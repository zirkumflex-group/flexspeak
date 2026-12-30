//! One stream's picture and sound between the threads that receive it and those that show it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::draw::Sheet;
use super::view::SLOTS;
use super::{MAX_VOLUME, duck, playout};

/// Generations are unique across surfaces, so a stream's events can't reach another's view.
static NEXT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// RGBA scene fixture (rows top first), converted once to I420 when published.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Image {
    /// The picture as a decoder hands one over.
    pub(crate) fn planes(&self) -> Arc<dyn Planes> {
        let (w, h) = (self.width as usize, self.height as usize);
        let cw = w.div_ceil(2);
        let mut planes = [
            vec![0; w * h],
            vec![0; cw * h.div_ceil(2)],
            vec![0; cw * h.div_ceil(2)],
        ];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let [r, g, b] =
                    [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]].map(i32::from);
                planes[0][y * w + x] =
                    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
            }
        }
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let mut rgb = [0i32; 3];
                let mut count = 0;
                for yy in y..(y + 2).min(h) {
                    for xx in x..(x + 2).min(w) {
                        for (c, sum) in rgb.iter_mut().enumerate() {
                            *sum += i32::from(self.pixels[(yy * w + xx) * 4 + c]);
                        }
                        count += 1;
                    }
                }
                let [r, g, b] = rgb.map(|v| (v + count / 2) / count);
                let i = (y / 2) * cw + x / 2;
                planes[1][i] =
                    (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                planes[2][i] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            }
        }
        Arc::new(Packed {
            planes,
            strides: [w, cw, cw],
        })
    }
}

/// Picture metadata; the planar pixels live in the surface mailbox.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub generation: u64,
    pub sequence: u64,
    pub rotation: f32,
    pub width: u32,
    pub height: u32,
}

/// A picture's planes, each with its row stride in bytes. Rows may run past the visible width
/// (decoders pad them), and the last one may end with its pixels.
#[derive(Clone, Copy)]
pub(crate) enum PlaneData<'a> {
    I420([(&'a [u8], usize); 3]),
    /// Brightness, then both colours side by side.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
        allow(dead_code)
    )]
    Nv12([(&'a [u8], usize); 2]),
}

pub(crate) trait Planes: Send + Sync {
    fn planes(&self) -> PlaneData<'_>;
}

/// Tightly packed planes, built from a synthetic scene picture.
struct Packed {
    planes: [Vec<u8>; 3],
    strides: [usize; 3],
}

impl Planes for Packed {
    fn planes(&self) -> PlaneData<'_> {
        PlaneData::I420(std::array::from_fn(|n| {
            (self.planes[n].as_slice(), self.strides[n])
        }))
    }
}

/// The `n`th picture of a moving 1080p pattern, for the `stream-playing` scene.
pub(crate) fn moving_picture(n: usize) -> Arc<dyn Planes> {
    let plane = |w: usize, h: usize, base: usize| {
        (0..w * h)
            .map(|i| (base + ((i % w + i / w + n * 24) / 16 % 8) * 12) as u8)
            .collect()
    };
    Arc::new(Packed {
        planes: [
            plane(1920, 1080, 60),
            plane(960, 540, 90),
            plane(960, 540, 110),
        ],
        strides: [1920, 960, 960],
    })
}

#[derive(Default)]
pub(super) struct SurfaceState {
    generation: u64,
    active: bool,
    sequence: u64,
    frame: Option<Frame>,
    /// The newest picture's planes, shared with the painter uploading them. Received video
    /// keeps the decoder's own buffer here, so publishing swaps a pointer instead of copying.
    pub(super) picture: Option<Arc<dyn Planes>>,
    #[cfg(test)]
    image: Option<Image>,
    /// Whether the picture was taken by a test already.
    #[cfg(test)]
    taken: bool,
}

/// Stream audio, apart from the pictures: the voice tick that mixes it never waits behind a
/// frame copy.
pub(super) struct AudioState {
    generation: u64,
    active: bool,
    playout: playout::Playout,
    disabled: bool,
    /// This stream's level and the gain evening it out, learned anew for each watch.
    pub(super) leveler: flexspeak_leveler::Leveler,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            generation: 0,
            active: false,
            playout: Default::default(),
            disabled: false,
            leveler: flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS),
        }
    }
}

