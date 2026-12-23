//! Video stays in its planes, I420 or NV12, until the compositor draws it in painter order.
use crate::{
    App,
    streaming::{PlaneData, SLOTS},
};
use rune::compose::{DeviceKey, Frame};
use rune::gpu::{self, util::DeviceExt};
use rune::render::EffectSite;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub const VIDEO: u32 = 2;
/// A stream's picture, fitted inside its box and never cropped: a shared screen has things at
/// its very edge, such as window buttons and the clock.
pub fn picture(slot: usize, rotation: f32) -> rune::El {
    rune::effect(VIDEO).effect_data([slot as f32, rotation, 0.0, 0.0])
}
struct Picture {
    /// Unique per set of textures, so a placement knows when its bind group is stale.
    id: u64,
    layout: Layout,
    stamp: (u64, u64),
    /// One per plane.
    textures: Vec<gpu::Texture>,
    /// Brightness and both colours. NV12's colours lie in one plane, which is there twice.
    views: [gpu::TextureView; 3],
    staging: Vec<Staging>,
}
/// How a picture's planes are laid out in textures.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    size: (u32, u32),
    nv12: bool,
}
impl Layout {
    fn planes(self) -> usize {
        if self.nv12 { 2 } else { 3 }
    }
    fn extent(self, n: usize) -> gpu::Extent3d {
        let (w, h) = self.size;
        gpu::Extent3d {
            width: if n == 0 { w } else { w.div_ceil(2) },
            height: if n == 0 { h } else { h.div_ceil(2) },
            depth_or_array_layers: 1,
        }
    }
    /// The bytes of one row of pixels.
    fn row(self, n: usize) -> u32 {
        self.extent(n).width * if self.nv12 && n == 1 { 2 } else { 1 }
    }
    fn format(self, n: usize) -> gpu::TextureFormat {
        if self.nv12 && n == 1 {
            gpu::TextureFormat::Rg8Unorm
        } else {
            gpu::TextureFormat::R8Unorm
        }
    }
    /// How far apart the rows lie in a staging buffer.
    fn pitch(self, n: usize) -> u32 {
        self.row(n)
            .next_multiple_of(gpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }
    /// The bytes a plane takes in a staging buffer, up to where the next one may start.
    fn bytes(self, n: usize) -> u64 {
        (u64::from(self.pitch(n)) * u64::from(self.extent(n).height)).next_multiple_of(PLANE_START)
    }
}
/// What a plane's start in a staging buffer must be a multiple of: Direct3D 12 copies textures
/// from no other place.
const PLANE_START: u64 = 512;
/// A CPU-visible buffer a picture's planes are copied into for the GPU to fetch, used again
/// once it has. The queue's own `write_texture` makes a new buffer for every plane this large
/// and drops it after the frame, which cost more than copying the picture.
struct Staging {
    buffer: gpu::Buffer,
    /// Whether the GPU is done with it and it is mapped for the next picture.
    free: Arc<AtomicBool>,
}
/// The most buffers one picture has: one being filled while the GPU still fetches from two.
const STAGING: usize = 3;
impl Picture {
    /// Copies the planes, each with its row stride, into the textures through a staging
    /// buffer. `false` when none is free, or its memory can't be reached.
    fn stage(
        &mut self,
        device: &gpu::Device,
        encoder: &mut gpu::CommandEncoder,
        planes: &[(&[u8], usize)],
    ) -> bool {
        let layout = self.layout;
        let free = |staging: &Staging| staging.free.load(Ordering::Acquire);
        let staging = match self.staging.iter().position(free) {
            Some(n) => &self.staging[n],
            None if self.staging.len() < STAGING => {
                self.staging.push(Staging {
                    buffer: device.create_buffer(&gpu::BufferDescriptor {
                        label: Some("Video staging"),
                        size: (0..layout.planes()).map(|n| layout.bytes(n)).sum(),
                        usage: gpu::BufferUsages::MAP_WRITE | gpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: true,
                    }),
                    free: Arc::new(AtomicBool::new(true)),
                });
                self.staging.last().unwrap()
            }
            None => return false,
        };
        let Ok(mut mapped) = staging.buffer.get_mapped_range_mut(..) else {
            return false;
        };
        let mut at = 0;
        for (n, &(data, stride)) in planes.iter().enumerate() {
            let (row, pitch) = (layout.row(n) as usize, layout.pitch(n) as usize);
            let rows = layout.extent(n).height as usize;
            for (line, source) in data.chunks(stride).take(rows).enumerate() {
                let start = at + line * pitch;
                mapped
                    .slice(start..start + row)
                    .copy_from_slice(&source[..row]);
            }
            at += layout.bytes(n) as usize;
        }
        drop(mapped);
        staging.buffer.unmap();
        staging.free.store(false, Ordering::Release);
        let mut offset = 0;
        for (n, texture) in self.textures.iter().enumerate() {
            let extent = layout.extent(n);
            encoder.copy_buffer_to_texture(
                gpu::TexelCopyBufferInfo {
                    buffer: &staging.buffer,
                    layout: gpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(layout.pitch(n)),
                        rows_per_image: Some(extent.height),
                    },
                },
                gpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: gpu::Origin3d::ZERO,
                    aspect: gpu::TextureAspect::All,
                },
                extent,
            );
            offset += layout.bytes(n);
        }
        let free = staging.free.clone();
        encoder.map_buffer_on_submit(&staging.buffer, gpu::MapMode::Write, .., move |mapped| {
            // Left busy after a failure, which only a lost device brings.
            free.store(mapped.is_ok(), Ordering::Release);
        });
        true
    }
}
/// The uniform bytes `video.wgsl` reads as `Placement`.
const PLACEMENT_BYTES: usize = 96;
/// One drawn occurrence's uniform and bind group, kept across frames. Occurrences are told
/// apart by their order in the frame, so thumbnails and drag ghosts sharing a picture each
/// keep their own uniform.
struct Placement {
    slot: usize,
    picture: u64,
    bytes: [u8; PLACEMENT_BYTES],
    uniform: gpu::Buffer,
    group: gpu::BindGroup,
}
/// What `video.wgsl` reads: three planes, the placement and a sampler for its gathers.
fn bindings(device: &gpu::Device) -> gpu::BindGroupLayout {
    let entries: Vec<_> = (0..5)
        .map(|binding| gpu::BindGroupLayoutEntry {
            binding,
            visibility: gpu::ShaderStages::VERTEX_FRAGMENT,
            ty: match binding {
                3 => gpu::BindingType::Buffer {
                    ty: gpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                4 => gpu::BindingType::Sampler(gpu::SamplerBindingType::NonFiltering),
                _ => gpu::BindingType::Texture {
                    sample_type: gpu::TextureSampleType::Float { filterable: false },
                    view_dimension: gpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            },
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
        label: Some("I420"),
        entries: &entries,
    })
}
struct Gpu {
    layout: gpu::BindGroupLayout,
    nearest: gpu::Sampler,
    shader: gpu::ShaderModule,
    pipelines: Vec<(gpu::TextureFormat, gpu::RenderPipeline)>,
    pictures: [Option<Picture>; SLOTS],
    /// `draw` has no queue of its own; uniform updates go through this one.
    queue: gpu::Queue,
    next_picture: u64,
    placements: Vec<Option<Placement>>,
    /// Occurrences drawn so far this frame: the index of the next one's placement.
    drawn: usize,
}
impl Gpu {
    /// Drops the placements bound to a slot's old textures, so those textures can go.
    fn forget(&mut self, slot: usize) {
        for placement in &mut self.placements {
            if placement.as_ref().is_some_and(|p| p.slot == slot) {
                *placement = None;
            }
        }
    }
}
#[derive(Default)]
pub struct Videos {
    gpu: Option<(DeviceKey, Gpu)>,
}
impl Videos {
    /// Drops every texture, buffer and pipeline; `prepare` makes them again on the next device.
    pub fn release_gpu(&mut self) {
        self.gpu = None;
    }

    pub fn prepare(&mut self, f: &mut Frame<'_, App>) -> bool {
        if let Some((_, gpu)) = &mut self.gpu {
            gpu.drawn = 0;
        }
        let surfaces = &f.rt.state.server().streaming.surfaces;
        // The streams some painter draws this frame, exits and drag ghosts included. Only
        // those upload, and only those wake the window for each new frame.
        let mut drawn = [false; SLOTS];
        for (n, i) in f.rt.instances.iter().enumerate() {
            if i.params[1] == rune::render::KIND_EFFECT
                && f.rt.marks.get(n).copied().unwrap_or(0) & 0xff == VIDEO
                && let Some(slot) = drawn.get_mut(i.uv[0] as usize)
            {
                *slot = true;
            }
        }
        for (slot, drawn) in drawn.iter().enumerate() {
            let surface = surfaces.get(slot);
            surface.set_shown(*drawn);
            // An ended stream's picture goes, even when no video is left to draw.
            if surface.latest().is_none()
                && let Some((_, gpu)) = &mut self.gpu
                && gpu.pictures[slot].take().is_some()
            {
                gpu.forget(slot);
            }
            // Out of sight, a picture needs no buffers for new frames.
            if !drawn
                && let Some((_, gpu)) = &mut self.gpu
                && let Some(picture) = &mut gpu.pictures[slot]
            {
                picture.staging = Vec::new();
            }
        }
        if !drawn.contains(&true) {
            return false;
        }
        let key = f.device_key();
        if self.gpu.as_ref().is_none_or(|(k, _)| *k != key) {
            tracing::info!(gpu = rune::describe_gpu(f.device), "video drawn on");
            let layout = bindings(f.device);
            let shader = f.device.create_shader_module(gpu::ShaderModuleDescriptor {
                label: Some("I420 BT.601 limited"),
                source: gpu::ShaderSource::Wgsl(
                    format!(
                        "{}\n{}",
                        rune::render::CLIP_WGSL,
                        include_str!("video.wgsl")
                    )
                    .into(),
                ),
            });
            // Past the edge of a picture its last pixels go on, as they do for `textureLoad`.
            let nearest = f.device.create_sampler(&gpu::SamplerDescriptor {
                label: Some("Video plane"),
                ..Default::default()
            });
            self.gpu = Some((
                key,
                Gpu {
                    layout,
                    nearest,
                    shader,
                    pipelines: Vec::new(),
                    pictures: std::array::from_fn(|_| None),
                    queue: f.queue.clone(),
                    next_picture: 0,
                    placements: Vec::new(),
                    drawn: 0,
                },
            ));
        }
        let gpu = &mut self.gpu.as_mut().unwrap().1;
        for slot in (0..SLOTS).filter(|&slot| drawn[slot]) {
            let surface = surfaces.get(slot);
            // Only taking the handle locks the surface; the decoder publishes on meanwhile.
            let Some((frame, picture)) = surface.picture() else {
                continue;
            };
            let data = picture.planes();
            let (planes, nv12): (&[_], _) = match &data {
                PlaneData::I420(planes) => (&planes[..], false),
                PlaneData::Nv12(planes) => (&planes[..], true),
            };
            let layout = Layout {
                size: (frame.width, frame.height),
                nv12,
            };
            if (gpu.pictures[slot].as_ref()).is_none_or(|p| p.layout != layout) {
                let textures: Vec<_> = (0..layout.planes())
                    .map(|n| {
                        f.device.create_texture(&gpu::TextureDescriptor {
                            label: Some("Video plane"),
                            size: layout.extent(n),
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: gpu::TextureDimension::D2,
                            format: layout.format(n),
                            usage: gpu::TextureUsages::TEXTURE_BINDING
                                | gpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        })
                    })
                    .collect();
                let views = std::array::from_fn(|n| {
                    textures[n.min(textures.len() - 1)].create_view(&Default::default())
                });
                gpu.next_picture += 1;
                gpu.pictures[slot] = Some(Picture {
                    id: gpu.next_picture,
                    layout,
                    stamp: (0, 0),
                    textures,
                    views,
                    staging: Vec::new(),
                });
                gpu.forget(slot);
            }
            let p = gpu.pictures[slot].as_mut().unwrap();
            let stamp = (frame.generation, frame.sequence);
            if p.stamp == stamp {
                continue;
            }
            // Each plane straight from its owner's buffer, its row padding skipped by the copy.
            let complete = planes.iter().enumerate().all(|(n, &(data, stride))| {
                let (row, rows) = (layout.row(n) as usize, layout.extent(n).height as usize);
                stride >= row && data.len() >= stride * rows.saturating_sub(1) + row
            });
            if !complete {
                continue;
            }
            let staged = p.stage(f.device, f.encoder, planes);
            for (n, &(data, stride)) in planes.iter().enumerate().filter(|_| !staged) {
                let extent = layout.extent(n);
                f.queue.write_texture(
                    gpu::TexelCopyTextureInfo {
                        texture: &p.textures[n],
                        mip_level: 0,
                        origin: gpu::Origin3d::ZERO,
                        aspect: gpu::TextureAspect::All,
                    },
                    data,
                    gpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride as u32),
                        rows_per_image: Some(extent.height),
                    },
                    extent,
                );
            }
            p.stamp = stamp;
            surface.note_presented();
        }
        true
    }
    pub fn draw(
        &mut self,
        device: &gpu::Device,
        pass: &mut gpu::RenderPass<'_>,
        site: &EffectSite<'_>,
    ) {
        if site.mark & 0xff != VIDEO {
            return;
        }
        let Some((_, gpu)) = &mut self.gpu else {
            return;
        };
        let slot = site.data[0] as usize;
        if slot >= SLOTS || gpu.pictures[slot].is_none() {
            return;
        }
        if !gpu.pipelines.iter().any(|(fmt, _)| *fmt == site.format) {
            let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
                label: Some("I420"),
                bind_group_layouts: &[Some(&gpu.layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
                label: Some("I420"),
                layout: Some(&layout),
                vertex: gpu::VertexState {
                    module: &gpu.shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: gpu::PrimitiveState {
                    topology: gpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(gpu::FragmentState {
                    module: &gpu.shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(gpu::ColorTargetState {
                        format: site.format,
                        blend: Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: gpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
            gpu.pipelines.push((site.format, pipeline));
        }
        let p = gpu.pictures[slot].as_ref().unwrap();
        let mut bytes = [0u8; PLACEMENT_BYTES];
        let words = (site.instance.rect.into_iter().chain(site.instance.clip))
            .map(f32::to_ne_bytes)
            .chain(site.instance.fade.map(u32::to_ne_bytes))
            .chain(
                [
                    site.size[0] as f32,
                    site.size[1] as f32,
                    site.origin[0],
                    site.origin[1],
                    p.layout.size.0 as f32,
                    p.layout.size.1 as f32,
                    site.data[1],
                    f32::from(site.srgb_blend),
                    site.instance.fill[3],
                    f32::from(p.layout.nv12),
                    0.0,
                    0.0,
                ]
                .map(f32::to_ne_bytes),
            );
        for (word, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *word = value;
        }
        // A distinct uniform per occurrence: thumbnails and drag ghosts can share a picture.
        // Each keeps its buffer and bind group across frames, rewritten only when it moves.
        let k = gpu.drawn;
        gpu.drawn += 1;
        if gpu.placements.len() <= k {
            gpu.placements.resize_with(k + 1, || None);
        }
        let placement = &mut gpu.placements[k];
        match placement {
            Some(cached) if cached.slot == slot && cached.picture == p.id => {
                if cached.bytes != bytes {
                    // Staged now, applied before the submit that carries this pass.
                    gpu.queue.write_buffer(&cached.uniform, 0, &bytes);
                    cached.bytes = bytes;
                }
            }
            _ => {
                let uniform = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
                    label: Some("I420 placement"),
                    contents: &bytes,
                    usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
                });
                let group = device.create_bind_group(&gpu::BindGroupDescriptor {
                    label: Some("I420"),
                    layout: &gpu.layout,
                    entries: &[
                        gpu::BindGroupEntry {
                            binding: 0,
                            resource: gpu::BindingResource::TextureView(&p.views[0]),
                        },
                        gpu::BindGroupEntry {
                            binding: 1,
                            resource: gpu::BindingResource::TextureView(&p.views[1]),
                        },
                        gpu::BindGroupEntry {
                            binding: 2,
                            resource: gpu::BindingResource::TextureView(&p.views[2]),
                        },
                        gpu::BindGroupEntry {
                            binding: 3,
                            resource: uniform.as_entire_binding(),
                        },
                        gpu::BindGroupEntry {
                            binding: 4,
                            resource: gpu::BindingResource::Sampler(&gpu.nearest),
                        },
                    ],
                });
                *placement = Some(Placement {
                    slot,
                    picture: p.id,
                    bytes,
                    uniform,
                    group,
                });
            }
        }
        let group = &placement.as_ref().unwrap().group;
        pass.set_pipeline(
            &gpu.pipelines
                .iter()
                .find(|(fmt, _)| *fmt == site.format)
                .unwrap()
                .1,
        );
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..4, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::render::Gpu as Device;

    /// What `video.wgsl` makes of an I420 picture drawn over a whole target of `size`, as RGBA,
    /// and the milliseconds the GPU took for each of `frames`.
    fn drawn(
        gpu: &Device,
        planes: [&[u8]; 3],
        picture: (u32, u32),
        size: (u32, u32),
        frames: usize,
    ) -> (Vec<u8>, Vec<f64>) {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let layout = Layout {
            size: picture,
            nv12: false,
        };
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: None,
            source: gpu::ShaderSource::Wgsl(
                format!(
                    "{}\n{}",
                    rune::render::CLIP_WGSL,
                    include_str!("video.wgsl")
                )
                .into(),
            ),
        });
        let format = gpu::TextureFormat::Rgba8Unorm;
        let bindings = bindings(device);
        let planned = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bindings)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&planned),
            vertex: gpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(gpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let views = [0, 1, 2].map(|n| {
            let texture = device.create_texture(&gpu::TextureDescriptor {
                label: None,
                size: layout.extent(n),
                mip_level_count: 1,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                format: layout.format(n),
                usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                texture.as_image_copy(),
                planes[n],
                gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layout.row(n)),
                    rows_per_image: None,
                },
                layout.extent(n),
            );
            texture.create_view(&Default::default())
        });
        let (w, h) = (size.0 as f32, size.1 as f32);
        let mut placement = vec![0.0, 0.0, w, h, 0.0, 0.0, w, h];
        placement.extend([0.0; 4]);
        placement.extend([w, h, 0.0, 0.0, picture.0 as f32, picture.1 as f32, 0.0, 1.0]);
        placement.extend([1.0, 0.0, 0.0, 0.0]);
        let placement: Vec<u8> = placement
            .iter()
            .flat_map(|v: &f32| v.to_ne_bytes())
            .collect();
        assert_eq!(placement.len(), PLACEMENT_BYTES);
        let uniform = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
            label: None,
            contents: &placement,
            usage: gpu::BufferUsages::UNIFORM,
        });
        let nearest = device.create_sampler(&gpu::SamplerDescriptor::default());
        let view = gpu::BindingResource::TextureView;
        let resources = [
            view(&views[0]),
            view(&views[1]),
            view(&views[2]),
            uniform.as_entire_binding(),
            gpu::BindingResource::Sampler(&nearest),
        ];
        let entries: Vec<_> = (0..)
            .zip(resources)
            .map(|(binding, resource)| gpu::BindGroupEntry { binding, resource })
            .collect();
        let group = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: None,
            layout: &bindings,
            entries: &entries,
        });
        let target = device.create_texture(&gpu::TextureDescriptor {
            label: None,
            size: gpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format,
            usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let shown = target.create_view(&Default::default());
        let buffer = |size, usage| {
            device.create_buffer(&gpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let pitch = (size.0 * 4).next_multiple_of(gpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let read = gpu::BufferUsages::MAP_READ | gpu::BufferUsages::COPY_DST;
        let pixels = buffer(u64::from(pitch * size.1), read);
        let times = buffer(16, read);
        let resolved = buffer(
            16,
            gpu::BufferUsages::QUERY_RESOLVE | gpu::BufferUsages::COPY_SRC,
        );
        let stamps = device.create_query_set(&gpu::QuerySetDescriptor {
            label: None,
            ty: gpu::QueryType::Timestamp,
            count: 2,
        });
        let bytes = |buffer: &gpu::Buffer| {
            buffer.map_async(gpu::MapMode::Read, .., |mapped| mapped.unwrap());
            device.poll(gpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buffer.get_mapped_range(..).unwrap().to_vec();
            buffer.unmap();
            bytes
        };
        let mut took = Vec::new();
        for _ in 0..frames {
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &shown,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                depth_stencil_attachment: None,
                timestamp_writes: Some(gpu::RenderPassTimestampWrites {
                    query_set: &stamps,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..4, 0..1);
            drop(pass);
            encoder.resolve_query_set(&stamps, 0..2, &resolved, 0);
            encoder.copy_buffer_to_buffer(&resolved, 0, &times, 0, 16);
            queue.submit([encoder.finish()]);
            let ticks = bytes(&times);
            let ticks = ticks.as_chunks::<8>().0;
            let [from, to] = [0, 1].map(|n| u64::from_ne_bytes(ticks[n]));
            took.push((to - from) as f64 * f64::from(queue.get_timestamp_period()) / 1e6);
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            gpu::TexelCopyBufferInfo {
                buffer: &pixels,
                layout: gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: None,
                },
            },
            target.size(),
        );
        queue.submit([encoder.finish()]);
        let rows = bytes(&pixels);
        let rows = rows.chunks(pitch as usize);
        let rgba = rows.flat_map(|row| &row[..size.0 as usize * 4]).copied();
        (rgba.collect(), took)
    }

    /// Enlarging sharpens edges without a halo, changes no colour, and stays cheap. Set
    /// `WGPU_ADAPTER_NAME` to measure another GPU than the one that drives the display.
    #[test]
    #[ignore = "Draws on the GPU"]
    fn an_enlarged_picture_is_crisp_true_and_cheap() {
        let wanted = gpu::Features::TIMESTAMP_QUERY;
        let gpu = Device::try_with_features(Device::instance(), None, wanted).unwrap();
        println!("{}", rune::describe_gpu(&gpu.device));
        gpu::register_wgsl_compiler();
        gpu.device
            .on_uncaptured_error(Arc::new(|error: gpu::Error| panic!("{error}")));

        // Squares of 16 pixels in every brightness, each with colours of its own.
        let (w, h) = (256_usize, 256_usize);
        let square = |x: usize, y: usize, size: usize| (y / size) * (w / 16) + x / size;
        let y: Vec<u8> = (0..w * h).map(|n| square(n % w, n / w, 16) as u8).collect();
        let half = w / 2;
        let colour = |times: usize| -> Vec<u8> {
            let place = |n| square(n % half, n / half, 8);
            (0..half * half)
                .map(|n| (place(n) * times % 256) as u8)
                .collect()
        };
        let (cb, cr) = (colour(37), colour(101));
        let picture = (w as u32, h as u32);
        let at = |pixels: &[u8], width: usize, x: usize, y: usize| -> [u8; 3] {
            let at = (y * width + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        let (same, _) = drawn(&gpu, [&y, &cb, &cr], picture, picture, 1);
        let (large, _) = drawn(&gpu, [&y, &cb, &cr], picture, (640, 640), 1);
        for (x, y) in (0..16).flat_map(|y| (0..16).map(move |x| (x, y))) {
            let large = at(&large, 640, x * 40 + 20, y * 40 + 20);
            let same = at(&same, w, x * 16 + 8, y * 16 + 8);
            assert!(
                (0..3).all(|n| large[n].abs_diff(same[n]) <= 1),
                "square {x} {y} keeps its colour: {large:?}, not {same:?}"
            );
        }

        // A black and white edge, twice the size: linear filtering would go a quarter of the way
        // on the dark side of it, and three on the other.
        let grey = vec![128; half * half];
        let y: Vec<u8> = (0..w * h)
            .map(|n| if n % w < 128 { 16 } else { 235 })
            .collect();
        let (edge, _) = drawn(&gpu, [&y, &grey, &grey], picture, (512, 512), 1);
        let row: Vec<u8> = (250..262).map(|x| at(&edge, 512, x, 100)[0]).collect();
        println!("{row:?}");
        assert!(row.is_sorted(), "no halo: {row:?}");
        assert!(
            row[4] == 0 && row[7] == 255,
            "none beyond the pixels beside it"
        );
        assert!(row[5] < 56 && row[6] > 199, "{row:?}");

        // 1080p on a 4K screen.
        let picture = (1920, 1080);
        let noise: Vec<u8> = (0..1920 * 1080u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let colour = &noise[..960 * 540];
        let (_, mut took) = drawn(&gpu, [&noise, colour, colour], picture, (3840, 2160), 100);
        took.sort_by(f64::total_cmp);
        println!("1080p on 4K: {:.3} ms, {:.3} at worst", took[50], took[99]);
        assert!(took[50] < 8.0, "{} ms", took[50]);
    }

    /// Every plane has to start where Direct3D 12 can copy a texture from, whatever the size,
    /// and its rows must not reach into the next one.
    #[test]
    fn staging_planes_start_where_a_copy_can() {
        for size in [
            (1, 1),
            (2, 2),
            (161, 91),
            (640, 361),
            (1366, 768),
            (2560, 1440),
        ] {
            for nv12 in [false, true] {
                let layout = Layout { size, nv12 };
                let mut at = 0;
                for n in 0..layout.planes() {
                    let extent = layout.extent(n);
                    let texel = layout.format(n).block_copy_size(None).unwrap();
                    assert_eq!(layout.row(n), extent.width * texel, "{size:?} {n}");
                    assert_eq!(layout.pitch(n) % gpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
                    assert!(layout.pitch(n) >= layout.row(n));
                    assert_eq!(at % PLANE_START, 0, "{size:?} {n}");
                    let used = u64::from(layout.pitch(n)) * u64::from(extent.height);
                    assert!(layout.bytes(n) >= used);
                    at += layout.bytes(n);
                }
            }
        }
    }
}
