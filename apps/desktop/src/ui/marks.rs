//! What is drawn on the streams you watch, painted by the GPU: lines, the rings of clicks and
//! other people's pointers, over each stream's picture. Words are the window's own
//! (`streams::drawing`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use rune::compose::{DeviceKey, Frame};
use rune::gpu::{self, util::DeviceExt};
use rune::render::{EffectSite, KIND_EFFECT};
use rune::{El, Live};

use super::theme::ty;
use crate::App;
use crate::streaming::draw::{self, Board, Dab, ME, Mark, Next, Person, Sheet};

pub const MARKS: u32 = 6;

/// The marks on a stream's picture, in an element as large as the picture's.
pub fn marks(slot: usize) -> El {
    rune::effect(MARKS).effect_data([slot as f32, 0.0, 0.0, 0.0])
}

/// Where a picture lies in a box, as `video.wgsl` fits it: left, top, width and height.
pub fn fitted((w, h): (u32, u32), [room_w, room_h]: [f32; 2]) -> [f32; 4] {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let fit = (room_w / w).min(room_h / h);
    let (w, h) = (w * fit, h * fit);
    [(room_w - w) * 0.5, (room_h - h) * 0.5, w, h]
}

/// The letters of a name beside a pointer, on a picture this high in points.
pub fn name_style(height: f32) -> rune::TextStyle {
    rune::TextStyle::new(draw::size::name(height), ty::SMALL_STRONG.weight)
}

/// The name beside somebody else's pointer. It moves without the window being built again.
#[derive(Clone)]
pub struct Tag {
    /// From the picture's top left corner, in points.
    pub at: Live<[f32; 2]>,
    /// How much of it is left, from 1 to 0.
    pub shown: Live<f32>,
}

/// Those on one picture.
#[derive(Default)]
struct Named {
    /// The picture's size as the window has it, in points.
    picture: [f32; 2],
    /// By each person's number.
    people: HashMap<u8, Tag>,
}

/// Those on every picture, by its slot.
#[derive(Default)]
pub struct Tags(RefCell<HashMap<usize, Named>>);

impl Tags {
    /// The name of this person on a picture shown this large, where their pointer is now.
    pub fn of(&self, slot: usize, picture: [f32; 2], person: &Person, now: Instant) -> Tag {
        let mut all = self.0.borrow_mut();
        let named = all.entry(slot).or_default();
        named.picture = picture;
        let tag = named.people.entry(person.who).or_insert_with(|| Tag {
            at: Live::new([0.0, 0.0]),
            shown: Live::new(0.0),
        });
        tag.follow(person, picture, now);
        tag.clone()
    }

    /// Moves the names on this picture to where their pointers are now.
    pub fn follow(&self, slot: usize, sheet: &Sheet, now: Instant) {
        let all = self.0.borrow();
        let Some(named) = all.get(&slot) else {
            return;
        };
        sheet.look(now, |board| {
            for person in board.people() {
                if let Some(tag) = named.people.get(&person.who) {
                    tag.follow(person, named.picture, now);
                }
            }
        });
    }
}

impl Tag {
    fn follow(&self, person: &Person, picture: [f32; 2], now: Instant) {
        let Some(pointer) = person.pointer else {
            self.shown.set(0.0);
            return;
        };
        let style = name_style(picture[1]);
        let (w, h) = rune::text::measure(&person.name, &[], style, None);
        let [left, top, ..] = draw::tag(pointer.at.on(picture), [w, h], style.size, picture);
        self.at.set([left, top]);
        self.shown.set(pointer.left(now));
    }
}

/// The bytes of one stroke, as the shader's vertices take them.
const STROKE: usize = 52;

fn write(out: &mut Vec<u8>, dab: &Dab) {
    let [start, end] = dab.cuts;
    let values =
        (dab.a.into_iter().chain(dab.b).chain(start).chain(end)).chain([dab.ring, dab.reach]);
    values.for_each(|value| out.extend(value.to_ne_bytes()));
    out.extend(dab.colour);
    out.push((dab.alpha * 255.0).round() as u8);
}

