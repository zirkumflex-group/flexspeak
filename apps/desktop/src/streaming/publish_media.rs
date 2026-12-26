use super::{
    protocol,
    publishing::{Options, ShareSource, Still},
};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
use anyhow::Context as _;
use anyhow::Result;
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{mpsc, watch};

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerKey {
    pub client: u16,
    pub serial: u64,
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub enum Input {
    Add(PeerKey),
    Remove(PeerKey),
    Signal(PeerKey, protocol::Input),
    /// Changes system audio and quality while the share runs. The same again asks for system
    /// audio that isn't running once more.
    Configure(Live),
    /// This app plays its voices on another output now. System audio leaves those out.
    VoiceOutput(Option<crate::audio::DeviceChoice>),
    /// Shows the pictures sent to viewers on this surface too, under this generation, or
    /// stops showing them.
    Preview(Option<(Arc<super::Surface>, u64)>),
}

/// What a running share can change without starting again.
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    pub audio: Option<crate::audio::DeviceChoice>,
    pub quality: super::publishing::Quality,
}
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub enum Output {
    /// The first frame was sent. Says whether fast capture produced it and
    /// whether hardware AV1 is offered to viewers.
    Ready {
        fast_capture: bool,
        hardware_av1: bool,
    },
    Offer(PeerKey, String),
    Signal(PeerKey, Value),
    Connected(PeerKey),
    Left(PeerKey),
    Stats {
        video: u64,
        audio: u64,
        level: f32,
    },
    /// Whether system audio goes out now, for a share that asked for it. Said whenever that
    /// changes, and in answer to every `Configure` that asks for it.
    Sound(bool),
    /// System audio could not be opened or its output went away; the share carries on without
    /// it. Shown as "Your PC's sound isn't shared", so other problems need a variant of their
    /// own.
    Warning(anyhow::Error),
    /// Fast capture gave up during the share, which carries on with the standard capture.
    StandardCapture(anyhow::Error),
    /// The share is over.
    Failed(anyhow::Error),
}

/// Words for whoever shares, given to an error where it is known what went wrong for them. An
/// error without them is only for the log: they read a general sentence instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plain(pub &'static str);
impl std::fmt::Display for Plain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Plain {}
pub struct Publisher {
    pub input: mpsc::Sender<Input>,
    pub output: mpsc::Receiver<Output>,
    pub stop: Stop,
}
/// Stops a share's capture straight from the window.
#[derive(Debug, Clone)]
pub struct Stop {
    cancel: watch::Sender<bool>,
    active: Arc<AtomicBool>,
    by_you: Arc<AtomicBool>,
}
impl Stop {
    /// You stop the share.
    pub fn stop(&self) {
        self.by_you.store(true, Ordering::Release);
        self.end();
    }
    /// Whether you stopped the share. One that ended for another reason, taking its capture
    /// with it, wasn't stopped, and may go on later.
    pub fn stopped(&self) -> bool {
        self.by_you.load(Ordering::Acquire)
    }
    fn end(&self) {
        self.active.store(false, Ordering::Release);
        self.cancel.send_replace(true);
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        self.stop.end();
    }
}

#[cfg(test)]
pub fn test_worker() -> (
    Publisher,
    mpsc::Receiver<Input>,
    mpsc::Sender<Output>,
    Arc<AtomicBool>,
) {
    let (input, commands) = mpsc::channel(64);
    let (events, output) = mpsc::channel(128);
    let (cancel, _) = watch::channel(false);
    let active = Arc::new(AtomicBool::new(true));
    (
        Publisher {
            input,
            output,
            stop: Stop {
                cancel,
                active: active.clone(),
                by_you: Arc::default(),
            },
        },
        commands,
        events,
        active,
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn sources() -> Result<Vec<ShareSource>> {
    anyhow::bail!("Screen sharing is available on Mac and Windows")
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn quick_sources() -> Result<Vec<ShareSource>> {
    Ok(Vec::new())
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub async fn still(_: ShareSource) -> Result<Option<Still>> {
    Ok(None)
}
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "ios")))]
pub fn start(_: Options) -> Result<Publisher> {
    anyhow::bail!("Screen sharing is available on Mac and Windows")
}

/// One picture of a source for the share dialog. `None` when it can't be known in advance.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub async fn still(source: ShareSource) -> Result<Option<Still>> {
    if source.kind.is_camera() {
        native::camera_access().await?;
    }
    tokio::task::spawn_blocking(move || native::still(&source)).await?
}

/// What one click can share: the main screen, then the game being played.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn quick_sources() -> Result<Vec<ShareSource>> {
    native::quick_sources()
}

#[cfg(target_os = "windows")]
pub use native::monitor;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn sources() -> Result<Vec<ShareSource>> {
    let mut sources = native::sources()?;
    // The picker resolves display labels; disambiguate identical camera/window names.
    let mut counts = std::collections::HashMap::new();
    for source in &sources {
        *counts.entry(source.name.clone()).or_insert(0) += 1;
    }
    for (index, source) in sources.iter_mut().enumerate() {
        if counts[&source.name] > 1 {
            source.name = format!("{} ({})", source.name, index + 1);
        }
    }
    Ok(sources)
}
#[cfg(target_os = "macos")]
pub fn request_system_audio_access(device: crate::audio::DeviceChoice) -> Result<()> {
    native::request_system_audio_access(device)
}
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
pub fn start(options: Options) -> Result<Publisher> {
    let (input, commands) = mpsc::channel(64);
    let (events, output) = mpsc::channel(128);
    let (cancel, cancelled) = watch::channel(false);
    let active = Arc::new(AtomicBool::new(true));
    let running = active.clone();
    std::thread::Builder::new()
        .name("stream-publisher".into())
        .spawn(move || {
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(native::run(options, commands, cancelled, running, &events))
            })();
            if let Err(error) = result {
                let _ = events.try_send(Output::Failed(error));
            }
        })
        .context(Plain(
            "Your computer couldn't start the capture. Try again.",
        ))?;
    Ok(Publisher {
        input,
        output,
        stop: Stop {
            cancel,
            active,
            by_you: Arc::default(),
        },
    })
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
mod native {
    #[cfg(not(target_os = "ios"))]
    use super::super::camera;
    use super::super::{
        MAX_CANDIDATES,
        pace::{Limits, Line, Looks, Next, Pictures, Reading, SoundClock},
        publishing::{MAX_VIEWERS, Quality, SourceKind, Struggle},
        room, sdp,
    };
    use super::*;
    use crate::audio::{self, RateConverter};
    use crate::streaming::PlaneData;
    use anyhow::{Context, anyhow, bail, ensure};
    use cpal::{
        FromSample, Sample, SampleFormat, SizedSample,
        traits::{DeviceTrait, StreamTrait},
    };
    use crossbeam_queue::ArrayQueue;
    use futures::{FutureExt, StreamExt, future::LocalBoxFuture, stream::FuturesUnordered};
    /// macOS's stand-in id for its main display, which it finds by itself.
    #[cfg(target_os = "macos")]
    const MAIN_DISPLAY: u64 = 0;

