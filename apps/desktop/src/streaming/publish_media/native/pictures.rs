//! Captured pictures on their way to the encoder: turned upright, scaled, and shown to you.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::ensure;
use libwebrtc::video_frame::{BoxVideoBuffer, I420Buffer, VideoBuffer, VideoRotation};

#[cfg(target_os = "windows")]
use super::super::super::camera;
use super::super::super::publish_media::*;
use super::super::super::room;
use super::super::super::surface::PlaneData;
use super::unpack;
use super::viewers::IDLE_FRAME;

#[cfg(test)]
pub(super) fn video_buffer(
    data: &[u8],
    stride: u32,
    width: i32,
    height: i32,
    (max_width, max_height): (u32, u32),
) -> Result<I420Buffer> {
    video_buffer_reusing(
        data,
        stride,
        width,
        height,
        (max_width, max_height),
        &mut None,
    )
}

#[cfg(not(target_os = "ios"))]
fn video_buffer_reusing(
    data: &[u8],
    stride: u32,
    width: i32,
    height: i32,
    (max_width, max_height): (u32, u32),
    intermediate: &mut Option<I420Buffer>,
) -> Result<I420Buffer> {
    ensure!(
        (1..=8192).contains(&width) && (1..=8192).contains(&height),
        "Unsupported capture dimensions"
    );
    ensure!(
        stride >= width as u32 * 4
            && stride <= 131072
            && data.len() >= stride as usize * height as usize,
        "Invalid capture buffer"
    );
    let mut buffer = intermediate
        .take()
        .filter(|buffer| {
            use libwebrtc::video_frame::VideoBuffer;
            buffer.width() == width as u32 && buffer.height() == height as u32
        })
        .unwrap_or_else(|| I420Buffer::new(width as u32, height as u32));
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    // DesktopFrame stores little-endian ARGB (BGRA bytes), including row padding.
    libwebrtc::native::yuv_helper::argb_to_i420(data, stride, y, sy, u, su, v, sv, width, height);
    Ok(fit(buffer, (max_width, max_height), intermediate))
}

/// A camera's I420 picture, copied as it is and scaled down to fit: nothing is converted,
/// where a round trip through BGRA cost two conversions and a little colour.
#[cfg(target_os = "windows")]
pub(super) fn video_buffer_from_planes(
    planes: &camera::Planes<'_>,
    largest: (u32, u32),
    intermediate: &mut Option<I420Buffer>,
) -> Result<I420Buffer> {
    let (width, height) = (planes.width, planes.height);
    ensure!(
        (1..=8192).contains(&width) && (1..=8192).contains(&height),
        "Unsupported capture dimensions"
    );
    let mut buffer = intermediate
        .take()
        .filter(|buffer| {
            use libwebrtc::video_frame::VideoBuffer;
            buffer.width() == width && buffer.height() == height
        })
        .unwrap_or_else(|| I420Buffer::new(width, height));
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    for (n, (to, to_stride)) in [(y, sy), (u, su), (v, sv)].into_iter().enumerate() {
        let (row, rows) = if n == 0 {
            (width as usize, height as usize)
        } else {
            (width.div_ceil(2) as usize, height.div_ceil(2) as usize)
        };
        let (from, from_stride) = (planes.data[n], planes.strides[n] as usize);
        let to_stride = to_stride as usize;
        ensure!(
            from_stride >= row
                && to_stride >= row
                && from.len() >= from_stride * (rows - 1) + row
                && to.len() >= to_stride * (rows - 1) + row,
            "Invalid capture buffer"
        );
        for line in 0..rows {
            to[line * to_stride..][..row].copy_from_slice(&from[line * from_stride..][..row]);
        }
    }
    Ok(fit(buffer, largest, intermediate))
}