/// A mark that is among the strokes, as it was then.
struct Stroked {
    mark: Arc<Mark>,
    left: f32,
    /// Where the bytes of its strokes end.
    end: usize,
}

/// What one picture's marks are painted with, kept while they stay as they are: a new line costs
/// its own strokes, however much is there already.
#[derive(Default)]
struct Strokes {
    /// Which stream they are on, what had happened to its marks by then, and how large it was
    /// shown.
    of: Option<(usize, u64, [f32; 2])>,
    /// When they look different by themselves.
    next: Option<Next>,
    marks: Vec<Stroked>,
    /// The lowest first, and other people's pointers after all marks.
    bytes: Vec<u8>,
    /// Up to here the GPU has them.
    kept: usize,
}

impl Strokes {
    /// Whether they may look different from last time.
    fn stale(&self, of: (usize, u64, [f32; 2]), now: Instant) -> bool {
        self.of != Some(of)
            || match self.next {
                Some(Next::At(at)) => at <= now,
                Some(Next::Never) => false,
                Some(Next::Now) | None => true,
            }
    }

    fn follow(&mut self, slot: usize, sheet: &Sheet, picture: [f32; 2], now: Instant) {
        if !self.stale((slot, sheet.changes(), picture), now) {
            return;
        }
        sheet.look(now, |board| {
            if self
                .of
                .is_none_or(|(before, _, size)| (before, size) != (slot, picture))
            {
                self.marks.clear();
            }
            self.take(board, picture, now);
            self.next = Some(board.next(now));
        });
        self.of = Some((slot, sheet.changes(), picture));
    }

    fn take(&mut self, board: &Board, picture: [f32; 2], now: Instant) {
        let all = || board.people().iter().flat_map(|person| &person.marks);
        let same = |(old, new): &(&Stroked, &Arc<Mark>)| {
            Arc::ptr_eq(&old.mark, new) && old.left == new.left(now)
        };
        let same = self.marks.iter().zip(all()).take_while(same).count();
        self.marks.truncate(same);
        let end = self.marks.last().map_or(0, |last| last.end);
        self.bytes.truncate(end);
        self.kept = self.kept.min(end);
        let mut dabs = Vec::new();
        for mark in all().skip(same) {
            draw::dabs(&mut dabs, mark, picture, now);
            dabs.drain(..).for_each(|dab| write(&mut self.bytes, &dab));
            self.marks.push(Stroked {
                mark: mark.clone(),
                left: mark.left(now),
                end: self.bytes.len(),
            });
        }
        // Your own is where your mouse is.
        for person in board.people().iter().filter(|person| person.who != ME) {
            let Some(pointer) = person.pointer else {
                continue;
            };
            let left = pointer.left(now);
            let paint = draw::colour(person.colour);
            for mut dab in draw::dot(pointer.at.on(picture), paint, picture[1]) {
                dab.alpha *= left;
                write(&mut self.bytes, &dab);
            }
        }
    }

    fn count(&self) -> u32 {
        (self.bytes.len() / STROKE) as u32
    }
}

/// The uniform bytes `marks.wgsl` reads as `Placed`.
const PLACED: usize = 64;

/// The marks of one picture on screen.
#[derive(Default)]
struct Place {
    /// Which of the frame's elements it is.
    index: u32,
    /// Where the picture begins, in the window's pixels.
    at: [f32; 2],
    strokes: Strokes,
    /// The strokes on the GPU, and how many bytes have room there.
    buffer: Option<(gpu::Buffer, usize)>,
    placed: Option<(gpu::Buffer, gpu::BindGroup, [u8; PLACED])>,
}