    #[cfg(not(target_os = "ios"))]
    use libwebrtc::desktop_capturer::{
        CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
    };
    use libwebrtc::{
        MediaType,
        audio_frame::AudioFrame,
        audio_source::{AudioSourceOptions, native::NativeAudioSource},
        audio_track::RtcAudioTrack,
        ice_candidate::IceCandidate,
        media_stream_track::MediaStreamTrack,
        peer_connection::{
            BitrateSettings, IceGatheringState, OfferOptions, PeerConnection, PeerConnectionState,
        },
        peer_connection_factory::{
            ContinualGatheringPolicy, IceServer, PeerConnectionFactory, RtcConfiguration,
            native::PeerConnectionFactoryExt,
        },
        rtp_parameters::{DegradationPreference, RtpCodecCapability},
        rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit},
        session_description::{SdpType, SessionDescription},
        video_frame::{BoxVideoBuffer, I420Buffer, VideoBuffer, VideoFrame, VideoRotation},
        video_source::{VideoResolution, native::NativeVideoSource},
    };
    use std::{
        borrow::Cow,
        collections::HashMap,
        f32::consts::FRAC_1_SQRT_2,
        sync::Mutex,
        time::{Duration, Instant},
    };

    /// With `picker`, macOS asks the user what to share; without it, the app says.
    #[cfg(not(target_os = "ios"))]
    fn capturer(window: bool, picker: bool) -> Result<DesktopCapturer> {
        #[cfg(target_os = "macos")]
        let source_type = match (picker, window) {
            (true, _) => DesktopCaptureSourceType::Generic,
            (false, true) => DesktopCaptureSourceType::Window,
            (false, false) => DesktopCaptureSourceType::Screen,
        };
        #[cfg(target_os = "windows")]
        let _ = picker;
        #[cfg(target_os = "windows")]
        let source_type = if window {
            DesktopCaptureSourceType::Window
        } else {
            DesktopCaptureSourceType::Screen
        };
        let mut options = DesktopCapturerOptions::new(source_type);
        options.set_include_cursor(true);
        #[cfg(target_os = "macos")]
        options.set_sck_system_picker(picker);
        DesktopCapturer::new(options).ok_or_else(|| anyhow!(NO_CAPTURE))
    }
    #[cfg(target_os = "macos")]
    const NO_CAPTURE: Plain =
        Plain("macOS doesn't let Flexspeak record the screen. Allow it in System Settings.");
    #[cfg(target_os = "windows")]
    const NO_CAPTURE: Plain = Plain("Windows didn't let Flexspeak record the screen.");

    /// Why a source can't be shared any more, once it is gone.
    #[cfg(not(target_os = "ios"))]
    fn gone(kind: &SourceKind) -> Plain {
        Plain(match kind {
            SourceKind::Window(_) => "The window was closed.",
            SourceKind::Screen(Some(_)) => "That screen isn't connected any more.",
            // The system chose it, and ended it.
            SourceKind::Screen(None) => "The screen or window can't be recorded any more.",
            SourceKind::Camera(_) => "The camera isn't connected any more.",
        })
    }
    /// The capturer's id for the main screen: the screen the system calls primary, else the
    /// first one on. The capturer numbers screens by their place among display devices,
    /// counting the ones that are off.
    #[cfg(target_os = "windows")]
    fn main_screen() -> Option<u64> {
        use windows_sys::Win32::Graphics::Gdi::{
            DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW,
            EnumDisplayDevicesW,
        };
        let mut first = None;
        for index in 0..64_u32 {
            // SAFETY: zeroed is valid for this plain struct, whose size is set as the call needs.
            let flags = unsafe {
                let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
                device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
                if EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) == 0 {
                    break;
                }
                device.StateFlags
            };
            if flags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            if flags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0 {
                return Some(u64::from(index));
            }
            first.get_or_insert(u64::from(index));
        }
        first
    }

    /// The system's own name for the monitor a screen shows, which stays the same while the
    /// screen's place in the list may pass to another one. None if there is none there.
    #[cfg(target_os = "windows")]
    pub fn monitor(screen: u64) -> Option<String> {
        use windows_sys::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
        use windows_sys::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
        let screen = u32::try_from(screen).ok()?;
        // SAFETY: zeroed is valid for this plain struct, whose size is set as the calls need,
        // and the name passed on is the one the first call ended with a zero.
        let id = unsafe {
            let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
            device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), screen, &mut device, 0) == 0 {
                return None;
            }
            let adapter = device.DeviceName;
            if EnumDisplayDevicesW(
                adapter.as_ptr(),
                0,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            ) == 0
            {
                return None;
            }
            device.DeviceID
        };
        let end = id.iter().position(|unit| *unit == 0).unwrap_or(id.len());
        Some(String::from_utf16_lossy(&id[..end])).filter(|id| !id.is_empty())
    }

    /// Runs every 15 seconds on Home. On Windows it asks the system directly: a capturer starts
    /// a graphics device each time, which took about 180 ms, kept 2 handles and could hold up
    /// the microphone.
    #[cfg(not(target_os = "ios"))]
    pub fn quick_sources() -> Result<Vec<ShareSource>> {
        let screen = |id| ShareSource {
            kind: SourceKind::Screen(Some(id)),
            name: "Main screen".into(),
        };
        #[cfg(target_os = "macos")]
        {
            let mut quick = vec![screen(MAIN_DISPLAY)];
            let is_game = super::super::games::detector();
            quick.extend(
                capturer(true, false)?
                    .get_source_list()
                    .into_iter()
                    .find(|window| is_game(window.id()))
                    .map(|window| ShareSource {
                        kind: SourceKind::Window(window.id()),
                        name: window
                            .title()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(160)
                            .collect(),
                    }),
            );
            Ok(quick)
        }
        #[cfg(target_os = "windows")]
        {
            let mut quick: Vec<ShareSource> = main_screen().map(screen).into_iter().collect();
            quick.extend(
                super::super::games::game_window().map(|(id, name)| ShareSource {
                    kind: SourceKind::Window(id),
                    name,
                }),
            );
            Ok(quick)
        }
    }

    #[cfg(not(target_os = "ios"))]
    pub async fn camera_access() -> Result<()> {
        camera::request_access().await
    }

    #[cfg(not(target_os = "ios"))]
    pub fn still(source: &ShareSource) -> Result<Option<Still>> {
        let (window, id) = match &source.kind {
            SourceKind::Camera(id) => return camera::still(id).map(Some),
            // The system picker chooses the screen or window only once sharing starts.
            SourceKind::Screen(None) => return Ok(None),
            SourceKind::Screen(Some(id)) => (false, *id),
            SourceKind::Window(id) => (true, *id),
        };
        let mut desktop = capturer(window, false)?;
        let selected = desktop
            .get_source_list()
            .into_iter()
            .find(|source| source.id() == id)
            .ok_or_else(|| anyhow!("The selected screen or window is no longer available"))?;
        let taken = std::sync::Arc::new(Mutex::new(None));
        let slot = taken.clone();
        desktop.start_capture(Some(selected), move |frame| {
            if let Ok(frame) = frame {
                *slot.lock().unwrap() =
                    Still::from_bgra(frame.data(), frame.stride(), frame.width(), frame.height());
            }
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            desktop.capture_frame();
            if let Some(still) = taken.lock().unwrap().take() {
                return Ok(Some(still));
            }
            ensure!(Instant::now() < deadline, "No picture arrived in time");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(not(target_os = "ios"))]
    pub fn sources() -> Result<Vec<ShareSource>> {
        #[cfg(target_os = "macos")]
        {
            let mut sources = vec![ShareSource {
                kind: SourceKind::Screen(None),
                name: "Screen or window".into(),
            }];
            sources.extend(camera::sources());
            Ok(sources)
        }
        #[cfg(target_os = "windows")]
        {
            let mut sources = Vec::new();
            let primary = main_screen();
            for window in [false, true] {
                for (index, source) in capturer(window, false)?
                    .get_source_list()
                    .into_iter()
                    .take(128)
                    .enumerate()
                {
                    let name = source
                        .title()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(160)
                        .collect::<String>();
                    sources.push(ShareSource {
                        kind: if window {
                            SourceKind::Window(source.id())
                        } else {
                            SourceKind::Screen(Some(source.id()))
                        },
                        name: if !window && Some(source.id()) == primary {
                            "Main screen".into()
                        } else if name.is_empty() {
                            format!("Screen {}", index + 1)
                        } else {
                            name
                        },
                    });
                }
            }
            sources.extend(camera::sources());
            Ok(sources)
        }
    }
    #[cfg(test)]
    fn video_buffer(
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
        libwebrtc::native::yuv_helper::argb_to_i420(
            data, stride, y, sy, u, su, v, sv, width, height,
        );
        Ok(fit(buffer, (max_width, max_height), intermediate))
    }

    /// A camera's I420 picture, copied as it is and scaled down to fit: nothing is converted,
    /// where a round trip through BGRA cost two conversions and a little colour.
    #[cfg(target_os = "windows")]
    fn video_buffer_from_planes(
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
        picture: &super::super::broadcast::Picture<'_>,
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
    fn rotation() -> VideoRotation {
        #[cfg(target_os = "ios")]
        return match super::super::broadcast::rotation() {
            90 => VideoRotation::VideoRotation90,
            180 => VideoRotation::VideoRotation180,
            270 => VideoRotation::VideoRotation270,
            _ => VideoRotation::VideoRotation0,
        };
        #[cfg(not(target_os = "ios"))]
        VideoRotation::VideoRotation0
    }

    /// `buffer`, or a copy scaled down to fit `largest`; then `buffer` is kept for the next frame.
    fn fit(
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
    struct Sink {
        running: Arc<AtomicBool>,
        /// Nobody watches yet: pictures are taken only now and then.
        idle: Arc<AtomicBool>,
        last_conversion: Mutex<Instant>,
        /// The largest picture, which a quality change can move while the share runs.
        largest: Arc<std::sync::atomic::AtomicU64>,
        intermediate: Mutex<Option<I420Buffer>>,
        latest: Arc<Mutex<Option<I420Buffer>>>,
        failure: Arc<Mutex<Option<anyhow::Error>>>,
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
        fn bgra(&self, data: &[u8], stride: u32, width: i32, height: i32) {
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
        fn nv12(&self, picture: &super::super::broadcast::Picture<'_>) {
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
        fn planes(&self, planes: &camera::Planes<'_>) {
            if self.wanted(planes.width, planes.height) {
                self.keep(video_buffer_from_planes(
                    planes,
                    unpack(self.largest.load(Ordering::Relaxed)),
                    &mut self.intermediate.lock().unwrap(),
                ));
            }
        }
    }

    /// Where shared system audio comes from; held for as long as it records.
    #[expect(dead_code, reason = "only held, so that it keeps recording")]
    enum Recording {
        /// Everything played on one output.
        Output(cpal::Stream),
        /// Everything every other app plays (see `process_audio`).
        #[cfg(target_os = "windows")]
        Others(super::super::process_audio::Capture),
    }
    /// The samples of one block for viewers: 10 ms in stereo, the only size WebRTC takes without
    /// a queue of its own, which fell behind the sound card or ran dry.
    const BLOCK: usize = 480 * 2;

    fn block(samples: Vec<i16>) -> AudioFrame<'static> {
        AudioFrame {
            data: Cow::Owned(samples),
            sample_rate: 48000,
            num_channels: 2,
            samples_per_channel: (BLOCK / 2) as u32,
        }
    }

    struct SystemAudio {
        /// `None` only in tests, which fill the queue themselves.
        _recording: Option<Recording>,
        /// The id of the one output it records, or `None` while it records every other app.
        output: Option<String>,
        queue: Arc<ArrayQueue<[f32; 2]>>,
        errors: Arc<ArrayQueue<String>>,
        converter: RateConverter,
        /// Converted sound that isn't a whole block yet, and the peak so far.
        ready: Vec<i16>,
        peak: f32,
        /// Sound was passed over while nobody watched, so the converter's history is stale.
        skipped: bool,
    }
    impl SystemAudio {
        fn new(
            recording: Option<Recording>,
            output: Option<String>,
            queue: Arc<ArrayQueue<[f32; 2]>>,
            errors: Arc<ArrayQueue<String>>,
            rate: u32,
        ) -> Result<Self> {
            Ok(Self {
                _recording: recording,
                output,
                queue,
                errors,
                converter: RateConverter::new(rate, 48000, 2, rate as usize / 100)?,
                ready: Vec::with_capacity(BLOCK * 2),
                peak: 0.0,
                skipped: false,
            })
        }
        /// Records `selected`. When that is the output this app plays to (`voice_output`), the
        /// app's own voices and sounds are left out where the system allows: on Windows by
        /// recording every other app instead, on macOS by the patched tap in our cpal fork.
        fn open(
            selected: &audio::DeviceChoice,
            voice_output: Option<&audio::DeviceChoice>,
            active: Arc<AtomicBool>,
        ) -> Result<Self> {
            #[cfg(target_os = "windows")]
            if voice_output.is_none_or(|voice| voice.id == selected.id) {
                use super::super::process_audio;
                let queue = Arc::new(ArrayQueue::new(process_audio::RATE as usize / 4));
                let errors = Arc::new(ArrayQueue::new(4));
                match process_audio::Capture::open(queue.clone(), errors.clone(), active.clone()) {
                    Ok(capture) => {
                        let recording = Some(Recording::Others(capture));
                        return Self::new(recording, None, queue, errors, process_audio::RATE);
                    }
                    Err(error) => tracing::warn!(
                        "System audio without this app's sound is unavailable, sharing the whole output: {error:#}"
                    ),
                }
            }
            #[cfg(not(target_os = "windows"))]
            let _ = voice_output;
            let device = audio::find_device(selected, false)?;
            // CPAL treats a duplex Mac endpoint as microphone input, never as loopback.
            #[cfg(target_os = "macos")]
            ensure!(
                !device.supports_input(),
                Plain(
                    "macOS can't record an output that has a microphone, too. Take the sound from another one, such as the Mac's speakers."
                )
            );
            let config = device.default_output_config()?;
            ensure!(
                config.channels() > 0 && config.sample_rate() >= 8000,
                "Unsupported system-audio format"
            );
            let queue = Arc::new(ArrayQueue::new(config.sample_rate() as usize / 4));
            let errors = Arc::new(ArrayQueue::new(4));
            macro_rules! stream {
                ($t:ty) => {
                    loopback::<$t>(&device, &config, queue.clone(), errors.clone(), active)
                };
            }
            let stream = match config.sample_format() {
                SampleFormat::F32 => stream!(f32),
                SampleFormat::I16 => stream!(i16),
                SampleFormat::I32 => stream!(i32),
                SampleFormat::U16 => stream!(u16),
                SampleFormat::F64 => stream!(f64),
                other => bail!("Unsupported system-audio format: {other}"),
            };
            #[cfg(target_os = "macos")]
            let stream = stream.context(Plain(
                "Check that macOS lets Flexspeak record your Mac's sound, or take it from another output.",
            ));
            let stream = stream.context("Cannot record system audio")?;
            stream.play()?;
            Self::new(
                Some(Recording::Output(stream)),
                Some(selected.id.clone()),
                queue,
                errors,
                config.sample_rate(),
            )
        }
        /// The next 10 ms and its peak. With nobody to hear it (`wanted` false) the sound is
        /// only measured for the meter, not converted: there is no frame.
        fn next(&mut self, wanted: bool) -> Result<Option<(Option<AudioFrame<'static>>, f32)>> {
            if let Some(error) = self.errors.pop() {
                bail!(error);
            }
            loop {
                if wanted && self.ready.len() >= BLOCK {
                    let samples = self.ready.drain(..BLOCK).collect();
                    let peak = std::mem::take(&mut self.peak);
                    return Ok(Some((Some(block(samples)), peak)));
                }
                if self.queue.len() < self.converter.input[0].len() {
                    return Ok(None);
                }
                // The first viewer's sound starts clean, not blended with what was passed over.
                if wanted && std::mem::take(&mut self.skipped) {
                    self.converter.reset();
                }
                for i in 0..self.converter.input[0].len() {
                    let frame = self.queue.pop().unwrap_or([0.0; 2]);
                    for (c, sample) in frame.into_iter().enumerate() {
                        self.converter.input[c][i] = sample;
                        self.peak = self.peak.max(sample.abs());
                    }
                }
                if !wanted {
                    self.skipped = true;
                    self.ready.clear();
                    return Ok(Some((None, std::mem::take(&mut self.peak))));
                }
                let (samples, count) = self.converter.process()?;
                for i in 0..count {
                    for channel in samples.iter().take(2) {
                        self.ready
                            .push((channel[i].clamp(-1.0, 1.0) * 32767.0) as i16);
                    }
                }
            }
        }
    }

    /// Where a share's system audio can come from. Tests stand in for it.
    trait Outputs {
        /// The chosen output while it is plugged in, else the one Windows or macOS plays to
        /// instead, where the other apps' sound has gone as well.
        fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice;
        fn open(
            &self,
            device: &audio::DeviceChoice,
            voice_output: Option<&audio::DeviceChoice>,
        ) -> Result<SystemAudio>;
    }

    /// This computer's outputs. A false flag discards every sample.
    struct Speakers(Arc<AtomicBool>);
    impl Outputs for Speakers {
        fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice {
            audio::stand_in(Some(chosen), false).unwrap_or_else(|| chosen.clone())
        }
        fn open(
            &self,
            device: &audio::DeviceChoice,
            voice_output: Option<&audio::DeviceChoice>,
        ) -> Result<SystemAudio> {
            SystemAudio::open(device, voice_output, self.0.clone())
        }
    }

    /// How often a share that records a stand-in looks whether the chosen output is back.
    const LOOK_BACK: Duration = Duration::from_secs(30);
    /// How long a recording runs before losing it counts as a new loss. One that opens and fails
    /// at once is a device that doesn't work, and is tried less and less often.
    const STEADY: Duration = Duration::from_secs(10);
    /// So many recordings in a row that opened and failed at once, and the sharer hears that
    /// there is no sound. A single one may be the computer moving everything to another output.
    const FAILURES: u32 = 2;

    /// The system audio a share was asked for, recorded for as long as an output allows. Losing
    /// it never ends the share: the picture carries on, the sharer is told once, and the sound
    /// comes back with the next output that works.
    struct Sound<O> {
        outputs: O,
        wanted: Option<audio::DeviceChoice>,
        /// Where this app plays its voices now, which must not end up in the share.
        voice_output: Option<audio::DeviceChoice>,
        capture: Option<SystemAudio>,
        looks: Looks,
        /// What the sharer was told last: that the sound goes out, or that it doesn't.
        told: bool,
        /// How many recordings in a row failed right after they opened.
        failures: u32,
        /// When it last made sure that it still records the right output.
        checked: Instant,
        /// When the running recording started.
        opened: Instant,
    }
    impl<O: Outputs> Sound<O> {
        fn new(outputs: O, voice_output: Option<audio::DeviceChoice>) -> Self {
            Self {
                outputs,
                wanted: None,
                voice_output,
                capture: None,
                looks: Looks::default(),
                told: false,
                failures: 0,
                checked: Instant::now(),
                opened: Instant::now(),
            }
        }
        fn open(&mut self, now: Instant) -> Result<()> {
            // The old recording goes first, so the same device can open again.
            self.capture = None;
            self.checked = now;
            let Some(wanted) = &self.wanted else {
                return Ok(());
            };
            let device = self.outputs.stand_in(wanted);
            let opened = self.outputs.open(&device, self.voice_output.as_ref())?;
            if device.id != wanted.id {
                tracing::info!(target: "flexspeak::stream", "system audio comes from a stand-in output");
            }
            self.capture = Some(opened);
            self.opened = now;
            self.looks.found();
            Ok(())
        }
        /// Turns system audio on, off or to another output, as the sharer asked.
        fn set(
            &mut self,
            wanted: Option<audio::DeviceChoice>,
            now: Instant,
            said: &mut Vec<Output>,
        ) {
            self.wanted = wanted;
            self.looks = Looks::default();
            self.failures = 0;
            let opened = self.open(now);
            self.told = self.capture.is_some();
            if self.wanted.is_none() {
                return;
            }
            said.push(Output::Sound(self.told));
            if let Err(error) = opened {
                self.looks.again(now);
                said.push(Output::Warning(
                    error.context("System audio could not be turned on"),
                ));
            }
        }
        /// Takes over what the share is asked for now, and answers if that is sound. `pressed`:
        /// nothing else changed, so with no sound the sharer pressed the button to try again. A
        /// slider's many changes don't open the output each time. Whether it started over.
        fn configure(
            &mut self,
            wanted: Option<audio::DeviceChoice>,
            pressed: bool,
            now: Instant,
            said: &mut Vec<Output>,
        ) -> bool {
            let again = wanted.is_some() && pressed && !self.told;
            if wanted != self.wanted || again {
                self.set(wanted, now, said);
                return true;
            }
            if self.wanted.is_some() {
                said.push(Output::Sound(self.told));
            }
            false
        }
        /// The recording stopped. Windows needs a moment to move what plays to another output,
        /// and only if that doesn't bring the sound back is there something to tell.
        fn lose(&mut self, error: anyhow::Error, now: Instant, said: &mut Vec<Output>) {
            tracing::warn!(target: "flexspeak::stream", %error, "system audio stopped; the share carries on");
            self.capture = None;
            if now.saturating_duration_since(self.opened) >= STEADY {
                self.failures = 0;
                self.looks = Looks::default();
                self.looks.soon(now);
                return;
            }
            self.failures += 1;
            self.looks.again(now);
            if self.failures >= FAILURES {
                self.tell_lost(error, said);
            }
        }
        /// This app plays its voices somewhere else now. A recording of that very output would
        /// carry them to every viewer, and one of a stand-in may have had its day.
        fn voice_moved(&mut self, voice_output: Option<audio::DeviceChoice>, now: Instant) {
            self.voice_output = voice_output;
            let voice = self.voice_output.as_ref().map(|device| device.id.as_str());
            let Some(wanted) = &self.wanted else {
                return;
            };
            match &self.capture {
                Some(capture) => {
                    if let Some(output) = capture.output.as_deref()
                        && (output != wanted.id || Some(output) == voice)
                    {
                        self.capture = None;
                        self.looks.now(now);
                    }
                }
                None => {
                    self.looks = Looks::default();
                    self.looks.soon(now);
                }
            }
        }
        /// Looks for an output again when it is time to.
        fn look(&mut self, now: Instant, said: &mut Vec<Output>) {
            if self.capture.is_some() && now.saturating_duration_since(self.opened) >= STEADY {
                self.failures = 0;
                self.tell_back(said);
            }
            let Some(wanted) = &self.wanted else {
                return;
            };
            if let Some(capture) = &self.capture {
                if capture
                    .output
                    .as_deref()
                    .is_some_and(|output| output != wanted.id)
                    && now.saturating_duration_since(self.checked) >= LOOK_BACK
                {
                    self.checked = now;
                    if Some(self.outputs.stand_in(wanted).id) != capture.output {
                        self.capture = None;
                        self.looks.now(now);
                    }
                }
                return;
            }
            if !self.looks.due(now) {
                return;
            }
            match self.open(now) {
                // One that opens doesn't work yet: that shows once it delivers sound, or lasts.
                Ok(()) => {
                    tracing::info!(target: "flexspeak::stream", "system audio is recorded again");
                }
                Err(error) => {
                    self.looks.again(now);
                    self.tell_lost(error, said);
                }
            }
        }
        /// The recording delivered sound.
        fn heard(&mut self, said: &mut Vec<Output>) {
            // After several that failed at once, a little sound proves nothing.
            if self.failures < FAILURES {
                self.tell_back(said);
            }
        }
        /// Tells the sharer that the sound goes out again, unless they never missed it.
        fn tell_back(&mut self, said: &mut Vec<Output>) {
            if !std::mem::replace(&mut self.told, true) {
                said.push(Output::Sound(true));
            }
        }
        /// Tells the sharer that the sound stopped, unless they know.
        fn tell_lost(&mut self, error: anyhow::Error, said: &mut Vec<Output>) {
            if std::mem::take(&mut self.told) {
                said.push(Output::Sound(false));
                said.push(Output::Warning(error.context("System audio stopped")));
            } else {
                tracing::debug!(target: "flexspeak::stream", "system audio is still unavailable: {error:#}");
            }
        }
    }
    #[cfg(target_os = "macos")]
    pub(super) fn request_system_audio_access(device: audio::DeviceChoice) -> Result<()> {
        // Starting tap I/O triggers macOS consent. A false flag discards every callback sample.
        let access = SystemAudio::open(&device, None, Arc::new(AtomicBool::new(false)))?;
        drop(access);
        Ok(())
    }
    fn stereo_sample<T: SizedSample>(frame: &[T]) -> [f32; 2]
    where
        f32: FromSample<T>,
    {
        let sample = |value| {
            let value = f32::from_sample(value);
            if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        match frame {
            [left, right] => [sample(*left), sample(*right)],
            [one] => [sample(*one); 2],
            // CPAL gives the number of channels, not which is which, but every layout starts
            // with the front pair, and these are the common ones: left and right take turns,
            // after a centre and a subwoofer where there are six or more. The centre and the
            // back go to the front pair at the usual -3 dB; the subwoofer is left out, as
            // everywhere. Ordinary stereo sound stays as loud as it was.
            [left, right, rest @ ..] => {
                let (centre, sides) = match rest {
                    [_, _] => (None, rest),
                    [centre, _, sides @ ..] if matches!(sides.len(), 2 | 4) => {
                        (Some(*centre), sides)
                    }
                    _ => (None, &rest[..0]),
                };
                let mut front = [sample(*left), sample(*right)];
                for (channel, value) in sides.iter().enumerate() {
                    front[channel % 2] += FRAC_1_SQRT_2 * sample(*value);
                }
                front.map(|front| {
                    (front + centre.map_or(0.0, |c| FRAC_1_SQRT_2 * sample(c))).clamp(-1.0, 1.0)
                })
            }
            [] => [0.0; 2],
        }
    }
    fn loopback<T: SizedSample>(
        device: &cpal::Device,
        config: &cpal::SupportedStreamConfig,
        queue: Arc<ArrayQueue<[f32; 2]>>,
        errors: Arc<ArrayQueue<String>>,
        active: Arc<AtomicBool>,
    ) -> Result<cpal::Stream>
    where
        f32: FromSample<T>,
    {
        let channels = config.channels() as usize;
        Ok(device.build_input_stream(
            config.config(),
            move |data: &[T], _| {
                if !active.load(Ordering::Acquire) {
                    return;
                }
                for frame in data.chunks_exact(channels) {
                    // Prefer recent sound to a growing backlog when encoding stalls.
                    let _ = queue.force_push(stereo_sample(frame));
                }
            },
            move |error| audio::report_stream_error(error, &errors),
            Some(Duration::from_secs(5)),
        )?)
    }

    enum Callback {
        Candidate(PeerKey, Value),
        State(PeerKey, PeerConnectionState),
    }
    struct Peer {
        pc: PeerConnection,
        /// The share's pictures on their way to this viewer. Each has a source of their own:
        /// WebRTC holds a shared one back to the slowest viewer's frame rate.
        video: NativeVideoSource,
        /// How their connection does, and the last reading of it.
        line: Line,
        read: Option<Totals>,
        reading: Option<Reading>,
        answered: bool,
        /// Its answer is being applied; candidates wait for it.
        answering: bool,
        candidates: Vec<protocol::Input>,
        started: Instant,
        candidate_count: usize,
        /// When the connection last dropped to `Disconnected`, which it can recover from.
        disconnected: Option<Instant>,
    }
    /// How long one signaling step of a viewer may take.
    const NEGOTIATION_TIMEOUT: Duration = Duration::from_secs(10);
    /// How long a viewer's connection may stay `Disconnected` before it counts as gone.
    const RECONNECT_GRACE: Duration = Duration::from_secs(10);
    /// How often a share nobody watches yet captures, to keep its checks alive.
    const IDLE_FRAME: Duration = Duration::from_secs(1);
    /// How often each viewer's connection is read, for what it gets and for the log.
    const VIEWER_STATS: Duration = Duration::from_secs(2);
    /// Below this sound bitrate one channel sounds better than two.
    const STEREO_KBPS: u32 = 48;

    /// Each viewer's connection, read together. A viewer whose stats don't come in time is
    /// left out of that round.
    type ViewerStats = LocalBoxFuture<'static, Vec<(PeerKey, Vec<libwebrtc::stats::RtcStats>)>>;

    fn viewer_stats<'a>(peers: impl Iterator<Item = (&'a PeerKey, &'a Peer)>) -> ViewerStats {
        let asks: Vec<_> = peers
            .filter(|(_, peer)| peer.answered)
            .map(|(id, peer)| {
                let (id, pc) = (*id, peer.pc.clone());
                async move {
                    let stats = tokio::time::timeout(Duration::from_secs(2), pc.get_stats()).await;
                    (id, stats.ok().and_then(Result::ok).unwrap_or_default())
                }
            })
            .collect();
        futures::future::join_all(asks).boxed_local()
    }

    /// How a viewer's video goes out, with debug logging on: what the encoder aims for and what
    /// the connection is thought to carry, what the viewer asked for again and lost, and how long
    /// ago they last said so. Totals since they joined, except the target, that estimate, the
    /// frame rate, the round trip and the age of their report.
    fn log_viewer(id: PeerKey, stats: &[libwebrtc::stats::RtcStats]) {
        use libwebrtc::stats::RtcStats;
        let Some(out) = stats.iter().find_map(|stat| match stat {
            RtcStats::OutboundRtp(stat) if stat.stream.kind == "video" => Some(stat),
            _ => None,
        }) else {
            return;
        };
        let remote = stats.iter().find_map(|stat| match stat {
            RtcStats::RemoteInboundRtp(stat) if stat.remote_inbound.local_id == out.rtc.id => {
                Some(stat)
            }
            _ => None,
        });
        let carries = stats.iter().find_map(|stat| match stat {
            RtcStats::CandidatePair(pair) if pair.candidate_pair.nominated => {
                Some(pair.candidate_pair.available_outgoing_bitrate)
            }
            _ => None,
        });
        tracing::debug!(
            target: "flexspeak::stream",
            viewer = id.client,
            serial = id.serial,
            carries_kbps = carries.map(|bits| (bits / 1000.0).round()),
            target_kbps = (out.outbound.target_bitrate / 1000.0).round(),
            bytes = out.sent.bytes_sent,
            fps = out.outbound.frames_per_second,
            width = out.outbound.frame_width,
            height = out.outbound.frame_height,
            frames_encoded = out.outbound.frames_encoded,
            frames_sent = out.outbound.frames_sent,
            keyframes = out.outbound.key_frames_encoded,
            huge_frames = out.outbound.huge_frames_sent,
            nacks = out.outbound.nack_count,
            keyframe_requests = out.outbound.pli_count + out.outbound.fir_count,
            retransmitted = out.outbound.retransmitted_packets_sent,
            lost = remote.map(|remote| remote.received.packets_lost),
            rtt_ms = remote.map(|remote| (remote.remote_inbound.round_trip_time * 1000.0).round()),
            report_age_ms = remote.map(|remote| (out.rtc.timestamp - remote.rtc.timestamp) / 1000),
            encoder = out.outbound.encoder_implementation.as_str(),
            "viewer stats"
        );
    }
    /// What a viewer's video came to since they joined.
    #[derive(Clone, Copy)]
    struct Totals {
        at: Instant,
        bytes: u64,
        /// How often they asked for a whole picture.
        asked: u32,
    }

    impl Peer {
        /// Follows a viewer's connection. What that calls for, and whether the viewer asked for
        /// a whole picture since the last time.
        fn read(
            &mut self,
            stats: &[libwebrtc::stats::RtcStats],
            quality: Quality,
            pixels: u32,
            camera: bool,
        ) -> (Next, bool) {
            use libwebrtc::stats::RtcStats;
            let Some(out) = stats.iter().find_map(|stat| match stat {
                RtcStats::OutboundRtp(stat) if stat.stream.kind == "video" => Some(stat),
                _ => None,
            }) else {
                return (Next::default(), false);
            };
            let now = Totals {
                at: Instant::now(),
                bytes: out.sent.bytes_sent,
                asked: out.outbound.pli_count + out.outbound.fir_count,
            };
            let Some(before) = self.read.replace(now) else {
                return (Next::default(), false);
            };
            let remote = stats.iter().find_map(|stat| match stat {
                RtcStats::RemoteInboundRtp(stat) if stat.remote_inbound.local_id == out.rtc.id => {
                    Some(&stat.remote_inbound)
                }
                _ => None,
            });
            let vp8 = stats.iter().any(|stat| {
                matches!(stat, RtcStats::Codec(codec) if codec.rtc.id == out.stream.codec_id
                    && codec.codec.mime_type.eq_ignore_ascii_case("video/VP8"))
            });
            let time = now.at.saturating_duration_since(before.at).as_secs_f64();
            let reading = Reading {
                target: out.outbound.target_bitrate,
                sent: now.bytes.saturating_sub(before.bytes) as f64 * 8.0 / time.max(0.1),
                lost: remote.map_or(0.0, |remote| remote.fraction_lost),
                round_trip: remote
                    .and_then(|remote| Duration::try_from_secs_f64(remote.round_trip_time).ok())
                    .unwrap_or_default(),
            };
            self.reading = Some(reading);
            // WebRTC shrinks a camera's VP8 picture by itself, and nothing else.
            let next = self.line.read(reading, quality, pixels, !(camera && vp8));
            (next, now.asked != before.asked)
        }
    }

    /// The shortest time between two pictures of your own preview: 30 a second is plenty for a
    /// picture you only glance at, and leaves the encoder its time.
    const PREVIEW_FRAME: Duration = Duration::from_millis(33);

    /// A picture sent to viewers, shared with your own preview rather than copied.
    #[derive(Clone)]
    struct Shared(Arc<BoxVideoBuffer>);

    impl Shared {
        /// Both captures make I420 or NV12, which is what the preview can draw.
        fn new(buffer: BoxVideoBuffer) -> Self {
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
    struct Preview {
        surface: Arc<crate::streaming::Surface>,
        generation: u64,
        last: Option<Instant>,
        /// Whether there may be a picture it hasn't had. A screen that doesn't change is sent
        /// again and again, and the window isn't drawn again for that.
        behind: bool,
    }

    impl Preview {
        fn new(surface: Arc<crate::streaming::Surface>, generation: u64) -> Self {
            Self {
                surface,
                generation,
                last: None,
                behind: true,
            }
        }
        /// Whether the next picture should be shown: often while it is drawn, once a second
        /// while it is tucked away, so its shape still reaches the window.
        fn due(&mut self) -> bool {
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
        fn show(&self, picture: &Shared) {
            let size = (picture.0.width(), picture.0.height());
            self.surface
                .publish_planes(self.generation, size, Arc::new(picture.clone()), 0.0);
        }
    }
    /// A finished signaling step of one viewer.
    enum Step {
        Offered(Box<Peer>, String),
        Answered,
        Candidates,
    }
    type Negotiation = LocalBoxFuture<'static, (PeerKey, Result<Step>)>;
    /// Runs a viewer's signaling step beside the media, bounded by `NEGOTIATION_TIMEOUT`.
    fn step(id: PeerKey, work: impl Future<Output = Result<Step>> + 'static) -> Negotiation {
        async move {
            let result = tokio::time::timeout(NEGOTIATION_TIMEOUT, work)
                .await
                .unwrap_or_else(|_| Err(anyhow!("Viewer negotiation timed out")));
            (id, result)
        }
        .boxed_local()
    }
    async fn add_candidates(pc: PeerConnection, inputs: Vec<protocol::Input>) -> Result<Step> {
        for input in inputs {
            add_candidate(&pc, input).await;
        }
        Ok(Step::Candidates)
    }
    /// One viewer's answer or candidate. An error ends only that viewer.
    fn signal(
        peer: &mut Peer,
        id: PeerKey,
        signal: protocol::Input,
        quality: Quality,
        negotiating: &mut FuturesUnordered<Negotiation>,
    ) -> Result<()> {
        match signal {
            protocol::Input::Answer(sdp) if !peer.answered && !peer.answering => {
                // Sound goes out in stereo whether the viewer's app asks for that or not: one
                // that plays a single channel folds the two, and keeps the bass WebRTC cuts
                // from a single one.
                let sound = sdp::with_stereo(&sdp, quality.audio_kbps >= STEREO_KBPS);
                let answer = SessionDescription::parse(&sound, SdpType::Answer)
                    .or_else(|_| SessionDescription::parse(&sdp, SdpType::Answer))?;
                let pc = peer.pc.clone();
                peer.answering = true;
                negotiating.push(step(id, async move {
                    pc.set_remote_description(answer).await?;
                    Ok(Step::Answered)
                }));
            }
            candidate @ protocol::Input::Candidate { .. } => {
                peer.candidate_count += 1;
                ensure!(
                    peer.candidate_count <= MAX_CANDIDATES,
                    "Too many viewer candidates"
                );
                if peer.answered {
                    negotiating.push(step(id, add_candidates(peer.pc.clone(), vec![candidate])));
                } else {
                    peer.candidates.push(candidate);
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Ends one viewer's connection and tells the publisher it left.
    fn leave(
        peers: &mut HashMap<PeerKey, Peer>,
        id: PeerKey,
        events: &mpsc::Sender<Output>,
        reason: &anyhow::Error,
    ) -> Result<()> {
        let peer = peers.remove(&id);
        let away = peer.as_ref().and_then(|peer| peer.disconnected);
        tracing::warn!(
            target: "flexspeak::stream",
            viewer = id.client,
            serial = id.serial,
            watched_s = peer.as_ref().map(|peer| peer.started.elapsed().as_secs()),
            disconnected_s = away.map(|since| since.elapsed().as_secs()),
            reason = format!("{reason:#}"),
            "viewer left the share"
        );
        emit(events, Output::Left(id))
    }
    impl Drop for Peer {
        fn drop(&mut self) {
            self.pc.close();
        }
    }
    /// Starts WebRTC's own capture of a screen or window, which hands its pictures to `sink`.
    #[cfg(not(target_os = "ios"))]
    fn start_desktop(kind: &SourceKind, sink: Arc<Sink>) -> Result<DesktopCapturer> {
        let (window, id) = match *kind {
            SourceKind::Window(id) => (true, Some(id)),
            SourceKind::Screen(id) => (false, id),
            SourceKind::Camera(_) => bail!("A camera is not captured as a screen"),
        };
        let mut desktop = capturer(window, id.is_none())?;
        // Without its picker, macOS captures the main display when given no source.
        #[cfg(target_os = "macos")]
        let id = id.filter(|_| window);
        let selected = id
            .map(|id| {
                desktop
                    .get_source_list()
                    .into_iter()
                    .find(|source| source.id() == id)
                    .ok_or_else(|| anyhow!(gone(kind)))
            })
            .transpose()?;
        let over = gone(kind);
        desktop.start_capture(selected, move |frame| match frame {
            Ok(frame) => sink.bgra(frame.data(), frame.stride(), frame.width(), frame.height()),
            Err(CaptureError::Permanent) => {
                *sink.failure.lock().unwrap() = Some(anyhow!("The capture ended").context(over));
            }
            Err(CaptureError::Temporary) => {}
        });
        Ok(desktop)
    }

    /// Fast capture failed during a share: the standard capture takes over where it left off,
    /// so viewers see a hitch at most, and the sharer is told.
    #[cfg(target_os = "windows")]
    fn fall_back(
        kind: &SourceKind,
        sink: &Arc<Sink>,
        events: &mpsc::Sender<Output>,
        error: anyhow::Error,
    ) -> Result<DesktopCapturer> {
        let desktop = start_desktop(kind, sink.clone())
            .with_context(|| format!("Fast capture stopped working ({error:#})"))?;
        emit(events, Output::StandardCapture(error))?;
        Ok(desktop)
    }

    fn emit(events: &mpsc::Sender<Output>, event: Output) -> Result<()> {
        events
            .try_send(event)
            .map_err(|_| anyhow!("The publisher event queue is unavailable"))
    }
    async fn add_candidate(pc: &PeerConnection, input: protocol::Input) {
        if let protocol::Input::Candidate { sdp, mid, mline } = input
            && let Ok(candidate) = IceCandidate::parse(&mid, mline, &sdp)
        {
            let _ = pc.add_ice_candidate(candidate).await;
        }
    }
    /// Offered video codecs, most preferred first. With `hardware_av1` (an experimental
    /// option) on Windows, AV1 leads when a hardware encoder (NVENC) offers it: the build
    /// leaves libaom's software AV1 encoder out, because it is slower than VP8. macOS's
    /// VideoToolbox factory can still list a software AV1 encoder, so there AV1 is not
    /// offered at all. VP8 always follows, for viewers that cannot decode AV1.
    ///
    /// RTX comes last, so resends and bandwidth-probe padding get a stream of their own.
    /// Without it libwebrtc pads on the video stream itself, and an AV1 viewer, which chains
    /// frames by sequence number alone, needs every padding packet too: one lost (padding is
    /// never resent), or a padding burst outrunning a resend (it keeps 100 sequence numbers of
    /// it), freezes the picture until the viewer asks for a keyframe 3 s later.
    fn video_codecs(
        factory: &PeerConnectionFactory,
        hardware_av1: bool,
    ) -> Vec<RtpCodecCapability> {
        pick_video_codecs(
            &factory.get_rtp_sender_capabilities(MediaType::Video).codecs,
            hardware_av1,
        )
    }
    /// [`video_codecs`] out of the codecs the factory can send.
    fn pick_video_codecs(
        codecs: &[RtpCodecCapability],
        hardware_av1: bool,
    ) -> Vec<RtpCodecCapability> {
        let named = |name: &'static str| {
            codecs
                .iter()
                .filter(move |c| c.mime_type.eq_ignore_ascii_case(name))
                .cloned()
        };
        named("video/AV1")
            .filter(|_| hardware_av1 && cfg!(target_os = "windows"))
            .chain(named("video/VP8"))
            .chain(named("video/rtx"))
            .collect()
    }
    #[allow(clippy::too_many_arguments)]
    async fn add_peer(
        factory: &PeerConnectionFactory,
        video: NativeVideoSource,
        audio: &RtcAudioTrack,
        id: PeerKey,
        callbacks: mpsc::Sender<Callback>,
        overflow: Arc<AtomicBool>,
        servers: Vec<String>,
        quality: Quality,
        codecs: &[RtpCodecCapability],
    ) -> Result<(Peer, String)> {
        let mut config = RtcConfiguration::default();
        config.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
        if !servers.is_empty() {
            config.ice_servers = vec![IceServer {
                urls: servers,
                username: String::new(),
                password: String::new(),
            }];
        }
        let pc = factory.create_peer_connection(config)?;
        let track = factory.create_video_track("shared-video", video.clone());
        let peer = Peer {
            pc,
            video,
            line: Line::default(),
            read: None,
            reading: None,
            answered: false,
            answering: false,
            candidates: vec![],
            started: Instant::now(),
            candidate_count: 0,
            disconnected: None,
        };
        let tx = callbacks.clone();
        // A candidate there is no room for is left out: the connection has others, and a
        // burst from several viewers at once must not end the share. A lost state change
        // would, so only those count as overflow.
        // Nobody can reach a virtual machine's adapter (see `adapters`).
        let adapters = crate::streaming::adapters::VirtualAdapters::current();
        let gathering = sdp::Gathering::default();
        let (held, gathered) = (gathering.clone(), gathering.clone());
        peer.pc
            .on_ice_gathering_state_change(Some(Box::new(move |state| {
                if state == IceGatheringState::Complete {
                    gathered.finish();
                }
            })));
        peer.pc.on_ice_candidate(Some(Box::new(move |c| {
            let sdp = c.candidate();
            if adapters.hosts(&sdp) {
                tracing::debug!(target: "flexspeak::stream", "candidate on a virtual machine adapter left out");
                return;
            }
            let value = serde_json::json!({"cmd":"iceCandidate","args":{"sdp":sdp,"mid":c.sdp_mid(),"mLine":c.sdp_mline_index()}});
            if let Some(value) = held.hold(value) { let _ = tx.try_send(Callback::Candidate(id,value)); }
        })));
        let tx = callbacks.clone();
        peer.pc
            .on_connection_state_change(Some(Box::new(move |state| {
                if callbacks.try_send(Callback::State(id, state)).is_err() {
                    overflow.store(true, Ordering::Relaxed);
                }
            })));
        let init = || RtpTransceiverInit {
            direction: RtpTransceiverDirection::SendOnly,
            stream_ids: vec!["screen-share".into()],
            send_encodings: vec![],
        };
        let transceiver = peer
            .pc
            .add_transceiver(MediaStreamTrack::Video(track), init())?;
        let codecs = codecs.to_vec();
        ensure!(
            codecs
                .iter()
                .any(|c| c.mime_type.eq_ignore_ascii_case("video/VP8")),
            "The native VP8 encoder is unavailable"
        );
        transceiver.set_codec_preferences(codecs)?;
        peer.pc
            .add_transceiver(MediaStreamTrack::Audio(audio.clone()), init())?;
        let offer = peer.pc.create_offer(OfferOptions::default()).await?;
        // Lost sound can be asked for again, as lost video always could.
        let offer =
            SessionDescription::parse(&sdp::with_resends(&offer.to_string()), SdpType::Offer)
                .unwrap_or(offer);
        let wire = offer.to_string();
        protocol::offer(&wire)?;
        peer.pc.set_local_description(offer).await?;
        limit(&peer.pc, quality, peer.line.limits(quality))?;
        // The way in travels with the offer rather than as commands that wait behind it.
        let candidates = gathering.take().await;
        let (gathered, bytes) = (candidates.len(), wire.len());
        let (wire, later) = sdp::with_candidates(&wire, candidates);
        tracing::info!(
            target: "flexspeak::stream",
            viewer = id.client,
            serial = id.serial,
            carried = gathered - later.len(),
            later = later.len(),
            bytes,
            bytes_with_candidates = wire.len(),
            "offer ready"
        );
        for candidate in later {
            let _ = tx.try_send(Callback::Candidate(id, candidate));
        }
        Ok((peer, wire))
    }
    /// Caps one viewer's video and audio at the share's quality, and at what their connection
    /// carries. Also used while the share runs, so a changed bitrate or frame rate reaches
    /// viewers already watching. None of it negotiates anything anew.
    fn limit(pc: &PeerConnection, quality: Quality, limits: Limits) -> Result<()> {
        bitrate(pc, limits, None)?;
        for sender in pc.senders() {
            let video = matches!(sender.track(), Some(MediaStreamTrack::Video(_)));
            let mut params = sender.parameters();
            if video {
                params.set_degradation_preference(match quality.struggle {
                    Struggle::Sharpness => DegradationPreference::MaintainResolution,
                    Struggle::Smoothness => DegradationPreference::MaintainFramerate,
                });
            }
            for encoding in &mut params.encodings {
                encoding.max_bitrate = Some(if video {
                    quality.bitrate()
                } else {
                    quality.audio_bitrate()
                });
                if video {
                    encoding.max_framerate = Some(limits.fps);
                    encoding.scale_resolution_down_by = Some(limits.shrink);
                }
            }
            sender.set_parameters(params)?;
        }
        Ok(())
    }
    fn bitrate(pc: &PeerConnection, limits: Limits, most: Option<u64>) -> Result<()> {
        Ok(pc.set_bitrate(BitrateSettings {
            min_bitrate_bps: limits.floor,
            max_bitrate_bps: most,
            ..BitrateSettings::default()
        })?)
    }
    /// Has libwebrtc find out whether a viewer's connection carries `rate` bit/s, with a burst
    /// of some hundredths of a second. It sends one whenever the most it may use goes up, except
    /// while the line is full.
    fn measure(pc: &PeerConnection, limits: Limits, rate: u64) -> Result<()> {
        for most in [Some(rate - 1), Some(rate), None] {
            bitrate(pc, limits, most)?;
        }
        Ok(())
    }
    /// What to say when a source that opened never gave a picture.
    fn no_picture(kind: &SourceKind) -> Plain {
        Plain(match kind {
            SourceKind::Camera(_) => {
                "No picture came from the camera. Another app may be using it."
            }
            SourceKind::Window(_) => {
                "No picture came from the window. If it's minimized, open it and share it again."
            }
            SourceKind::Screen(_) if cfg!(target_os = "macos") => {
                "No picture arrived. Check that macOS lets Flexspeak record the screen."
            }
            SourceKind::Screen(_) => "No picture came from the screen.",
        })
    }
    /// The tick that checks the share and moves system audio along: often while there is
    /// audio to move, otherwise once a second.
    fn audio_tick(audio: bool) -> tokio::time::Interval {
        let mut tick = tokio::time::interval(if audio {
            Duration::from_millis(10)
        } else {
            Duration::from_secs(1)
        });
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick
    }
    fn frame_interval(quality: Quality) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(quality.fps()))
    }
    fn frame_tick(quality: Quality) -> tokio::time::Interval {
        let mut tick = tokio::time::interval(frame_interval(quality));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick
    }
    /// How soon to look again for a picture that is nearly there.
    const LOOK: Duration = Duration::from_millis(2);
    /// Waits for the next video tick, or with `nearly` for the next look in between. Whether it
    /// was the tick.
    async fn next_look(tick: &mut tokio::time::Interval, nearly: bool) -> bool {
        tokio::select! {
            biased;
            _ = tick.tick() => true,
            _ = tokio::time::sleep(LOOK), if nearly => false,
        }
    }
    /// Packs a largest size into one atomic, so the capture callback reads it without a lock.
    fn pack((width, height): (u32, u32)) -> u64 {
        (u64::from(width) << 32) | u64::from(height)
    }
    fn unpack(size: u64) -> (u32, u32) {
        ((size >> 32) as u32, size as u32)
    }
    pub async fn run(
        options: Options,
        mut input: mpsc::Receiver<Input>,
        mut cancel: watch::Receiver<bool>,
        active: Arc<AtomicBool>,
        events: &mpsc::Sender<Output>,
    ) -> Result<()> {
        if !active.load(Ordering::Acquire) {
            return Ok(());
        }
        let factory = PeerConnectionFactory::default();
        factory.set_adm_recording_enabled(false);
        factory.set_adm_playout_enabled(false);
        let camera = options.source.kind.is_camera();
        let codecs = video_codecs(&factory, options.hardware_av1);
        let hardware_av1 = codecs
            .first()
            .is_some_and(|c| c.mime_type.eq_ignore_ascii_case("video/AV1"));
        tracing::info!(
            codecs = ?codecs.iter().map(|c| c.mime_type.as_str()).collect::<Vec<_>>(),
            hardware_av1,
            asked_hardware_av1 = options.hardware_av1,
            fast_capture = options.fast_capture,
            quality = ?options.quality,
            camera,
            "share starting"
        );
        // The official TS6 client silently drops an offer without an audio section, so a share
        // without system audio still negotiates this track and sends silence on it. No queue:
        // blocks go out as they come, and `SoundClock` says where silence belongs.
        let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
        let audio_track = factory.create_audio_track("system-audio", audio.clone());
        let mut quality = options.quality;
        quality.validate()?;
        let max_size = quality.max_size();
        #[cfg(target_os = "windows")]
        let first_interval = frame_interval(quality);
        // The largest picture, which a quality change can move while the share runs.
        let largest = Arc::new(std::sync::atomic::AtomicU64::new(pack(max_size)));
        let latest = Arc::new(Mutex::new(None));
        let failure = Arc::new(Mutex::new(None));
        // Until someone watches, a camera's frames are converted only now and then.
        let idle = Arc::new(AtomicBool::new(false));
        let sink = Arc::new(Sink {
            running: active.clone(),
            idle: idle.clone(),
            last_conversion: Mutex::new(
                Instant::now()
                    .checked_sub(IDLE_FRAME)
                    .unwrap_or_else(Instant::now),
            ),
            largest: largest.clone(),
            intermediate: Mutex::new(None),
            latest: latest.clone(),
            failure: failure.clone(),
        });
        #[cfg(not(target_os = "ios"))]
        let mut capture = None;
        #[cfg(not(target_os = "ios"))]
        let mut camera_capture = None;
        #[cfg(target_os = "windows")]
        let mut fast = None;
        #[cfg(target_os = "windows")]
        if options.fast_capture {
            let target = match options.source.kind {
                SourceKind::Screen(Some(id)) => Some(crate::streaming::wgc::Target::Screen(id)),
                SourceKind::Window(id) => Some(crate::streaming::wgc::Target::Window(id)),
                _ => None,
            };
            if let Some(target) = target {
                // NVENC takes NV12 as the GPU made it. Without it, frames stay I420.
                match crate::streaming::wgc::Capture::open(
                    target,
                    max_size,
                    first_interval,
                    hardware_av1,
                ) {
                    Ok(started) => fast = Some(started),
                    Err(error) => {
                        tracing::warn!(
                            "Fast capture unavailable, using standard capture: {error:#}"
                        )
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        let fast_started = fast.is_some();
        // The newest picture, and whether it has still to go out. Fast capture's is sent again
        // until a newer one arrives: Windows gives frames only when the picture changes, but
        // encoders expect them steadily, and a viewer who joins needs one to start from.
        let mut picture: Option<VideoFrame<Shared>> = None;
        let mut fresh = false;
        // When it was taken, which its time stamp says so that motion plays as it happened.
        let mut taken = Instant::now();
        #[cfg(target_os = "macos")]
        let fast_started = false;
        #[cfg(not(target_os = "ios"))]
        if let SourceKind::Camera(id) = &options.source.kind {
            tokio::select! {
                biased;
                _ = cancel.changed() => return Ok(()),
                result = camera::request_access() => result.context(Plain(
                    "Flexspeak isn't allowed to use the camera. Allow it in your system's privacy settings.",
                ))?,
            }
            if !active.load(Ordering::Acquire) {
                return Ok(());
            }
            let sink = sink.clone();
            #[cfg(target_os = "windows")]
            let opened =
                camera::Capture::open_planes(id, quality, move |planes| sink.planes(&planes));
            #[cfg(not(target_os = "windows"))]
            let opened = camera::Capture::open(id, quality, move |data, stride, width, height| {
                sink.bgra(data, stride, width, height)
            });
            camera_capture = Some(opened.context(Plain(
                "The camera can't be opened. Another app may be using it.",
            ))?);
        } else if !fast_started {
            capture = Some(start_desktop(&options.source.kind, sink.clone())?);
        }
        // A phone's screen arrives from its broadcast extension, by way of the app.
        #[cfg(target_os = "ios")]
        let _broadcast = {
            ensure!(
                matches!(options.source.kind, SourceKind::Screen(_)),
                "A phone shares its screen"
            );
            let sink = sink.clone();
            super::super::broadcast::attach(Box::new(move |picture| sink.nv12(&picture)))
        };
        // What the sound has to tell the sharer, sent on after each step.
        let mut said: Vec<Output> = Vec::new();
        let mut sound = Sound::new(Speakers(active.clone()), options.voice_output.clone());
        if options.audio.is_some() {
            sound.set(options.audio.clone(), Instant::now(), &mut said);
        }
        let mut sound_clock = SoundClock::default();
        let (callbacks, mut callback_rx) = mpsc::channel(128);
        let overflow = Arc::new(AtomicBool::new(false));
        let mut peers: HashMap<PeerKey, Peer> = HashMap::new();
        // Viewers whose offer is still being made, with the candidates gathered meanwhile.
        let mut adding: HashMap<PeerKey, Vec<Value>> = HashMap::new();
        // Each viewer's signaling runs here, beside the media, so a slow or failing viewer
        // delays and ends only itself.
        let mut negotiating: FuturesUnordered<Negotiation> = FuturesUnordered::new();
        let servers: Vec<String> = vec![
            "stun:turn.teamspeak.com:3478".into(),
            "stun:turn2.teamspeak.com:3478".into(),
        ];
        let start = Instant::now();
        // The last picture's time stamp, in microseconds. They only ever go up.
        let mut stamp = 0_i64;
        let mut last_video = Instant::now();
        let mut last_stats = Instant::now();
        let mut last_viewer_stats = Instant::now();
        let mut reading_viewers: Option<ViewerStats> = None;
        let mut frames = 0;
        let mut audio_frames = 0;
        let mut level = 0.0_f32;
        let mut ticking = sound.capture.is_some();
        let mut tick = audio_tick(ticking);
        let mut video_tick = frame_tick(quality);
        let mut pictures = Pictures::new(frame_interval(quality), start);
        let mut preview: Option<Preview> = None;
        let result = async {
            loop {
                if !active.load(Ordering::Acquire) { return Ok(()); }
                ensure!(!overflow.load(Ordering::Relaxed),"Too many publisher connection events");
                // Your own preview on screen counts as someone watching.
                let previewed = preview.as_ref().is_some_and(|p| p.surface.shown());
                idle.store(peers.is_empty() && adding.is_empty() && frames > 0 && !previewed, Ordering::Relaxed);
                for event in said.drain(..) { emit(events,event)?; }
                // Whoever watches gets sound without a break, be it silence.
                let brisk = sound.capture.is_some() || !peers.is_empty();
                if brisk != ticking { ticking = brisk; tick = audio_tick(brisk); }
                // A picture that is on its way from the GPU, or came right after the last one.
                #[cfg(target_os = "windows")]
                let nearly = fresh || fast.as_ref().is_some_and(crate::streaming::wgc::Capture::waiting);
                #[cfg(not(target_os = "windows"))]
                let nearly = fresh;
                tokio::select! {
                    biased;
                    _ = cancel.changed() => return Ok(()),
                    command = input.recv() => {
                        let Some(command) = command else { return Ok(()); };
                        match command {
                            Input::Add(id) if !peers.contains_key(&id) && !adding.contains_key(&id) => {
                                if peers.len() + adding.len() >= MAX_VIEWERS {
                                    leave(&mut peers, id, events, &anyhow!("Too many viewers"))?;
                                    continue;
                                }
                                adding.insert(id, Vec::new());
                                let video = NativeVideoSource::new(VideoResolution { width: quality.max_size().0, height: quality.max_size().1 }, !camera);
                                // They start from the picture there is. Until its first one a
                                // source sends black.
                                if let Some(picture) = &picture { video.capture_frame(picture); }
                                pictures.wake(Instant::now());
                                let (factory, audio) = (factory.clone(), audio_track.clone());
                                let (callbacks, overflow, servers, codecs) = (callbacks.clone(), overflow.clone(), servers.clone(), codecs.clone());
                                negotiating.push(step(id, async move {
                                    let (peer, offer) = add_peer(&factory,video,&audio,id,callbacks,overflow,servers,quality,&codecs).await?;
                                    Ok(Step::Offered(Box::new(peer), offer))
                                }));
                            },
                            Input::Remove(id) => { peers.remove(&id); adding.remove(&id); },
                            Input::Configure(live) => {
                                let pressed = live.quality == quality;
                                if sound.configure(live.audio, pressed, Instant::now(), &mut said) { level = 0.0; }
                                if live.quality != quality && live.quality.validate().is_ok() {
                                    quality = live.quality;
                                    largest.store(pack(quality.max_size()), Ordering::Relaxed);
                                    video_tick = frame_tick(quality);
                                    pictures.set_interval(frame_interval(quality), Instant::now());
                                    // A still screen gives no other picture, so the last one is
                                    // made to fit and carries the new quality.
                                    if let Some(picture) = &mut picture {
                                        let (width, height) = quality.max_size();
                                        if picture.buffer.0.width() > width || picture.buffer.0.height() > height {
                                            picture.buffer = Shared::new(Box::new(fit(picture.buffer.0.to_i420(), (width, height), &mut None)));
                                        }
                                    }
                                    #[cfg(target_os = "windows")]
                                    if let Some(running) = &mut fast
                                        && let Err(error) = running.reconfigure(quality.max_size(), frame_interval(quality))
                                    {
                                        fast = None;
                                        capture = Some(fall_back(&options.source.kind, &sink, events, error)?);
                                    }
                                    for (id, peer) in &peers {
                                        if let Err(error) = limit(&peer.pc, quality, peer.line.limits(quality)) {
                                            tracing::warn!("Could not apply the new quality to viewer {id:?}: {error:#}");
                                        }
                                    }
                                }
                            },
                            Input::VoiceOutput(device) => sound.voice_moved(device, Instant::now()),
                            Input::Preview(next) => {
                                preview = next.map(|(surface, generation)| Preview::new(surface, generation));
                            },
                            Input::Signal(id,input) => {
                                if let Some(Err(error)) = peers.get_mut(&id).map(|peer| signal(peer,id,input,quality,&mut negotiating)) {
                                    leave(&mut peers, id, events, &error)?;
                                }
                            },
                            Input::Add(_) => {},
                        }
                    },
                    Some((id,result)) = negotiating.next(), if !negotiating.is_empty() => match result {
                        // A viewer removed meanwhile drops (and closes) its connection here.
                        Ok(Step::Offered(peer,offer)) => if let Some(gathered) = adding.remove(&id) {
                            let sent = emit(events,Output::Offer(id,offer));
                            // Candidates there is no room for are left out, as above.
                            if sent.is_ok() { for value in gathered { let _ = emit(events,Output::Signal(id,value)); } }
                            match sent {
                                Ok(()) => {
                                    // The quality may have changed while the offer was made.
                                    if let Err(error) = limit(&peer.pc, quality, peer.line.limits(quality)) {
                                        tracing::warn!("Could not apply the quality to viewer {id:?}: {error:#}");
                                    }
                                    peers.insert(id,*peer);
                                },
                                Err(error) => leave(&mut peers, id, events, &error)?,
                            }
                        },
                        Ok(Step::Answered) => if let Some(peer) = peers.get_mut(&id) {
                            peer.answering = false;
                            peer.answered = true;
                            let early = std::mem::take(&mut peer.candidates);
                            if !early.is_empty() { negotiating.push(step(id, add_candidates(peer.pc.clone(), early))); }
                        },
                        Ok(Step::Candidates) => {},
                        Err(error) => if adding.remove(&id).is_some() || peers.contains_key(&id) {
                            leave(&mut peers, id, events, &error)?;
                        },
                    },
                    Some(callback) = callback_rx.recv() => match callback {
                        Callback::Candidate(id,value) => if let Some(gathered) = adding.get_mut(&id) {
                            if gathered.len() < MAX_CANDIDATES { gathered.push(value); }
                        } else if peers.contains_key(&id) {
                            let _ = emit(events,Output::Signal(id,value));
                        },
                        Callback::State(id,PeerConnectionState::Connected) => if let Some(peer) = peers.get_mut(&id) {
                            if let Some(since) = peer.disconnected.take() {
                                tracing::info!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, after_ms = since.elapsed().as_millis() as u64, "viewer reached again");
                            }
                            // Their first pictures, at the full rate even of a still screen.
                            pictures.wake(Instant::now());
                            emit(events,Output::Connected(id))?;
                        },
                        // Disconnected can recover by itself; the tick ends it after a grace.
                        Callback::State(id,PeerConnectionState::Disconnected) => if let Some(peer) = peers.get_mut(&id)
                            && peer.disconnected.is_none()
                        {
                            peer.disconnected = Some(Instant::now());
                            tracing::info!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, "viewer out of reach");
                        },
                        Callback::State(id,PeerConnectionState::Failed | PeerConnectionState::Closed) if peers.contains_key(&id) => {
                            leave(&mut peers, id, events, &anyhow!("The connection ended"))?;
                        },
                        _ => {},
                    },
                    ticked = next_look(&mut video_tick, nearly) => {
                        // Nobody watches yet: an occasional frame keeps the checks and the
                        // first viewer's start, without capturing at full rate for no one.
                        if ticked && idle.load(Ordering::Relaxed) && last_video.elapsed() < IDLE_FRAME { continue; }
                        #[cfg(not(target_os = "ios"))]
                        if ticked && let Some(capture) = &mut capture { capture.capture_frame(); }
                        #[cfg(target_os = "windows")]
                        if let Some(running) = &mut fast {
                            match if ticked { running.poll() } else { running.look() } {
                                Ok(Some(new)) => {
                                    picture = Some(VideoFrame::new(VideoRotation::VideoRotation0,Shared::new(new.buffer)));
                                    taken = new.taken;
                                    fresh = true;
                                },
                                Ok(None) => {},
                                // The screen or window itself is gone: nothing else can capture it.
                                Err(error) if running.closed() => return Err(error.context(gone(&options.source.kind))),
                                Err(error) => {
                                    fast = None;
                                    capture = Some(fall_back(&options.source.kind, &sink, events, error)?);
                                },
                            }
                        }
                        if let Some(buffer) = latest.lock().unwrap().take() {
                            picture = Some(VideoFrame::new(rotation(),Shared::new(Box::new(buffer))));
                            taken = Instant::now();
                            fresh = true;
                        }
                        #[cfg(target_os = "windows")]
                        let repeats = fast.is_some();
                        #[cfg(not(target_os = "windows"))]
                        let repeats = false;
                        let now = Instant::now();
                        // A viewer who gets it smaller has a copy made of it.
                        if (fresh || repeats) && pictures.due(fresh, now) && let Some(frame) = &mut picture
                            && room::for_picture(frame.buffer.0.width(), frame.buffer.0.height())
                        {
                            let since = if fresh { taken } else { now }.saturating_duration_since(start);
                            stamp = (stamp + 1).max(since.as_micros() as i64);
                            frame.timestamp_us = stamp;
                            for peer in peers.values() { peer.video.capture_frame(frame); }
                            if let Some(preview) = preview.as_mut() {
                                preview.behind |= fresh;
                                if preview.due() { preview.show(&frame.buffer); }
                            }
                            pictures.sent(fresh, now);
                            fresh = false; last_video = now; frames += 1;
                            if frames == 1 { emit(events,Output::Ready { fast_capture: repeats, hardware_av1 })?; }
                        }
                    }
                    _ = tick.tick() => {
                        if let Some(error) = failure.lock().unwrap().take() { return Err(error); }
                        let stalled_camera = camera && frames > 0 && last_video.elapsed() > Duration::from_secs(5);
                        ensure!(!stalled_camera, Plain("The camera stopped sending a picture. Check that it's connected."));
                        ensure!(frames > 0 || last_video.elapsed() < Duration::from_secs(60), no_picture(&options.source.kind));
                        let now = Instant::now();
                        sound.look(now, &mut said);
                        let watched = !peers.is_empty();
                        let mut blocks = Vec::new();
                        // Bounded by what the capture's buffer holds.
                        while let Some(capture) = &mut sound.capture {
                            match capture.next(watched) {
                                Ok(Some((frame,peak))) => {
                                    blocks.extend(frame); level = level.max(peak); audio_frames += 1;
                                    sound.heard(&mut said);
                                },
                                Ok(None) => break,
                                Err(error) => sound.lose(error, now, &mut said),
                            }
                        }
                        if watched {
                            let silent = if blocks.is_empty() { sound_clock.silence(now) } else { sound_clock.sound(now, blocks.len() as u32) };
                            for frame in std::iter::repeat_with(|| block(vec![0; BLOCK])).take(silent as usize).chain(blocks) {
                                // Without a queue it is taken at once, and refused only if it weren't a whole block.
                                audio.capture_frame(&frame).await?;
                            }
                        } else {
                            sound_clock = SoundClock::default();
                        }
                        let expired: Vec<_> = peers.iter().filter_map(|(id,p)| {
                            let unanswered = !p.answered && p.started.elapsed() > Duration::from_secs(45);
                            let lost = p.disconnected.is_some_and(|at| at.elapsed() > RECONNECT_GRACE);
                            (unanswered || lost).then_some(*id)
                        }).collect();
                        for id in expired { leave(&mut peers, id, events, &anyhow!("It did not answer or reconnect in time"))?; }
                        if last_stats.elapsed() >= Duration::from_secs(1) {
                            let _ = events.try_send(Output::Stats { video:frames,audio:audio_frames,level });
                            level = 0.0; last_stats = Instant::now();
                        }
                        if reading_viewers.is_none() && watched && last_viewer_stats.elapsed() >= VIEWER_STATS {
                            last_viewer_stats = Instant::now();
                            reading_viewers = Some(viewer_stats(peers.iter()));
                        }
                    }
                    read = async { match &mut reading_viewers { Some(reading) => reading.await, None => std::future::pending().await } } => {
                        reading_viewers = None;
                        let pixels = picture.as_ref().map_or(0, |picture| picture.buffer.0.width() * picture.buffer.0.height());
                        for (id, stats) in read {
                            if crate::diagnostics::debug_lines() { log_viewer(id, &stats); }
                            let Some(peer) = peers.get_mut(&id) else { continue; };
                            let (next, asked) = peer.read(&stats, quality, pixels, camera);
                            // A new whole picture starts out rough, so a still screen sharpens again.
                            if asked { pictures.wake(Instant::now()); }
                            let limits = peer.line.limits(quality);
                            if let Some(rate) = next.measure {
                                tracing::debug!(target: "flexspeak::stream", viewer = id.client, serial = id.serial, kbps = rate / 1000, "measuring a viewer's connection again");
                                if let Err(error) = measure(&peer.pc, limits, rate) { tracing::warn!("Could not measure the connection of viewer {id:?}: {error:#}"); }
                            }
                            if next.changed {
                                let kbps = |bits: f64| (bits / 1000.0).round();
                                let reading = peer.reading;
                                tracing::info!(
                                    target: "flexspeak::stream",
                                    viewer = id.client,
                                    serial = id.serial,
                                    max_fps = limits.fps,
                                    shrink = limits.shrink,
                                    floor_kbps = limits.floor.map(|floor| floor / 1000),
                                    target_kbps = reading.map(|reading| kbps(reading.target)),
                                    sent_kbps = reading.map(|reading| kbps(reading.sent)),
                                    lost_percent = reading.map(|reading| (reading.lost * 100.0).round()),
                                    rtt_ms = reading.map(|reading| reading.round_trip.as_millis() as u64),
                                    "viewer's limits changed"
                                );
                                if let Err(error) = limit(&peer.pc, quality, limits) { tracing::warn!("Could not change the limits of viewer {id:?}: {error:#}"); }
                            }
                        }
                    }
                }
            }
        }.await;
        active.store(false, Ordering::Release);
        audio_track.set_enabled(false);
        peers.clear();
        #[cfg(not(target_os = "ios"))]
        drop(capture);
        #[cfg(not(target_os = "ios"))]
        drop(camera_capture);
        drop(sound);
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::streaming::{Surface, rtc};
        use libwebrtc::video_frame::{NV12Buffer, VideoBuffer};
        use std::{
            net::{SocketAddr, UdpSocket},
            sync::atomic::AtomicU64,
        };

        /// A screen shared again after an update has to be the same one: no two may share a name,
        /// and one that isn't there has none.
        #[cfg(target_os = "windows")]
        #[test]
        fn every_monitor_has_a_name_of_its_own() {
            let monitors: Vec<_> = (0..64).filter_map(monitor).collect();
            let mut own = monitors.clone();
            own.sort();
            own.dedup();
            assert_eq!(own.len(), monitors.len(), "{monitors:?}");
            assert_eq!(monitors, (0..64).filter_map(monitor).collect::<Vec<_>>());
            assert_eq!(monitor(4000), None);
            assert_eq!(monitor(u64::MAX), None);
        }

        /// Sharing a still screen sends the same picture again and again, which must not draw
        /// the window again; a picture that came too soon after the last still has to show.
        #[test]
        fn preview_shows_every_change_and_nothing_twice() {
            let surface = Arc::new(Surface::default());
            let mut preview = Preview::new(surface.clone(), surface.begin());
            surface.set_shown(true);
            assert!(preview.due(), "a new preview needs a picture");
            assert!(!preview.due(), "the screen hasn't changed");
            preview.last = None;
            assert!(!preview.due(), "the screen still hasn't changed");
            preview.behind = true;
            assert!(preview.due());
            preview.behind = true;
            assert!(!preview.due(), "the last picture has only just been shown");
            preview.last = Instant::now().checked_sub(PREVIEW_FRAME);
            assert!(preview.due(), "the change shows once it is due");

            let picture = Shared::new(Box::new(NV12Buffer::new(6, 4)));
            preview.show(&picture);
            let (frame, shown) = surface.picture().expect("a picture");
            assert_eq!((frame.width, frame.height), (6, 4));
            let PlaneData::Nv12([(y, sy), (uv, suv)]) = shown.planes() else {
                panic!("the encoder's picture is shown as it is");
            };
            assert!(y.len() >= sy * 3 + 6 && uv.len() >= suv + 6);
        }

        /// The quick check runs every 15 seconds for as long as the app is open, so it must
        /// leave nothing behind. Ignored: it reads this computer's real screens and windows.
        #[cfg(target_os = "windows")]
        #[test]
        #[ignore = "Reads the real desktop; run by hand to measure the quick-share check"]
        fn quick_checks_leave_no_handles_behind() {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
            let handles = || {
                let mut count = 0_u32;
                // SAFETY: the pseudo-handle names this process; the count is a plain out value.
                unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
                i64::from(count)
            };
            // The first check loads what stays loaded for good.
            let found = quick_sources().expect("quick sources");
            let before = handles();
            let started = Instant::now();
            for _ in 0..40 {
                quick_sources().expect("quick sources");
            }
            let grown = handles() - before;
            eprintln!(
                "40 quick checks: {grown} handles more, {:?} each; found {found:?}",
                started.elapsed() / 40
            );
            assert!(grown <= 8, "40 quick checks left {grown} handles behind");
            // What one click shares has to be something the capturer can open.
            for quick in &found {
                let (window, id) = match quick.kind {
                    SourceKind::Screen(Some(id)) => (false, id),
                    SourceKind::Window(id) => (true, id),
                    _ => continue,
                };
                let listed = capturer(window, false).expect("capturer").get_source_list();
                assert!(
                    listed.iter().any(|source| source.id() == id),
                    "the capturer doesn't list {quick:?}"
                );
            }
        }

        /// The game window is looked up without the capturer, so its filter has to keep to
        /// windows the capturer lists. Checked with every window, since a game may not be open.
        #[cfg(target_os = "windows")]
        #[test]
        #[ignore = "Reads the real desktop; run by hand"]
        fn windows_found_without_the_capturer_are_ones_it_lists() {
            let ours: Vec<(u64, String)> =
                super::super::super::games::capturable_windows(|_| true).collect();
            let listed: Vec<(u64, String)> = capturer(true, false)
                .expect("capturer")
                .get_source_list()
                .iter()
                .map(|source| (source.id(), source.title()))
                .collect();
            let missing: Vec<_> = ours
                .iter()
                .filter(|(id, _)| !listed.iter().any(|(listed, _)| listed == id))
                .collect();
            let extra: Vec<_> = listed
                .iter()
                .filter(|(id, _)| !ours.iter().any(|(ours, _)| ours == id))
                .collect();
            eprintln!(
                "{} windows found, {} listed by the capturer; only found: {missing:?}; only \
                 listed: {extra:?}",
                ours.len(),
                listed.len()
            );
            assert!(!ours.is_empty(), "no windows found");
            assert!(missing.is_empty(), "the capturer doesn't list {missing:?}");
        }

        #[test]
        fn system_audio_keeps_stereo_and_surround_center_without_invalid_samples() {
            assert_eq!(stereo_sample(&[0.75_f32, -0.25]), [0.75, -0.25]);
            assert_eq!(stereo_sample(&[0.5_f32]), [0.5, 0.5]);
            assert_eq!(stereo_sample(&[f32::NAN, f32::INFINITY]), [0.0, 0.0]);
            assert_eq!(stereo_sample::<f32>(&[]), [0.0, 0.0]);
            let close = |got: [f32; 2], want: [f32; 2]| {
                got.iter()
                    .zip(want)
                    .all(|(got, want)| (got - want).abs() < 1e-6)
            };
            // Stereo sound on a surround output keeps its two sides and its loudness.
            for channels in [3, 4, 5, 6, 7, 8] {
                let mut frame = vec![0.0_f32; channels];
                (frame[0], frame[1]) = (0.75, -0.25);
                assert!(close(stereo_sample(&frame), [0.75, -0.25]), "{channels}");
            }
            // The centre goes to both sides, the back and the sides to theirs, all at -3 dB,
            // and the subwoofer nowhere.
            const HALF: f32 = FRAC_1_SQRT_2 * 0.5;
            assert!(close(
                stereo_sample(&[0.0_f32, 0.0, 0.5, 1.0, 0.0, 0.0]),
                [HALF, HALF]
            ));
            assert!(close(stereo_sample(&[0.0_f32, 0.0, 0.5, 0.0]), [HALF, 0.0]));
            for (channel, want) in [
                (4, [HALF, 0.0]),
                (5, [0.0, HALF]),
                (6, [HALF, 0.0]),
                (7, [0.0, HALF]),
            ] {
                let mut frame = [0.0_f32; 8];
                frame[channel] = 0.5;
                assert!(close(stereo_sample(&frame), want), "{channel}");
            }
            assert_eq!(
                stereo_sample(&[1.0_f32; 8]),
                [1.0, 1.0],
                "never past full scale"
            );
        }

        fn output(id: &str) -> audio::DeviceChoice {
            audio::DeviceChoice {
                id: id.into(),
                name: id.into(),
            }
        }

        /// A recording without a device: the test puts its sound in and its errors.
        type Feed = (Arc<ArrayQueue<[f32; 2]>>, Arc<ArrayQueue<String>>);
        fn recording(output: Option<&str>, rate: u32) -> (SystemAudio, Feed) {
            let queue = Arc::new(ArrayQueue::new(rate as usize / 4));
            let errors = Arc::new(ArrayQueue::new(4));
            let feed = (queue.clone(), errors.clone());
            let output = output.map(str::to_owned);
            let capture = SystemAudio::new(None, output, queue, errors, rate).unwrap();
            (capture, feed)
        }

        /// WebRTC takes blocks of exactly 10 ms, whatever the sound card's own rate makes of them.
        #[test]
        fn shared_sound_leaves_in_whole_blocks_at_any_rate() {
            for rate in [48_000_u32, 44_100, 96_000, 32_000] {
                let (mut capture, (queue, errors)) = recording(None, rate);
                let mut blocks = 0;
                let mut heard = 0.0_f32;
                // Two seconds in uneven pieces.
                let mut given = 0_u32;
                for piece in 0..200_u32 {
                    let count = rate / 100 + [7, 0, 13, 1][piece as usize % 4];
                    for _ in 0..count {
                        let at = given as f32 / rate as f32;
                        let tone = (at * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                        queue.push([tone, -tone]).unwrap();
                        given += 1;
                    }
                    while let Some((frame, peak)) = capture.next(true).unwrap() {
                        let frame = frame.expect("someone hears it");
                        assert_eq!((frame.data.len(), frame.samples_per_channel), (960, 480));
                        assert!(frame.data.as_chunks::<2>().0.iter().all(|[l, r]| *l == -*r));
                        blocks += 1;
                        heard = heard.max(peak);
                    }
                }
                let seconds = f64::from(given) / f64::from(rate);
                assert!(
                    (f64::from(blocks) - seconds * 100.0).abs() < 5.0,
                    "{rate} Hz: {blocks} blocks for {seconds} s"
                );
                assert!((0.45..=0.51).contains(&heard), "{heard}");
                // Nobody listens: measured only, and what was left over isn't kept for later.
                while queue.pop().is_some() {}
                for _ in 0..rate / 50 {
                    queue.push([0.25, 0.0]).unwrap();
                }
                let (frame, peak) = capture.next(false).unwrap().expect("a block to measure");
                assert!(frame.is_none() && peak == 0.25);
                errors.push("gone".into()).unwrap();
                assert_eq!(capture.next(true).unwrap_err().to_string(), "gone");
            }
        }

        /// Outputs that come and go as the test says, and what was opened on them.
        #[derive(Clone, Default)]
        struct Rack(std::rc::Rc<std::cell::RefCell<RackState>>);
        #[derive(Default)]
        struct RackState {
            /// Plugged in, the system's default first.
            plugged: Vec<String>,
            /// What was opened: the output, and whether the app's own voices were left out.
            opened: Vec<(String, bool)>,
            feed: Option<Feed>,
            /// Every recording opens and then fails at once.
            broken: bool,
        }
        impl Rack {
            fn plug(&self, ids: &[&str]) {
                self.0.borrow_mut().plugged = ids.iter().map(|id| (*id).to_owned()).collect();
            }
            /// The device behind the running recording goes away.
            fn pull(&self) {
                let state = self.0.borrow();
                let (_, errors) = state.feed.as_ref().expect("something records");
                errors.push("OS Error -2004287484".into()).unwrap();
            }
            /// Something plays on the output being recorded, for a tenth of a second.
            fn sing(&self) {
                let state = self.0.borrow();
                let (queue, _) = state.feed.as_ref().expect("something records");
                for _ in 0..4800 {
                    queue.push([0.25; 2]).unwrap();
                }
            }
            fn opened(&self) -> Vec<(String, bool)> {
                std::mem::take(&mut self.0.borrow_mut().opened)
            }
        }
        impl Outputs for Rack {
            fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice {
                let state = self.0.borrow();
                if state.plugged.contains(&chosen.id) {
                    return chosen.clone();
                }
                state
                    .plugged
                    .first()
                    .map_or(chosen.clone(), |id| output(id))
            }
            fn open(
                &self,
                device: &audio::DeviceChoice,
                voice_output: Option<&audio::DeviceChoice>,
            ) -> Result<SystemAudio> {
                let mut state = self.0.borrow_mut();
                ensure!(state.plugged.contains(&device.id), "it is gone");
                let others = voice_output.is_none_or(|voice| voice.id == device.id);
                state.opened.push((device.id.clone(), others));
                let (capture, feed) = recording((!others).then_some(device.id.as_str()), 48_000);
                if state.broken {
                    feed.1.push("OS Error -2004287484".into()).unwrap();
                }
                state.feed = Some(feed);
                Ok(capture)
            }
        }

        /// What the sharer is told: "on", "off" or what is behind a warning.
        fn told(said: &mut Vec<Output>) -> Vec<String> {
            said.drain(..)
                .map(|event| match event {
                    Output::Sound(true) => "on".into(),
                    Output::Sound(false) => "off".into(),
                    Output::Warning(error) => format!("{error:#}"),
                    _ => panic!("the sound says nothing else"),
                })
                .collect()
        }
        /// The publisher's tick as far as sound goes, for `seconds` from `now`.
        fn play(sound: &mut Sound<Rack>, now: &mut Instant, seconds: u64, said: &mut Vec<Output>) {
            for _ in 0..seconds * 10 {
                *now += Duration::from_millis(100);
                sound.look(*now, said);
                while let Some(capture) = &mut sound.capture {
                    match capture.next(true) {
                        Ok(Some(_)) => sound.heard(said),
                        Ok(None) => break,
                        Err(error) => sound.lose(error, *now, said),
                    }
                }
            }
        }

        #[test]
        fn a_lost_output_costs_the_share_its_sound_for_a_while_and_nothing_else() {
            let rack = Rack::default();
            rack.plug(&["speakers", "headset"]);
            let mut now = Instant::now();
            let mut said = Vec::new();
            let mut sound = Sound::new(rack.clone(), Some(output("mic-headset")));
            sound.set(Some(output("headset")), now, &mut said);
            assert_eq!(told(&mut said), ["on"]);
            assert_eq!(rack.opened(), [("headset".into(), false)]);

            // The headset turns off and another output is there: heard again without a word.
            rack.plug(&["speakers"]);
            rack.pull();
            play(&mut sound, &mut now, 2, &mut said);
            assert_eq!(rack.opened(), [("speakers".into(), false)]);
            // Once the headset is back, within half a minute, it is recorded again.
            rack.plug(&["speakers", "headset"]);
            play(&mut sound, &mut now, 35, &mut said);
            assert_eq!(rack.opened(), [("headset".into(), false)]);
            assert!(told(&mut said).is_empty());

            // Nothing is left to record: one warning, however long it lasts.
            rack.plug(&[]);
            rack.pull();
            play(&mut sound, &mut now, 60, &mut said);
            assert_eq!(told(&mut said), ["off", "System audio stopped: it is gone"]);
            assert!(sound.capture.is_none() && rack.opened().is_empty());
            // It comes back by itself, which shows once it has lasted: nothing plays yet.
            rack.plug(&["headset"]);
            play(&mut sound, &mut now, 31, &mut said);
            assert_eq!(rack.opened(), [("headset".into(), false)]);
            assert!(told(&mut said).is_empty());
            play(&mut sound, &mut now, 10, &mut said);
            assert_eq!(told(&mut said), ["on"]);

            // Turned off, nothing looks for it any more.
            sound.set(None, now, &mut said);
            play(&mut sound, &mut now, 60, &mut said);
            assert!(told(&mut said).is_empty() && rack.opened().is_empty());
        }

        #[test]
        fn an_output_that_fails_as_soon_as_it_opens_is_not_tried_for_ever() {
            let rack = Rack::default();
            rack.plug(&["headset"]);
            rack.0.borrow_mut().broken = true;
            let mut now = Instant::now();
            let mut said = Vec::new();
            let mut sound = Sound::new(rack.clone(), None);
            sound.set(Some(output("headset")), now, &mut said);
            // Nobody hears anything, and the button has to say so within seconds.
            play(&mut sound, &mut now, 3, &mut said);
            let failed = "System audio stopped: OS Error -2004287484";
            assert_eq!(told(&mut said), ["on", "off", failed]);
            play(&mut sound, &mut now, 57, &mut said);
            assert!((3..10).contains(&rack.opened().len()));
            play(&mut sound, &mut now, 1200, &mut said);
            assert!(rack.opened().len() < 25);
            assert!(told(&mut said).is_empty(), "said once");
            // It works again, and a press on the sound button finds that out.
            rack.0.borrow_mut().broken = false;
            assert!(sound.configure(Some(output("headset")), true, now, &mut said));
            play(&mut sound, &mut now, 60, &mut said);
            assert_eq!(told(&mut said), ["on"]);
            assert_eq!(rack.opened().len(), 1);
        }

        /// A new recording that delivers sound works. After several that broke off at once, only
        /// one that lasts does.
        #[test]
        fn sound_that_comes_back_counts_once_it_is_heard() {
            let rack = Rack::default();
            let mut now = Instant::now();
            let mut said = Vec::new();
            let mut sound = Sound::new(rack.clone(), None);
            sound.set(Some(output("headset")), now, &mut said);
            assert_eq!(told(&mut said)[0], "off");
            rack.plug(&["headset"]);
            play(&mut sound, &mut now, 1, &mut said);
            assert_eq!(rack.opened().len(), 1);
            assert!(told(&mut said).is_empty(), "nothing plays yet");
            rack.sing();
            play(&mut sound, &mut now, 1, &mut said);
            assert_eq!(told(&mut said), ["on"]);

            // It sounds for a moment each time and breaks off again.
            for _ in 0..5 {
                rack.pull();
                while rack.opened().is_empty() {
                    play(&mut sound, &mut now, 1, &mut said);
                }
                rack.sing();
                play(&mut sound, &mut now, 1, &mut said);
            }
            let broken = "System audio stopped: OS Error -2004287484";
            assert_eq!(told(&mut said), ["off", broken], "no going back and forth");
            play(&mut sound, &mut now, 10, &mut said);
            assert_eq!(told(&mut said), ["on"]);
        }

        /// A share that asks for sound always hears whether it goes out: its button waits for
        /// that. Moving a slider doesn't open the output, however often.
        #[test]
        fn every_change_is_answered_and_only_a_press_tries_again() {
            let rack = Rack::default();
            let now = Instant::now();
            let mut said = Vec::new();
            let mut sound = Sound::new(rack.clone(), None);
            let headset = Some(output("headset"));
            assert!(sound.configure(headset.clone(), false, now, &mut said));
            assert_eq!(told(&mut said)[0], "off");
            rack.plug(&["headset"]);
            for _ in 0..20 {
                assert!(!sound.configure(headset.clone(), false, now, &mut said));
                assert_eq!(told(&mut said), ["off"]);
            }
            assert!(rack.opened().is_empty());
            assert!(sound.configure(headset.clone(), true, now, &mut said));
            assert_eq!(told(&mut said), ["on"]);
            assert_eq!(rack.opened().len(), 1);
            // It works, so there is nothing to try again.
            assert!(!sound.configure(headset, true, now, &mut said));
            assert_eq!(told(&mut said), ["on"]);
            assert!(rack.opened().is_empty());
            assert!(sound.configure(None, false, now, &mut said));
            assert!(!sound.configure(None, true, now, &mut said));
            assert!(told(&mut said).is_empty() && sound.capture.is_none());
        }

        #[test]
        fn a_share_never_records_the_output_the_call_moved_to() {
            let rack = Rack::default();
            rack.plug(&["speakers", "headset"]);
            let mut now = Instant::now();
            let mut said = Vec::new();
            // The game plays on the speakers and the call in the headset.
            let mut sound = Sound::new(rack.clone(), Some(output("headset")));
            sound.set(Some(output("speakers")), now, &mut said);
            assert_eq!(rack.opened(), [("speakers".into(), false)]);
            // The headset goes, and the call moves to the speakers too: recorded without it.
            rack.plug(&["speakers"]);
            sound.voice_moved(Some(output("speakers")), now);
            play(&mut sound, &mut now, 1, &mut said);
            assert_eq!(rack.opened(), [("speakers".into(), true)]);
            assert_eq!(told(&mut said), ["on"], "and nothing to warn about");
            // Back in the headset, every other app is still recorded, so nothing starts again.
            sound.voice_moved(Some(output("headset")), now);
            play(&mut sound, &mut now, 40, &mut said);
            assert!(rack.opened().is_empty() && told(&mut said).is_empty());
        }

        #[test]
        fn sound_that_never_started_says_so_and_a_press_or_a_new_output_tries_again() {
            let rack = Rack::default();
            let mut now = Instant::now();
            let mut said = Vec::new();
            let mut sound = Sound::new(rack.clone(), None);
            sound.set(Some(output("headset")), now, &mut said);
            let failed = "System audio could not be turned on: it is gone";
            assert_eq!(told(&mut said), ["off", failed]);
            // It has stopped looking by now.
            play(&mut sound, &mut now, 1200, &mut said);
            rack.plug(&["headset"]);
            play(&mut sound, &mut now, 60, &mut said);
            assert!(told(&mut said).is_empty() && rack.opened().is_empty());
            // The call found an output again, so the share may, too.
            sound.voice_moved(Some(output("headset")), now);
            play(&mut sound, &mut now, 11, &mut said);
            assert_eq!(told(&mut said), ["on"]);
            assert_eq!(rack.opened(), [("headset".into(), true)]);
        }
        const HD: (u32, u32) = (1280, 720);

        #[test]
        fn capture_conversion_preserves_bgra_channels_padding_and_bounds() {
            let mut pixels = vec![0_u8; 24 * 4];
            for row in pixels.as_chunks_mut::<24>().0 {
                for pixel in row[..16].as_chunks_mut::<4>().0 {
                    pixel.copy_from_slice(&[0, 0, 255, 255]);
                }
            }
            let buffer = video_buffer(&pixels, 24, 4, 4, HD).unwrap();
            let (y, u, v) = buffer.data();
            assert!(y[0] > 60 && y[0] < 100);
            assert!(v[0] > 200 && u[0] < 130, "Red must not become blue");
            assert!(video_buffer(&pixels[..5], 24, 4, 4, HD).is_err());
            assert!(video_buffer(&pixels, 2, 4, 4, HD).is_err());
            assert!(video_buffer(&pixels, 24, -1, 4, HD).is_err());
            let pixels = vec![128; 1920 * 1080 * 4];
            let scaled = video_buffer(&pixels, 1920 * 4, 1920, 1080, HD).unwrap();
            assert_eq!((scaled.width(), scaled.height()), (1280, 720));
            let full = video_buffer(
                &pixels,
                1920 * 4,
                1920,
                1080,
                super::super::super::publishing::Preset::Quality
                    .quality()
                    .max_size(),
            );
            assert_eq!(
                full.map(|b| (b.width(), b.height())).unwrap(),
                (1920, 1080),
                "never enlarged"
            );
            let performance = video_buffer(
                &pixels,
                1920 * 4,
                1920,
                1080,
                super::super::super::publishing::Preset::Performance
                    .quality()
                    .max_size(),
            );
            assert_eq!(
                performance.map(|b| (b.width(), b.height())).unwrap(),
                (1280, 720)
            );
        }

        #[cfg(target_os = "windows")]
        #[test]
        fn a_camera_picture_is_copied_as_it_is_past_its_row_padding() {
            use super::super::super::camera::Planes;
            // 5×3 with padded rows: odd sizes round the colour planes up to 3×2.
            let plane = |row: usize, rows: usize, stride: usize, base: u8| -> Vec<u8> {
                let mut bytes = vec![255; stride * rows];
                for line in 0..rows {
                    for column in 0..row {
                        bytes[line * stride + column] = base + (line * row + column) as u8;
                    }
                }
                bytes
            };
            let (y, u, v) = (plane(5, 3, 8, 0), plane(3, 2, 4, 100), plane(3, 2, 6, 200));
            let planes = Planes {
                data: [&y, &u, &v],
                strides: [8, 4, 6],
                width: 5,
                height: 3,
            };
            let buffer = video_buffer_from_planes(&planes, HD, &mut None).unwrap();
            assert_eq!((buffer.width(), buffer.height()), (5, 3));
            let (sy, su, sv) = buffer.strides();
            let (by, bu, bv) = buffer.data();
            for (got, stride, row, rows, base) in [
                (by, sy as usize, 5, 3, 0_u8),
                (bu, su as usize, 3, 2, 100),
                (bv, sv as usize, 3, 2, 200),
            ] {
                for line in 0..rows {
                    let want: Vec<u8> = (0..row).map(|c| base + (line * row + c) as u8).collect();
                    assert_eq!(&got[line * stride..][..row], want);
                }
            }
            // A plane too short for its size is refused, not read past.
            let short = Planes {
                data: [&y[..10], &u, &v],
                ..planes
            };
            assert!(video_buffer_from_planes(&short, HD, &mut None).is_err());
            // Larger than the share allows, it is scaled down like a captured screen.
            let big = vec![128; 1920 * 1080];
            let chroma = vec![128; 960 * 540];
            let scaled = video_buffer_from_planes(
                &Planes {
                    data: [&big, &chroma, &chroma],
                    strides: [1920, 960, 960],
                    width: 1920,
                    height: 1080,
                },
                HD,
                &mut None,
            )
            .unwrap();
            assert_eq!((scaled.width(), scaled.height()), (1280, 720));
        }

        /// The codec name of the first payload type on the SDP's video line.
        fn first_video_codec(sdp: &str) -> Option<String> {
            let payload = sdp
                .lines()
                .find(|l| l.starts_with("m=video"))?
                .split(' ')
                .nth(3)?;
            let prefix = format!("a=rtpmap:{payload} ");
            let rtpmap = sdp.lines().find_map(|l| l.strip_prefix(prefix.as_str()))?;
            Some(rtpmap.split('/').next()?.to_owned())
        }

        /// Whether every video codec on the SDP's video line has an RTX payload type pointing
        /// at it (`a=fmtp:<rtx> apt=<codec>`), so resends and padding get a stream of their own.
        fn rtx_for_every_video_codec(sdp: &str) -> bool {
            let Some(payloads) = sdp
                .lines()
                .find(|l| l.starts_with("m=video"))
                .map(|l| l.split(' ').skip(3).collect::<Vec<_>>())
            else {
                return false;
            };
            let codec = |payload: &str| {
                let prefix = format!("a=rtpmap:{payload} ");
                sdp.lines()
                    .find_map(|l| l.strip_prefix(prefix.as_str()))
                    .and_then(|rtpmap| rtpmap.split('/').next())
                    .map(str::to_ascii_lowercase)
            };
            let resent: Vec<&str> = payloads
                .iter()
                .filter(|p| codec(p).as_deref() == Some("rtx"))
                .filter_map(|p| {
                    let prefix = format!("a=fmtp:{p} apt=");
                    let apt = sdp.lines().find_map(|l| l.strip_prefix(prefix.as_str()))?;
                    apt.split(';').next()
                })
                .collect();
            let media: Vec<&str> = payloads
                .iter()
                .copied()
                .filter(|p| {
                    codec(p).is_some_and(|c| {
                        !matches!(c.as_str(), "rtx" | "red" | "ulpfec" | "flexfec-03")
                    })
                })
                .collect();
            !media.is_empty() && media.iter().all(|p| resent.contains(p))
        }

        #[test]
        fn rtx_for_every_video_codec_needs_one_per_codec() {
            let both = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 45 46 96 97
a=rtpmap:45 AV1/90000
a=rtpmap:46 rtx/90000
a=fmtp:46 apt=45
a=rtpmap:96 VP8/90000
a=rtpmap:97 rtx/90000
a=fmtp:97 apt=96;rtx-time=3000
";
            assert!(rtx_for_every_video_codec(both));
            let vp8_without = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 45 46 96
a=rtpmap:45 AV1/90000
a=rtpmap:46 rtx/90000
a=fmtp:46 apt=45
a=rtpmap:96 VP8/90000
";
            assert!(!rtx_for_every_video_codec(vp8_without));
            let none = "v=0
m=video 9 UDP/TLS/RTP/SAVPF 96
a=rtpmap:96 VP8/90000
";
            assert!(!rtx_for_every_video_codec(none));
            assert!(!rtx_for_every_video_codec("v=0\n"));
        }

        /// CI runs no native tests, so this guards RTX in the offer: without it, AV1 freezes.
        #[test]
        fn video_codecs_include_rtx() {
            // As the factory lists them: each name once, RTX without parameters.
            let listed = [
                "video/VP8",
                "video/rtx",
                "video/H264",
                "video/AV1",
                "video/red",
                "video/ulpfec",
            ]
            .map(|mime_type| RtpCodecCapability {
                channels: None,
                clock_rate: Some(90000),
                mime_type: mime_type.into(),
                sdp_fmtp_line: None,
            });
            let picked = |hardware_av1| {
                pick_video_codecs(&listed, hardware_av1)
                    .into_iter()
                    .map(|codec| codec.mime_type)
                    .collect::<Vec<_>>()
            };
            assert_eq!(picked(false), ["video/VP8", "video/rtx"]);
            let with_av1: &[&str] = if cfg!(target_os = "windows") {
                &["video/AV1", "video/VP8", "video/rtx"]
            } else {
                &["video/VP8", "video/rtx"]
            };
            assert_eq!(picked(true), with_av1);
        }

        #[test]
        fn first_video_codec_reads_the_preferred_payload() {
            let sdp = "v=0
m=audio 9 UDP/TLS/RTP/SAVPF 111
m=video 9 UDP/TLS/RTP/SAVPF 45 96
a=rtpmap:96 VP8/90000
a=rtpmap:45 AV1/90000
";
            assert_eq!(first_video_codec(sdp).as_deref(), Some("AV1"));
            assert_eq!(
                first_video_codec(
                    "v=0
"
                ),
                None
            );
        }

        #[tokio::test]
        #[ignore = "Native codec integration; builds an offer and an answer, opens no sockets"]
        async fn offer_and_answer_carry_rtx_for_every_video_codec() -> Result<()> {
            use libwebrtc::peer_connection::AnswerOptions;
            let factory = PeerConnectionFactory::default();
            factory.set_adm_recording_enabled(false);
            factory.set_adm_playout_enabled(false);
            let source = NativeVideoSource::new(
                VideoResolution {
                    width: 320,
                    height: 180,
                },
                true,
            );
            let track = factory.create_video_track("test-screen", source);
            let sender = factory.create_peer_connection(RtcConfiguration::default())?;
            let transceiver = sender.add_transceiver(
                MediaStreamTrack::Video(track),
                RtpTransceiverInit {
                    direction: RtpTransceiverDirection::SendOnly,
                    stream_ids: vec!["screen-share".into()],
                    send_encodings: vec![],
                },
            )?;
            transceiver.set_codec_preferences(video_codecs(&factory, true))?;
            // Only offers and answers: the ICE ports open with a local description.
            let offer = sender
                .create_offer(OfferOptions::default())
                .await?
                .to_string();
            ensure!(
                rtx_for_every_video_codec(&offer) && offer.contains("a=ssrc-group:FID"),
                "The offer must pair every video codec with RTX:\n{offer}"
            );
            let viewer = factory.create_peer_connection(RtcConfiguration::default())?;
            viewer.add_transceiver_for_media(
                MediaType::Video,
                RtpTransceiverInit {
                    direction: RtpTransceiverDirection::RecvOnly,
                    stream_ids: vec![],
                    send_encodings: vec![],
                },
            )?;
            viewer
                .set_remote_description(SessionDescription::parse(&offer, SdpType::Offer)?)
                .await?;
            let answer = viewer
                .create_answer(AnswerOptions::default())
                .await?
                .to_string();
            ensure!(
                rtx_for_every_video_codec(&answer),
                "The viewer's answer must keep RTX:\n{answer}"
            );
            let lines = |sdp: &str| {
                sdp.lines()
                    .filter(|l| {
                        l.starts_with("m=video")
                            || l.contains(" rtx/")
                            || l.contains("apt=")
                            || l.starts_with("a=ssrc-group")
                    })
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            println!("offer: {}\nanswer: {}", lines(&offer), lines(&answer));
            Ok(())
        }

        /// What a line does to the packets a publisher sends.
        #[derive(Default)]
        struct Weather {
            delay_ms: AtomicU64,
            loss_percent: AtomicU64,
            /// What it carries, or 0 for anything.
            kbps: AtomicU64,
        }
        /// Stands between a publisher and a viewer in this process, each of which is told the
        /// relay's address in place of the other's.
        struct Relay {
            weather: Arc<Weather>,
            /// Where they really are: the publisher, then the viewer.
            ends: Arc<[Mutex<Option<SocketAddr>>; 2]>,
            /// What each of them talks to.
            sockets: Option<[Arc<UdpSocket>; 2]>,
            stop: Arc<AtomicBool>,
        }
        impl Relay {
            fn new() -> Self {
                Self {
                    weather: Arc::default(),
                    ends: Arc::default(),
                    sockets: None,
                    stop: Arc::default(),
                }
            }
            /// `text`, a description or a candidate of end `from`, with one address left in it:
            /// the relay's. `None` when nothing is left.
            fn rewrite(&mut self, text: &str, from: usize) -> Result<Option<String>> {
                let mut kept = Vec::new();
                for line in text.lines() {
                    let fields: Vec<&str> = line.split(' ').collect();
                    if !line.contains("candidate:") {
                        kept.push(line.to_owned());
                        continue;
                    }
                    let address: Option<std::net::Ipv4Addr> =
                        fields.get(4).and_then(|a| a.parse().ok());
                    let (Some(address), true) = (address, fields[2] == "udp") else {
                        continue;
                    };
                    let mut end = self.ends[from].lock().unwrap();
                    if end.is_some() {
                        continue;
                    }
                    *end = Some(SocketAddr::from((address, fields[5].parse()?)));
                    drop(end);
                    if self.sockets.is_none() {
                        self.start(address)?;
                    }
                    let faces = &self.sockets.as_ref().expect("started")[1 - from];
                    let port = faces.local_addr()?.port().to_string();
                    let mut fields = fields;
                    fields[5] = &port;
                    kept.push(fields.join(" "));
                }
                Ok((!kept.is_empty()).then(|| kept.join("\r\n") + "\r\n"))
            }
            fn start(&mut self, address: std::net::Ipv4Addr) -> Result<()> {
                let socket = || -> Result<Arc<UdpSocket>> {
                    let socket = UdpSocket::bind((address, 0))?;
                    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
                    Ok(Arc::new(socket))
                };
                let sockets = [socket()?, socket()?];
                for from in [0, 1] {
                    let (here, there) = (sockets[from].clone(), sockets[1 - from].clone());
                    let (weather, stop) = (self.weather.clone(), self.stop.clone());
                    let ends = self.ends.clone();
                    let (queue, queued) = std::sync::mpsc::channel::<(Instant, Vec<u8>)>();
                    std::thread::spawn(move || {
                        let mut bytes = [0_u8; 2048];
                        let mut free = Instant::now();
                        let mut dice = 7_u32;
                        while !stop.load(Ordering::Relaxed) {
                            let Ok((size, _)) = here.recv_from(&mut bytes) else {
                                continue;
                            };
                            let now = Instant::now();
                            let mut due = now;
                            // Only what the publisher sends has weather.
                            if from == 0 {
                                dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                                if u64::from(dice >> 16) % 100
                                    < weather.loss_percent.load(Ordering::Relaxed)
                                {
                                    continue;
                                }
                                let kbps = weather.kbps.load(Ordering::Relaxed);
                                free = free.max(now);
                                // A router that holds half a second and drops the rest.
                                if let Some(takes) = (size as u64 * 8000).checked_div(kbps) {
                                    if free > now + Duration::from_millis(500) {
                                        continue;
                                    }
                                    free += Duration::from_micros(takes);
                                }
                                due = free
                                    + Duration::from_millis(
                                        weather.delay_ms.load(Ordering::Relaxed),
                                    );
                            }
                            if queue.send((due, bytes[..size].to_vec())).is_err() {
                                break;
                            }
                        }
                    });
                    std::thread::spawn(move || {
                        for (due, bytes) in queued {
                            std::thread::sleep(due.saturating_duration_since(Instant::now()));
                            let to = *ends[1 - from].lock().unwrap();
                            if let Some(to) = to {
                                let _ = there.send_to(&bytes, to);
                            }
                        }
                    });
                }
                self.sockets = Some(sockets);
                Ok(())
            }
        }
        impl Drop for Relay {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }

        fn test_factory() -> PeerConnectionFactory {
            let factory = PeerConnectionFactory::default();
            factory.set_adm_recording_enabled(false);
            factory.set_adm_playout_enabled(false);
            factory
        }

        /// A publisher and one viewer in this process, joined as the app joins them.
        struct Pair {
            sender: Peer,
            receiver: rtc::Receiver,
            surface: Arc<Surface>,
            offer: String,
            answer: String,
            stats: Box<crate::streaming::Stats>,
            _relay: Option<Relay>,
        }
        impl Pair {
            /// `asks_stereo` off is a viewer whose app says nothing about stereo.
            async fn join(
                factory: &PeerConnectionFactory,
                audio: &NativeAudioSource,
                quality: Quality,
                hardware_av1: bool,
                asks_stereo: bool,
                mut relay: Option<Relay>,
            ) -> Result<Self> {
                let key = PeerKey {
                    client: 7,
                    serial: 1,
                };
                let (callbacks, mut callback_rx) = mpsc::channel(128);
                let (width, height) = quality.max_size();
                let video = NativeVideoSource::new(VideoResolution { width, height }, true);
                video.capture_frame(&VideoFrame::new(
                    VideoRotation::VideoRotation0,
                    noise(64, 64, 0),
                ));
                let track = factory.create_audio_track("test-system-audio", audio.clone());
                let (mut sender, offer) = add_peer(
                    factory,
                    video,
                    &track,
                    key,
                    callbacks,
                    Arc::new(AtomicBool::new(false)),
                    vec![],
                    quality,
                    &video_codecs(factory, hardware_av1),
                )
                .await?;
                let mut passed = |text: &str, from: usize| match &mut relay {
                    Some(relay) => relay.rewrite(text, from),
                    None => Ok(Some(text.to_owned())),
                };
                let surface = Arc::new(Surface::default());
                let given = passed(&offer, 0)?.context("The offer went missing")?;
                let mut receiver = rtc::start_with_servers(
                    given,
                    vec![],
                    surface.begin(),
                    surface.clone(),
                    vec![],
                )?;
                let mut answer = String::new();
                let mut negotiating = FuturesUnordered::new();
                tokio::time::timeout(Duration::from_secs(10), async {
                    loop {
                        tokio::select! {
                            Some(callback) = callback_rx.recv() => if let Callback::Candidate(_, value) = callback {
                                let text = value["args"]["sdp"].as_str().unwrap_or_default().to_owned();
                                ensure!(!offer.contains(&text), "Sent in the offer and once more: {text}");
                                if let Some(text) = passed(&text, 0)?
                                    && let Some(input) = protocol::incoming_signal(&candidate_value(&value, text.trim()).to_string())? {
                                    receiver.input.send(input).await?;
                                }
                            },
                            Some((_, result)) = negotiating.next(), if !negotiating.is_empty() => if let Step::Answered = result? {
                                sender.answered = true;
                                let early = std::mem::take(&mut sender.candidates);
                                negotiating.push(step(key, add_candidates(sender.pc.clone(), early)));
                            },
                            event = receiver.output.recv() => match event {
                                Some(rtc::Output::Signal(value)) if value["cmd"] == "answer" => {
                                    answer = value["args"]["answer"].as_str().context("Missing answer")?.to_owned();
                                    let mut given = passed(&answer, 1)?.context("The answer went missing")?;
                                    if !asks_stereo { given = sdp::with_stereo(&given, false); }
                                    signal(&mut sender, key, protocol::Input::Answer(given), quality, &mut negotiating)?;
                                },
                                Some(rtc::Output::Signal(value)) => {
                                    let text = value["args"]["sdp"].as_str().unwrap_or_default().to_owned();
                                    ensure!(!answer.contains(&text), "Sent in the answer and once more: {text}");
                                    if let Some(text) = passed(&text, 1)?
                                        && let Some(input) = protocol::incoming_signal(&candidate_value(&value, text.trim()).to_string())? {
                                        signal(&mut sender, key, input, quality, &mut negotiating)?;
                                    }
                                },
                                Some(rtc::Output::TransportConnected) => return Ok(()),
                                Some(rtc::Output::Failed(error)) => bail!(error),
                                Some(_) => {},
                                None => bail!("Receiver stopped"),
                            },
                        }
                    }
                })
                .await
                .context("The two did not connect")??;
                Ok(Self {
                    sender,
                    receiver,
                    surface,
                    offer,
                    answer,
                    stats: Box::default(),
                    _relay: relay,
                })
            }
            /// Takes in what the viewer reports.
            fn drain(&mut self) -> Result<()> {
                while let Ok(event) = self.receiver.output.try_recv() {
                    match event {
                        rtc::Output::Stats(stats) => self.stats = stats,
                        rtc::Output::Failed(error) => bail!(error),
                        _ => {}
                    }
                }
                Ok(())
            }
            /// What the publisher may send this viewer, and what it did send.
            async fn outbound(&self) -> Result<Outbound> {
                use libwebrtc::stats::RtcStats;
                let mut result = Outbound::default();
                for stat in self.sender.pc.get_stats().await? {
                    if let RtcStats::OutboundRtp(stat) = stat {
                        if stat.stream.kind == "video" {
                            result.kbps = stat.outbound.target_bitrate / 1000.0;
                            result.pictures = stat.outbound.frames_sent;
                            result.width = stat.outbound.frame_width;
                            result.encoder = stat.outbound.encoder_implementation;
                        } else {
                            result.sound_again = stat.outbound.retransmitted_packets_sent;
                        }
                    }
                }
                Ok(result)
            }
            /// What the share does with the viewer's stats every two seconds.
            async fn follow(&mut self, quality: Quality, pixels: u32) -> Result<()> {
                let stats = self.sender.pc.get_stats().await?;
                let (next, _) = self.sender.read(&stats, quality, pixels, false);
                let limits = self.sender.line.limits(quality);
                if let Some(rate) = next.measure {
                    measure(&self.sender.pc, limits, rate)?;
                }
                if next.changed {
                    limit(&self.sender.pc, quality, limits)?;
                }
                Ok(())
            }
        }
        #[derive(Default)]
        struct Outbound {
            /// What the encoder may use.
            kbps: f64,
            /// How many pictures went out so far, and how wide the last one was.
            pictures: u32,
            width: u32,
            encoder: String,
            /// How many packets of sound went out again.
            sound_again: u64,
        }
        fn candidate_value(value: &Value, sdp: &str) -> Value {
            let mut value = value.clone();
            value["args"]["sdp"] = sdp.into();
            value
        }

        /// A picture of soft tiles moved along by `shift` rows, about as hard to encode as a game.
        fn noise(width: u32, height: u32, shift: usize) -> Shared {
            let mut buffer = I420Buffer::new(width, height);
            let (sy, _, _) = buffer.strides();
            let (y, u, v) = buffer.data_mut();
            for (row, line) in y.chunks_mut(sy as usize).enumerate() {
                let row = row + shift;
                for (column, pixels) in line.chunks_mut(16).enumerate() {
                    let tile = ((row / 16 * 131 + column) as u32).wrapping_mul(2_654_435_761);
                    pixels.fill(80 + (tile >> 26) as u8 + (row % 16) as u8);
                }
            }
            u.fill(110);
            v.fill(140);
            Shared::new(Box::new(buffer))
        }

        /// Pictures to go through in turn, made beforehand as that takes longer than a tick.
        fn reel((width, height): (u32, u32)) -> Vec<Shared> {
            (0..12)
                .map(|shift| noise(width, height, shift * 24))
                .collect()
        }

        /// How strong `frequency` is in every `channels`th sample of `samples`, 0 to 1.
        fn tone(samples: &[f32], channel: usize, frequency: f64) -> f64 {
            let mut at = [0.0_f64; 2];
            let count = samples.len() / 2;
            for (n, frame) in samples.as_chunks::<2>().0.iter().enumerate() {
                let angle = n as f64 * frequency * std::f64::consts::TAU / 48000.0;
                at[0] += f64::from(frame[channel]) * angle.cos();
                at[1] += f64::from(frame[channel]) * angle.sin();
            }
            at[0].hypot(at[1]) * 2.0 / count as f64
        }

        /// The whole way from a share to a viewer, with generated pictures and sound: the picture
        /// keeps its colours, and the sound arrives in stereo with its bass, for a viewer whose app
        /// asks for that and for one that doesn't.
        #[tokio::test]
        #[ignore = "Native codec/UDP integration; generated pixels and audio only, no capture or server"]
        async fn publisher_sends_generated_video_and_stereo_audio() -> Result<()> {
            let factory = test_factory();
            let expected = if video_codecs(&factory, true)[0]
                .mime_type
                .eq_ignore_ascii_case("video/AV1")
            {
                "AV1"
            } else {
                "VP8"
            };
            ensure!(
                video_codecs(&factory, false)
                    .iter()
                    .filter(|c| !c.mime_type.eq_ignore_ascii_case("video/rtx"))
                    .all(|c| c.mime_type.eq_ignore_ascii_case("video/VP8")),
                "Without the hardware AV1 option only VP8 may be offered"
            );
            for asks_stereo in [true, false] {
                let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
                let mut pair = Pair::join(
                    &factory,
                    &audio,
                    Quality::default(),
                    true,
                    asks_stereo,
                    None,
                )
                .await?;
                for (sdp, who) in [(&pair.offer, "offer"), (&pair.answer, "answer")] {
                    ensure!(
                        rtx_for_every_video_codec(sdp),
                        "Every video codec in the {who} needs RTX, so padding stays off the video stream"
                    );
                    ensure!(
                        sdp::resends_sound(sdp),
                        "The {who} must let sound be sent again"
                    );
                    ensure!(
                        sdp.contains("\r\na=candidate:"),
                        "The {who} must carry its addresses"
                    );
                }
                ensure!(pair.offer.contains("m=audio") && pair.offer.contains("a=ssrc-group:FID"));
                ensure!(
                    !pair.answer.contains("a=sendrecv") && !pair.answer.contains("a=sendonly"),
                    "Receiver must not send media"
                );
                ensure!(
                    pair.answer.contains("stereo=1"),
                    "The viewer must ask for stereo"
                );
                let negotiated = first_video_codec(&pair.answer);
                ensure!(
                    negotiated.as_deref() == Some(expected),
                    "Expected {expected} video, negotiated {negotiated:?}"
                );
                let mut decoded_video = 0;
                let mut distinct = std::collections::HashSet::new();
                let mut heard: Vec<f32> = Vec::new();
                let start = Instant::now();
                let mut count = 0_u64;
                let mut tick = tokio::time::interval(Duration::from_millis(10));
                // Half a second to settle, then a second and a half to listen to.
                while heard.len() < 2 * 48000 * 2 || decoded_video < 8 || distinct.len() < 2 {
                    ensure!(
                        start.elapsed() < Duration::from_secs(20),
                        "Generated publishing test timed out: {decoded_video} pictures, {} samples",
                        heard.len()
                    );
                    tick.tick().await;
                    pair.drain()?;
                    count += 1;
                    if count.is_multiple_of(3) {
                        // The same red picture in both layouts, turn about: the standard
                        // capture and cameras send I420, fast capture sends NV12 to NVENC.
                        let luma = 60 + (count % 100) as u8;
                        let buffer: BoxVideoBuffer = if count.is_multiple_of(2) {
                            let mut buffer = I420Buffer::new(320, 180);
                            let (y, u, v) = buffer.data_mut();
                            y.fill(luma);
                            u.fill(90);
                            v.fill(220);
                            Box::new(buffer)
                        } else {
                            let mut buffer = NV12Buffer::new(320, 180);
                            let (y, uv) = buffer.data_mut();
                            y.fill(luma);
                            for chroma in uv.as_chunks_mut::<2>().0 {
                                *chroma = [90, 220];
                            }
                            Box::new(buffer)
                        };
                        let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, buffer);
                        frame.timestamp_us = start.elapsed().as_micros() as i64;
                        pair.sender.video.capture_frame(&frame);
                    }
                    // Its own tone on each side, and the same deep one on both.
                    let mut data = Vec::with_capacity(960);
                    for i in 0..480 {
                        let at = (count * 480 + i) as f64 * std::f64::consts::TAU / 48000.0;
                        let bass = (at * 50.0).sin();
                        for own in [440.0, 1000.0] {
                            data.push((((at * own).sin() + bass) * 6000.0) as i16);
                        }
                    }
                    audio.capture_frame(&block(data)).await?;
                    if let Some(crate::streaming::Image { pixels, .. }) = pair.surface.take() {
                        // Until the first picture of the share itself, the test's own.
                        let at = (pixels.len() / 8) * 4;
                        let [r, g, b] = [0, 1, 2].map(|c| i32::from(pixels[at + c]));
                        if decoded_video > 0 || r > g + 60 {
                            decoded_video += 1;
                            distinct.insert(r);
                            // Swapped or misplaced chroma would turn the red blue or green.
                            ensure!(
                                r > g + 60 && r > b + 60,
                                "The picture must stay red, got {r} {g} {b}"
                            );
                        }
                    }
                    let mut pcm = [0.0_f32; 960];
                    pair.surface.mix_audio(&mut pcm, &mut |_, _| {});
                    if start.elapsed() > Duration::from_millis(500) {
                        heard.extend(pcm);
                    }
                }
                // Tenths of a second, as the player stretches sound a little here and there.
                let strength = |channel, frequency| {
                    let mut parts: Vec<f64> = heard
                        .as_chunks::<9600>()
                        .0
                        .iter()
                        .map(|part| tone(part, channel, frequency))
                        .collect();
                    parts.sort_by(f64::total_cmp);
                    parts[parts.len() / 2]
                };
                let sides = [[440.0, 1000.0], [1000.0, 440.0]];
                for (channel, [own, other]) in sides.into_iter().enumerate() {
                    let (own, other, bass) = (
                        strength(channel, own),
                        strength(channel, other),
                        strength(channel, 50.0),
                    );
                    println!(
                        "asks for stereo: {asks_stereo}, channel {channel}: own tone {own:.3}, the other side's {other:.4}, bass {bass:.3}"
                    );
                    ensure!(
                        (own - 0.183).abs() < 0.03,
                        "A side's own tone keeps its strength"
                    );
                    ensure!(
                        other < own * 0.05,
                        "The other side's tone must not be heard"
                    );
                    ensure!((bass / own - 1.0).abs() < 0.12, "The bass must survive");
                }
                ensure!(
                    !factory.adm_recording_enabled(),
                    "The publishing test must never enable microphone capture"
                );
                println!(
                    "Publisher proof: {expected} video, {decoded_video} decoded video frames, {} distinct levels; offer {} bytes, answer {} bytes; no capture devices or server",
                    distinct.len(),
                    pair.offer.len(),
                    pair.answer.len()
                );
                let Pair {
                    sender,
                    mut receiver,
                    surface,
                    ..
                } = pair;
                drop(sender);
                let mut receiver_output =
                    std::mem::replace(&mut receiver.output, mpsc::channel(1).1);
                drop(receiver);
                tokio::time::timeout(Duration::from_secs(5), async {
                    while receiver_output.recv().await.is_some() {}
                })
                .await?;
                assert!(surface.take().is_none());
                // The last of the sound dies away in the first block after.
                surface.mix_audio(&mut [0.0; 960], &mut |_, _| {});
                let mut pcm = [0.0; 960];
                surface.mix_audio(&mut pcm, &mut |_, _| {});
                assert!(pcm.iter().all(|v| *v == 0.0));
            }
            Ok(())
        }

        /// Lost sound comes again: a line that loses a packet in twenty.
        #[tokio::test]
        #[ignore = "Native codec/UDP integration; generated audio only, no capture or server"]
        async fn lost_sound_is_sent_again() -> Result<()> {
            let factory = test_factory();
            let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
            let relay = Relay::new();
            let weather = relay.weather.clone();
            let quality = Quality::default();
            let pair = Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
            weather.loss_percent.store(5, Ordering::Relaxed);
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            for count in 0..600_u64 {
                tick.tick().await;
                let tone = |i| ((count * 480 + i) as f64 * 0.0576).sin() * 8000.0;
                let data = (0..480).flat_map(|i| [tone(i) as i16; 2]).collect();
                audio.capture_frame(&block(data)).await?;
            }
            let again = pair.outbound().await?.sound_again;
            println!("300 packets of sound at 5% loss: {again} sent again");
            ensure!((5..60).contains(&again), "{again} packets were sent again");
            Ok(())
        }

        /// How long a flash takes to the eye and its beep to the ear, in milliseconds, for each of
        /// a row of them, and what the viewer's app thought of it then. `late` says how much longer than usual
        /// packets take, by seconds since the start.
        async fn flash_and_beep(
            factory: &PeerConnectionFactory,
            hardware_av1: bool,
            seconds: f64,
            late: impl Fn(f64) -> u64,
        ) -> Result<(Vec<(f64, f64, crate::streaming::Sound)>, Vec<u64>)> {
            /// How old a picture is when the capture hands it over.
            const PICTURE_AGE: Duration = Duration::from_millis(13);
            /// From the mix to the ear, as measured with a USB headset: 20 ms queued before the
            /// device, which takes another 32. And from a new picture to the eye.
            const TO_EAR: Duration = Duration::from_millis(52);
            const TO_EYE: Duration = Duration::from_millis(20);
            let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
            let relay = Relay::new();
            let weather = relay.weather.clone();
            weather.delay_ms.store(15 + late(0.0), Ordering::Relaxed);
            let quality = Quality::default();
            let mut pair =
                Pair::join(factory, &audio, quality, hardware_av1, true, Some(relay)).await?;
            let done = Arc::new(AtomicBool::new(false));
            let start = Instant::now();
            let nap = || std::thread::sleep(Duration::from_micros(500));
            let shown = {
                let (video, done) = (pair.sender.video.clone(), done.clone());
                std::thread::spawn(move || {
                    let dark = noise(320, 180, 0);
                    let mut lit = I420Buffer::new(320, 180);
                    let (y, u, v) = lit.data_mut();
                    y.fill(235);
                    u.fill(128);
                    v.fill(128);
                    let lit = Shared::new(Box::new(lit));
                    // Ones on their way from the capture, by when they were taken.
                    let mut taken = std::collections::VecDeque::new();
                    let (mut pictures, mut blocks) = (0_u32, 0_u32);
                    let mut flashes: Vec<Duration> = Vec::new();
                    let mut last = start.elapsed();
                    while !done.load(Ordering::Relaxed) {
                        let now = start.elapsed();
                        if now - last > Duration::from_millis(40) {
                            println!("this computer stalled for {:?} at {now:?}", now - last);
                        }
                        last = now;
                        if now >= Duration::from_secs(1) * pictures / 30 {
                            pictures += 1;
                            let due = Duration::from_millis(1000 + 1010 * flashes.len() as u64);
                            if now >= due {
                                flashes.push(now);
                            }
                            let on = flashes
                                .last()
                                .is_some_and(|at| now - *at < Duration::from_millis(120));
                            taken.push_back((now, if on { lit.clone() } else { dark.clone() }));
                        }
                        if taken
                            .front()
                            .is_some_and(|(at, _)| now >= *at + PICTURE_AGE)
                        {
                            let (at, picture) = taken.pop_front().unwrap();
                            let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
                            frame.timestamp_us = at.as_micros() as i64;
                            video.capture_frame(&frame);
                        }
                        // A block can only go out once all of it was heard.
                        if now >= Duration::from_millis(10) * (blocks + 1) {
                            let data = (0..480)
                                .flat_map(|i| {
                                    let at = f64::from(blocks) * 0.01 + f64::from(i) / 48000.0;
                                    let since =
                                        flashes.last().map_or(-1.0, |f| at - f.as_secs_f64());
                                    let on = (0.0..0.06).contains(&since);
                                    let wave = (since * 1500.0 * std::f64::consts::TAU).cos();
                                    [if on { (wave * 16000.0) as i16 } else { 0 }; 2]
                                })
                                .collect();
                            blocks += 1;
                            futures::executor::block_on(audio.capture_frame(&block(data))).unwrap();
                        }
                        nap();
                    }
                    flashes
                })
            };
            let seen = {
                let (surface, done) = (pair.surface.clone(), done.clone());
                std::thread::spawn(move || {
                    let (mut flashes, mut beeps) = (Vec::new(), Vec::new());
                    let (mut sequence, mut was_lit) = (0, false);
                    // How long each picture stayed, and since when the last one does.
                    let (mut stays, mut last) = (Vec::new(), start.elapsed());
                    let (mut blocks, mut quiet) = (0_u32, 0);
                    while !done.load(Ordering::Relaxed) {
                        let now = start.elapsed();
                        if let Some((frame, picture)) = surface.picture()
                            && frame.sequence != sequence
                        {
                            sequence = frame.sequence;
                            stays.push((now - last).as_millis() as u64);
                            last = now;
                            let PlaneData::I420([(y, stride), ..]) = picture.planes() else {
                                unreachable!()
                            };
                            let lit = y[(frame.height / 2) as usize * stride + 9] > 200;
                            if lit && !was_lit {
                                flashes.push(now + TO_EYE);
                            }
                            was_lit = lit;
                        }
                        if now >= Duration::from_millis(10) * (blocks + 1) {
                            blocks += 1;
                            let mut pcm = [0.0_f32; 960];
                            surface.set_output_delay(TO_EAR);
                            surface.mix_audio(&mut pcm, &mut |_, _| {});
                            for (i, [left, _]) in pcm.as_chunks::<2>().0.iter().enumerate() {
                                if left.abs() < 0.1 {
                                    quiet += 1;
                                    continue;
                                }
                                if quiet > 48 * 200 {
                                    let into = Duration::from_micros(i as u64 * 125 / 6);
                                    beeps.push(now + into + TO_EAR);
                                }
                                quiet = 0;
                            }
                        }
                        nap();
                    }
                    (flashes, beeps, stays)
                })
            };
            let mut told = Vec::new();
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            while start.elapsed().as_secs_f64() < seconds {
                tick.tick().await;
                pair.drain()?;
                let at = start.elapsed().as_secs_f64();
                weather.delay_ms.store(15 + late(at), Ordering::Relaxed);
                told.push((at, pair.stats.sound));
            }
            done.store(true, Ordering::Relaxed);
            let shown = shown.join().unwrap();
            let (flashes, beeps, mut stays) = seen.join().unwrap();
            let near = |all: &[Duration], at: Duration| {
                let of = |t: &Duration| (*t).saturating_sub(at).as_secs_f64() * 1000.0;
                all.iter()
                    .filter(|t| **t > at)
                    .map(of)
                    .find(|ms| *ms < 1000.0)
            };
            stays.sort_unstable();
            let apart = shown
                .iter()
                .filter_map(|at| {
                    let (picture, sound) = (near(&flashes, *at)?, near(&beeps, *at)?);
                    let said = told.iter().rfind(|(t, _)| *t < at.as_secs_f64() + 0.3)?.1;
                    Some((picture, sound, said))
                })
                .collect();
            Ok((apart, stays))
        }

        /// A flash is seen when its beep is heard, on a good line and on worse ones.
        #[tokio::test]
        #[ignore = "Native codec/UDP integration over simulated lines, about a minute; generated pixels and audio only"]
        async fn a_flash_and_its_beep_come_out_together() -> Result<()> {
            let dice = |at: f64, most: u64| {
                let n = ((at * 100.0) as u32).wrapping_mul(2_654_435_761) >> 16;
                u64::from(n) % (most + 1)
            };
            let lines = [
                ("even line", 0),
                ("up to 30 ms late", 30),
                ("up to 80 ms late", 80),
                ("0.4 s without a packet every 6 s", 400),
                ("0.7 s without a packet once", 700),
            ];
            let runs = [false, true].into_iter().flat_map(|hardware_av1| {
                lines.map(|(name, most)| async move {
                    let factory = test_factory();
                    let result = flash_and_beep(&factory, hardware_av1, 60.0, |at| match most {
                        400 if at % 6.0 > 5.0 => {
                            (400.0 - (at % 6.0 - 5.0) * 1000.0).max(0.0) as u64
                        }
                        700 if (15.0..15.7).contains(&at) => (15_700.0 - at * 1000.0) as u64,
                        400 | 700 => 0,
                        _ => dice(at, most),
                    })
                    .await?;
                    Ok::<_, anyhow::Error>((hardware_av1, name, result))
                })
            });
            let mut failed = Vec::new();
            for run in futures::future::join_all(runs).await {
                let (hardware_av1, name, (result, stays)) = run?;
                println!(
                    "{} pictures, half of them for up to {} ms, 99% up to {}, the longest {:?}",
                    stays.len(),
                    stays[stays.len() / 2],
                    stays[stays.len() * 99 / 100],
                    &stays[stays.len() - 4..]
                );
                println!(
                    "AV1 {hardware_av1}, {name}: seen after, heard after, apart (as the app thinks; hold)"
                );
                for part in result.chunks(8) {
                    let line: Vec<_> = part
                        .iter()
                        .map(|(picture, sound, said)| {
                            format!(
                                "{picture:.0} {sound:.0} {:+.0} ({}; {:.0})",
                                sound - picture,
                                said.behind_ms.map_or("?".into(), |ms| format!("{ms:+.0}")),
                                said.hold_ms
                            )
                        })
                        .collect();
                    println!("  {}", line.join(" | "));
                }
                // The first flash comes before the first look at the sound's wait. After that,
                // people notice sound that is some 45 ms early or 125 late.
                let mut apart: Vec<_> = result.iter().skip(1).map(|r| r.1 - r.0).collect();
                apart.sort_unstable_by(f64::total_cmp);
                let half = apart.get(apart.len() / 2).copied().unwrap_or(f64::NAN);
                let far = apart.iter().filter(|ms| ms.abs() > 45.0).count();
                let all = apart.len();
                println!("  half of them within {half:+.0} ms, {far} of {all} over 45 ms apart");
                if all < 50 || half.abs() > 30.0 || far * 5 > all {
                    failed.push(format!(
                        "AV1 {hardware_av1}, {name}: {half:+.0} ms, {far} of {all}"
                    ));
                }
            }
            ensure!(failed.is_empty(), "sound and picture are apart: {failed:?}");
            Ok(())
        }

        /// What a share does with its pictures on each video tick, without a capture.
        struct Show {
            pair: Pair,
            audio: NativeAudioSource,
            quality: Quality,
            reel: Vec<Shared>,
            pictures: Pictures,
            start: Instant,
            tick: usize,
            /// For a picture of how many pixels the viewer's stats are followed, and when they last
            /// were.
            follows: Option<u32>,
            read: Instant,
        }
        impl Show {
            async fn run(
                &mut self,
                seconds: f64,
                moving: bool,
                mut each: impl FnMut(f64),
            ) -> Result<()> {
                let interval = frame_interval(self.quality);
                let begun = Instant::now();
                let mut next = begun;
                let mut ticks = tokio::time::interval(Duration::from_millis(10));
                ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                while begun.elapsed().as_secs_f64() < seconds {
                    ticks.tick().await;
                    self.pair.drain()?;
                    each(begun.elapsed().as_secs_f64());
                    self.audio.capture_frame(&block(vec![0; BLOCK])).await?;
                    let now = Instant::now();
                    if let Some(pixels) = self.follows
                        && now - self.read >= VIEWER_STATS
                    {
                        self.read = now;
                        self.pair.follow(self.quality, pixels).await?;
                    }
                    if now < next {
                        continue;
                    }
                    next += interval;
                    self.tick += usize::from(moving);
                    if self.pictures.due(moving, now) {
                        let mut picture = VideoFrame::new(
                            VideoRotation::VideoRotation0,
                            self.reel[self.tick % self.reel.len()].clone(),
                        );
                        picture.timestamp_us = self.start.elapsed().as_micros() as i64;
                        self.pair.sender.video.capture_frame(&picture);
                        self.pictures.sent(moving, now);
                    }
                }
                Ok(())
            }
        }

        /// A quiet screen, a few late packets, then motion: the connection was fine all along, and
        /// the picture has to move at once. Shown without the floor and the measuring first, as it
        /// was, then with them.
        #[tokio::test]
        #[ignore = "Native codec/UDP integration over a simulated line, about 45 s; no capture or server"]
        async fn late_packets_after_a_still_picture_leave_it_moving() -> Result<()> {
            let factory = test_factory();
            let quality = Quality::default();
            let mut results = Vec::new();
            for helped in [false, true] {
                let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
                let relay = Relay::new();
                let weather = relay.weather.clone();
                weather.delay_ms.store(15, Ordering::Relaxed);
                let pair = Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
                if !helped {
                    let mut limits = pair.sender.line.limits(quality);
                    limits.floor = None;
                    limit(&pair.sender.pc, quality, limits)?;
                }
                let start = Instant::now();
                let mut show = Show {
                    pair,
                    audio,
                    quality,
                    reel: reel((1280, 720)),
                    pictures: Pictures::new(frame_interval(quality), start),
                    start,
                    tick: 0,
                    follows: helped.then_some(1280 * 720),
                    read: start,
                };
                show.run(5.0, true, |_| {}).await?;
                let moving = show.pair.outbound().await?.kbps;
                show.run(6.0, false, |_| {}).await?;
                let still = show.pair.outbound().await?.kbps;
                // Packets come later and later for half a second, then on time again.
                show.run(1.2, false, |at| {
                    let late = if at < 0.6 { at } else { (1.2 - at).max(0.0) } * 500.0;
                    weather.delay_ms.store(15 + late as u64, Ordering::Relaxed);
                })
                .await?;
                weather.delay_ms.store(15, Ordering::Relaxed);
                let mut before = show.pair.outbound().await?;
                let late = before.kbps;
                let mut line = format!(
                    "helped {helped}: target {moving:.0} kbit/s moving, {still:.0} still, {late:.0} after late packets; then moving:"
                );
                let (mut slowest, mut least) = (u32::MAX, f64::MAX);
                for second in 0..8 {
                    show.run(1.0, true, |_| {}).await?;
                    let now = show.pair.outbound().await?;
                    let fps = now.pictures - before.pictures;
                    slowest = slowest.min(fps);
                    if second >= 4 {
                        least = least.min(now.kbps);
                    }
                    line += &format!(" {fps} fps at {:.0}", now.kbps);
                    before = now;
                }
                println!("{line}");
                results.push((late, slowest, least));
            }
            let (late, slowest, least) = results[1];
            ensure!(
                late >= 350.0,
                "The target fell below the floor to {late:.0}"
            );
            ensure!(slowest >= 15, "The picture fell to {slowest} a second");
            ensure!(
                least >= 1500.0,
                "Seconds later the target was still {least:.0}"
            );
            Ok(())
        }

        /// A 1440p share to one viewer whose line carried 6 Mbit/s and more, for the floor it then
        /// has (see [`pace`]) and for the one every line has. `bad` is what happens to the line,
        /// second by second; what comes out is, for each second of motion after it, the pictures
        /// the viewer got and the target.
        async fn after_a_good_spell(
            higher: bool,
            still: f64,
            bad: impl Fn(&Weather, f64),
            lasts: f64,
            seconds: u32,
        ) -> Result<Vec<(u64, f64)>> {
            let factory = test_factory();
            let size = (2560, 1440);
            let quality = crate::streaming::publishing::Preset::Quality.quality();
            let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
            let relay = Relay::new();
            let weather = relay.weather.clone();
            weather.delay_ms.store(15, Ordering::Relaxed);
            let mut pair = Pair::join(&factory, &audio, quality, true, true, Some(relay)).await?;
            let start = Instant::now();
            pair.sender.line.usual_floor = !higher;
            let mut show = Show {
                pair,
                audio,
                quality,
                reel: reel(size),
                pictures: Pictures::new(frame_interval(quality), start),
                start,
                tick: 0,
                follows: Some(size.0 * size.1),
                read: start,
            };
            show.run(8.0, true, |_| {}).await?;
            let good = show.pair.outbound().await?.kbps;
            ensure!(good > 4200.0, "The line only came to {good:.0} kbit/s");
            show.run(still, false, |_| {}).await?;
            show.run(lasts, false, |at| bad(&weather, at)).await?;
            let mut seen = Vec::new();
            let shown = |pair: &Pair| pair.surface.latest().map_or(0, |frame| frame.sequence);
            let mut before = shown(&show.pair);
            for _ in 0..seconds {
                show.run(1.0, true, |_| {}).await?;
                let now = shown(&show.pair);
                seen.push((now - before, show.pair.outbound().await?.kbps));
                before = now;
            }
            let sender = &show.pair.sender;
            println!(
                "higher floor {higher}: {good:.0} kbit/s before; then {:?}, {:?}, {:?}",
                seen.iter()
                    .map(|(fps, kbps)| format!("{fps} at {kbps:.0}"))
                    .collect::<Vec<_>>(),
                sender.reading,
                sender.line.limits(quality),
            );
            Ok(seen)
        }

        /// The same for a line with only the usual floor and for one with the higher, at once.
        fn both<F: Future<Output = Result<Vec<(u64, f64)>>>>(
            run: impl Fn(bool) -> F + Copy + Send + 'static,
        ) -> Result<[Vec<(u64, f64)>; 2]> {
            let [usual, higher] = [false, true].map(|higher| {
                std::thread::spawn(move || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?
                        .block_on(run(higher))
                })
            });
            Ok([usual, higher].map(|run| run.join().unwrap()))
                .and_then(|[usual, higher]| Ok([usual?, higher?]))
        }

        /// The estimate falls for a few late packets on a line that is fine: the higher floor
        /// keeps what the picture needs.
        #[test]
        #[ignore = "Native codec/UDP integration over a simulated line, about 25 s; no capture or server"]
        fn late_packets_leave_a_large_picture_what_it_needs() -> Result<()> {
            let [_, higher] = both(|higher| {
                let late = |weather: &Weather, at: f64| {
                    let late = if at < 0.6 { at } else { (1.2 - at).max(0.0) } * 500.0;
                    weather.delay_ms.store(15 + late as u64, Ordering::Relaxed);
                };
                after_a_good_spell(higher, 6.0, late, 1.2, 8)
            })?;
            let least = higher
                .iter()
                .map(|(_, kbps)| *kbps)
                .fold(f64::MAX, f64::min);
            ensure!(least > 1700.0, "The target fell to {least:.0}");
            Ok(())
        }

        /// The line really gets worse, to less than the higher floor: that must not cost the
        /// viewer much more of the picture than the usual one does.
        #[test]
        #[ignore = "Native codec/UDP integration over a simulated line, about 30 s; no capture or server"]
        fn a_good_line_that_gets_worse_loses_its_higher_floor() -> Result<()> {
            let seen = both(|higher| {
                let worse = |weather: &Weather, _: f64| weather.kbps.store(1200, Ordering::Relaxed);
                after_a_good_spell(higher, 0.0, worse, 0.1, 18)
            })?;
            let got = seen.map(|seen| seen.iter().map(|(fps, _)| *fps).sum::<u64>());
            println!("Pictures in 18 s: {got:?}");
            ensure!(got[1] * 10 >= got[0] * 8, "The higher floor cost pictures");
            Ok(())
        }

        /// A graphics card encodes only so many videos at once. Whoever watches beyond that gets
        /// their picture from the processor instead.
        #[tokio::test]
        #[ignore = "Uses the graphics card's encoder for about 20 s; generated pixels only, no capture or server"]
        async fn viewers_beyond_the_encoders_limit_still_get_a_picture() -> Result<()> {
            let factory = test_factory();
            if !video_codecs(&factory, true)
                .iter()
                .any(|codec| codec.mime_type.eq_ignore_ascii_case("video/AV1"))
            {
                println!("No AV1 encoder here");
                return Ok(());
            }
            let quality = Quality::default();
            let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
            let mut pairs = Vec::new();
            for _ in 0..14 {
                pairs.push(Pair::join(&factory, &audio, quality, true, true, None).await?);
            }
            // As the graphics card makes them for its encoder, and the other one has to take them.
            let reel: Vec<_> = reel((640, 360))
                .iter()
                .map(|picture| {
                    let from = picture.0.to_i420();
                    let mut to = NV12Buffer::new(640, 360);
                    let stride = from.strides().0 as usize;
                    let own = to.strides().0 as usize;
                    let (y, uv) = to.data_mut();
                    for (row, line) in y.chunks_mut(own).enumerate() {
                        line[..640].copy_from_slice(&from.data().0[row * stride..][..640]);
                    }
                    uv.fill(128);
                    Shared::new(Box::new(to))
                })
                .collect();
            let start = Instant::now();
            let mut tick = frame_tick(quality);
            let mut count = 0;
            while start.elapsed() < Duration::from_secs(8) {
                tick.tick().await;
                count += 1;
                let mut picture = VideoFrame::new(
                    VideoRotation::VideoRotation0,
                    reel[count % reel.len()].clone(),
                );
                picture.timestamp_us = start.elapsed().as_micros() as i64;
                for pair in &mut pairs {
                    pair.sender.video.capture_frame(&picture);
                    pair.drain()?;
                }
            }
            let mut encoders = Vec::new();
            for (viewer, pair) in pairs.iter().enumerate() {
                let sent = pair.outbound().await?;
                let shown = pair.surface.picture().map_or(0, |(frame, _)| frame.width);
                ensure!(
                    shown == 640 && sent.pictures > 150,
                    "Viewer {} got {} pictures",
                    viewer + 1,
                    sent.pictures
                );
                encoders.push(sent.encoder);
            }
            println!("Fourteen viewers at once, all with a picture, from {encoders:?}");
            Ok(())
        }

        /// A line that really carries only so much: what a struggling viewer gets, and that the
        /// one beside them on a good line loses nothing by it.
        #[tokio::test]
        #[ignore = "Native codec/UDP integration over a simulated line, about 50 s; no capture or server"]
        async fn a_weak_line_changes_one_viewers_picture_alone() -> Result<()> {
            let factory = test_factory();
            let size = (1280_u32, 720_u32);
            let reel = reel(size);
            for struggle in Struggle::ALL {
                let quality = Quality {
                    struggle,
                    ..Quality::default()
                };
                let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 0);
                let relay = Relay::new();
                let weather = relay.weather.clone();
                let mut weak =
                    Pair::join(&factory, &audio, quality, false, true, Some(relay)).await?;
                let mut good = Pair::join(&factory, &audio, quality, false, true, None).await?;
                weather.kbps.store(400, Ordering::Relaxed);
                let clock = Instant::now();
                let mut tick = tokio::time::interval(frame_interval(quality));
                let mut read = Instant::now();
                let mut count = 0;
                let mut seen = Vec::new();
                while clock.elapsed() < Duration::from_secs(24) {
                    tick.tick().await;
                    count += 1;
                    let mut picture = VideoFrame::new(
                        VideoRotation::VideoRotation0,
                        reel[count % reel.len()].clone(),
                    );
                    picture.timestamp_us = clock.elapsed().as_micros() as i64;
                    for pair in [&mut weak, &mut good] {
                        pair.sender.video.capture_frame(&picture);
                        pair.drain()?;
                    }
                    if read.elapsed() >= VIEWER_STATS {
                        read = Instant::now();
                        for pair in [&mut weak, &mut good] {
                            pair.follow(quality, size.0 * size.1).await?;
                        }
                        seen.push((weak.outbound().await?, good.outbound().await?));
                    }
                }
                // Over the last 12 s: a weak line's frame rate swings between 5 and 30 from one
                // reading to the next.
                let last = seen.len() - 1;
                let fps = |of: fn(&(Outbound, Outbound)) -> &Outbound| {
                    f64::from(of(&seen[last]).pictures - of(&seen[last - 6]).pictures) / 12.0
                };
                let (weak_fps, good_fps) = (fps(|seen| &seen.0), fps(|seen| &seen.1));
                let (weak_now, good_now) = &seen[last];
                println!(
                    "{}: weak line {weak_fps} fps, {} wide, target {:.0}, {:?}; good line {good_fps} fps, {} wide",
                    struggle.label(),
                    weak_now.width,
                    weak_now.kbps,
                    weak.sender.line.limits(quality),
                    good_now.width,
                );
                ensure!(
                    good_fps > 25.0 && good_now.width == 1280,
                    "The good line lost something"
                );
                match struggle {
                    Struggle::Sharpness => ensure!(weak_now.width == 1280 && weak_fps < 20.0),
                    Struggle::Smoothness => ensure!(weak_now.width < 1280 && weak_fps > 15.0),
                }
            }
            Ok(())
        }
    }
}
