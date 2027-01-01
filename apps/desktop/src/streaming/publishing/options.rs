//! What a share can be: its source, who may watch, and its picture and sound.

use std::fmt;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::audio::DeviceChoice;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSource {
    pub kind: SourceKind,
    pub name: String,
}

impl fmt::Display for ShareSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub enum SourceKind {
    Screen(Option<u64>),
    Window(u64),
    Camera(String),
}

impl SourceKind {
    pub fn wire_type(&self) -> u8 {
        match self {
            Self::Camera(_) => 1,
            Self::Screen(_) => 2,
            Self::Window(_) => 3,
        }
    }
    pub fn is_camera(&self) -> bool {
        matches!(self, Self::Camera(_))
    }
    /// Whether its sound is that of the window's app alone, not of the whole computer. Only
    /// Windows records one app by itself.
    pub fn sounds_alone(&self) -> bool {
        cfg!(target_os = "windows") && matches!(self, Self::Window(_))
    }
}

/// The share dialog's three kinds of source, one shown at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceGroup {
    Screen,
    Window,
    Camera,
}

impl SourceGroup {
    pub const ALL: [Self; 3] = [Self::Screen, Self::Window, Self::Camera];
    pub fn of(kind: &SourceKind) -> Self {
        match kind {
            SourceKind::Screen(_) => Self::Screen,
            SourceKind::Window(_) => Self::Window,
            SourceKind::Camera(_) => Self::Camera,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Window => "Window",
            Self::Camera => "Camera",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Public,
    #[default]
    Private,
}

impl Access {
    pub const ALL: [Self; 2] = [Self::Public, Self::Private];
    /// The word on the Privacy choice: public shares let channel members join by themselves.
    pub fn label(self) -> &'static str {
        match self {
            Self::Public => "Public",
            Self::Private => "Private",
        }
    }
    /// One line on what the choice means for viewers.
    pub fn help(self) -> &'static str {
        match self {
            Self::Public => "Anyone in the channel can watch without asking.",
            Self::Private => "Viewers ask, and you let each one in.",
        }
    }
    pub fn wire_value(self) -> u8 {
        match self {
            Self::Public => 1,
            Self::Private => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub source: ShareSource,
    pub audio: Option<DeviceChoice>,
    /// Where this app plays voice and sounds. When system audio is taken from the same output,
    /// the app's own sound is left out of it where the system allows.
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    pub voice_output: Option<DeviceChoice>,
    pub quality: Quality,
    pub access: Access,
    /// Settings > Streaming, on by default: capture screens and windows on the GPU without
    /// waiting for it (Windows only; see `streaming/wgc.rs`). Falls back to the standard
    /// capture, at the start or during the share.
    pub fast_capture: bool,
    /// Settings > Streaming, on by default: offer AV1 from the NVIDIA hardware encoder before
    /// VP8 (Windows, RTX 40 series and newer). Without such a GPU, VP8 is used.
    pub hardware_av1: bool,
}

/// The largest picture a share sends. A smaller source keeps its own size; nothing is
/// enlarged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    P480,
    #[default]
    P720,
    P1080,
    P1440,
    P2160,
    /// The source's own size, however large.
    Source,
}

impl Resolution {
    pub const ALL: [Self; 6] = [
        Self::P480,
        Self::P720,
        Self::P1080,
        Self::P1440,
        Self::P2160,
        Self::Source,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "2160p (4K)",
            Self::Source => "Source",
        }
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn max_size(self) -> (u32, u32) {
        match self {
            Self::P480 => (854, 480),
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P1440 => (2560, 1440),
            Self::P2160 => (3840, 2160),
            // The largest picture a viewer accepts (see `rtc::present_frame`).
            Self::Source => (7680, 4320),
        }
    }
}

/// What gives way when the connection or the computer can't keep up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Struggle {
    /// Fewer frames, every one sharp: text stays readable.
    #[default]
    Sharpness,
    /// A softer picture that keeps moving.
    Smoothness,
}

