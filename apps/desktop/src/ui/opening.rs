//! A can being opened: it walks out of the dark, tells what it is clue by clue, and its drink
//! forms the card and spells out how rare it is. `walkout` works out what happens, `pours` how
//! the liquid moves before that, `forming` what it forms, the crate `flexspeak-fluid` moves it, and
//! this draws it, in two slots of the view: the light in the cabinet, which lies behind the card,
//! and the can with its drink, which lies over it.

mod forming;
mod letters;
mod pours;
mod walkout;
mod worker;

use rune::compose::{DeviceKey, Frame};
use rune::gpu::{self, util::DeviceExt};
use rune::render::{EffectSite, Instance};

use crate::App;
use crate::monster::Rarity;
use walkout::{EYE, POINTS_PER_MM, Walkout};
use worker::Worker;

/// The light in the cabinet, and the can with its drink.
const LIGHT: u32 = 4;
const DRINK: u32 = 5;

pub fn is_mark(mark: u32) -> bool {
    matches!(mark, LIGHT | DRINK)
}

/// Where the middle of the card is in the cabinet, in points.
#[derive(Debug, Clone, Copy)]
pub enum CardAt {
    /// Over the cabinet's own middle.
    OverMiddle(f32),
    FromTop(f32),
}

/// The light in the cabinet, which fills it. `radius` is that of the cabinet's corners, and
/// `room` how wide it will be once it has opened up.
pub fn light(card: CardAt, radius: f32, room: f32) -> rune::El {
    let (from_top, by) = match card {
        CardAt::OverMiddle(by) => (0.0, by),
        CardAt::FromTop(by) => (1.0, by),
    };
    rune::effect(LIGHT)
        .effect_data([from_top, by, radius, room])
        .effect_applies_opacity(true)
        .a11y_hidden()
}

/// The can and its drink, over everything they may reach. Where they are is up to `light`.
pub fn drink() -> rune::El {
    rune::effect(DRINK)
        .effect_applies_opacity(true)
        .a11y_hidden()
}

/// Whether a card of this rarity splashes out of the cabinet, over the page. Only the rarest,
/// so that it stays an event.
fn spills(rarity: Rarity) -> bool {
    rarity == Rarity::Legendary
}

/// The drops' textures and the lit picture hold no more pixels than this. A window with more is
/// drawn coarser: it is a splash, and a weak graphics chip has to keep up with it.
const FIELD_PIXELS: f32 = 1_100_000.0;
const LIT_PIXELS: f32 = 2_600_000.0;
/// Pixels a millimetre the drops are drawn with at most.
const FIELD_SHARPNESS: f32 = 2.6;
const CAN_PIXELS: f32 = 720.0;

const SUMS: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;
const SURFACE: gpu::TextureFormat = gpu::TextureFormat::Rg32Float;
const PICTURE: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;
const CAN_DEPTH: gpu::TextureFormat = gpu::TextureFormat::R16Float;

/// The bytes of the shader's `Scene`, `Placed` and one drop.
const SCENE_SIZE: usize = 21 * 16;
const PLACED_SIZE: usize = 5 * 16;
const DROP_SIZE: u64 = 32;
/// The buffer holds the most an opening ever has, so that it isn't made anew in the middle of one.
const MOST_DROPS: u64 = 8192;

fn bytes(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_ne_bytes).collect()
}

/// The part of the window the drink is drawn in, and how finely.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Region {
    /// Left, top, width and height in the window, in device pixels.
    rect: [f32; 4],
    /// The drops' textures: their size, and their pixels for a device pixel.
    field: [u32; 2],
    field_scale: f32,
    lit: [u32; 2],
    lit_scale: f32,
}

impl Region {
    /// `sharpness` is device pixels a millimetre.
    fn new(rect: [f32; 4], sharpness: f32) -> Self {
        let area = (rect[2] * rect[3]).max(1.0);
        let lit_scale = (LIT_PIXELS / area).sqrt().min(1.0);
        let field_scale = (FIELD_PIXELS / area)
            .sqrt()
            .min(FIELD_SHARPNESS / sharpness)
            .min(1.0);
        let size = |scale: f32| [rect[2], rect[3]].map(|v| (v * scale).ceil().max(1.0) as u32);
        Self {
            rect,
            field: size(field_scale),
            field_scale,
            lit: size(lit_scale),
            lit_scale,
        }
    }
}

