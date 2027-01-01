//! The share dialog's state: sources and their stills, what is chosen, and your own pictures.

use super::super::MAX_SHARES;
use super::Status;
use super::options::{
    Access, Quality, ShareDefaults, ShareSource, SourceGroup, SourceKind, Subject,
};
use crate::audio::DeviceChoice;

/// One picture of a source, small enough for the share dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Still {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
impl Still {
    const MAX_SIZE: (usize, usize) = (640, 360);

    /// Averages captured BGRA down to fit. `None` for a buffer that can't be this size.
    pub fn from_bgra(data: &[u8], stride: u32, width: i32, height: i32) -> Option<Self> {
        let (stride, width) = (stride as usize, usize::try_from(width).ok()?);
        let height = usize::try_from(height).ok()?;
        if !(1..=8192).contains(&width)
            || !(1..=8192).contains(&height)
            || stride < width * 4
            || data.len() < stride * height
        {
            return None;
        }
        let step = width
            .div_ceil(Self::MAX_SIZE.0)
            .max(height.div_ceil(Self::MAX_SIZE.1));
        let (out_width, out_height) = ((width / step).max(1), (height / step).max(1));
        let mut rgba = Vec::with_capacity(out_width * out_height * 4);
        for row in 0..out_height {
            for column in 0..out_width {
                let mut sum = [0_usize; 3];
                for y in row * step..((row + 1) * step).min(height) {
                    for x in column * step..((column + 1) * step).min(width) {
                        let pixel = &data[y * stride + x * 4..][..3];
                        sum.iter_mut()
                            .zip(pixel)
                            .for_each(|(s, p)| *s += *p as usize);
                    }
                }
                let count = (((row + 1) * step).min(height) - row * step)
                    * (((column + 1) * step).min(width) - column * step);
                rgba.extend([sum[2], sum[1], sum[0]].map(|s| (s / count) as u8));
                rgba.push(255);
            }
        }
        Some(Self {
            width: out_width as u32,
            height: out_height as u32,
            rgba,
        })
    }
}

pub enum PreviewState {
    Taking,
    Ready(rune::Pixels),
    Unavailable,
}

pub struct SourcePreview {
    pub source: ShareSource,
    pub state: PreviewState,
}

/// The share dialog's choices and your running shares, for the window.
pub struct Ui {
    pub sources: Vec<ShareSource>,
    pub selected: Option<ShareSource>,
    pub loading: bool,
    pub audio: bool,
    /// The output the running share the dialog shows takes its sound from. A new share goes by
    /// what was picked last.
    pub audio_device: Option<DeviceChoice>,
    pub quality: Quality,
    /// The quality was changed for the running share the dialog shows, so it counts for the
    /// next one, too.
    pub quality_chosen: bool,
    /// What that quality is for: the kind of source chosen, or that of the running share the
    /// dialog shows.
    pub subject: Subject,
    pub access: Access,
    /// Every running share, the oldest first.
    pub shares: Vec<Status>,
    /// The running share the dialog shows; `None` while it starts another.
    pub editing: Option<u64>,
    /// One still per source chosen since the dialog opened.
    pub previews: Vec<SourcePreview>,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            sources: vec![],
            selected: None,
            loading: false,
            audio: true,
            audio_device: None,
            quality: Quality::default(),
            quality_chosen: false,
            subject: Subject::default(),
            access: Access::default(),
            shares: Vec::new(),
            editing: None,
            previews: Vec::new(),
        }
    }
}