impl Struggle {
    pub const ALL: [Self; 2] = [Self::Sharpness, Self::Smoothness];
    pub fn label(self) -> &'static str {
        match self {
            Self::Sharpness => "Keep It Sharp",
            Self::Smoothness => "Keep It Smooth",
        }
    }
}

/// Independent encoder ceilings. Presets just fill these values; changing one leaves the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Quality {
    pub resolution: Resolution,
    pub frame_rate: u32,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    /// Saved before this existed as sharpness, which is what every share kept then.
    pub struggle: Struggle,
}

impl Default for Quality {
    fn default() -> Self {
        Preset::Quality.quality()
    }
}

impl Quality {
    /// Upload per viewer at most, in Mbit/s: video and audio. Each viewer gets their own.
    pub fn upload_mbps(self) -> f64 {
        f64::from(self.video_kbps + self.audio_kbps) / 1000.0
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn max_size(self) -> (u32, u32) {
        self.resolution.max_size()
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn fps(self) -> u32 {
        self.frame_rate
    }
    pub fn bitrate(self) -> u64 {
        u64::from(self.video_kbps) * 1000
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn audio_bitrate(self) -> u64 {
        u64::from(self.audio_kbps) * 1000
    }
    pub fn validate(self) -> Result<()> {
        ensure!(
            (5..=60).contains(&self.frame_rate),
            "Frame rate must be 5–60 fps"
        );
        ensure!(
            (250..=20_000).contains(&self.video_kbps),
            "Video bitrate must be 250–20,000 kbit/s"
        );
        ensure!(
            (32..=320).contains(&self.audio_kbps),
            "Audio bitrate must be 32–320 kbit/s"
        );
        Ok(())
    }
    pub fn preset(self) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.quality() == self)
    }
}

/// The two ways to share without touching the details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Light on the computer and the connection; stays smooth when either struggles.
    Performance,
    /// 1080p at 60 fps, for games and fast motion.
    Smooth,
    /// The source's own size up to 1440p, sharp enough for small text.
    Quality,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Performance, Self::Smooth, Self::Quality];
    pub fn label(self) -> &'static str {
        match self {
            Self::Performance => "Performance",
            Self::Smooth => "Smooth",
            Self::Quality => "Quality",
        }
    }
    /// One line on what the preset is for, for its tooltip.
    pub fn help(self) -> &'static str {
        match self {
            Self::Performance => "720p at 30 fps: light on your computer and connection",
            Self::Smooth => "1080p at 60 fps: fluid motion for games",
            Self::Quality => "Up to 1440p at 30 fps: sharp enough for small text",
        }
    }
    pub fn quality(self) -> Quality {
        // Generous for their size: a screen share at 30 fps is mostly text and sharp edges,
        // which VP8 needs bits for. Hardware AV1 makes the same bitrate look better still.
        let (resolution, frame_rate, video_kbps, struggle) = match self {
            Self::Performance => (Resolution::P720, 30, 3000, Struggle::Smoothness),
            // Twice the frames need nearly twice the bits to look the same.
            Self::Smooth => (Resolution::P1080, 60, 7000, Struggle::Smoothness),
            Self::Quality => (Resolution::P1440, 30, 8000, Struggle::Sharpness),
        };
        Quality {
            resolution,
            frame_rate,
            video_kbps,
            audio_kbps: 128,
            struggle,
        }
    }
}

/// What a share shows, as far as its quality goes: each keeps the quality last chosen for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Subject {
    /// A screen, or a window that isn't known to be a game.
    #[default]
    Screen,
    Game,
    Camera,
}

/// What a camera starts with: a talking head needs far fewer bits than a screen full of text,
/// and moving matters more than sharpness. It often runs beside a screen share, on the same
/// upload.
pub const CAMERA_QUALITY: Quality = Quality {
    resolution: Resolution::P1080,
    frame_rate: 30,
    video_kbps: 3000,
    audio_kbps: 128,
    struggle: Struggle::Smoothness,
};