/// Whether two rectangles, as left, top, width and height, have more than an edge in common.
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    [0, 1].into_iter().all(|axis| {
        let ends = (a[axis] + a[axis + 2]).min(b[axis] + b[axis + 2]);
        ends - a[axis].max(b[axis]) >= 2.0
    })
}

/// The cabinet as it is once it has opened up to `wide`. It is drawn whole from the start and
/// wherever it is scrolled to: textures of another size for every frame it moves in would make
/// it stutter.
fn whole_cabinet([left, top, width, height]: [f32; 4], wide: f32) -> [f32; 4] {
    const STEP: f32 = 64.0;
    let high = (height / STEP).ceil() * STEP;
    [left.floor(), top.floor(), wide.max(width).ceil(), high]
}

struct Pipelines {
    drops: gpu::RenderPipeline,
    smooth_first: gpu::RenderPipeline,
    smooth_across: gpu::RenderPipeline,
    smooth_down: gpu::RenderPipeline,
    can: gpu::RenderPipeline,
    light: gpu::RenderPipeline,
    smaller: [gpu::RenderPipeline; 3],
    spread_across: gpu::RenderPipeline,
    spread_down: gpu::RenderPipeline,
}

struct Gpu {
    shader: gpu::ShaderModule,
    scene_layout: gpu::BindGroupLayout,
    textures_layout: gpu::BindGroupLayout,
    placed_layout: gpu::BindGroupLayout,
    pipelines: Pipelines,
    /// What draws the light and the drink into the window, for each format of target.
    shown: Vec<(gpu::TextureFormat, [gpu::RenderPipeline; 2])>,
    sampler: gpu::Sampler,
    scene: gpu::Buffer,
    scene_group: gpu::BindGroup,
    /// Stand in for textures a pass doesn't read.
    blank: gpu::TextureView,
    blank_surface: gpu::TextureView,
}

/// Textures the size of one region, and what binds them for each pass.
struct Canvas {
    size: ([u32; 2], [u32; 2]),
    sums: [gpu::TextureView; 2],
    surface: [gpu::TextureView; 2],
    can: [gpu::TextureView; 2],
    lit: gpu::TextureView,
    /// Each level of the bloom twice, to blur it from one to the other.
    bloom: [[gpu::TextureView; 2]; 3],
    /// For the passes, in the order they run.
    read_sums: gpu::BindGroup,
    read_surface: [gpu::BindGroup; 2],
    read_all: gpu::BindGroup,
    read_lit: gpu::BindGroup,
    read_bloom: [[gpu::BindGroup; 2]; 3],
    read_picture: gpu::BindGroup,
}

const BLOOM_SHARES: [u32; 3] = [2, 8, 24];