impl Ui {
    /// Whether any share runs.
    pub fn active(&self) -> bool {
        !self.shares.is_empty()
    }
    /// Whether any share is live on the server.
    pub fn live(&self) -> bool {
        self.shares.iter().any(|share| share.live)
    }
    pub fn share(&self, key: u64) -> Option<&Status> {
        self.shares.iter().find(|share| share.key == key)
    }
    /// The running share the dialog shows, if it shows one.
    pub fn editing_share(&self) -> Option<&Status> {
        self.editing.and_then(|key| self.share(key))
    }
    /// Whether no other share can start until one stops.
    pub fn full(&self) -> bool {
        self.shares.len() >= MAX_SHARES
    }
    /// Whether a running share already shows this source. The system picker asks each time,
    /// so it never counts.
    pub fn in_use(&self, source: &ShareSource) -> bool {
        source.kind != SourceKind::Screen(None)
            && self
                .shares
                .iter()
                .any(|share| share.kind.as_ref() == Some(&source.kind))
    }
    /// Takes in a share's news. One that ended is gone.
    pub fn update(&mut self, status: Status) {
        let index = self.shares.iter().position(|share| share.key == status.key);
        if !status.active {
            if let Some(index) = index {
                self.shares.remove(index);
            }
            if self.editing == Some(status.key) {
                self.editing = None;
            }
            return;
        }
        match index {
            Some(index) => self.shares[index] = status,
            None => self.shares.push(status),
        }
    }
    /// What the dialog is about: the running share's source, else the one picked.
    pub fn shown_kind(&self) -> Option<&SourceKind> {
        match self.editing_share() {
            Some(share) => share.kind.as_ref(),
            None => self.selected.as_ref().map(|source| &source.kind),
        }
    }
    fn chose_camera(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|source| source.kind.is_camera())
    }
    /// Whether the next share starts with system audio. `wanted` is what you last chose; a
    /// camera goes without all the same, and so does a share beside one that sends it already,
    /// as a second would double it.
    pub fn starts_with_sound(&self, wanted: bool) -> bool {
        wanted && !self.chose_camera() && !self.shares.iter().any(Status::asks_sound)
    }
    /// Whether switching the sound of this share, or with `None` of the next one, says how you
    /// want it from now on. It doesn't for a camera, or while another share sends it.
    pub fn sound_is_a_choice(&self, share: Option<u64>) -> bool {
        let camera = match share {
            Some(key) => self
                .share(key)
                .is_some_and(|share| share.kind.as_ref().is_some_and(SourceKind::is_camera)),
            None => self.chose_camera(),
        };
        let mut others = self.shares.iter().filter(|other| Some(other.key) != share);
        !camera && !others.any(Status::asks_sound)
    }
    /// Chooses what the next share shows. On the way to a camera the sound goes off, and it
    /// comes back as you last chose it (`sound`) on the way from one.
    pub fn select(&mut self, source: Option<ShareSource>, sound: bool) {
        let camera = self.chose_camera();
        self.selected = source;
        if self.chose_camera() != camera {
            self.audio = self.starts_with_sound(sound);
        }
    }
    /// Takes in what can be shared now. The chosen source stays while it is there, under the
    /// name it has by now: a window's title changes with what it shows. With the options of a
    /// running share open it is that share's, whatever the list says.
    pub fn found(&mut self, sources: Vec<ShareSource>, sound: bool) {
        let now = |kind: &SourceKind| sources.iter().find(|source| source.kind == *kind);
        if self.editing_share().is_none() {
            let selected = self.selected.as_ref().and_then(|source| now(&source.kind));
            self.select(selected.cloned(), sound);
        }
        self.previews
            .retain(|preview| now(&preview.source.kind).is_some());
        self.sources = sources;
    }
    /// Moves the dialog off a source that already runs: to a camera when one is free, since
    /// a screen and a camera is the usual pair, then to anything free of the same kind, then
    /// to anything free at all. `sound` is whether you last chose system audio.
    pub fn pick_free(&mut self, sound: bool) {
        let Some(selected) = self.selected.clone().filter(|source| self.in_use(source)) else {
            return;
        };
        let group = SourceGroup::of(&selected.kind);
        let free = |wanted: Option<SourceGroup>| {
            self.sources
                .iter()
                .find(|source| {
                    !self.in_use(source)
                        && wanted.is_none_or(|group| SourceGroup::of(&source.kind) == group)
                })
                .cloned()
        };
        let next = free(Some(SourceGroup::Camera))
            .or_else(|| free(Some(group)))
            .or_else(|| free(None));
        self.select(next, sound);
    }
    /// Starts from what was last used.
    pub fn apply(&mut self, defaults: ShareDefaults) {
        if self.editing_share().is_some() {
            return;
        }
        self.quality = defaults.quality_for(self.subject);
        self.access = defaults.access;
        self.audio = self.starts_with_sound(defaults.audio);
    }

    pub fn preview(&self, source: &ShareSource) -> Option<&PreviewState> {
        let mut previews = self.previews.iter();
        let found = previews.find(|preview| preview.source.kind == source.kind);
        found.map(|preview| &preview.state)
    }

    /// Whether this source still needs its one picture. Marks it as being taken.
    pub fn begin_preview(&mut self, source: &ShareSource) -> bool {
        if source.kind == SourceKind::Screen(None) || self.preview(source).is_some() {
            return false;
        }
        self.previews.push(SourcePreview {
            source: source.clone(),
            state: PreviewState::Taking,
        });
        true
    }

    /// Stores a finished picture, unless the dialog closed while it was being taken.
    pub fn finish_preview(&mut self, source: &ShareSource, still: Option<Still>) {
        let mut previews = self.previews.iter_mut();
        let Some(preview) = previews.find(|preview| preview.source.kind == source.kind) else {
            return;
        };
        preview.state = match still {
            Some(still) => {
                let pixels = rune::Pixels::new();
                pixels.set(still.width, still.height, still.rgba);
                PreviewState::Ready(pixels)
            }
            None => PreviewState::Unavailable,
        };
    }

    /// Stops one share's capture at once, or with `None` every one's, ahead of the commands
    /// the voice connection has queued.
    pub fn stop_capture(&self, key: Option<u64>) {
        for share in &self.shares {
            if key.is_none_or(|key| key == share.key)
                && let Some(stop) = &share.stop
            {
                stop.stop();
            }
        }
    }
}