impl Place {
    /// Hands over the strokes the GPU doesn't have yet.
    fn upload(&mut self, device: &gpu::Device, queue: &gpu::Queue) {
        let bytes = &self.strokes.bytes;
        if self
            .buffer
            .as_ref()
            .is_none_or(|(_, room)| *room < bytes.len())
        {
            let room = bytes.len().next_multiple_of(STROKE * 256) * 2;
            let buffer = device.create_buffer(&gpu::BufferDescriptor {
                label: Some("Marks"),
                size: room as u64,
                usage: gpu::BufferUsages::VERTEX | gpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.buffer = Some((buffer, room));
            self.strokes.kept = 0;
        }
        if let Some((buffer, _)) = &self.buffer
            && self.strokes.kept < bytes.len()
        {
            let kept = self.strokes.kept;
            queue.write_buffer(buffer, kept as u64, &bytes[kept..]);
        }
        // Pointers move most, so what comes after the last mark is always sent anew.
        self.strokes.kept = self.strokes.marks.last().map_or(0, |last| last.end);
    }
}

struct Gpu {
    layout: gpu::BindGroupLayout,
    shader: gpu::ShaderModule,
    pipelines: Vec<(gpu::TextureFormat, gpu::RenderPipeline)>,
    /// `draw` has no queue of its own.
    queue: gpu::Queue,
}

impl Gpu {
    fn new(device: &gpu::Device, queue: &gpu::Queue) -> Self {
        let layout = device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
            label: Some("Marks"),
            entries: &[gpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: gpu::ShaderStages::VERTEX_FRAGMENT,
                ty: gpu::BindingType::Buffer {
                    ty: gpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let source = [rune::render::CLIP_WGSL, include_str!("marks.wgsl")].join("\n");
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("Marks"),
            source: gpu::ShaderSource::Wgsl(source.into()),
        });
        Self {
            layout,
            shader,
            pipelines: Vec::new(),
            queue: queue.clone(),
        }
    }

    /// Builds what paints into targets of `format`, unless it's built.
    fn add_format(&mut self, device: &gpu::Device, format: gpu::TextureFormat) {
        if self.pipelines.iter().any(|(known, _)| *known == format) {
            return;
        }
        let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("Marks"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let stroke = gpu::VertexBufferLayout {
            array_stride: STROKE as u64,
            step_mode: gpu::VertexStepMode::Instance,
            attributes: &gpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x3, 2 => Float32x3, 3 => Float32x2, 4 => Unorm8x4
            ],
        };
        let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
            label: Some("Marks"),
            layout: Some(&layout),
            vertex: gpu::VertexState {
                module: &self.shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(stroke)],
            },
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(gpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(gpu::ColorTargetState {
                    format,
                    blend: Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: gpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.push((format, pipeline));
    }

    fn paint(
        &mut self,
        device: &gpu::Device,
        pass: &mut gpu::RenderPass<'_>,
        place: &mut Place,
        format: gpu::TextureFormat,
        placed: [u8; PLACED],
    ) {
        let count = place.strokes.count();
        let Some((strokes, _)) = place.buffer.as_ref().filter(|_| count > 0) else {
            return;
        };
        self.add_format(device, format);
        let (_, group, _) = match &mut place.placed {
            Some(kept) => {
                if kept.2 != placed {
                    // Staged now, applied before the submit that carries this pass.
                    self.queue.write_buffer(&kept.0, 0, &placed);
                    kept.2 = placed;
                }
                kept
            }
            none => {
                let uniform = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
                    label: Some("Marks placed"),
                    contents: &placed,
                    usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
                });
                let group = device.create_bind_group(&gpu::BindGroupDescriptor {
                    label: Some("Marks"),
                    layout: &self.layout,
                    entries: &[gpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    }],
                });
                none.insert((uniform, group, placed))
            }
        };
        let known = self.pipelines.iter().find(|(known, _)| *known == format);
        pass.set_pipeline(&known.expect("added above").1);
        pass.set_bind_group(0, &*group, &[]);
        pass.set_vertex_buffer(0, strokes.slice(..));
        pass.draw(0..4, 0..count);
    }
}

/// What this frame has of the marks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub visible: bool,
    /// Some of them fade, so another frame has to follow.
    pub moving: bool,
}