/// A picture from the iOS broadcast extension, which sends NV12, scaled down to fit.
#[cfg(target_os = "ios")]
fn video_buffer_from_nv12(
    picture: &super::super::super::broadcast::Picture<'_>,
    largest: (u32, u32),
    intermediate: &mut Option<I420Buffer>,
) -> Result<I420Buffer> {
    let (width, height) = (picture.width, picture.height);
    ensure!(
        (2..=8192).contains(&width)
            && (2..=8192).contains(&height)
            && width.is_multiple_of(2)
            && height.is_multiple_of(2),
        "Unsupported broadcast dimensions"
    );
    ensure!(
        picture.y_stride >= width
            && picture.uv_stride >= width
            && picture.y.len() >= picture.y_stride as usize * height as usize
            && picture.uv.len() >= picture.uv_stride as usize * height as usize / 2,
        "Invalid broadcast buffer"
    );
    let mut buffer = intermediate
        .take()
        .filter(|buffer| {
            use libwebrtc::video_frame::VideoBuffer;
            buffer.width() == width && buffer.height() == height
        })
        .unwrap_or_else(|| I420Buffer::new(width, height));
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    libwebrtc::native::yuv_helper::nv12_to_i420(
        picture.y,
        picture.y_stride,
        picture.uv,
        picture.uv_stride,
        y,
        sy,
        u,
        su,
        v,
        sv,
        width as i32,
        height as i32,
    );
    Ok(fit(buffer, largest, intermediate))
}

/// How far a picture is turned. A phone's screen arrives as the device holds it, with the
/// turn beside it; a desktop capture is always upright.
pub(super) fn rotation() -> VideoRotation {
    #[cfg(target_os = "ios")]
    return match super::super::super::broadcast::rotation() {
        90 => VideoRotation::VideoRotation90,
        180 => VideoRotation::VideoRotation180,
        270 => VideoRotation::VideoRotation270,
        _ => VideoRotation::VideoRotation0,
    };
    #[cfg(not(target_os = "ios"))]
    VideoRotation::VideoRotation0
}

/// `buffer`, or a copy scaled down to fit `largest`; then `buffer` is kept for the next frame.
pub(super) fn fit(
    mut buffer: I420Buffer,
    (max_width, max_height): (u32, u32),
    intermediate: &mut Option<I420Buffer>,
) -> I420Buffer {
    use libwebrtc::video_frame::VideoBuffer;
    let (width, height) = (buffer.width(), buffer.height());
    let scale = (f64::from(max_width) / width as f64)
        .min(f64::from(max_height) / height as f64)
        .min(1.0);
    if scale < 1.0 {
        let scaled = buffer.scale(
            ((width as f64 * scale) as i32 / 2 * 2).max(2),
            ((height as f64 * scale) as i32 / 2 * 2).max(2),
        );
        // Only the scaled destination escapes the callback.
        *intermediate = Some(buffer);
        scaled
    } else {
        buffer
    }
}

/// Where pictures arrive from a capture thread. The newest waits for the next video tick.
pub(super) struct Sink {
    pub(super) running: Arc<AtomicBool>,
    /// Nobody watches yet: pictures are taken only now and then.
    pub(super) idle: Arc<AtomicBool>,
    pub(super) last_conversion: Mutex<Instant>,
    /// The largest picture, which a quality change can move while the share runs.
    pub(super) largest: Arc<std::sync::atomic::AtomicU64>,
    pub(super) intermediate: Mutex<Option<I420Buffer>>,
    pub(super) latest: Arc<Mutex<Option<I420Buffer>>>,
    pub(super) failure: Arc<Mutex<Option<anyhow::Error>>>,
}

