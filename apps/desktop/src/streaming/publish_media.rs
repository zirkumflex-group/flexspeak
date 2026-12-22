use super::{
    protocol,
    publishing::{Options, ShareSource, Still},
};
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
    /// Changes system audio and quality while the share runs.
    Configure(Live),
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
    /// System audio could not be opened after a change; the share carries on without it.
    /// Shown as "System audio not shared", so other problems need a variant of their own.
    Warning(String),
    /// Fast capture gave up during the share, which carries on with the standard capture.
    StandardCapture(String),
    Failed(String),
}
pub struct Publisher {
    pub input: mpsc::Sender<Input>,
    pub output: mpsc::Receiver<Output>,
    pub stop: Stop,
}
#[derive(Debug, Clone)]
pub struct Stop {
    cancel: watch::Sender<bool>,
    active: Arc<AtomicBool>,
}
impl Stop {
    pub fn stop(&self) {
        self.active.store(false, Ordering::Release);
        self.cancel.send_replace(true);
    }
    pub fn stopped(&self) -> bool {
        *self.cancel.borrow()
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        self.stop.stop();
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
                let _ = events.try_send(Output::Failed(error.to_string()));
            }
        })?;
    Ok(Publisher {
        input,
        output,
        stop: Stop { cancel, active },
    })
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
mod native {
    #[cfg(not(target_os = "ios"))]
    use super::super::camera;
    use super::super::{
        MAX_CANDIDATES,
        publishing::{MAX_VIEWERS, Quality, SourceKind, Struggle},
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
        peer_connection::{OfferOptions, PeerConnection, PeerConnectionState},
        peer_connection_factory::{
            ContinualGatheringPolicy, IceServer, PeerConnectionFactory, RtcConfiguration,
            native::PeerConnectionFactoryExt,
        },
        rtp_parameters::{DegradationPreference, RtpCodecCapability},
        rtp_transceiver::{RtpTransceiverDirection, RtpTransceiverInit},
        session_description::{SdpType, SessionDescription},
        video_frame::{BoxVideoBuffer, I420Buffer, VideoBuffer, VideoFrame, VideoRotation},
        video_source::{VideoResolution, native::NativeVideoSource},
        video_track::RtcVideoTrack,
    };
    use std::{
        borrow::Cow,
        collections::HashMap,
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
        DesktopCapturer::new(options).ok_or_else(|| {
            anyhow!("Screen capture is unavailable. Check screen-recording permission.")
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
        failure: Arc<Mutex<Option<String>>>,
    }
    impl Sink {
        /// Whether this picture is worth any work: asked before anything is converted.
        fn wanted(&self) -> bool {
            if !self.running.load(Ordering::Acquire) {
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
                Err(error) => *self.failure.lock().unwrap() = Some(error.to_string()),
            }
        }
        #[cfg(not(target_os = "ios"))]
        fn bgra(&self, data: &[u8], stride: u32, width: i32, height: i32) {
            if self.wanted() {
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
            if self.wanted() {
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
            if self.wanted() {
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
    struct SystemAudio {
        _recording: Recording,
        queue: Arc<ArrayQueue<[f32; 2]>>,
        errors: Arc<ArrayQueue<String>>,
        converter: RateConverter,
        /// Sound was passed over while nobody watched, so the converter's history is stale.
        skipped: bool,
    }
    impl SystemAudio {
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
                        return Ok(Self {
                            _recording: Recording::Others(capture),
                            queue,
                            errors,
                            converter: RateConverter::new(
                                process_audio::RATE,
                                48000,
                                2,
                                process_audio::RATE as usize / 100,
                            )?,
                            skipped: false,
                        });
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
                "This output also exposes microphone input. Choose an output-only system-audio device, such as the Mac speakers."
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
                SampleFormat::F32 => stream!(f32), SampleFormat::I16 => stream!(i16),
                SampleFormat::I32 => stream!(i32), SampleFormat::U16 => stream!(u16),
                SampleFormat::F64 => stream!(f64), other => bail!("Unsupported system-audio format: {other}"),
            }.context("Cannot capture system audio. Check system-audio recording permission and the selected output device.")?;
            let converter = RateConverter::new(
                config.sample_rate(),
                48000,
                2,
                config.sample_rate() as usize / 100,
            )?;
            stream.play()?;
            Ok(Self {
                _recording: Recording::Output(stream),
                queue,
                errors,
                converter,
                skipped: false,
            })
        }
        /// The next 10 ms and its peak. With nobody to hear it (`wanted` false) the sound is
        /// only measured for the meter, not converted: there is no frame.
        fn next(&mut self, wanted: bool) -> Result<Option<(Option<AudioFrame<'static>>, f32)>> {
            if let Some(error) = self.errors.pop() {
                bail!("System audio stopped: {error}");
            }
            if self.queue.len() < self.converter.input[0].len() {
                return Ok(None);
            }
            let mut level = 0.0_f32;
            if !wanted {
                self.skipped = true;
                for _ in 0..self.converter.input[0].len() {
                    let frame = self.queue.pop().unwrap_or([0.0; 2]);
                    level = level.max(frame[0].abs()).max(frame[1].abs());
                }
                return Ok(Some((None, level)));
            }
            // The first viewer's sound starts clean, not blended with what was passed over.
            if std::mem::take(&mut self.skipped) {
                self.converter.reset();
            }
            for i in 0..self.converter.input[0].len() {
                let frame = self.queue.pop().unwrap_or([0.0; 2]);
                for (c, sample) in frame.into_iter().enumerate() {
                    self.converter.input[c][i] = sample;
                    level = level.max(sample.abs());
                }
            }
            let (samples, count) = self.converter.process()?;
            let mut data = Vec::with_capacity(count * 2);
            for i in 0..count {
                for channel in samples.iter().take(2) {
                    data.push((channel[i].clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
            Ok(Some((
                Some(AudioFrame {
                    data: Cow::Owned(data),
                    sample_rate: 48000,
                    num_channels: 2,
                    samples_per_channel: count as u32,
                }),
                level,
            )))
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
            _ => {
                // CPAL exposes channel count, not a speaker map; retain every surround channel.
                let mono = frame.iter().map(|value| sample(*value)).sum::<f32>()
                    / frame.len().max(1) as f32;
                [mono, mono]
            }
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
    /// How often each viewer's connection is read for the log.
    const VIEWER_STATS: Duration = Duration::from_secs(2);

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
    /// holds it back, what the viewer asked for again and lost. Totals since they joined, except
    /// the target, the frame rate and the round trip.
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
        tracing::debug!(
            target: "flexspeak::stream",
            viewer = id.client,
            serial = id.serial,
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
            limited_by = ?out.outbound.quality_limitation_reason,
            lost = remote.map(|remote| remote.received.packets_lost),
            rtt_ms = remote.map(|remote| (remote.remote_inbound.round_trip_time * 1000.0).round()),
            encoder = out.outbound.encoder_implementation.as_str(),
            "viewer stats"
        );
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
        Offered(Peer, String),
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
        negotiating: &mut FuturesUnordered<Negotiation>,
    ) -> Result<()> {
        match signal {
            protocol::Input::Answer(sdp) if !peer.answered && !peer.answering => {
                let answer = SessionDescription::parse(&sdp, SdpType::Answer)?;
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
        tracing::warn!("Viewer {id:?} left the share: {reason:#}");
        peers.remove(&id);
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
                    .ok_or_else(|| anyhow!("The selected screen or window is no longer available"))
            })
            .transpose()?;
        desktop.start_capture(selected, move |frame| match frame {
            Ok(frame) => sink.bgra(frame.data(), frame.stride(), frame.width(), frame.height()),
            Err(CaptureError::Permanent) => {
                *sink.failure.lock().unwrap() = Some(
                    "Screen capture stopped. Check permission or select another window.".into(),
                )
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
        error: &anyhow::Error,
    ) -> Result<DesktopCapturer> {
        tracing::warn!("Fast capture stopped, using standard capture: {error:#}");
        let desktop = start_desktop(kind, sink.clone())
            .with_context(|| format!("Fast capture stopped working ({error:#})"))?;
        emit(
            events,
            Output::StandardCapture(format!(
                "Fast capture stopped working ({error:#}). Your share carries on."
            )),
        )?;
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
        video: &RtcVideoTrack,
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
        let peer = Peer {
            pc,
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
        peer.pc.on_ice_candidate(Some(Box::new(move |c| {
            let sdp = c.candidate();
            if adapters.hosts(&sdp) {
                tracing::debug!(target: "flexspeak::stream", "candidate on a virtual machine adapter left out");
                return;
            }
            let _ = tx.try_send(Callback::Candidate(id,serde_json::json!({"cmd":"iceCandidate","args":{"sdp":sdp,"mid":c.sdp_mid(),"mLine":c.sdp_mline_index()}})));
        })));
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
            .add_transceiver(MediaStreamTrack::Video(video.clone()), init())?;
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
        let wire = offer.to_string();
        protocol::offer(&wire)?;
        peer.pc.set_local_description(offer).await?;
        limit(&peer.pc, quality)?;
        Ok((peer, wire))
    }
    /// Caps one viewer's video and audio at the share's quality. Also used while the share
    /// runs, so a changed bitrate or frame rate reaches viewers already watching.
    fn limit(pc: &PeerConnection, quality: Quality) -> Result<()> {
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
                    encoding.max_framerate = Some(f64::from(quality.fps()));
                }
            }
            sender.set_parameters(params)?;
        }
        Ok(())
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
        let video = NativeVideoSource::new(
            VideoResolution {
                width: options.quality.max_size().0,
                height: options.quality.max_size().1,
            },
            !options.source.kind.is_camera(),
        );
        let video_track = factory.create_video_track("shared-video", video.clone());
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
            camera = options.source.kind.is_camera(),
            "share starting"
        );
        // The official TS6 client silently drops an offer without an audio section, so a share
        // without system audio still negotiates this track and simply never feeds it.
        let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 50);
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
        // Fast capture's newest frame. Windows sends frames only when the picture changes,
        // but encoders expect one every tick (a viewer who joins needs one to start from),
        // so it is sent again until a newer one arrives, as the standard capture does.
        #[cfg(target_os = "windows")]
        let mut fast_frame: Option<VideoFrame<Shared>> = None;
        #[cfg(target_os = "macos")]
        let fast_started = false;
        #[cfg(not(target_os = "ios"))]
        if let SourceKind::Camera(id) = &options.source.kind {
            tokio::select! {
                biased;
                _ = cancel.changed() => return Ok(()),
                result = camera::request_access() => result?,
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
            camera_capture = Some(opened?);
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
        let mut audio_device = options.audio.clone();
        let mut system_audio = audio_device
            .as_ref()
            .map(|device| SystemAudio::open(device, options.voice_output.as_ref(), active.clone()))
            .transpose()?;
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
        let mut last_video = Instant::now();
        let mut last_stats = Instant::now();
        let mut last_viewer_stats = Instant::now();
        let mut reading_viewers: Option<ViewerStats> = None;
        let mut frames = 0;
        let mut audio_frames = 0;
        let mut level = 0.0_f32;
        let mut tick = audio_tick(system_audio.is_some());
        let mut video_tick = frame_tick(quality);
        let mut preview: Option<Preview> = None;
        let result = async {
            loop {
                if !active.load(Ordering::Acquire) { return Ok(()); }
                ensure!(!overflow.load(Ordering::Relaxed),"Too many publisher connection events");
                // Your own preview on screen counts as someone watching.
                let previewed = preview.as_ref().is_some_and(|p| p.surface.shown());
                idle.store(peers.is_empty() && adding.is_empty() && frames > 0 && !previewed, Ordering::Relaxed);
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
                                let (factory, video, audio) = (factory.clone(), video_track.clone(), audio_track.clone());
                                let (callbacks, overflow, servers, codecs) = (callbacks.clone(), overflow.clone(), servers.clone(), codecs.clone());
                                negotiating.push(step(id, async move {
                                    let (peer, offer) = add_peer(&factory,&video,&audio,id,callbacks,overflow,servers,quality,&codecs).await?;
                                    Ok(Step::Offered(peer, offer))
                                }));
                            },
                            Input::Remove(id) => { peers.remove(&id); adding.remove(&id); },
                            Input::Configure(live) => {
                                if live.audio != audio_device {
                                    // The old capture goes first, so the same device can reopen.
                                    system_audio = None;
                                    audio_device = live.audio;
                                    if let Some(device) = &audio_device {
                                        match SystemAudio::open(device, options.voice_output.as_ref(), active.clone()) {
                                            Ok(opened) => system_audio = Some(opened),
                                            Err(error) => {
                                                audio_device = None;
                                                emit(events, Output::Warning(format!("System audio could not be turned on: {error:#}")))?;
                                            }
                                        }
                                    }
                                    tick = audio_tick(system_audio.is_some());
                                    level = 0.0;
                                }
                                if live.quality != quality && live.quality.validate().is_ok() {
                                    quality = live.quality;
                                    largest.store(pack(quality.max_size()), Ordering::Relaxed);
                                    video_tick = frame_tick(quality);
                                    #[cfg(target_os = "windows")]
                                    if let Some(running) = &mut fast {
                                        // The last frame may be larger than the new limit.
                                        fast_frame = None;
                                        if let Err(error) = running.reconfigure(quality.max_size(), frame_interval(quality)) {
                                            fast = None;
                                            capture = Some(fall_back(&options.source.kind, &sink, events, &error)?);
                                        }
                                    }
                                    for (id, peer) in &peers {
                                        if let Err(error) = limit(&peer.pc, quality) {
                                            tracing::warn!("Could not apply the new quality to viewer {id:?}: {error:#}");
                                        }
                                    }
                                }
                            },
                            Input::Preview(next) => {
                                preview = next.map(|(surface, generation)| Preview::new(surface, generation));
                            },
                            Input::Signal(id,input) => {
                                if let Some(Err(error)) = peers.get_mut(&id).map(|peer| signal(peer,id,input,&mut negotiating)) {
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
                                Ok(()) => { peers.insert(id,peer); },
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
                            peer.disconnected = None;
                            emit(events,Output::Connected(id))?;
                        },
                        // Disconnected can recover by itself; the tick ends it after a grace.
                        Callback::State(id,PeerConnectionState::Disconnected) => if let Some(peer) = peers.get_mut(&id) {
                            peer.disconnected.get_or_insert_with(Instant::now);
                        },
                        Callback::State(id,PeerConnectionState::Failed | PeerConnectionState::Closed) if peers.contains_key(&id) => {
                            leave(&mut peers, id, events, &anyhow!("The connection ended"))?;
                        },
                        _ => {},
                    },
                    _ = video_tick.tick() => {
                        // Nobody watches yet: an occasional frame keeps the checks and the
                        // first viewer's start, without capturing at full rate for no one.
                        if idle.load(Ordering::Relaxed) && last_video.elapsed() < IDLE_FRAME { continue; }
                        #[cfg(not(target_os = "ios"))]
                        if let Some(capture) = &mut capture { capture.capture_frame(); }
                        #[cfg(target_os = "windows")]
                        if let Some(running) = &mut fast {
                            match running.poll() {
                                Ok(Some(buffer)) => {
                                    fast_frame = Some(VideoFrame::new(VideoRotation::VideoRotation0,Shared::new(buffer)));
                                    if let Some(preview) = &mut preview { preview.behind = true; }
                                },
                                Ok(None) => {},
                                // The screen or window itself is gone: nothing else can capture it.
                                Err(error) if running.closed() => return Err(error),
                                Err(error) => {
                                    fast = None;
                                    fast_frame = None;
                                    capture = Some(fall_back(&options.source.kind, &sink, events, &error)?);
                                },
                            }
                            if let Some(frame) = &mut fast_frame {
                                frame.timestamp_us = start.elapsed().as_micros() as i64;
                                video.capture_frame(frame); last_video = Instant::now(); frames += 1;
                                if let Some(preview) = preview.as_mut() && preview.due() { preview.show(&frame.buffer); }
                                if frames == 1 { emit(events,Output::Ready { fast_capture: true, hardware_av1 })?; }
                            }
                        }
                        if let Some(buffer) = latest.lock().unwrap().take() {
                            let buffer = Shared::new(Box::new(buffer));
                            if let Some(preview) = preview.as_mut() {
                                preview.behind = true;
                                if preview.due() { preview.show(&buffer); }
                            }
                            let mut frame = VideoFrame::new(rotation(),buffer);
                            frame.timestamp_us = start.elapsed().as_micros() as i64;
                            video.capture_frame(&frame); last_video = Instant::now(); frames += 1;
                            if frames == 1 { emit(events,Output::Ready { fast_capture: false, hardware_av1 })?; }
                        }
                    }
                    _ = tick.tick() => {
                        if let Some(error) = failure.lock().unwrap().take() { bail!(error); }
                        let stalled_camera = options.source.kind.is_camera() && frames > 0 && last_video.elapsed() > Duration::from_secs(5);
                        ensure!(!stalled_camera, "Camera stopped delivering video. Check its connection and start sharing again.");
                        ensure!(frames > 0 || last_video.elapsed() < Duration::from_secs(60),"No video frames arrived. Check capture permission and choose an available source.");
                        if let Some(capture) = &mut system_audio {
                            for _ in 0..4 {
                                let Some((frame,peak)) = capture.next(!peers.is_empty())? else { break; };
                                if let Some(frame) = frame {
                                    tokio::select! { _ = cancel.changed() => return Ok(()), result = tokio::time::timeout(Duration::from_secs(1),audio.capture_frame(&frame)) => result.context("System audio delivery stalled")?? }
                                }
                                level = level.max(peak); audio_frames += 1;
                            }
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
                        if reading_viewers.is_none() && last_viewer_stats.elapsed() >= VIEWER_STATS && tracing::enabled!(target: "flexspeak::stream", tracing::Level::DEBUG) {
                            last_viewer_stats = Instant::now();
                            reading_viewers = Some(viewer_stats(peers.iter()));
                        }
                    }
                    read = async { match &mut reading_viewers { Some(reading) => reading.await, None => std::future::pending().await } } => {
                        reading_viewers = None;
                        for (id, stats) in read { log_viewer(id, &stats); }
                    }
                }
            }
        }.await;
        active.store(false, Ordering::Release);
        video_track.set_enabled(false);
        audio_track.set_enabled(false);
        audio.clear_buffer();
        peers.clear();
        #[cfg(not(target_os = "ios"))]
        drop(capture);
        #[cfg(not(target_os = "ios"))]
        drop(camera_capture);
        drop(system_audio);
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::streaming::{Surface, rtc};
        use libwebrtc::video_frame::{NV12Buffer, VideoBuffer};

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
            assert_eq!(
                stereo_sample(&[0.0_f32, 0.0, 0.6, 0.0, 0.0, 0.0]),
                [0.1, 0.1]
            );
            assert_eq!(stereo_sample(&[f32::NAN, f32::INFINITY]), [0.0, 0.0]);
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

        #[tokio::test]
        #[ignore = "Native codec/UDP integration; generated pixels and audio only, no capture or server"]
        async fn publisher_sends_generated_video_and_stereo_audio() -> Result<()> {
            let factory = PeerConnectionFactory::default();
            factory.set_adm_recording_enabled(false);
            factory.set_adm_playout_enabled(false);
            let video = NativeVideoSource::new(
                VideoResolution {
                    width: 320,
                    height: 180,
                },
                true,
            );
            let video_track = factory.create_video_track("test-screen", video.clone());
            let audio = NativeAudioSource::new(AudioSourceOptions::default(), 48000, 2, 50);
            let audio_track = factory.create_audio_track("test-system-audio", audio.clone());
            let (callbacks, mut callback_rx) = mpsc::channel(128);
            let key = PeerKey {
                client: 7,
                serial: 1,
            };
            let (sender, sdp) = add_peer(
                &factory,
                &video_track,
                &audio_track,
                key,
                callbacks,
                Arc::new(AtomicBool::new(false)),
                vec![],
                Quality::default(),
                &video_codecs(&factory, true),
            )
            .await?;
            ensure!(
                sdp.contains("m=video") && sdp.contains("m=audio"),
                "Offer must contain both tracks"
            );
            ensure!(
                rtx_for_every_video_codec(&sdp) && sdp.contains("a=ssrc-group:FID"),
                "Every offered video codec needs RTX, so padding stays off the video stream"
            );
            let surface = Arc::new(Surface::default());
            let generation = surface.begin();
            let mut receiver =
                rtc::start_with_servers(sdp, vec![], generation, surface.clone(), vec![])?;
            ensure!(
                video_codecs(&factory, false)
                    .iter()
                    .filter(|c| !c.mime_type.eq_ignore_ascii_case("video/rtx"))
                    .all(|c| c.mime_type.eq_ignore_ascii_case("video/VP8")),
                "Without the hardware AV1 option only VP8 may be offered"
            );
            let expected = if video_codecs(&factory, true)[0]
                .mime_type
                .eq_ignore_ascii_case("video/AV1")
            {
                "AV1"
            } else {
                "VP8"
            };
            let mut negotiated = None;
            let mut answered = false;
            let mut pending = Vec::new();
            let mut decoded_video = 0;
            let mut decoded_audio = 0;
            let mut peak = 0.0_f32;
            let mut distinct = HashMap::new();
            let start = Instant::now();
            let mut count = 0_u64;
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            tokio::time::timeout(Duration::from_secs(20),async {
                loop {
                    tokio::select! {
                        Some(callback) = callback_rx.recv() => if let Callback::Candidate(_,value) = callback
                            && let Some(candidate) = protocol::incoming_signal(&value.to_string())? {
                                receiver.input.send(candidate).await?;
                            },
                        event = receiver.output.recv() => match event {
                            Some(rtc::Output::Signal(value)) if value["cmd"] == "answer" => {
                                let sdp = value["args"]["answer"].as_str().context("Missing answer")?;
                                ensure!(!sdp.contains("a=sendrecv") && !sdp.contains("a=sendonly"),"Receiver must not send media");
                                ensure!(rtx_for_every_video_codec(sdp), "The viewer must accept RTX for its video codec");
                                negotiated = first_video_codec(sdp);
                                sender.pc.set_remote_description(SessionDescription::parse(sdp,SdpType::Answer)?).await?;
                                answered = true;
                                for candidate in pending.drain(..) { add_candidate(&sender.pc,candidate).await; }
                            },
                            Some(rtc::Output::Signal(value)) => if let Some(candidate) = protocol::incoming_signal(&value.to_string())? {
                                if answered { add_candidate(&sender.pc,candidate).await; } else { pending.push(candidate); }
                            },
                            Some(rtc::Output::Failed(error)) => bail!(error),
                            Some(_) => {},
                            None => bail!("Receiver stopped"),
                        },
                        _ = tick.tick() => {
                            count += 1;
                            if count.is_multiple_of(3) {
                                // The same red picture in both layouts, turn about: the standard
                                // capture and cameras send I420, fast capture sends NV12 to NVENC.
                                let luma = 60+(count%100) as u8;
                                let buffer: libwebrtc::video_frame::BoxVideoBuffer = if count.is_multiple_of(2) {
                                    let mut buffer = I420Buffer::new(320,180);
                                    let (y,u,v) = buffer.data_mut(); y.fill(luma); u.fill(90); v.fill(220);
                                    Box::new(buffer)
                                } else {
                                    let mut buffer = libwebrtc::video_frame::NV12Buffer::new(320,180);
                                    let (y,uv) = buffer.data_mut(); y.fill(luma);
                                    for pair in uv.as_chunks_mut::<2>().0 { *pair = [90,220]; }
                                    Box::new(buffer)
                                };
                                let mut frame = VideoFrame::new(VideoRotation::VideoRotation0,buffer); frame.timestamp_us = start.elapsed().as_micros() as i64;
                                video.capture_frame(&frame);
                            }
                            let mut data = Vec::with_capacity(960);
                            for i in 0..480 { let sample = (((count*480+i) as f64 * 440.0 * std::f64::consts::TAU/48000.0).sin()*8000.0) as i16; data.extend([sample,sample]); }
                            audio.capture_frame(&AudioFrame {data:Cow::Owned(data),sample_rate:48000,num_channels:2,samples_per_channel:480}).await?;
                            if let Some(crate::streaming::Image { pixels, .. }) = surface.take() {
                                let pixels: &[u8] = pixels.as_ref(); distinct.insert(pixels[(90*320+160)*4],()); decoded_video += 1;
                                // Swapped or misplaced chroma would turn the red blue or green.
                                let [r, g, b] = [0, 1, 2].map(|c| i32::from(pixels[(90*320+160)*4+c]));
                                ensure!(r > g + 60 && r > b + 60, "The picture must stay red, got {r} {g} {b}");
                            }
                            let mut pcm = [0.0_f32;960]; surface.mix_audio(&mut pcm, &mut |_, _| {});
                            let block_peak = pcm.iter().map(|v| v.abs()).fold(0.0_f32,f32::max);
                            if block_peak > 0.01 { decoded_audio += 1; } peak = peak.max(block_peak);
                        },
                    }
                    if decoded_video>=8 && decoded_audio>=20 && distinct.len()>=2 && peak>0.03 { break; }
                }
                Ok::<_,anyhow::Error>(())
            }).await.context("Generated publishing test timed out")??;
            ensure!(
                !factory.adm_recording_enabled(),
                "The publishing test must never enable microphone capture"
            );
            ensure!(
                negotiated.as_deref() == Some(expected),
                "Expected {expected} video, negotiated {negotiated:?}"
            );
            println!(
                "Publisher proof: {expected} video, {decoded_video} decoded video frames, {} distinct levels, {decoded_audio} stereo audio blocks, peak {peak}; no capture devices or server",
                distinct.len()
            );
            video_track.set_enabled(false);
            audio_track.set_enabled(false);
            audio.clear_buffer();
            drop(sender);
            let mut receiver_output = std::mem::replace(&mut receiver.output, mpsc::channel(1).1);
            drop(receiver);
            tokio::time::timeout(Duration::from_secs(5), async {
                while receiver_output.recv().await.is_some() {}
            })
            .await?;
            assert!(surface.take().is_none());
            let mut pcm = [0.0; 960];
            surface.mix_audio(&mut pcm, &mut |_, _| {});
            assert!(pcm.iter().all(|v| *v == 0.0));
            Ok(())
        }
    }
}