/// A stream's own volume, 0–300%, as `f32` bits.
struct Volume(std::sync::atomic::AtomicU32);

impl Default for Volume {
    fn default() -> Self {
        Self(std::sync::atomic::AtomicU32::new(1.0_f32.to_bits()))
    }
}

impl Volume {
    fn set(&self, volume: f32) {
        self.0.store(volume.to_bits(), Ordering::Relaxed);
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// One latest frame, never a queue of image buffers. Old sessions cannot publish into new ones.
#[derive(Default)]
pub struct Surface {
    pub(super) state: Mutex<SurfaceState>,
    pub(super) audio: Mutex<AudioState>,
    waker: Mutex<Option<rune::Waker>>,
    volume: Volume,
    /// What it is turned down by while someone talks, the same for every stream.
    lowered: Volume,
    /// How long the mix takes from here to the ear, in microseconds, the same for every stream.
    output_delay: std::sync::atomic::AtomicU32,
    /// This stream's sound is brought to one level with the others (`flexspeak_leveler::STREAMS`).
    even_out: std::sync::atomic::AtomicBool,
    /// Set while no painter draws this stream: a new frame of the same shape then doesn't
    /// wake the window, which would redraw everything for a picture nobody sees.
    hidden: std::sync::atomic::AtomicBool,
    /// Told when a painter draws this stream again.
    seen: tokio::sync::Notify,
    /// Frames this session uploaded to the GPU for drawing.
    presented: std::sync::atomic::AtomicU64,
    /// What is drawn on this stream.
    sheet: Sheet,
}

impl Surface {
    /// The audio, even after a panic while it was being mixed: the audio thread starts it over
    /// then ([`Surfaces::restart_audio`]), and the stream's own thread should not fall with it.
    pub(super) fn audio(&self) -> std::sync::MutexGuard<'_, AudioState> {
        self.audio
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// Wakes the window for each new planar upload.
    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }
    /// Has the window show what changed on top of the picture.
    pub fn wake(&self) {
        if let Some(waker) = self.waker.lock().unwrap().as_ref() {
            waker();
        }
    }
    /// What you and others draw on this stream.
    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }
    /// This stream's playback volume, 0–3, on top of the app's playback volume. The playback
    /// mix eases what goes past full scale back in (see `audio::soft_limit`).
    pub fn set_volume(&self, volume: f32) {
        let most = f32::from(MAX_VOLUME) / 100.0;
        self.volume.set(volume.clamp(0.0, most));
    }
    pub fn volume(&self) -> f32 {
        self.volume.get()
    }
    /// The queue before the sound card goes up and down by a whole block, so this is averaged
    /// over about a second.
    pub(super) fn set_output_delay(&self, delay: std::time::Duration) {
        let delay = u32::try_from(delay.as_micros()).unwrap_or(u32::MAX);
        let last = self.output_delay.load(Ordering::Relaxed);
        let next = if last.abs_diff(delay) > 50_000 {
            delay
        } else {
            last.saturating_add_signed((delay as i32 - last as i32) / 100)
        };
        self.output_delay.store(next, Ordering::Relaxed);
    }
    /// Whether this stream's sound is evened out; switched off, its gain eases back to none.
    pub fn set_even_out(&self, on: bool) {
        self.even_out.store(on, Ordering::Relaxed);
    }
    #[cfg(test)]
    pub fn even_out(&self) -> bool {
        self.even_out.load(Ordering::Relaxed)
    }
    pub fn begin(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        state.active = true;
        state.sequence = 0;
        state.frame = None;
        // The previous session's picture may still hold one of its decoder's buffers.
        let previous = state.picture.take();
        #[cfg(test)]
        {
            state.image = None;
        }
        let generation = state.generation;
        drop(state);
        drop(previous);
        let mut audio = self.audio();
        audio.generation = generation;
        audio.active = true;
        audio.playout.begin();
        audio.leveler = flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS);
        drop(audio);
        self.presented.store(0, Ordering::Relaxed);
        self.sheet.begin(generation);
        generation
    }
    pub fn end(&self, generation: u64) {
        let mut state = self.state.lock().unwrap();
        let mut previous = None;
        if state.generation == generation {
            state.active = false;
            state.frame = None;
            // A stopped 4K stream would otherwise keep its 12 MiB of planes.
            previous = state.picture.take();
            #[cfg(test)]
            {
                state.image = None;
            }
        }
        drop(state);
        drop(previous);
        self.sheet.end(generation);
        let mut audio = self.audio();
        if audio.generation == generation {
            audio.active = false;
            audio.playout.stop();
        }
    }
    /// Whether any painter draws this stream; see `hidden`.
    pub(crate) fn set_shown(&self, shown: bool) {
        if self.hidden.swap(!shown, Ordering::Relaxed) && shown {
            self.seen.notify_one();
        }
    }
    /// Returns once a painter draws this stream again after a time out of sight.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) async fn seen(&self) {
        self.seen.notified().await;
    }
    /// Whether a painter drew this stream last time.
    pub(crate) fn shown(&self) -> bool {
        !self.hidden.load(Ordering::Relaxed)
    }
    pub(crate) fn note_presented(&self) {
        self.presented.fetch_add(1, Ordering::Relaxed);
    }
    /// Frames this session drew, as opposed to the ones it decoded.
    pub fn presented(&self) -> u64 {
        self.presented.load(Ordering::Relaxed)
    }
    /// Puts a picture in the latest-frame mailbox: a pointer swap under the lock, never a
    /// copy. The previous picture goes once the painter, if it is uploading it, lets go.
    pub(crate) fn publish_planes(
        &self,
        generation: u64,
        size: (u32, u32),
        picture: Arc<dyn Planes>,
        rotation: f32,
    ) {
        let mut state = self.state.lock().unwrap();
        if !state.active || state.generation != generation {
            return;
        }
        let (width, height) = size;
        #[cfg(test)]
        {
            state.image = None;
            state.taken = false;
        }
        let previous = state.picture.replace(picture);
        state.sequence += 1;
        let reshaped = state
            .frame
            .is_none_or(|f| (f.width, f.height, f.rotation) != (width, height, rotation));
        state.frame = Some(Frame {
            generation,
            sequence: state.sequence,
            rotation,
            width,
            height,
        });
        drop(state);
        // Released outside the lock: a decoder buffer goes back to its pool from here.
        drop(previous);
        // A new shape changes the view, so it wakes the window even while nothing draws it.
        if (reshaped || !self.hidden.load(Ordering::Relaxed))
            && let Some(waker) = self.waker.lock().unwrap().as_ref()
        {
            waker();
        }
    }
    /// The newest frame and a handle to its planes. Only the clone happens under the lock;
    /// the caller reads the planes after it is released.
    pub(crate) fn picture(&self) -> Option<(Frame, Arc<dyn Planes>)> {
        let state = self.state.lock().unwrap();
        Some((state.frame?, state.picture.clone()?))
    }
    /// Shows a picture and keeps it for `take`. It takes the same GPU path as received video.
    #[cfg(test)]
    pub fn publish(&self, generation: u64, image: Image, rotation: f32) {
        self.publish_planes(
            generation,
            (image.width, image.height),
            image.planes(),
            rotation,
        );
        let mut state = self.state.lock().unwrap();
        if state.active && state.generation == generation {
            state.image = Some(image);
        }
    }
    /// The newest frame's description, if a session is showing one.
    pub fn latest(&self) -> Option<Frame> {
        self.state.lock().unwrap().frame
    }
    /// The newest decoded image, once. Test builds keep a copy for checking decoded pixels.
    #[cfg(test)]
    pub fn take(&self) -> Option<Image> {
        let mut state = self.state.lock().unwrap();
        if std::mem::replace(&mut state.taken, true) {
            return None;
        }
        if let Some(image) = state.image.take() {
            return Some(image);
        }
        // Converted only now: for a large picture that takes longer than it is shown.
        let (frame, picture) = (state.frame?, state.picture.clone()?);
        drop(state);
        let (width, height) = (frame.width, frame.height);
        // Where a chroma sample lies in its row, by plane format.
        let ([(y, sy), (u, su), (v, sv)], step) = match picture.planes() {
            PlaneData::I420(planes) => (planes, 1),
            PlaneData::Nv12([luma, (uv, stride)]) => ([luma, (uv, stride), (&uv[1..], stride)], 2),
        };
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height as usize {
            for x in 0..width as usize {
                let chroma = row / 2;
                pixels.extend(i601_pixel(
                    y[row * sy + x],
                    u[chroma * su + x / 2 * step],
                    v[chroma * sv + x / 2 * step],
                ));
            }
        }
        Some(Image {
            width,
            height,
            pixels,
        })
    }
    pub fn set_audio_enabled(&self, enabled: bool) {
        let mut audio = self.audio();
        if !enabled && !audio.disabled {
            audio.playout.stop();
        }
        audio.disabled = !enabled;
    }
    /// What the queue between the receiver and the mix did since the watch began.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) fn playout(&self) -> playout::Report {
        self.audio().playout.report()
    }
    /// How long sound takes from the receiver to the ear, in milliseconds: this stream's queue,
    /// then the way of the whole mix.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) fn to_ear_ms(&self) -> f64 {
        f64::from(self.playout().queue_ms)
            + f64::from(self.output_delay.load(Ordering::Relaxed)) / 1000.0
    }
    /// Queues sound for the mix. Whether there is any in it that somebody hears.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn publish_audio(&self, generation: u64, pcm: &[i16]) -> bool {
        let mut audio = self.audio();
        if !audio.active || audio.generation != generation || audio.disabled {
            return false;
        }
        audio.playout.push(pcm);
        // Under -66 dB is a silent stream's noise.
        self.volume() > 0.0 && pcm.iter().any(|sample| sample.unsigned_abs() > 16)
    }
    /// Adds the next of this stream's audio at its volume and, while it is evened out, at the
    /// gain evening it out; that gain then rests back to none. Sound that was just stopped or
    /// deafened still dies away.
    pub(super) fn mix_audio(
        &self,
        stereo: &mut [f32],
        heard: &mut dyn FnMut(&[f32], crate::voice_levels::Played),
    ) {
        let even_out = self.even_out.load(Ordering::Relaxed);
        let mut audio = self.audio();
        let AudioState {
            active,
            disabled,
            playout,
            leveler,
            ..
        } = &mut *audio;
        if !*active || *disabled {
            return playout.fade_out(stereo);
        }
        playout.mix(stereo, |samples| {
            if even_out {
                leveler.hear(samples);
            } else {
                leveler.rest(samples.len() / 2);
            }
            let volume = self.volume();
            heard(
                samples,
                crate::voice_levels::Played {
                    volume,
                    evened: even_out.then(|| leveler.gain_db()),
                    music: false,
                },
            );
            let gain = leveler.gain();
            leveler.limit(samples, gain);
            volume * gain * self.lowered.get()
        });
    }
}