impl Sink {
    /// Whether this picture is worth any work: asked before anything is converted.
    fn wanted(&self, width: u32, height: u32) -> bool {
        if !self.running.load(Ordering::Acquire) || !room::for_picture(width, height) {
            return false;
        }
        if self.idle.load(Ordering::Relaxed) {
            let mut last = self.last_conversion.lock().unwrap();
            if last.elapsed() < IDLE_FRAME / 2 {
                return false;
            }
            *last = Instant::now();
        }
        true
    }
    fn keep(&self, picture: Result<I420Buffer>) {
        match picture {
            Ok(buffer) => *self.latest.lock().unwrap() = Some(buffer),
            Err(error) => *self.failure.lock().unwrap() = Some(error),
        }
    }
    #[cfg(not(target_os = "ios"))]
    pub(super) fn bgra(&self, data: &[u8], stride: u32, width: i32, height: i32) {
        if self.wanted(width.max(0) as u32, height.max(0) as u32) {
            self.keep(video_buffer_reusing(
                data,
                stride,
                width,
                height,
                unpack(self.largest.load(Ordering::Relaxed)),
                &mut self.intermediate.lock().unwrap(),
            ));
        }
    }
    /// A phone's screen. Held upright it is a tall picture, so the limit turns with it.
    #[cfg(target_os = "ios")]
    pub(super) fn nv12(&self, picture: &super::super::super::broadcast::Picture<'_>) {
        if self.wanted(picture.width, picture.height) {
            let (long, short) = unpack(self.largest.load(Ordering::Relaxed));
            let largest = if picture.height > picture.width {
                (short, long)
            } else {
                (long, short)
            };
            self.keep(video_buffer_from_nv12(
                picture,
                largest,
                &mut self.intermediate.lock().unwrap(),
            ));
        }
    }
    #[cfg(target_os = "windows")]
    pub(super) fn planes(&self, planes: &camera::Planes<'_>) {
        if self.wanted(planes.width, planes.height) {
            self.keep(video_buffer_from_planes(
                planes,
                unpack(self.largest.load(Ordering::Relaxed)),
                &mut self.intermediate.lock().unwrap(),
            ));
        }
    }
}

/// The shortest time between two pictures of your own preview: 30 a second is plenty for a
/// picture you only glance at, and leaves the encoder its time.
pub(super) const PREVIEW_FRAME: Duration = Duration::from_millis(33);

/// A picture sent to viewers, shared with your own preview rather than copied.
#[derive(Clone)]
pub(super) struct Shared(pub(super) Arc<BoxVideoBuffer>);

impl Shared {
    /// Both captures make I420 or NV12, which is what the preview can draw.
    pub(super) fn new(buffer: BoxVideoBuffer) -> Self {
        debug_assert!(buffer.as_i420().is_some() || buffer.as_nv12().is_some());
        Self(Arc::new(buffer))
    }
}

impl AsRef<dyn VideoBuffer> for Shared {
    fn as_ref(&self) -> &(dyn VideoBuffer + 'static) {
        &**self.0
    }
}

impl crate::streaming::Planes for Shared {
    fn planes(&self) -> PlaneData<'_> {
        if let Some(buffer) = self.0.as_nv12() {
            let (y, uv) = buffer.data();
            let (sy, suv) = buffer.strides();
            return PlaneData::Nv12([(y, sy as usize), (uv, suv as usize)]);
        }
        let buffer = self.0.as_i420().expect("Shared holds I420 or NV12");
        let (y, u, v) = buffer.data();
        let (sy, su, sv) = buffer.strides();
        PlaneData::I420([(y, sy as usize), (u, su as usize), (v, sv as usize)])
    }
}

/// Where your own preview goes and when it last got a picture.
pub(super) struct Preview {
    pub(super) surface: Arc<crate::streaming::Surface>,
    generation: u64,
    pub(super) last: Option<Instant>,
    /// Whether there may be a picture it hasn't had. A screen that doesn't change is sent
    /// again and again, and the window isn't drawn again for that.
    pub(super) behind: bool,
}

impl Preview {
    pub(super) fn new(surface: Arc<crate::streaming::Surface>, generation: u64) -> Self {
        Self {
            surface,
            generation,
            last: None,
            behind: true,
        }
    }
    /// Whether the next picture should be shown: often while it is drawn, once a second
    /// while it is tucked away, so its shape still reaches the window.
    pub(super) fn due(&mut self) -> bool {
        if !self.behind {
            return false;
        }
        let gap = if self.surface.shown() {
            PREVIEW_FRAME
        } else {
            IDLE_FRAME
        };
        if self.last.is_some_and(|last| last.elapsed() < gap) {
            return false;
        }
        self.last = Some(Instant::now());
        self.behind = false;
        true
    }
    pub(super) fn show(&self, picture: &Shared) {
        let size = (picture.0.width(), picture.0.height());
        self.surface
            .publish_planes(self.generation, size, Arc::new(picture.clone()), 0.0);
    }
}