impl Gpu {
    fn new(device: &gpu::Device) -> Self {
        let uniform = |label, size: usize| {
            device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[gpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: gpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: gpu::BindingType::Buffer {
                        ty: gpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: gpu::BufferSize::new(size as u64),
                    },
                    count: None,
                }],
            })
        };
        let scene_layout = uniform("opening scene", SCENE_SIZE);
        let placed_layout = uniform("opening slot", PLACED_SIZE);
        let texture = |binding, filterable| gpu::BindGroupLayoutEntry {
            binding,
            visibility: gpu::ShaderStages::FRAGMENT,
            ty: gpu::BindingType::Texture {
                sample_type: gpu::TextureSampleType::Float { filterable },
                view_dimension: gpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let textures_layout = device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
            label: Some("opening textures"),
            entries: &[
                texture(0, true),
                texture(1, true),
                texture(2, true),
                texture(3, true),
                texture(4, false),
                gpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: gpu::ShaderStages::FRAGMENT,
                    ty: gpu::BindingType::Sampler(gpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("opening"),
            source: gpu::ShaderSource::Wgsl(
                [
                    rune::render::CLIP_WGSL,
                    super::can3d::CAN_SHAPE_WGSL,
                    include_str!("opening/opening.wgsl"),
                ]
                .join("\n")
                .into(),
            ),
        });
        let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("opening"),
            bind_group_layouts: &[Some(&scene_layout), Some(&textures_layout)],
            immediate_size: 0,
        });
        let pass = |entry, formats: &[gpu::TextureFormat]| {
            let targets: Vec<_> = formats.iter().map(|format| target(*format, None)).collect();
            pipeline(device, &layout, &shader, ("whole", &[]), entry, &targets)
        };
        let adding = gpu::BlendComponent {
            src_factor: gpu::BlendFactor::One,
            dst_factor: gpu::BlendFactor::One,
            operation: gpu::BlendOperation::Add,
        };
        let adding = gpu::BlendState {
            color: adding,
            alpha: adding,
        };
        let drop = gpu::VertexBufferLayout {
            array_stride: DROP_SIZE,
            step_mode: gpu::VertexStepMode::Instance,
            attributes: &gpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
        };
        let pipelines = Pipelines {
            drops: pipeline(
                device,
                &layout,
                &shader,
                ("drop_at", &[Some(drop)]),
                "drop_add",
                &[target(SUMS, Some(adding)), target(SUMS, Some(adding))],
            ),
            smooth_first: pass("smooth_first", &[SURFACE]),
            smooth_across: pass("smooth_across", &[SURFACE]),
            smooth_down: pass("smooth_down", &[SURFACE]),
            can: pass("can", &[PICTURE, CAN_DEPTH]),
            light: pass("light", &[PICTURE]),
            smaller: ["bright", "smaller_eighth", "smaller_last"]
                .map(|entry| pass(entry, &[PICTURE])),
            spread_across: pass("spread_across", &[PICTURE]),
            spread_down: pass("spread_down", &[PICTURE]),
        };
        let sampler = device.create_sampler(&gpu::SamplerDescriptor {
            label: Some("opening"),
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            ..Default::default()
        });
        let scene = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("opening scene"),
            size: SCENE_SIZE as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_group = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("opening scene"),
            layout: &scene_layout,
            entries: &[gpu::BindGroupEntry {
                binding: 0,
                resource: scene.as_entire_binding(),
            }],
        });
        Self {
            shader,
            scene_layout,
            textures_layout,
            placed_layout,
            pipelines,
            shown: Vec::new(),
            sampler,
            scene,
            scene_group,
            blank: texture_view(device, [1, 1], SUMS),
            blank_surface: texture_view(device, [1, 1], SURFACE),
        }
    }

    /// Builds what draws into targets of `format`, unless it's built.
    fn add_format(&mut self, device: &gpu::Device, format: gpu::TextureFormat) {
        if self.shown.iter().any(|(f, _)| *f == format) {
            return;
        }
        let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("opening slot"),
            bind_group_layouts: &[
                Some(&self.scene_layout),
                Some(&self.textures_layout),
                Some(&self.placed_layout),
            ],
            immediate_size: 0,
        });
        let over = Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let shown = ["fog", "show"].map(|entry| {
            let targets = [target(format, over)];
            pipeline(
                device,
                &layout,
                &self.shader,
                ("slot", &[]),
                entry,
                &targets,
            )
        });
        self.shown.push((format, shown));
    }

    /// Binds the textures a pass reads: up to four for the sampler, and one that isn't.
    fn textures(
        &self,
        device: &gpu::Device,
        sampled: &[&gpu::TextureView],
        surface: Option<&gpu::TextureView>,
    ) -> gpu::BindGroup {
        let view = |binding: usize| gpu::BindGroupEntry {
            binding: binding as u32,
            resource: gpu::BindingResource::TextureView(
                sampled.get(binding).copied().unwrap_or(&self.blank),
            ),
        };
        device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("opening textures"),
            layout: &self.textures_layout,
            entries: &[
                view(0),
                view(1),
                view(2),
                view(3),
                gpu::BindGroupEntry {
                    binding: 4,
                    resource: gpu::BindingResource::TextureView(
                        surface.unwrap_or(&self.blank_surface),
                    ),
                },
                gpu::BindGroupEntry {
                    binding: 5,
                    resource: gpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn canvas(&self, device: &gpu::Device, field: [u32; 2], lit: [u32; 2]) -> Canvas {
        let new = |size, format| texture_view(device, size, format);
        let sums = [new(field, SUMS), new(field, SUMS)];
        let surface = [new(field, SURFACE), new(field, SURFACE)];
        let square = [CAN_PIXELS as u32; 2];
        let can = [new(square, PICTURE), new(square, CAN_DEPTH)];
        let picture = new(lit, PICTURE);
        let bloom = BLOOM_SHARES.map(|share| {
            let size = lit.map(|v| v.div_ceil(share));
            [new(size, PICTURE), new(size, PICTURE)]
        });
        let read = |view: &gpu::TextureView| self.textures(device, &[view], None);
        Canvas {
            size: (field, lit),
            read_sums: read(&sums[0]),
            read_surface: [0, 1].map(|n| self.textures(device, &[], Some(&surface[n]))),
            read_all: self.textures(
                device,
                &[&sums[0], &sums[1], &can[0], &can[1]],
                Some(&surface[1]),
            ),
            read_lit: read(&picture),
            read_bloom: [0, 1, 2].map(|n| [0, 1].map(|side| read(&bloom[n][side]))),
            read_picture: self.textures(
                device,
                &[&picture, &bloom[0][0], &bloom[1][0], &bloom[2][0]],
                None,
            ),
            sums,
            surface,
            can,
            lit: picture,
            bloom,
        }
    }
}

fn target(
    format: gpu::TextureFormat,
    blend: Option<gpu::BlendState>,
) -> Option<gpu::ColorTargetState> {
    Some(gpu::ColorTargetState {
        format,
        blend,
        write_mask: gpu::ColorWrites::ALL,
    })
}

fn pipeline(
    device: &gpu::Device,
    layout: &gpu::PipelineLayout,
    shader: &gpu::ShaderModule,
    (vertex, buffers): (&str, &[Option<gpu::VertexBufferLayout<'_>>]),
    entry: &str,
    targets: &[Option<gpu::ColorTargetState>],
) -> gpu::RenderPipeline {
    // `whole` covers the target with one triangle; the others are quads.
    let topology = if vertex == "whole" {
        gpu::PrimitiveTopology::TriangleList
    } else {
        gpu::PrimitiveTopology::TriangleStrip
    };
    device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: gpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: gpu::PrimitiveState {
            topology,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(gpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn texture_view(
    device: &gpu::Device,
    [width, height]: [u32; 2],
    format: gpu::TextureFormat,
) -> gpu::TextureView {
    let texture = device.create_texture(&gpu::TextureDescriptor {
        label: Some("opening"),
        size: gpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

/// The opening's shaders and pipelines, built ahead of time on another thread (`warm`).
pub struct Warm(Gpu);

/// Builds what drawing an opening takes on `device`, with a pipeline for each of `formats`, and
/// draws a few pixels with all of it: some drivers finish a pipeline only when it is first used,
/// which would be the first frame of an opening.
pub fn warm(device: &gpu::Device, queue: &gpu::Queue, formats: &[gpu::TextureFormat]) -> Warm {
    let mut gpu = Gpu::new(device);
    for &format in formats {
        gpu.add_format(device, format);
    }
    gpu.try_out(device, queue);
    Warm(gpu)
}

/// The opening on show, if one is: what happens in it, and the textures it is drawn on.
struct Showing {
    /// The reveal's id, and the room its cabinet has: another of either starts it anew.
    of: (u64, u32),
    /// Where the can and the light are; the drink is the worker's.
    walkout: Walkout,
    worker: Worker,
    /// For the drink within the cabinet, and for what spills over the page; and which of them
    /// this frame is drawn on.
    canvases: [Option<Canvas>; 2],
    spilt: bool,
    drops: Option<(gpu::Buffer, u64)>,
    /// The drops of this frame, on their way into that.
    written: Vec<u8>,
}

#[derive(Default)]
pub struct Openings {
    gpu: Option<(DeviceKey, Gpu)>,
    showing: Option<Showing>,
    /// Whether this frame drew the drink's textures.
    drawn: bool,
}

impl Openings {
    /// Lets go of everything on the device; it is built again on the next one.
    pub fn release_gpu(&mut self) {
        self.gpu = None;
        self.drawn = false;
        if let Some(showing) = &mut self.showing {
            showing.canvases = [None, None];
            showing.drops = None;
        }
    }

    /// Takes what `warm` built for the device `key`, unless that's already made.
    pub fn adopt(&mut self, key: DeviceKey, warm: Warm) {
        if !self.built_for(key) {
            self.gpu = Some((key, warm.0));
        }
    }

    pub fn built_for(&self, key: DeviceKey) -> bool {
        self.gpu.as_ref().is_some_and(|(k, _)| *k == key)
    }

    /// Moves the opening on to this frame's moment and draws it into its textures. Returns
    /// whether there is one on show.
    pub fn prepare(&mut self, f: &mut Frame<'_, App>) -> bool {
        self.drawn = false;
        let slot = |mark: u32| {
            f.rt.effect_slots()
                .find(|slot| slot.mark == mark)
                .map(|slot| (slot.rect, slot.scale, slot.data))
        };
        let seen =
            f.rt.state
                .monster
                .reveal
                .as_ref()
                .and_then(|reveal| Some((reveal, slot(LIGHT)?, slot(DRINK)?)));
        let Some((reveal, (cabinet, scale, data), (over, ..))) = seen else {
            // Its textures take some tens of megabytes.
            self.showing = None;
            return false;
        };
        let [from_top, by, radius, room] = data;
        // On the clock that times its beats. `rt.t`, which motion runs on, falls behind that
        // whenever a frame comes late.
        let (rarity, t) = (reveal.rarity, reveal.at(f.rt.clock));
        let of = (reveal.id, room as u32);
        if self.showing.as_ref().is_none_or(|showing| showing.of != of) {
            let canvases = self.showing.take().map(|showing| showing.canvases);
            self.showing = Some(Showing {
                of,
                walkout: Walkout::new(reveal, room, t),
                worker: Worker::new(Walkout::new(reveal, room, t)),
                canvases: canvases.unwrap_or_default(),
                spilt: false,
                drops: None,
                written: Vec::new(),
            });
        }
        let key = f.device_key();
        if !self.built_for(key) {
            self.gpu = Some((key, Gpu::new(f.device)));
        }
        let Some(showing) = &mut self.showing else {
            return false;
        };
        if super::headless() {
            showing.worker.wait_for(t);
        } else {
            showing.worker.advance(t, &mut showing.walkout);
        }

        // The cabinet can be scrolled out of the page.
        if !overlaps(cabinet, over) {
            return true;
        }
        let sharpness = POINTS_PER_MM * scale;
        let within = Region::new(whole_cabinet(cabinet, room * scale), sharpness);
        let beyond = Region::new(over.map(f32::floor), sharpness);
        // A larger region is drawn coarser, so from the start it would tell which one spills.
        let spilt = spills(rarity) && showing.walkout.opened(t);
        let region = if spilt { beyond } else { within };
        let [left, top, width, height] = cabinet;
        let card = if from_top > 0.5 {
            top + by * scale
        } else {
            top + height / 2.0 - by * scale
        };
        let middle = [left + width / 2.0, card];
        let Some((_, gpu)) = &self.gpu else {
            return true;
        };
        let scene = scene(
            &showing.walkout,
            t,
            &region,
            middle,
            (cabinet, radius * scale, scale),
        );
        f.queue.write_buffer(&gpu.scene, 0, &bytes(scene.values));
        let count = showing.upload(f.device, f.queue, t);
        let missing = |canvas: &Option<Canvas>, region: &Region| {
            let size = (region.field, region.lit);
            canvas.as_ref().is_none_or(|had| had.size != size)
        };
        let [first, second] = &mut showing.canvases;
        let canvas = if spilt { &mut *second } else { &mut *first };
        if missing(canvas, &region) {
            *canvas = Some(gpu.canvas(f.device, region.field, region.lit));
        } else if spills(rarity) && missing(second, &beyond) {
            // Made while there is time, and not by the frame it opens in.
            *second = Some(gpu.canvas(f.device, beyond.field, beyond.lit));
        }
        showing.spilt = spilt;
        if let (Some(canvas), Some((drops, _))) = (showing.canvas(), &showing.drops) {
            gpu.paint(f.encoder, canvas, drops, count, scene.can);
            self.drawn = true;
        }
        true
    }

    /// Draws one of the two slots into the window.
    pub fn draw(
        &mut self,
        key: DeviceKey,
        device: &gpu::Device,
        pass: &mut gpu::RenderPass<'_>,
        site: &EffectSite<'_>,
    ) {
        let mark = site.mark & 0xff;
        if !is_mark(mark) || !self.drawn {
            return;
        }
        let Some((_, gpu)) = self.gpu.as_mut().filter(|(k, _)| *k == key) else {
            return;
        };
        gpu.add_format(device, site.format);
        let Some(canvas) = self.showing.as_ref().and_then(Showing::canvas) else {
            return;
        };
        let Some((_, shown)) = gpu.shown.iter().find(|(f, _)| *f == site.format) else {
            return;
        };
        let placed = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
            label: Some("opening slot"),
            contents: &placement(
                site.instance,
                site.origin,
                site.size,
                site.opacity,
                site.srgb_blend,
            ),
            usage: gpu::BufferUsages::UNIFORM,
        });
        let group = gpu.placed(device, &placed);
        pass.set_pipeline(&shown[usize::from(mark == DRINK)]);
        pass.set_bind_group(0, &gpu.scene_group, &[]);
        pass.set_bind_group(1, &canvas.read_picture, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.draw(0..4, 0..1);
    }
}

/// The shader's `Placed`: where a slot is, and in which target.
fn placement(
    instance: &Instance,
    origin: [f32; 2],
    size: [u32; 2],
    opacity: f32,
    srgb: bool,
) -> Vec<u8> {
    let mut placed = bytes(instance.rect.into_iter().chain(instance.clip));
    placed.extend(instance.fade.into_iter().flat_map(u32::to_ne_bytes));
    placed.extend(bytes([
        size[0] as f32,
        size[1] as f32,
        origin[0],
        origin[1],
        opacity,
        f32::from(srgb),
        0.0,
        0.0,
    ]));
    debug_assert_eq!(placed.len(), PLACED_SIZE);
    placed
}

struct Scene {
    values: Vec<f32>,
    /// How many pixels of its texture the can takes on each side, or 0 when it isn't there.
    can: u32,
}

/// The shader's `Scene` at the moment `t`. `middle` is where the card's middle is in the window;
/// the cabinet comes with its corners' radius and the pixels a point takes.
fn scene(
    walkout: &Walkout,
    t: f32,
    region: &Region,
    middle: [f32; 2],
    (cabinet, radius, scale): ([f32; 4], f32, f32),
) -> Scene {
    let (can, light) = (walkout.can(t), walkout.light(t));
    let sharpness = POINTS_PER_MM * scale;
    let middle = [
        middle[0] + light.kick[0] * scale,
        middle[1] + light.kick[1] * scale,
    ];
    let [r, g, b] = light.colour;
    let place = |[x, y]: [f32; 2]| [middle[0] + x * sharpness, middle[1] - y * sharpness];
    let near = EYE / (EYE - can.at[2]);
    let [can_x, can_y] = place([can.at[0] * near, can.at[1] * near]);
    // The can turns in a ball 92 mm across, which nearness makes a little larger.
    let half = 98.0 * can.scale * near * sharpness;
    let can_scale = (CAN_PIXELS / (half * 2.0)).min(1.0);
    let can_pixels = (half * 2.0 * can_scale).floor();
    let source = place(light.from);
    let vec3 = |[x, y, z]: [f32; 3], w: f32| [x, y, z, w];
    // Until the can opens, light on the page would tell which one spills.
    let kept_in = !spills(walkout.rarity) || !walkout.opened(t);
    let values = [
        region.rect,
        [middle[0], middle[1], sharpness, EYE],
        [
            region.field[0] as f32,
            region.field[1] as f32,
            region.field_scale,
            t,
        ],
        [
            region.lit[0] as f32,
            region.lit[1] as f32,
            region.lit_scale,
            light.bloom,
        ],
        cabinet,
        [radius, f32::from(kept_in), scale, can.shown],
        [can_x - half, can_y - half, can_pixels, can_scale],
        vec3(can.at, can.scale),
        vec3(can.turn[0], 0.0),
        vec3(can.turn[1], 0.0),
        vec3(can.turn[2], 0.0),
        [can.lift, can.depth, can.spin, can.bulge],
        vec3(can.print[0], can.wet),
        vec3(can.print[1], can.dark),
        vec3(can.print[2], place([0.0, light.floor])[1]),
        vec3(can.print[3], light.mirror),
        vec3(light.drink, 0.0),
        vec3(light.rim, 0.0),
        [r, g, b, light.fog],
        [light.glow, light.ring, light.ring_strength, light.fizz],
        [source[0], source[1], light.spread, 0.0],
    ];
    Scene {
        values: values.into_iter().flatten().collect(),
        can: if can.shown > 0.0 {
            can_pixels as u32
        } else {
            0
        },
    }
}

impl Showing {
    fn canvas(&self) -> Option<&Canvas> {
        self.canvases[usize::from(self.spilt)].as_ref()
    }

    /// Hands the drops over as they are at `t`. Returns how many there are.
    fn upload(&mut self, device: &gpu::Device, queue: &gpu::Queue, t: f32) -> u32 {
        let count = self.worker.write(t, &mut self.written) as u64;
        if self.drops.as_ref().is_none_or(|(_, room)| *room < count) {
            let room = count.next_power_of_two().max(MOST_DROPS);
            let buffer = device.create_buffer(&gpu::BufferDescriptor {
                label: Some("opening drops"),
                size: room * DROP_SIZE,
                usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.drops = Some((buffer, room));
        }
        if let Some((buffer, _)) = self.drops.as_ref().filter(|_| count > 0) {
            queue.write_buffer(buffer, 0, &self.written);
        }
        count as u32
    }
}

impl Gpu {
    /// Draws one small picture of nothing, with every pipeline.
    fn try_out(&self, device: &gpu::Device, queue: &gpu::Queue) {
        let buffer = |label, size: u64, usage| {
            device.create_buffer(&gpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let drop = buffer("opening try", DROP_SIZE, gpu::BufferUsages::VERTEX);
        let canvas = self.canvas(device, [16; 2], [48; 2]);
        let mut encoder = device.create_command_encoder(&Default::default());
        self.paint(&mut encoder, &canvas, &drop, 1, 1);
        let placed = buffer(
            "opening slot",
            PLACED_SIZE as u64,
            gpu::BufferUsages::UNIFORM,
        );
        let placed = self.placed(device, &placed);
        for (format, shown) in &self.shown {
            let target = texture_view(device, [4; 2], *format);
            let mut pass = self.pass(&mut encoder, &[&target]);
            for pipeline in shown {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, &canvas.read_picture, &[]);
                pass.set_bind_group(2, &placed, &[]);
                pass.draw(0..4, 0..1);
            }
        }
        queue.submit([encoder.finish()]);
    }

    /// Binds a slot's `Placed`.
    fn placed(&self, device: &gpu::Device, placed: &gpu::Buffer) -> gpu::BindGroup {
        device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("opening slot"),
            layout: &self.placed_layout,
            entries: &[gpu::BindGroupEntry {
                binding: 0,
                resource: placed.as_entire_binding(),
            }],
        })
    }

    /// Draws the drops, their surface, the can, the lit picture and its bloom.
    fn paint(
        &self,
        encoder: &mut gpu::CommandEncoder,
        canvas: &Canvas,
        drops: &gpu::Buffer,
        count: u32,
        can: u32,
    ) {
        let all = &self.pipelines;
        {
            let mut pass = self.pass(encoder, &[&canvas.sums[0], &canvas.sums[1]]);
            if count > 0 {
                pass.set_pipeline(&all.drops);
                pass.set_bind_group(1, &canvas.read_lit, &[]);
                pass.set_vertex_buffer(0, drops.slice(..));
                pass.draw(0..4, 0..count);
            }
        }
        let [across, down] = &canvas.surface;
        self.run(encoder, &all.smooth_first, &canvas.read_sums, across);
        self.run(encoder, &all.smooth_down, &canvas.read_surface[0], down);
        for _ in 0..2 {
            self.run(encoder, &all.smooth_across, &canvas.read_surface[1], across);
            self.run(encoder, &all.smooth_down, &canvas.read_surface[0], down);
        }
        {
            let mut pass = self.pass(encoder, &[&canvas.can[0], &canvas.can[1]]);
            if can > 0 {
                pass.set_scissor_rect(0, 0, can, can);
                pass.set_pipeline(&all.can);
                pass.set_bind_group(1, &canvas.read_lit, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.run(encoder, &all.light, &canvas.read_all, &canvas.lit);
        for level in 0..BLOOM_SHARES.len() {
            let read = match level {
                0 => &canvas.read_lit,
                _ => &canvas.read_bloom[level - 1][0],
            };
            let [here, there] = &canvas.bloom[level];
            self.run(encoder, &all.smaller[level], read, here);
            self.run(
                encoder,
                &all.spread_across,
                &canvas.read_bloom[level][0],
                there,
            );
            self.run(
                encoder,
                &all.spread_down,
                &canvas.read_bloom[level][1],
                here,
            );
        }
    }

    /// Draws all of one texture from what `read` binds.
    fn run(
        &self,
        encoder: &mut gpu::CommandEncoder,
        pipeline: &gpu::RenderPipeline,
        read: &gpu::BindGroup,
        to: &gpu::TextureView,
    ) {
        let mut pass = self.pass(encoder, &[to]);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, read, &[]);
        pass.draw(0..3, 0..1);
    }

    /// A pass over some textures, cleared, with the scene bound.
    fn pass<'e>(
        &self,
        encoder: &'e mut gpu::CommandEncoder,
        targets: &[&gpu::TextureView],
    ) -> gpu::RenderPass<'e> {
        let attachments: Vec<_> = targets
            .iter()
            .map(|view| {
                Some(gpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
                        store: gpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
            label: Some("opening"),
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.scene_group, &[]);
        pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_window_is_drawn_coarser_and_a_small_one_at_its_own_size() {
        let small = Region::new([0.0, 0.0, 800.0, 420.0], 1.733);
        assert_eq!((small.field, small.lit), ([800, 420], [800, 420]));
        let huge = Region::new([0.0, 0.0, 3840.0, 2160.0], 3.466);
        assert!((huge.field[0] * huge.field[1]) as f32 <= FIELD_PIXELS * 1.01);
        assert!((huge.lit[0] * huge.lit[1]) as f32 <= LIT_PIXELS * 1.01);
        assert!(huge.lit[0] > huge.field[0]);
    }

    #[test]
    fn what_is_scrolled_away_is_not_drawn() {
        let page = [0.0, 100.0, 1000.0, 800.0];
        assert!(overlaps([100.0, 0.0, 400.0, 420.0], page));
        assert!(!overlaps([100.0, -500.0, 400.0, 420.0], page));
        assert!(!overlaps([100.0, -320.0, 400.0, 420.0], page));
    }

    #[test]
    fn the_cabinet_keeps_its_textures_while_it_opens_up_and_scrolls() {
        let of = |rect| {
            let region = Region::new(whole_cabinet(rect, 1232.0), POINTS_PER_MM);
            (region.field, region.lit)
        };
        let whole = of([24.0, 280.0, 1232.0, 426.0]);
        for width in 300..1232 {
            assert_eq!(of([24.0, 280.4, width as f32 + 0.3, 425.7]), whole);
        }
        for top in -400..800 {
            assert_eq!(of([24.0, top as f32 + 0.6, 1232.0, 426.0]), whole);
        }
    }

    #[test]
    fn the_scene_fills_what_the_shader_reads() {
        for rarity in Rarity::ALL {
            let walkout = Walkout::new(
                &crate::monster::Reveal::of("original", rarity, true),
                1232.0,
                0.0,
            );
            let region = Region::new([0.0, 0.0, 1232.0, 420.0], POINTS_PER_MM);
            for t in [0.0, 1.0, 2.0, 4.0, 8.0] {
                let cabinet = (region.rect, 10.0, 1.0);
                let scene = scene(&walkout, t, &region, [616.0, 191.0], cabinet);
                assert_eq!(scene.values.len() * 4, SCENE_SIZE);
                assert!(scene.values.iter().all(|v| v.is_finite()));
                assert!(scene.can as f32 <= CAN_PIXELS);
            }
        }
    }
}