/// CPU transcription of video.wgsl's fixed-point conversion, for the colour oracle.
#[cfg(test)]
pub(crate) fn i601_pixel(y: u8, u: u8, v: u8) -> [u8; 4] {
    let l = ((i32::from(y) * 257 * 18997) >> 16) - 1160;
    let u = i32::from(u) - 128;
    let v = i32::from(v) - 128;
    let [r, g, b] =
        [l + 102 * v, l - 25 * u - 52 * v, l + 128 * u].map(|c| (c >> 6).clamp(0, 255) as u8);
    [r, g, b, 255]
}

/// What [`View::sync_frame`](super::View::sync_frame) found since it last ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// A picture appeared or changed shape: the view lays it out again.
    pub reshaped: bool,
    /// A stream on screen has a newer picture. Rune paints a wake only when the poll asks for
    /// something, so the window asks for its next frame, which uploads the picture.
    pub fresh: bool,
}

/// One surface per watched stream, shared with the session and the audio callback.
pub struct Surfaces {
    slots: [Arc<Surface>; SLOTS],
    /// Settings > Streaming > Even out streams: whether streams start evened out, on every
    /// server.
    even_out: AtomicBool,
    /// Settings > Streaming > Lower streams while someone talks, and how far down they are.
    lower: AtomicBool,
    duck: Mutex<duck::Duck>,
}

