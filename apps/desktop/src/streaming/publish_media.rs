//! The worker behind a running share: what it is told ([`Input`]), what it reports ([`Output`]),
//! and starting it. What it does is in `native`.

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
mod native;

use super::{
    draw::{Canvas, Lets},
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

#[cfg(target_os = "windows")]
pub use native::monitor;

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
    /// What viewers draw on the shared picture, where they can at all.
    pub canvas: Option<Arc<Canvas>>,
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
        // Marks go with the share, not when its thread is done, and none come after that.
        if let Some(canvas) = &self.canvas {
            canvas.set(Lets::default());
        }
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
            canvas: Some(Canvas::new(super::draw::Lets::default(), true)),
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
    let canvas = super::draw::canvas_for(&options.source.kind, options.drawing);
    let drawn = canvas.clone();
    std::thread::Builder::new()
        .name("stream-publisher".into())
        .spawn(move || {
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(native::run(
                    options, commands, cancelled, running, drawn, &events,
                ))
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
        canvas,
    })
}