#[derive(Default)]
pub struct Marks {
    gpu: Option<(DeviceKey, Gpu)>,
    places: Vec<Place>,
    /// How many of those are on this frame.
    shown: usize,
}

impl Marks {
    /// Drops every buffer and pipeline; `prepare` makes them again on the next device.
    pub fn release_gpu(&mut self) {
        self.gpu = None;
        self.places.clear();
        self.shown = 0;
    }

    pub fn prepare(&mut self, f: &mut Frame<'_, App>) -> Seen {
        self.shown = 0;
        let mut seen = Seen::default();
        let now = Instant::now();
        let surfaces = &f.rt.state.server().streaming.surfaces;
        for (n, instance) in f.rt.instances.iter().enumerate() {
            if instance.params[1] != KIND_EFFECT
                || f.rt.marks.get(n).copied().unwrap_or(0) & 0xff != MARKS
            {
                continue;
            }
            let slot = instance.uv[0] as usize;
            let surface = surfaces.get(slot);
            let Some(frame) = surface.latest() else {
                continue;
            };
            let [x, y, w, h] = instance.rect;
            let [left, top, w, h] = fitted((frame.width, frame.height), [w, h]);
            if self.places.len() == self.shown {
                self.places.push(Place::default());
            }
            let place = &mut self.places[self.shown];
            self.shown += 1;
            place.index = n as u32;
            place.at = [x + left, y + top];
            place.strokes.follow(slot, surface.sheet(), [w, h], now);
            seen.visible |= place.strokes.count() > 0;
            seen.moving |= place.strokes.next == Some(Next::Now);
        }
        // Nothing of an earlier picture stays in memory.
        self.places.truncate(self.shown);
        if self.shown == 0 {
            return seen;
        }
        // Built as soon as a stream can be drawn on, so the first line waits for nothing.
        let key = f.device_key();
        if self.gpu.as_ref().is_none_or(|(known, _)| *known != key) {
            for place in &mut self.places {
                (place.buffer, place.placed) = (None, None);
            }
            self.gpu = Some((key, Gpu::new(f.device, f.queue)));
        }
        if let Some((_, gpu)) = &mut self.gpu {
            gpu.add_format(f.device, f.format);
        }
        for place in &mut self.places {
            if place.strokes.count() > 0 {
                place.upload(f.device, f.queue);
            }
        }
        seen
    }

    pub fn draw(
        &mut self,
        device: &gpu::Device,
        pass: &mut gpu::RenderPass<'_>,
        site: &EffectSite<'_>,
    ) {
        if site.mark & 0xff != MARKS {
            return;
        }
        let Some((_, gpu)) = &mut self.gpu else {
            return;
        };
        let mut places = self.places.iter_mut();
        let Some(place) = places.find(|place| place.index == site.index) else {
            return;
        };
        let instance = site.instance;
        let at = [place.at[0], place.at[1], site.origin[0], site.origin[1]];
        let room = [
            site.size[0] as f32,
            site.size[1] as f32,
            site.opacity,
            f32::from(site.srgb_blend),
        ];
        let placed = placed(at, instance.clip, instance.fade, room);
        gpu.paint(device, pass, place, site.format, placed);
    }
}

fn placed(at: [f32; 4], clip: [f32; 4], fade: [u32; 4], room: [f32; 4]) -> [u8; PLACED] {
    let mut bytes = [0; PLACED];
    let floats = |values: [f32; 4]| values.map(f32::to_ne_bytes);
    let words = [
        floats(at),
        floats(clip),
        fade.map(u32::to_ne_bytes),
        floats(room),
    ];
    for (to, word) in bytes
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(words.into_iter().flatten())
    {
        *to = word;
    }
    bytes
}

#[cfg(test)]
mod tests;