/// The name a share is announced under. It says only what kind of share it is: a window's
/// title can hold private text (a browser tab, a document), so it never leaves this machine.
/// Viewers see who shares, and the publisher's own sidebar tile shows the source.
pub(super) fn announced_name(source: &ShareSource) -> String {
    if source.kind.is_camera() {
        "Camera".into()
    } else {
        "Screen share".into()
    }
}

/// Whether a stream's name says only what kind of share it is, as older Flexspeak builds and
/// other clients announce, so the publisher's name should lead instead.
pub fn generic_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "" | "screen share" | "screenshare" | "screen" | "camera" | "stream" | "window"
    )
}

/// The source the share dialog starts on when none was picked: the main screen, so Go Live
/// works at once. `quick` names it (the quick share list starts with it); without that, the
/// first screen, which on a Mac is the system picker.
pub fn default_source(sources: &[ShareSource], quick: &[ShareSource]) -> Option<ShareSource> {
    let main = quick
        .iter()
        .find(|source| matches!(source.kind, SourceKind::Screen(_)));
    main.and_then(|main| sources.iter().find(|source| source.kind == main.kind))
        .or_else(|| {
            sources
                .iter()
                .find(|source| matches!(source.kind, SourceKind::Screen(_)))
        })
        .or(if sources.len() == 1 {
            sources.first()
        } else {
            None
        })
        .cloned()
}

/// What sharing starts with, kept between runs. Which source is left out: windows come and go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShareDefaults {
    /// For screens and windows.
    pub quality: Quality,
    /// For cameras and for windows known to be games, once chosen for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<Quality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game: Option<Quality>,
    pub access: Access,
    pub audio: bool,
}

impl Default for ShareDefaults {
    fn default() -> Self {
        Self {
            quality: Quality::default(),
            camera: None,
            game: None,
            access: Access::default(),
            audio: true,
        }
    }
}

impl ShareDefaults {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What a share of this starts with. A game gets the preset made for games, but not over a
    /// quality you chose for screens and windows: until you choose one for games, that counts
    /// for them, too.
    pub fn quality_for(&self, subject: Subject) -> Quality {
        match subject {
            Subject::Screen => self.quality,
            Subject::Camera => self.camera.unwrap_or(CAMERA_QUALITY),
            Subject::Game => self.game.unwrap_or(if self.quality == Quality::default() {
                Preset::Smooth.quality()
            } else {
                self.quality
            }),
        }
    }

    /// Keeps the quality last chosen for this, and leaves the others alone.
    pub fn keep(&mut self, subject: Subject, quality: Quality) {
        if quality == self.quality_for(subject) {
            return;
        }
        match subject {
            Subject::Screen => self.quality = quality,
            Subject::Camera => self.camera = Some(quality),
            Subject::Game => self.game = Some(quality),
        }
    }

    /// Choices saved with the four presets before Performance and Quality: Sharp text becomes
    /// Quality, the lighter three Performance, and anything adjusted stays as it was.
    pub fn upgraded(mut self) -> Self {
        let q = self.quality;
        let old = (q.resolution, q.frame_rate, q.video_kbps, q.audio_kbps);
        let preset = match old {
            (Resolution::P1080, 30, 4500, 128) => Some(Preset::Quality),
            (Resolution::P480, 30, 1200, 64)
            | (Resolution::P720, 30, 2500, 128)
            | (Resolution::P720, 60, 4000, 128) => Some(Preset::Performance),
            _ => None,
        };
        if let Some(preset) = preset.filter(|_| q.struggle == Struggle::default()) {
            self.quality = preset.quality();
        }
        let valid = |quality: &Quality| quality.validate().is_ok();
        self.camera = self.camera.filter(valid);
        self.game = self.game.filter(valid);
        self
    }
}