impl Default for Surfaces {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Arc::new(Surface::default())),
            even_out: AtomicBool::new(false),
            lower: AtomicBool::new(false),
            duck: Mutex::default(),
        }
    }
}

impl Surfaces {
    pub fn get(&self, slot: usize) -> &Arc<Surface> {
        &self.slots[slot.min(SLOTS - 1)]
    }
    pub fn all(&self) -> &[Arc<Surface>] {
        &self.slots
    }
    pub fn set_waker(&self, waker: rune::Waker) {
        for surface in &self.slots {
            surface.set_waker(waker.clone());
        }
    }
    pub fn set_audio_enabled(&self, enabled: bool) {
        for surface in &self.slots {
            surface.set_audio_enabled(enabled);
        }
    }
    /// Drops what is queued of every stream's audio and learns their levels anew.
    pub fn restart_audio(&self) {
        for surface in &self.slots {
            let mut audio = surface.audio();
            audio.playout = Default::default();
            audio.leveler = flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS);
        }
    }
    /// The window is in the tray or minimized: no stream shows until a painter draws it again.
    pub fn set_unseen(&self) {
        for surface in &self.slots {
            surface.set_shown(false);
        }
    }
    /// Whether streams start evened out. Each view puts the streams it shows on it
    /// ([`View::follow_even_out`](super::View::follow_even_out)).
    pub fn set_even_out(&self, on: bool) {
        self.even_out.store(on, Ordering::Relaxed);
    }
    pub fn even_out(&self) -> bool {
        self.even_out.load(Ordering::Relaxed)
    }
    /// Whether streams are lowered while someone talks. Switched off, they come back as they do
    /// after the last word.
    pub fn set_lower(&self, on: bool) {
        self.lower.store(on, Ordering::Relaxed);
    }
    pub fn lower(&self) -> bool {
        self.lower.load(Ordering::Relaxed)
    }
    /// How long what is mixed now takes to the ear, for each block that is mixed.
    pub fn set_output_delay(&self, delay: std::time::Duration) {
        for surface in &self.slots {
            surface.set_output_delay(delay);
        }
    }
    /// Says whether someone talks in this block of the mix, before [`Self::mix_audio`] adds the
    /// streams to it.
    pub fn voices(&self, stereo: &[f32], talking: bool) {
        let lowered = self.duck.lock().unwrap().step(talking, stereo);
        for surface in &self.slots {
            surface.lowered.set(lowered);
        }
    }
    #[cfg(test)]
    pub fn lowered(&self) -> f32 {
        self.slots[0].lowered.get()
    }
    /// Adds every watched stream's audio, each at its own volume and, while that stream is
    /// evened out, at the gain that evens it out. `heard` gets each stream's slot, its audio as
    /// it arrived and how it was played, for the log.
    pub fn mix_audio(
        &self,
        stereo: &mut [f32],
        mut heard: impl FnMut(usize, &[f32], crate::voice_levels::Played),
    ) {
        for (slot, surface) in self.slots.iter().enumerate() {
            surface.mix_audio(stereo, &mut |samples, played| heard(slot, samples, played));
        }
    }
}
