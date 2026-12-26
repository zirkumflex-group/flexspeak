//! Files sent in chat, as Flexspeak shows them (#118). A file's line, as `chat_files::message`
//! writes it, draws as a card (`ui::file_card`): what kind of file it is, its name, size and
//! how long Zirkumflex Files keeps it, a Download button and, where it makes sense, the file
//! itself: a picture, the start of a text or code file, rendered Markdown, or the files a zip
//! holds. TeamSpeak's own clients still show the line as it was sent, link and all.
//!
//! A preview loads only once its line is on screen ([`Previews::seen`]), [`AT_ONCE`] at a time,
//! and only up to a size for its kind. It opens the link the way the browser's page does: the
//! link is claimed (`POST /api/v1/shares/claim`), and the grant that answers lets the file be
//! read from its `downloadUrl` for a few minutes. Files takes 30 claims from one address in
//! five minutes, so previews spend at most [`CLAIMS`] of them and leave the rest for downloads.
//! A text's start and a zip's list come from part of the file. Pictures keep only their
//! thumbnail; the full-size view loads the picture again. The log never gets a file's name,
//! link or contents, only its kind and size.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::FutureExt;
use reqwest::{StatusCode, header};

use crate::backend_api;

/// Where Files lives; a file's line links here, and only links here become cards.
pub const ORIGIN: &str = "https://files.zirkumflex.io";
/// Previews loading at once. Files lets one address download three files at a time.
pub const AT_ONCE: usize = 2;
/// Claims previews make in [`CLAIM_WINDOW`], of the 30 Files allows one address.
pub const CLAIMS: usize = 20;
const CLAIM_WINDOW: Duration = Duration::from_secs(5 * 60);
/// The largest picture previewed.
pub const IMAGE_BYTES: u64 = 16_000_000;
/// How much of a text, code or Markdown file is read for its preview.
pub const TEXT_BYTES: u64 = 64 * 1024;
/// How much of a zip's end is read first for its list of files: its central directory, unless
/// the zip holds a great many.
const ZIP_TAIL: u64 = 64 * 1024;
/// The most of a central directory read for a zip's list. A longer one, of thousands of files,
/// is read from its start, and its own count says how many there are.
const ZIP_DIRECTORY: u64 = 1024 * 1024;
/// Files a zip's preview names; the rest are counted.
pub const ZIP_LISTED: usize = 8;
/// The longest side, in pixels, of a picture's thumbnail: about twice what the chat draws.
const THUMBNAIL: u32 = 480;
/// The longest side, in pixels, a picture is shown at full size.
const FULL: u32 = 4096;
/// The most a picture may take to decode. A small file can describe a huge picture.
const DECODE_BYTES: u64 = 160 * 1024 * 1024;
/// Thumbnails kept; the ones seen longest ago are dropped, and load again when seen.
pub const KEPT_PICTURES: usize = 48;
/// Finished downloads listed over the message box, besides the ones on their way.
const KEPT_DOWNLOADS: usize = 3;
/// How long after a failed preview another sighting of its line tries again, and how often.
const RETRY: Duration = Duration::from_secs(60);
const ATTEMPTS: u8 = 3;
/// The longest one preview may take, a big picture on a slow line included.
const FETCH_LIMIT: Duration = Duration::from_secs(3 * 60);

/// A file's line in the chat, read back into its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    /// As the line gives it: shortened with an ellipsis when the name was long, and brackets
    /// written as parentheses.
    pub name: String,
    /// As the line gives it, such as `812 KB`.
    pub size: String,
    /// The day Files deletes it, as the line gives it (`15 Dec`), when it says.
    pub until: Option<String>,
    pub link: String,
    /// The link's secret: whoever has it can download the file.
    pub token: String,
}

impl Shared {
    /// The parts of a line `chat_files::message` wrote: `name (size, kept until day) link`,
    /// where the link is on Files. Anything else is `None` and shows as text.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (head, link) = text.rsplit_once(' ')?;
        let token = link.strip_prefix(ORIGIN)?.strip_prefix("/share#")?;
        let token = token.strip_prefix("token=").unwrap_or(token);
        if !is_token(token) {
            return None;
        }
        let inner = head.strip_suffix(')')?;
        let open = inner.rfind(" (")?;
        let name = inner[..open].trim();
        let detail = &inner[open + 2..];
        let (size, until) = match detail.split_once(", kept until ") {
            Some((size, until)) => (size, Some(until.trim().to_owned())),
            None => (detail, None),
        };
        bytes_of(size)?;
        if name.is_empty() {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            size: size.to_owned(),
            until,
            link: link.to_owned(),
            token: token.to_owned(),
        })
    }

    pub fn kind(&self) -> Kind {
        Kind::of(&self.name)
    }

    /// About how big the line says it is, rounded up.
    pub fn bytes(&self) -> u64 {
        bytes_of(&self.size).unwrap_or(u64::MAX)
    }

    /// Whether the line says the file is small enough for its kind's preview.
    pub fn previewed(&self) -> bool {
        match self.kind() {
            Kind::Image => self.bytes() <= IMAGE_BYTES,
            // Only part of these is read, however big they are.
            Kind::Text(_) | Kind::Markdown | Kind::Zip => true,
            Kind::Other => false,
        }
    }
}

/// A secret as Files writes them: 32 bytes in unpadded URL-safe Base64.
fn is_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The bytes a size written by `chat_files::size_text` stands for, rounded up to the last
/// figure it shows.
fn bytes_of(size: &str) -> Option<u64> {
    let (figure, unit) = size.trim().split_once(' ')?;
    let unit: u64 = match unit {
        "B" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        _ => return None,
    };
    let (whole, decimals) = figure.split_once('.').unwrap_or((figure, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(decimals) || decimals.len() > 3 {
        return None;
    }
    // In units of the last figure shown: `12.3` is 123 tenths.
    let scale = 10u64.pow(decimals.len() as u32);
    let value: u64 = format!("{whole}{decimals}").parse().ok()?;
    // `12.3 MB` is anything up to 12.35 MB.
    let step = if unit > 1 { unit / scale / 2 } else { 0 };
    value
        .checked_mul(unit)?
        .checked_div(scale)?
        .checked_add(step)
}

/// What a file's preview can show, from its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Markdown,
    /// Text or code, and the language it is coloured as, when it is code.
    Text(Option<&'static str>),
    Zip,
    Other,
}

impl Kind {
    pub fn of(name: &str) -> Self {
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Self::Image,
            "md" | "markdown" | "mdown" | "mkd" => Self::Markdown,
            "zip" => Self::Zip,
            "txt" | "log" | "csv" | "tsv" | "ini" | "cfg" | "conf" | "nfo" | "srt" | "vtt"
            | "env" | "properties" => Self::Text(None),
            _ => match rune_kit::syntax::lang_for_path(name) {
                Some(lang) => Self::Text(Some(lang)),
                None => Self::Other,
            },
        }
    }

    /// The word the log and a screen reader use for it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Image => "picture",
            Self::Markdown => "markdown",
            Self::Text(Some(_)) => "code",
            Self::Text(None) => "text",
            Self::Zip => "zip",
            Self::Other => "file",
        }
    }
}

/// Why a preview or download didn't come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The link no longer opens: Files deleted the file after its week, or it was removed.
    Gone,
    /// Files is busy, or this address opened too many links just now: try again after this
    /// many seconds.
    Busy(u64),
    /// Anything else, said for the error text.
    Broken(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Self::Gone => "This file is no longer on Zirkumflex Files.".into(),
            Self::Busy(_) => "Zirkumflex Files is busy. Try again in a minute.".into(),
            Self::Broken(why) => why.clone(),
        }
    }
}

/// A link opened on Files: the file as Files describes it, and the grant to read it.
#[derive(Clone)]
pub struct Grant {
    /// The file's whole name, which the line may have shortened.
    pub name: String,
    pub size: u64,
    /// When Files deletes it, in Unix seconds; 0 when it didn't say.
    pub expires_at: i64,
    download: String,
    cookie: String,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The cookie and the address are as good as the link.
        f.debug_struct("Grant")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// A decoded picture, straight RGBA.
#[derive(Clone, Default)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// What a preview found, from a worker to the window.
#[derive(Debug, Clone)]
pub struct Fetched {
    /// The file's whole name, which the line may have shortened.
    pub name: String,
    pub size: u64,
    pub expires_at: i64,
    pub body: Body,
}

#[derive(Debug, Clone)]
pub enum Body {
    /// Nothing beyond the card: no preview for this kind, or it is too big or not what its
    /// name says.
    None,
    /// A thumbnail, and the picture's own size in pixels.
    Image {
        thumbnail: Picture,
        natural: (u32, u32),
    },
    /// The start of a text, code or Markdown file; `cut` when the file goes on.
    Text { text: String, cut: bool },
    /// Some of a zip's files, with their sizes, and how many it holds.
    Zip {
        files: Vec<(String, u64)>,
        count: usize,
    },
}

/// One line's preview, as the window has it.
pub enum Preview {
    Queued,
    Loading,
    Ready(Ready),
    Gone,
    Failed(Instant),
}

pub struct Ready {
    pub name: String,
    pub size: u64,
    pub expires_at: i64,
    pub body: Shown,
    /// When its line was last seen, by [`Previews`]' own count, for dropping old thumbnails.
    seen: u64,
}

/// A preview's body, ready to draw.
pub enum Shown {
    None,
    Image {
        thumbnail: rune::Pixels,
        /// The thumbnail's size in pixels, and the picture's own.
        size: (u32, u32),
        natural: (u32, u32),
    },
    Text {
        text: String,
        cut: bool,
    },
    Zip {
        files: Vec<(String, u64)>,
        count: usize,
    },
}

/// A file being saved, or saved.
pub struct Download {
    pub name: String,
    pub path: Option<PathBuf>,
    pub got: u64,
    pub total: u64,
    pub state: Saving,
}

pub enum Saving {
    /// The link is being opened, for the file's name and size.
    Opening,
    /// The save dialog is open.
    Choosing(Grant),
    Running(Arc<AtomicBool>),
    Done,
    Failed(String),
}

impl Saving {
    pub fn busy(&self) -> bool {
        matches!(self, Self::Opening | Self::Choosing(_) | Self::Running(_))
    }
}

/// The picture open full size over the window.
pub struct Viewer {
    pub token: String,
    pub name: String,
    pub natural: (u32, u32),
    /// Until the picture is decoded at full size, the thumbnail stands in.
    pub pixels: rune::Pixels,
    /// Why the full picture didn't come, while the thumbnail stands in for good.
    pub problem: Option<String>,
}

/// A preview a worker should load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub token: String,
    pub kind: Kind,
}

/// Every file line's preview and download, by link, for all servers.
#[derive(Default)]
pub struct Previews {
    entries: HashMap<String, Preview>,
    waiting: VecDeque<Job>,
    /// The previews loading now, by link, with their kind.
    running: HashMap<String, Kind>,
    /// Failed tries per link, so one that keeps failing stops loading.
    attempts: HashMap<String, u8>,
    /// When previews claimed links, within [`CLAIM_WINDOW`].
    claims: VecDeque<Instant>,
    /// Nothing loads until then: Files said it was busy, or the claims are spent.
    held: Option<Instant>,
    /// Previews that broke, with when, to try again after [`RETRY`]: a card that stays on
    /// screen isn't seen again.
    retry: Vec<(Instant, Job)>,
    /// In order of starting, newest last.
    downloads: Vec<(String, Download)>,
    /// Text and Markdown previews shown whole rather than folded.
    expanded: HashSet<String>,
    /// Changes whenever something a card shows does, so the history is drawn again. Download
    /// progress doesn't: it shows over the message box.
    pub version: u64,
    seen: u64,
    pub viewer: Option<Viewer>,
    pub zoom: rune_kit::ImageZoom,
    /// Loads nothing: tooling runs (screenshots, scenes) and tests.
    pub offline: bool,
}

impl Previews {
    /// Previews that load nothing when `offline`: tooling runs (screenshots, scenes) and tests.
    pub fn new(offline: bool) -> Self {
        Self {
            offline,
            ..Self::default()
        }
    }

    pub fn preview(&self, token: &str) -> Option<&Preview> {
        self.entries.get(token)
    }

    pub fn downloads(&self) -> impl Iterator<Item = (&str, &Download)> {
        self.downloads
            .iter()
            .map(|(token, download)| (token.as_str(), download))
    }

    /// How many files are being downloaded right now, which stops when the app quits.
    pub fn saving(&self) -> usize {
        let running =
            |(_, download): &&(String, Download)| matches!(download.state, Saving::Running(_));
        self.downloads.iter().filter(running).count()
    }

    /// The app ends, and with it what is still being downloaded: the part of a file that is here
    /// by now goes too.
    pub fn give_up(&self) {
        for (_, download) in &self.downloads {
            if let (Saving::Running(stop), Some(path)) = (&download.state, &download.path) {
                stop.store(true, Ordering::Relaxed);
                let _ = std::fs::remove_file(partial_path(path));
            }
        }
    }

    pub fn download_of(&self, token: &str) -> Option<&Download> {
        self.downloads
            .iter()
            .find(|(at, _)| at == token)
            .map(|(_, download)| download)
    }

    fn download_mut(&mut self, token: &str) -> Option<&mut Download> {
        self.downloads
            .iter_mut()
            .find(|(at, _)| at == token)
            .map(|(_, download)| download)
    }

    pub fn expanded(&self, token: &str) -> bool {
        self.expanded.contains(token)
    }

    pub fn toggle(&mut self, token: &str) {
        if !self.expanded.remove(token) {
            self.expanded.insert(token.to_owned());
        }
        self.version += 1;
    }

    /// Puts a preview in place without loading it: screenshots, and tests.
    pub fn show(&mut self, token: &str, fetched: Result<Fetched, Failure>) {
        let preview = match fetched {
            Ok(fetched) => self.ready(fetched),
            Err(Failure::Gone) => Preview::Gone,
            Err(_) => Preview::Failed(Instant::now()),
        };
        self.entries.insert(token.to_owned(), preview);
        self.version += 1;
    }

    /// Marks a preview as loading without loading it: screenshots.
    pub fn loading(&mut self, token: &str) {
        self.entries.insert(token.to_owned(), Preview::Loading);
        self.version += 1;
    }

    /// Puts a download in place without running it: screenshots.
    pub fn show_download(&mut self, token: &str, download: Download) {
        self.downloads.push((token.to_owned(), download));
        self.version += 1;
    }

    fn ready(&mut self, fetched: Fetched) -> Preview {
        self.seen += 1;
        Preview::Ready(Ready {
            name: fetched.name,
            size: fetched.size,
            expires_at: fetched.expires_at,
            body: shown(fetched.body),
            seen: self.seen,
        })
    }

    /// A file's line came on screen: its preview is queued unless it has one, is loading, or
    /// failed less than a minute ago or too often. Returns the previews to start loading.
    pub fn seen(&mut self, shared: &Shared, now: Instant) -> Vec<Job> {
        if self.offline || !shared.previewed() {
            return Vec::new();
        }
        self.seen += 1;
        let again = match self.entries.get_mut(&shared.token) {
            None => true,
            Some(Preview::Ready(ready)) => {
                ready.seen = self.seen;
                false
            }
            Some(Preview::Failed(at)) => {
                now.duration_since(*at) >= RETRY
                    && self.attempts.get(&shared.token).copied().unwrap_or(0) < ATTEMPTS
            }
            Some(_) => false,
        };
        if again {
            self.entries.insert(shared.token.clone(), Preview::Queued);
            self.waiting.push_back(Job {
                token: shared.token.clone(),
                kind: shared.kind(),
            });
        }
        self.next(now)
    }

    /// The queued previews that can start now.
    fn next(&mut self, now: Instant) -> Vec<Job> {
        while self
            .claims
            .front()
            .is_some_and(|at| now.duration_since(*at) >= CLAIM_WINDOW)
        {
            self.claims.pop_front();
        }
        if self.held.is_some_and(|until| now < until) {
            return Vec::new();
        }
        self.held = None;
        // A download of yours goes first: Files lets an address download three at a time.
        let at_once = if self.downloads.iter().any(|(_, d)| d.state.busy()) {
            1
        } else {
            AT_ONCE
        };
        let mut jobs = Vec::new();
        while self.running.len() < at_once && !self.waiting.is_empty() {
            if self.claims.len() >= CLAIMS {
                // Until the oldest claim leaves the window.
                self.held = self.claims.front().map(|at| *at + CLAIM_WINDOW);
                break;
            }
            let Some(job) = self.waiting.pop_front() else {
                break;
            };
            self.running.insert(job.token.clone(), job.kind);
            self.claims.push_back(now);
            self.entries.insert(job.token.clone(), Preview::Loading);
            jobs.push(job);
        }
        jobs
    }

    /// The previews to start once a hold is over or a broken one may try again; nothing
    /// otherwise. Asked every tick.
    pub fn due(&mut self, now: Instant) -> Vec<Job> {
        let mut again = false;
        if self
            .retry
            .iter()
            .any(|(at, _)| now.duration_since(*at) >= RETRY)
        {
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retry)
                .into_iter()
                .partition(|(at, _)| now.duration_since(*at) >= RETRY);
            self.retry = later;
            for (_, job) in due {
                // Unless it was seen again and loaded meanwhile.
                if matches!(self.entries.get(&job.token), Some(Preview::Failed(_))) {
                    self.entries.insert(job.token.clone(), Preview::Queued);
                    self.waiting.push_back(job);
                    again = true;
                }
            }
            if again {
                self.version += 1;
            }
        }
        if again || self.held.is_some_and(|until| now >= until) {
            self.next(now)
        } else {
            Vec::new()
        }
    }

    /// A preview finished loading. Returns the next ones to start.
    pub fn fetched(
        &mut self,
        token: &str,
        result: Result<Fetched, Failure>,
        now: Instant,
    ) -> Vec<Job> {
        let kind = self.running.remove(token).unwrap_or(Kind::Other);
        let job = Job {
            token: token.to_owned(),
            kind,
        };
        let preview = match result {
            Ok(fetched) => {
                self.attempts.remove(token);
                self.ready(fetched)
            }
            Err(Failure::Gone) => Preview::Gone,
            Err(Failure::Busy(wait)) => {
                // Nothing else loads meanwhile: it would be turned away too. This one goes
                // first once the wait is over.
                let wait = Duration::from_secs(wait.clamp(5, 300));
                self.held = Some(self.held.map_or(now + wait, |until| until.max(now + wait)));
                self.waiting.push_front(job);
                Preview::Queued
            }
            Err(Failure::Broken(_)) => {
                let tries = self.attempts.entry(token.to_owned()).or_default();
                *tries += 1;
                if *tries < ATTEMPTS {
                    self.retry.push((now, job));
                }
                Preview::Failed(now)
            }
        };
        self.entries.insert(token.to_owned(), preview);
        self.forget_old_pictures();
        self.version += 1;
        self.next(now)
    }

    /// Drops the thumbnails seen longest ago past [`KEPT_PICTURES`]; they load again when seen.
    fn forget_old_pictures(&mut self) {
        let mut pictures: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter_map(|(token, preview)| match preview {
                Preview::Ready(ready) if matches!(ready.body, Shown::Image { .. }) => {
                    Some((ready.seen, token.clone()))
                }
                _ => None,
            })
            .collect();
        if pictures.len() <= KEPT_PICTURES {
            return;
        }
        pictures.sort_unstable();
        for (_, token) in &pictures[..pictures.len() - KEPT_PICTURES] {
            self.entries.remove(token);
        }
    }

    /// Download pressed: the link is opened first, for the file's own name. False when it is
    /// already on its way.
    pub fn download(&mut self, shared: &Shared) -> bool {
        if self
            .download_of(&shared.token)
            .is_some_and(|download| download.state.busy())
        {
            return false;
        }
        self.downloads.retain(|(token, _)| *token != shared.token);
        // The oldest finished ones leave the list.
        while self
            .downloads
            .iter()
            .filter(|(_, download)| !download.state.busy())
            .count()
            >= KEPT_DOWNLOADS
        {
            if let Some(at) = self.downloads.iter().position(|(_, d)| !d.state.busy()) {
                self.downloads.remove(at);
            }
        }
        self.downloads.push((
            shared.token.clone(),
            Download {
                name: shared.name.clone(),
                path: None,
                got: 0,
                total: shared.bytes(),
                state: Saving::Opening,
            },
        ));
        self.version += 1;
        true
    }

    /// The link opened for a download: the name to offer in the save dialog, or `None` when
    /// it didn't open (or the download was stopped meanwhile).
    pub fn opened(&mut self, token: &str, result: Result<Grant, Failure>) -> Option<String> {
        let download = self.download_mut(token)?;
        if !matches!(download.state, Saving::Opening) {
            return None;
        }
        let name = match result {
            Ok(grant) => {
                download.name = grant.name.clone();
                download.total = grant.size;
                let name = save_name(&grant.name);
                download.state = Saving::Choosing(grant);
                Some(name)
            }
            Err(failure) => {
                download.state = Saving::Failed(failure.text());
                if failure == Failure::Gone {
                    self.entries.insert(token.to_owned(), Preview::Gone);
                }
                None
            }
        };
        self.version += 1;
        name
    }

    /// The save dialog answered: where to save, or nothing when it was cancelled. Returns the
    /// grant and the flag that stops the download, to start it.
    pub fn save_to(
        &mut self,
        token: &str,
        path: Option<PathBuf>,
    ) -> Option<(Grant, Arc<AtomicBool>)> {
        let Some(path) = path else {
            self.downloads.retain(|(at, _)| at != token);
            self.version += 1;
            return None;
        };
        let download = self.download_mut(token)?;
        let Saving::Choosing(grant) = &download.state else {
            return None;
        };
        let grant = grant.clone();
        let stop = Arc::new(AtomicBool::new(false));
        download.path = Some(path);
        download.state = Saving::Running(stop.clone());
        self.version += 1;
        Some((grant, stop))
    }

    /// Nobody could be asked where to save it.
    pub fn no_place(&mut self, token: &str, why: String) {
        if let Some(download) = self.download_mut(token)
            && matches!(download.state, Saving::Choosing(_))
        {
            download.state = Saving::Failed(why);
            self.version += 1;
        }
    }

    pub fn progress(&mut self, token: &str, got: u64, total: u64) {
        if let Some(download) = self.download_mut(token)
            && matches!(download.state, Saving::Running(_))
        {
            download.got = got;
            download.total = total;
        }
    }

    /// A download ended. Returns the previews that can start now it isn't in their way.
    pub fn saved(&mut self, token: &str, result: Result<(), Failure>, now: Instant) -> Vec<Job> {
        let mut gone = false;
        if let Some(download) = self.download_mut(token)
            && matches!(download.state, Saving::Running(_))
        {
            download.state = match result {
                Ok(()) => {
                    download.got = download.total;
                    Saving::Done
                }
                Err(failure) => {
                    gone = failure == Failure::Gone;
                    Saving::Failed(failure.text())
                }
            };
            self.version += 1;
        }
        if gone {
            self.entries.insert(token.to_owned(), Preview::Gone);
        }
        self.next(now)
    }

    /// Stops a download on its way, or takes a finished one off the list.
    pub fn stop(&mut self, token: &str) {
        if let Some(at) = self.downloads.iter().position(|(at, _)| at == token) {
            let (_, download) = self.downloads.remove(at);
            if let Saving::Running(stop) = download.state {
                stop.store(true, Ordering::Relaxed);
            }
            self.version += 1;
        }
    }

    /// Opens a picture full size, with its thumbnail until the full one is decoded. False when
    /// it has no picture to show.
    pub fn open(&mut self, token: &str) -> bool {
        let Some(Preview::Ready(ready)) = self.entries.get(token) else {
            return false;
        };
        let Shown::Image {
            thumbnail, natural, ..
        } = &ready.body
        else {
            return false;
        };
        self.viewer = Some(Viewer {
            token: token.to_owned(),
            name: ready.name.clone(),
            natural: *natural,
            pixels: thumbnail.clone(),
            problem: None,
        });
        self.zoom.reset();
        true
    }

    /// The full picture came, or didn't; it replaces the thumbnail if the viewer still shows it.
    pub fn full(&mut self, token: &str, picture: Result<Picture, Failure>) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        if viewer.token != token {
            return;
        }
        match picture {
            Ok(picture) if picture.width > 0 && picture.height > 0 => {
                let pixels = rune::Pixels::new();
                pixels.set(picture.width, picture.height, picture.rgba);
                viewer.pixels = pixels;
            }
            Ok(_) => viewer.problem = Some("The picture didn't open.".into()),
            Err(failure) => viewer.problem = Some(failure.text()),
        }
    }

    pub fn close(&mut self) {
        self.viewer = None;
    }
}

fn shown(body: Body) -> Shown {
    match body {
        Body::None => Shown::None,
        Body::Image { thumbnail, natural } => {
            let size = (thumbnail.width, thumbnail.height);
            if size.0 == 0 || size.1 == 0 {
                return Shown::None;
            }
            let pixels = rune::Pixels::new();
            pixels.set(size.0, size.1, thumbnail.rgba);
            Shown::Image {
                thumbnail: pixels,
                size,
                natural,
            }
        }
        Body::Text { text, cut } => Shown::Text { text, cut },
        Body::Zip { files, count } => Shown::Zip { files, count },
    }
}

// ---- Files ----

fn client() -> Result<reqwest::Client, Failure> {
    // Its read timeout ends a download that stalls, and a stop is seen with the next chunk.
    backend_api::client().map_err(|problem| Failure::Broken(problem.message))
}

/// Opens a link as the browser's page does, for its grant to read the file.
async fn claim(client: &reqwest::Client, token: &str) -> Result<Grant, Failure> {
    let body = serde_json::json!({ "token": token }).to_string();
    let response = client
        .post(format!("{ORIGIN}/api/v1/shares/claim"))
        .header(header::CONTENT_TYPE, "application/json")
        // Files takes a link's claim only as its own page sends it.
        .header(header::ORIGIN, ORIGIN)
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-Mode", "cors")
        .header("Sec-Fetch-Dest", "empty")
        .body(body)
        .send()
        .await
        .map_err(|error| broken("open", &error))?;
    status(&response)?;
    let cookie = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .map(str::trim)
        .filter(|pair| pair.contains('='))
        .collect::<Vec<_>>()
        .join("; ");
    let bytes = response
        .bytes()
        .await
        .map_err(|error| broken("open", &error))?;
    let odd = || Failure::Broken("Zirkumflex Files answered oddly.".into());
    let answer: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| odd())?;
    let download = answer["downloadUrl"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // Only a path on Files itself, so the grant is never sent anywhere else.
    if !download.starts_with("/api/v1/shares/") || download.contains("..") || cookie.is_empty() {
        return Err(odd());
    }
    let expires_at = answer["expiresAt"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(0, |at| at.timestamp());
    Ok(Grant {
        name: answer["fileName"].as_str().unwrap_or_default().to_owned(),
        size: answer["sizeBytes"].as_u64().unwrap_or_default(),
        expires_at,
        download,
        cookie,
    })
}

fn status(response: &reqwest::Response) -> Result<(), Failure> {
    let wait = || {
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(60)
    };
    let status = response.status();
    if !status.is_success() {
        tracing::debug!(
            target: "flexspeak::chat",
            status = status.as_u16(),
            "chat file request turned away"
        );
    }
    match status {
        status if status.is_success() => Ok(()),
        StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST | StatusCode::GONE => Err(Failure::Gone),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            Err(Failure::Busy(wait()))
        }
        status => Err(Failure::Broken(format!(
            "Zirkumflex Files answered {}.",
            status.as_u16()
        ))),
    }
}

fn broken(doing: &str, error: &reqwest::Error) -> Failure {
    let why = if error.is_timeout() {
        "Zirkumflex Files took too long."
    } else if error.is_connect() {
        "Zirkumflex Files can't be reached."
    } else {
        "The download broke off."
    };
    tracing::debug!(target: "flexspeak::chat", doing, why, "chat file request failed");
    Failure::Broken(why.into())
}

/// The file's download, `range` of it when given, at most `limit` bytes; with whether the
/// answer is that range (206) rather than the whole file.
async fn read(
    client: &reqwest::Client,
    grant: &Grant,
    range: Option<String>,
    limit: u64,
) -> Result<(bool, Vec<u8>), Failure> {
    let mut request = client
        .get(format!("{ORIGIN}{}", grant.download))
        .header(header::COOKIE, &grant.cookie);
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    let mut response = request
        .send()
        .await
        .map_err(|error| broken("read", &error))?;
    status(&response)?;
    let partial = response.status() == StatusCode::PARTIAL_CONTENT;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| broken("read", &error))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 >= limit {
            bytes.truncate(limit as usize);
            break;
        }
    }
    Ok((partial, bytes))
}

/// Runs a load to its end: a panic in a decoder becomes a failure, and a load that takes too
/// long stops, so every preview reports back.
async fn guarded<T>(load: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    let load = std::panic::AssertUnwindSafe(tokio::time::timeout(FETCH_LIMIT, load));
    match load.catch_unwind().await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(Failure::Broken("Zirkumflex Files took too long.".into())),
        Err(_) => Err(Failure::Broken("The file couldn't be shown.".into())),
    }
}

/// Loads one file's preview. Runs on a worker: pictures are decoded here.
pub async fn fetch(job: Job) -> Result<Fetched, Failure> {
    guarded(async move {
        let client = client()?;
        let grant = claim(&client, &job.token).await?;
        let body = match job.kind {
            _ if grant.size == 0 => Body::None,
            Kind::Image if grant.size <= IMAGE_BYTES => {
                let (_, bytes) = read(&client, &grant, None, IMAGE_BYTES).await?;
                match decode(&bytes, THUMBNAIL) {
                    Some((thumbnail, natural)) => Body::Image { thumbnail, natural },
                    None => Body::None,
                }
            }
            Kind::Text(_) | Kind::Markdown => {
                let range = format!("bytes=0-{}", TEXT_BYTES - 1);
                let (_, bytes) = read(&client, &grant, Some(range), TEXT_BYTES).await?;
                text(&bytes, grant.size > bytes.len() as u64)
            }
            Kind::Zip => zip(&client, &grant).await?,
            _ => Body::None,
        };
        tracing::debug!(
            target: "flexspeak::chat",
            kind = job.kind.word(),
            size = grant.size,
            "chat file previewed"
        );
        Ok(Fetched {
            name: grant.name,
            size: grant.size,
            expires_at: grant.expires_at,
            body,
        })
    })
    .await
}

/// Opens a link for a download: the file's own name and size, and the grant to read it.
pub async fn open(token: String) -> Result<Grant, Failure> {
    guarded(async move { claim(&client()?, &token).await }).await
}

/// Loads a picture again and decodes it at full size, for the viewer.
pub async fn fetch_full(token: String) -> Result<Picture, Failure> {
    guarded(async move {
        let client = client()?;
        let grant = claim(&client, &token).await?;
        if grant.size > IMAGE_BYTES {
            return Err(Failure::Broken(
                "The picture is too big to show here.".into(),
            ));
        }
        let (_, bytes) = read(&client, &grant, None, IMAGE_BYTES).await?;
        decode(&bytes, FULL)
            .map(|(picture, _)| picture)
            .ok_or_else(|| Failure::Broken("The picture didn't open.".into()))
    })
    .await
}

/// One picture decodes at a time, so two big ones never need their memory at once.
static DECODING: Mutex<()> = Mutex::new(());

/// Decodes a picture, turned as its camera says, no larger than `longest` pixels on its longer
/// side, with its own size (as shown, turned). Refuses a picture that would take more than
/// [`DECODE_BYTES`] to decode.
pub fn decode(bytes: &[u8], longest: u32) -> Option<(Picture, (u32, u32))> {
    use image::{DynamicImage, ImageDecoder, ImageReader, Limits, metadata::Orientation};
    let _one = DECODING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    let natural = (picture.width(), picture.height());
    let picture = if natural.0.max(natural.1) <= longest {
        picture
    } else if natural.0.max(natural.1) >= longest * 2 {
        // Each pixel counted once: fast, and smooth enough at half the size or less.
        picture.thumbnail(longest, longest)
    } else {
        picture.resize(longest, longest, image::imageops::FilterType::Triangle)
    };
    let rgba = picture.into_rgba8();
    Some((
        Picture {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        },
        natural,
    ))
}

/// The start of a text file, when it is text: no NUL bytes, and UTF-8 apart from a character
/// the read cut in half.
fn text(bytes: &[u8], cut: bool) -> Body {
    if bytes.contains(&0) {
        return Body::None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        // A character cut in half at the end of the read is fine; anything else isn't text.
        Err(error) if cut && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Body::None,
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // A file read in part ends at its last whole line.
    let text = match (cut, text.rfind('\n')) {
        (true, Some(end)) => text[..end].strip_suffix('\r').unwrap_or(&text[..end]),
        _ => text,
    };
    let text = text.replace("\r\n", "\n");
    if text.trim().is_empty() {
        return Body::None;
    }
    Body::Text { text, cut }
}

/// A zip's list of files, read from its central directory at the end of the file.
async fn zip(client: &reqwest::Client, grant: &Grant) -> Result<Body, Failure> {
    let tail = ZIP_TAIL.min(grant.size);
    let (partial, bytes) = read(client, grant, Some(format!("bytes=-{tail}")), tail).await?;
    // The whole file came instead of its end: only a small zip's is the end too.
    if !partial && (bytes.len() as u64) < grant.size {
        return Ok(Body::None);
    }
    let Some(end) = zip_end(&bytes, grant.size) else {
        return Ok(Body::None);
    };
    if end.size == 0 {
        return Ok(Body::Zip {
            files: Vec::new(),
            count: 0,
        });
    }
    let tail_start = grant.size - bytes.len() as u64;
    let directory = if end.offset >= tail_start {
        let from = (end.offset - tail_start) as usize;
        bytes
            .get(from..from + end.size as usize)
            .map(<[u8]>::to_vec)
    } else {
        let length = end.size.min(ZIP_DIRECTORY);
        let range = format!("bytes={}-{}", end.offset, end.offset + length - 1);
        Some(read(client, grant, Some(range), length).await?.1)
    };
    Ok(match directory {
        Some(directory) => {
            let (files, count) = zip_files(&directory, end.entries);
            // Past what was read only the count is known, which takes in the few folders too.
            let count = if end.size > directory.len() as u64 {
                count.max(usize::try_from(end.entries).unwrap_or(usize::MAX))
            } else {
                count
            };
            Body::Zip { files, count }
        }
        None => Body::None,
    })
}

/// Where a zip's central directory is, and how many entries it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ZipEnd {
    offset: u64,
    size: u64,
    entries: u64,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u16::from_le_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    )))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    )))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// Finds the end-of-central-directory record in a zip's last bytes (`tail`, of a file `size`
/// bytes long), following it to the ZIP64 record when the zip needs one.
fn zip_end(tail: &[u8], size: u64) -> Option<ZipEnd> {
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&at| tail[at..].starts_with(&[0x50, 0x4b, 0x05, 0x06]))?;
    let mut end = ZipEnd {
        entries: u16_at(tail, at + 10)?,
        size: u32_at(tail, at + 12)?,
        offset: u32_at(tail, at + 16)?,
    };
    if end.entries == 0xffff || end.size == 0xffff_ffff || end.offset == 0xffff_ffff {
        // The ZIP64 locator sits just before the record and says where the ZIP64 record is.
        let locator = at.checked_sub(20)?;
        if !tail[locator..].starts_with(&[0x50, 0x4b, 0x06, 0x07]) {
            return None;
        }
        let record = u64_at(tail, locator + 8)?;
        let tail_start = size.checked_sub(tail.len() as u64)?;
        let record = usize::try_from(record.checked_sub(tail_start)?).ok()?;
        if !tail.get(record..)?.starts_with(&[0x50, 0x4b, 0x06, 0x06]) {
            return None;
        }
        end = ZipEnd {
            entries: u64_at(tail, record + 32)?,
            size: u64_at(tail, record + 40)?,
            offset: u64_at(tail, record + 48)?,
        };
    }
    (end.offset.checked_add(end.size)? <= size).then_some(end)
}

/// The files a central directory lists, folders left out: the first [`ZIP_LISTED`] with their
/// sizes, and how many files there are.
fn zip_files(directory: &[u8], entries: u64) -> (Vec<(String, u64)>, usize) {
    let mut files = Vec::new();
    let mut count = 0;
    let mut at = 0usize;
    for _ in 0..entries {
        if !directory
            .get(at..)
            .is_some_and(|rest| rest.starts_with(&[0x50, 0x4b, 0x01, 0x02]))
        {
            break;
        }
        let (Some(mut size), Some(name_len), Some(extra_len), Some(comment_len)) = (
            u32_at(directory, at + 24),
            u16_at(directory, at + 28),
            u16_at(directory, at + 30),
            u16_at(directory, at + 32),
        ) else {
            break;
        };
        let name_at = at + 46;
        let Some(name) = directory.get(name_at..name_at + name_len as usize) else {
            break;
        };
        // A size too big for 32 bits is in the ZIP64 extra field, first in it.
        if size == 0xffff_ffff {
            let extra = name_at + name_len as usize;
            let mut field = extra;
            while field + 4 <= extra + extra_len as usize {
                let (Some(id), Some(length)) =
                    (u16_at(directory, field), u16_at(directory, field + 2))
                else {
                    break;
                };
                if id == 1 {
                    size = u64_at(directory, field + 4).unwrap_or(size);
                    break;
                }
                field += 4 + length as usize;
            }
        }
        let name = String::from_utf8_lossy(name);
        if !name.ends_with('/') {
            count += 1;
            if files.len() < ZIP_LISTED {
                files.push((name.into_owned(), size));
            }
        }
        at = name_at + (name_len + extra_len + comment_len) as usize;
    }
    (files, count)
}

/// Saves a file to `path` on the grant its link opened with, reporting the bytes in so far
/// and the whole size. Written beside it under a temporary name first, so a broken download
/// never leaves a file that looks whole.
pub async fn save(
    token: &str,
    grant: Grant,
    path: &Path,
    stop: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<(), Failure> {
    let client = client()?;
    let mut grant = grant;
    let mut tries = 0;
    let mut response = loop {
        tries += 1;
        let response = client
            .get(format!("{ORIGIN}{}", grant.download))
            .header(header::COOKIE, &grant.cookie)
            .send()
            .await
            .map_err(|error| broken("save", &error))?;
        match status(&response) {
            Ok(()) => break response,
            // A grant starts a download only for a few minutes after the link opened, and the
            // save dialog may have been open longer: the link is opened again, once.
            Err(Failure::Gone) if tries == 1 => grant = claim(&client, token).await?,
            // Files is busy for a moment: three of this address's downloads are running.
            Err(Failure::Busy(wait)) if tries <= 5 && wait <= 10 => {
                tokio::time::sleep(Duration::from_secs(wait.max(1))).await;
            }
            Err(failure) => return Err(failure),
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Broken("Stopped.".into()));
        }
    };
    let cannot_write = |error: std::io::Error| {
        tracing::info!(target: "flexspeak::chat", kind = ?error.kind(), "a chat file couldn't be written");
        let why = crate::file_words::why(&error);
        Failure::Broken(format!("The file can't be saved there: {why}."))
    };
    let partial = partial_path(path);
    let mut file = std::fs::File::create(&partial).map_err(cannot_write)?;
    let written = async {
        let mut got = 0;
        let mut told = Instant::now();
        progress(0, grant.size);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| broken("save", &error))?
        {
            if stop.load(Ordering::Relaxed) {
                return Err(Failure::Broken("Stopped.".into()));
            }
            file.write_all(&chunk).map_err(cannot_write)?;
            got += chunk.len() as u64;
            if told.elapsed() >= Duration::from_millis(250) {
                told = Instant::now();
                progress(got, grant.size);
            }
        }
        if got != grant.size {
            return Err(Failure::Broken("The download broke off.".into()));
        }
        file.flush().map_err(cannot_write)?;
        Ok(())
    }
    .await;
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&partial, path).map_err(cannot_write));
    match &result {
        Ok(()) => tracing::info!(target: "flexspeak::chat", size = grant.size, "chat file saved"),
        Err(_) => {
            let _ = std::fs::remove_file(&partial);
        }
    }
    result
}

/// `report.pdf` is written as `report.pdf.part` until it is whole.
fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

/// The name to offer in the save dialog: the file's own, safe for any file system.
pub fn save_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let name = name.trim().trim_matches('.');
    if name.is_empty() {
        "file".into()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_abcde";
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    fn line(name: &str, size: &str) -> String {
        format!("{name} ({size}, kept until 15 Dec) {ORIGIN}/share#{TOKEN}")
    }

    /// A line for the `n`th file, named `name`, each with its own link.
    fn file(n: u8, name: &str) -> Shared {
        let token = format!(
            "{}{}{}",
            &TOKEN[..41],
            ALPHABET[usize::from(n / 64)] as char,
            ALPHABET[usize::from(n % 64)] as char
        );
        let name = if name.is_empty() { "x.png" } else { name };
        Shared::parse(&format!("{name} (2 KB) {ORIGIN}/share#{token}")).unwrap()
    }

    fn fetched(body: Body) -> Fetched {
        Fetched {
            name: "a.png".into(),
            size: 2048,
            expires_at: 0,
            body,
        }
    }

    fn picture() -> Body {
        Body::Image {
            thumbnail: Picture {
                width: 2,
                height: 1,
                rgba: vec![0; 8],
            },
            natural: (2, 1),
        }
    }

    fn grant(name: &str) -> Grant {
        Grant {
            name: name.into(),
            size: 10,
            expires_at: 0,
            download: "/api/v1/shares/x/download".into(),
            cookie: "a=b".into(),
        }
    }

    #[test]
    fn a_file_line_reads_back_into_its_parts() {
        assert_eq!(TOKEN.len(), 43);
        let shared = Shared::parse(&line("report (final).pdf", "812 KB")).unwrap();
        assert_eq!(shared.name, "report (final).pdf");
        assert_eq!(shared.size, "812 KB");
        assert_eq!(shared.until.as_deref(), Some("15 Dec"));
        assert_eq!(shared.token, TOKEN);
        assert_eq!(shared.link, format!("{ORIGIN}/share#{TOKEN}"));
        // As chat_files writes it.
        let expires = chrono::Local::now().timestamp() + 7 * 24 * 3600;
        let written =
            crate::chat_files::message("a.png", 2_048, &format!("{ORIGIN}/share#{TOKEN}"), expires);
        let shared = Shared::parse(&written).unwrap();
        assert_eq!(
            (shared.name.as_str(), shared.size.as_str(), shared.kind()),
            ("a.png", "2 KB", Kind::Image)
        );
        assert!(shared.until.is_some());
        // Without the day.
        let shared = Shared::parse(&format!("a.png (2 KB) {ORIGIN}/share#{TOKEN}")).unwrap();
        assert_eq!(shared.until, None);
    }

    #[test]
    fn only_lines_linking_to_files_become_cards() {
        // Another site, a link with no secret, a link said in passing, a size that isn't one.
        for text in [
            format!("a.png (2 KB) https://example.com/share#{TOKEN}"),
            format!("a.png (2 KB) {ORIGIN}/share#short"),
            format!("look at this {ORIGIN}/share#{TOKEN}"),
            format!("a.png (big) {ORIGIN}/share#{TOKEN}"),
            format!(" (2 KB) {ORIGIN}/share#{TOKEN}"),
            format!("a.png (2 KB) {ORIGIN}/share#{TOKEN}/x"),
        ] {
            assert!(Shared::parse(&text).is_none(), "{text}");
        }
        // The share page's own form of a link reads too.
        assert!(Shared::parse(&format!("a.png (2 KB) {ORIGIN}/share#token={TOKEN}")).is_some());
    }

    #[test]
    fn sizes_are_read_rounded_up() {
        assert_eq!(bytes_of("812 B"), Some(812));
        assert_eq!(bytes_of("812 KB"), Some(812_500));
        assert_eq!(bytes_of("12.3 MB"), Some(12_350_000));
        assert_eq!(bytes_of("4.1 GB"), Some(4_150_000_000));
        assert_eq!(bytes_of("12 parsecs"), None);
        assert_eq!(bytes_of("-1 KB"), None);
    }

    #[test]
    fn kinds_come_from_the_name() {
        assert_eq!(Kind::of("Photo.JPG"), Kind::Image);
        assert_eq!(Kind::of("README.md"), Kind::Markdown);
        assert_eq!(Kind::of("server.log"), Kind::Text(None));
        assert_eq!(Kind::of("main.rs"), Kind::Text(Some("rust")));
        assert_eq!(Kind::of("mods.zip"), Kind::Zip);
        assert_eq!(Kind::of("setup.exe"), Kind::Other);
        assert_eq!(Kind::of("noextension"), Kind::Other);
    }

    #[test]
    fn big_pictures_and_unknown_files_load_nothing() {
        let mut previews = Previews::default();
        let now = Instant::now();
        let big = Shared::parse(&line("huge.png", "20.0 MB")).unwrap();
        assert!(previews.seen(&big, now).is_empty());
        let other = Shared::parse(&line("setup.exe", "2 KB")).unwrap();
        assert!(previews.seen(&other, now).is_empty());
        assert!(previews.preview(TOKEN).is_none());
        // Nor does anything, offline.
        previews.offline = true;
        assert!(previews.seen(&file(0, "a.png"), now).is_empty());
    }

    #[test]
    fn previews_load_two_at_a_time_and_once_each() {
        let mut previews = Previews::default();
        let now = Instant::now();
        assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
        assert_eq!(previews.seen(&file(1, "1.png"), now).len(), 1);
        // Two are loading: the third waits, and seeing one again starts nothing.
        assert!(previews.seen(&file(2, "2.png"), now).is_empty());
        assert!(previews.seen(&file(0, "0.png"), now).is_empty());
        assert!(matches!(
            previews.preview(&file(2, "").token),
            Some(Preview::Queued)
        ));
        let next = previews.fetched(&file(0, "").token, Err(Failure::Gone), now);
        assert_eq!(
            next,
            vec![Job {
                token: file(2, "").token,
                kind: Kind::Image
            }]
        );
        assert!(matches!(
            previews.preview(&file(0, "").token),
            Some(Preview::Gone)
        ));
        assert!(previews.seen(&file(0, "0.png"), now + RETRY).is_empty());
    }

    #[test]
    fn a_failed_preview_is_tried_again_later_and_not_for_ever() {
        let mut previews = Previews::default();
        let mut now = Instant::now();
        let shared = file(0, "notes.txt");
        for _ in 0..ATTEMPTS {
            assert_eq!(previews.seen(&shared, now).len(), 1);
            let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
            // Not at once.
            assert!(previews.seen(&shared, now).is_empty());
            now += RETRY;
        }
        assert!(previews.seen(&shared, now).is_empty());
    }

    #[test]
    fn busy_files_holds_every_preview() {
        let mut previews = Previews::default();
        let now = Instant::now();
        assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
        assert!(
            previews
                .fetched(&file(0, "").token, Err(Failure::Busy(30)), now)
                .is_empty()
        );
        assert!(previews.seen(&file(1, "1.png"), now).is_empty());
        assert!(previews.due(now + Duration::from_secs(29)).is_empty());
        let jobs = previews.due(now + Duration::from_secs(30));
        let tokens: Vec<&str> = jobs.iter().map(|job| job.token.as_str()).collect();
        // The one turned away goes first, as what it was.
        assert_eq!(tokens, [file(0, "").token, file(1, "").token]);
        assert_eq!(jobs[0].kind, Kind::Image);
    }

    #[test]
    fn a_broken_preview_on_screen_tries_again_by_itself() {
        let mut previews = Previews::default();
        let mut now = Instant::now();
        let shared = file(0, "notes.txt");
        assert_eq!(previews.seen(&shared, now).len(), 1);
        for _ in 1..ATTEMPTS {
            let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
            assert!(
                previews
                    .due(now + RETRY - Duration::from_secs(1))
                    .is_empty()
            );
            now += RETRY;
            let jobs = previews.due(now);
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].kind, Kind::Text(None));
        }
        let _ = previews.fetched(&shared.token, Err(Failure::Broken("x".into())), now);
        assert!(previews.due(now + RETRY * 10).is_empty());
        assert!(matches!(
            previews.preview(&shared.token),
            Some(Preview::Failed(_))
        ));
    }

    #[test]
    fn previews_leave_claims_for_downloads() {
        let mut previews = Previews::default();
        let now = Instant::now();
        let mut started = 0;
        for n in 0..(CLAIMS as u8 + 5) {
            for job in previews.seen(&file(n, &format!("{n}.png")), now) {
                started += 1;
                let _ = previews.fetched(&job.token, Ok(fetched(Body::None)), now);
            }
        }
        assert_eq!(started, CLAIMS);
        assert!(
            previews
                .due(now + CLAIM_WINDOW - Duration::from_secs(1))
                .is_empty()
        );
        assert_eq!(previews.due(now + CLAIM_WINDOW).len(), AT_ONCE);
    }

    #[test]
    fn old_thumbnails_are_dropped_and_load_again_when_seen() {
        let mut previews = Previews::default();
        let mut now = Instant::now();
        let count = KEPT_PICTURES as u8 + 2;
        for n in 0..count {
            for job in previews.seen(&file(n, &format!("{n}.png")), now) {
                let _ = previews.fetched(&job.token, Ok(fetched(picture())), now);
            }
            // Past the claims, a while later.
            now += CLAIM_WINDOW;
        }
        assert!(previews.preview(&file(0, "").token).is_none());
        assert!(previews.preview(&file(1, "").token).is_none());
        assert!(matches!(
            previews.preview(&file(2, "").token),
            Some(Preview::Ready(_))
        ));
        assert_eq!(previews.seen(&file(0, "0.png"), now).len(), 1);
    }

    #[test]
    fn a_download_opens_the_link_asks_where_and_saves_once() {
        let mut previews = Previews::default();
        let now = Instant::now();
        let shared = file(0, "notes (1).txt");
        assert!(previews.download(&shared));
        // Pressed again while it is on its way: nothing more.
        assert!(!previews.download(&shared));
        // The dialog offers the file's own name, brackets and all.
        assert_eq!(
            previews
                .opened(&shared.token, Ok(grant("notes [1].txt")))
                .as_deref(),
            Some("notes [1].txt")
        );
        let (grant, stop) = previews
            .save_to(&shared.token, Some(PathBuf::from("notes [1].txt")))
            .unwrap();
        assert_eq!(grant.size, 10);
        previews.progress(&shared.token, 5, 10);
        assert_eq!(previews.download_of(&shared.token).unwrap().got, 5);
        let _ = previews.saved(&shared.token, Ok(()), now);
        assert!(matches!(
            previews.download_of(&shared.token).unwrap().state,
            Saving::Done
        ));
        assert!(!stop.load(Ordering::Relaxed));
        // Taken off the list.
        previews.stop(&shared.token);
        assert!(previews.download_of(&shared.token).is_none());
        // A link that no longer opens marks the card too.
        assert!(previews.download(&shared));
        assert!(previews.opened(&shared.token, Err(Failure::Gone)).is_none());
        assert!(matches!(
            previews.preview(&shared.token),
            Some(Preview::Gone)
        ));
    }

    #[test]
    fn stopping_a_download_tells_it_to_stop() {
        let mut previews = Previews::default();
        let shared = file(0, "a.bin");
        assert!(previews.download(&shared));
        let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
        let (_, stop) = previews
            .save_to(&shared.token, Some(PathBuf::from("a.bin")))
            .unwrap();
        // Previews wait behind it, one at a time.
        assert_eq!(previews.seen(&file(1, "1.png"), Instant::now()).len(), 1);
        assert!(previews.seen(&file(2, "2.png"), Instant::now()).is_empty());
        previews.stop(&shared.token);
        assert!(stop.load(Ordering::Relaxed));
        // A cancelled dialog takes it off the list.
        assert!(previews.download(&shared));
        let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
        assert!(previews.save_to(&shared.token, None).is_none());
        assert!(previews.download_of(&shared.token).is_none());
    }

    /// Also while the download still has the file open.
    #[test]
    fn a_download_given_up_as_the_app_ends_leaves_no_part_of_a_file() {
        let folder =
            std::env::temp_dir().join(format!("flexspeak-given-up-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.bin");
        let mut previews = Previews::default();
        let shared = file(0, "a.bin");
        assert!(previews.download(&shared));
        let _ = previews.opened(&shared.token, Ok(grant("a.bin")));
        let (_, stop) = previews.save_to(&shared.token, Some(path.clone())).unwrap();
        let open = std::fs::File::create(partial_path(&path)).unwrap();
        previews.give_up();
        assert!(stop.load(Ordering::Relaxed));
        drop(open);
        assert!(!partial_path(&path).exists());
        // One that is whole stays.
        std::fs::write(&path, b"whole").unwrap();
        let _ = previews.saved(&shared.token, Ok(()), Instant::now());
        previews.give_up();
        assert!(path.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn text_is_cut_at_its_last_whole_line_and_binary_is_not_text() {
        let Body::Text { text: shown, cut } = text(b"one\r\ntwo\r\nthr", true) else {
            panic!("text");
        };
        assert_eq!((shown.as_str(), cut), ("one\ntwo", true));
        // A character cut in half by the read.
        let Body::Text { text: shown, .. } = text("a\nä".as_bytes().split_last().unwrap().1, true)
        else {
            panic!("text");
        };
        assert_eq!(shown, "a");
        assert!(matches!(text(b"PK\x03\x04\0\0", false), Body::None));
        assert!(matches!(text(&[0xff, 0xfe, 0x41], false), Body::None));
        assert!(matches!(text(b"  \n", false), Body::None));
    }

    /// A zip as `zip` writes it, with `names` holding `size` bytes each.
    fn zip_of(names: &[&str], size: usize) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut out);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for name in names {
            if name.ends_with('/') {
                writer.add_directory(*name, options).unwrap();
            } else {
                writer.start_file(*name, options).unwrap();
                writer.write_all(&vec![b'x'; size]).unwrap();
            }
        }
        writer.finish().unwrap();
        out.into_inner()
    }

    #[test]
    fn a_zips_files_are_listed_from_its_end() {
        let names: Vec<String> = (0..12).map(|n| format!("mods/{n}.jar")).collect();
        let mut all = vec!["mods/"];
        all.extend(names.iter().map(String::as_str));
        let bytes = zip_of(&all, 100);
        let size = bytes.len() as u64;
        // Only the last bytes, as the preview reads them.
        let tail = &bytes[bytes.len() - 1200..];
        let end = zip_end(tail, size).unwrap();
        assert_eq!(end.entries, 13);
        let from = (end.offset - (size - tail.len() as u64)) as usize;
        let (files, count) = zip_files(&tail[from..from + end.size as usize], end.entries);
        assert_eq!(count, 12);
        assert_eq!(files.len(), ZIP_LISTED);
        assert_eq!(files[0], ("mods/0.jar".to_owned(), 100));
        // A directory too long to read whole still names its first files.
        let start = &tail[from..from + 600];
        assert_eq!(zip_files(start, end.entries).0, files);
        // An empty zip is its end record alone, as one sent in chat was.
        let empty = zip_of(&[], 0);
        assert_eq!(empty.len(), 22);
        let end = zip_end(&empty, 22).unwrap();
        assert_eq!((end.entries, end.size, end.offset), (0, 0, 0));
        // Not a zip at all.
        assert!(zip_end(b"just some text that is long enough to look at", 46).is_none());
    }

    #[test]
    fn a_zip64_end_points_to_its_own_record() {
        let mut bytes = zip_of(&["big.iso"], 3);
        // Keep the entries and the central directory, then write the ZIP64 records by hand.
        let end = zip_end(&bytes, bytes.len() as u64).unwrap();
        bytes.truncate((end.offset + end.size) as usize);
        let record = bytes.len() as u64;
        bytes.extend_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
        bytes.extend_from_slice(&44u64.to_le_bytes());
        bytes.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&end.size.to_le_bytes());
        bytes.extend_from_slice(&end.offset.to_le_bytes());
        bytes.extend_from_slice(&[0x50, 0x4b, 0x06, 0x07, 0, 0, 0, 0]);
        bytes.extend_from_slice(&record.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0xff; 12]);
        bytes.extend_from_slice(&[0, 0]);
        let size = bytes.len() as u64;
        let found = zip_end(&bytes, size).unwrap();
        assert_eq!(found, end);
        let directory = &bytes[found.offset as usize..(found.offset + found.size) as usize];
        assert_eq!(
            zip_files(directory, found.entries),
            (vec![("big.iso".to_owned(), 3)], 1)
        );
    }

    #[test]
    fn a_picture_is_decoded_small_and_keeps_its_own_size() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(1000, 500, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (picture, natural) = decode(&png, THUMBNAIL).unwrap();
        assert_eq!(
            (picture.width, picture.height, natural),
            (480, 240, (1000, 500))
        );
        assert_eq!(picture.rgba.len(), 480 * 240 * 4);
        let (picture, _) = decode(&png, FULL).unwrap();
        assert_eq!((picture.width, picture.height), (1000, 500));
        assert!(decode(b"not a picture", THUMBNAIL).is_none());
    }

    #[test]
    fn a_picture_too_big_to_decode_is_refused() {
        // A PNG header claiming 16,000 × 16,000 pixels: a gigabyte to decode.
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png[16..20].copy_from_slice(&16_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&16_000u32.to_be_bytes());
        assert!(decode(&png, THUMBNAIL).is_none());
    }

    #[test]
    fn save_names_are_safe_on_any_file_system() {
        assert_eq!(save_name("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(save_name(".."), "file");
        assert_eq!(
            partial_path(Path::new("x/report.pdf")),
            Path::new("x/report.pdf.part")
        );
    }

    #[test]
    fn a_grant_never_prints_its_secret() {
        let grant = Grant {
            download: "/api/v1/shares/secret-id/download".into(),
            cookie: "__Host-zf_share=secret".into(),
            ..grant("a")
        };
        let printed = format!("{grant:?}");
        assert!(!printed.contains("secret"), "{printed}");
    }

    #[test]
    fn a_file_line_is_a_card_after_teamspeak_and_the_saved_history() {
        let link = format!("{ORIGIN}/share#{TOKEN}");
        let expires = chrono::Local::now().timestamp() + 7 * 86_400;
        let line = crate::chat_files::message("raid notes [v2] (final).md", 2_000, &link, expires);
        // As it goes out, with each address in `[URL]` for TeamSpeak's own clients.
        let wire = crate::chat::outgoing(&line).expect("a line");
        assert!(wire.contains(&format!("[URL]{link}[/URL]")), "{wire}");
        // What every client keeps of it, as it came over the server or from the saved history.
        let mut chat = crate::chat::Chat::default();
        let kept = chat
            .add(
                crate::chat::Scope::Channel,
                crate::chat::Kind::Message,
                false,
                "Ines".into(),
                "Lobby".into(),
                &wire,
                "21:16".into(),
            )
            .text
            .clone();
        let shared = Shared::parse(&kept).expect("a card");
        assert_eq!(shared.name, "raid notes (v2) (final).md");
        assert_eq!(shared.token, TOKEN);
        assert_eq!(shared.kind(), Kind::Markdown);
        assert!(shared.until.is_some());
        // TeamSpeak 3 writes a typed link with the address as its label too.
        let ts3 = format!("notes.md (2 KB) [URL={link}]{link}[/URL]");
        assert!(Shared::parse(&crate::chat::plain(&ts3)).is_some());
    }

    /// Against the real Zirkumflex Files: `FLEXSPEAK_FILES_LINK` holds a file's share link
    /// (never printed). Loads its preview, then saves it whole, as Download does.
    #[test]
    #[ignore = "needs a live link in FLEXSPEAK_FILES_LINK"]
    fn a_real_link_previews_and_saves() {
        let link = std::env::var("FLEXSPEAK_FILES_LINK").expect("FLEXSPEAK_FILES_LINK");
        let token = link
            .rsplit(['#', '='])
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        assert_eq!(token.len(), 43, "not a share link");
        let kind = Kind::of(&std::env::var("FLEXSPEAK_FILES_NAME").unwrap_or_default());
        let fetched = crate::updater::block_on(async {
            fetch(Job {
                token: token.clone(),
                kind,
            })
            .await
            .map_err(|failure| failure.text())
        })
        .expect("preview");
        eprintln!(
            "preview: {} bytes, {:?}",
            fetched.size,
            match &fetched.body {
                Body::None => "nothing".to_owned(),
                Body::Image { natural, .. } => format!("picture {natural:?}"),
                Body::Text { text, cut } => format!("{} chars of text, cut {cut}", text.len()),
                Body::Zip { files, count } => format!("zip of {count}, {} listed", files.len()),
            }
        );
        if let Body::Image { natural, .. } = &fetched.body {
            let full = crate::updater::block_on(async {
                fetch_full(token.clone())
                    .await
                    .map_err(|failure| failure.text())
            })
            .expect("full picture");
            assert!(full.width > 0 && full.width <= natural.0 && full.height <= natural.1);
            eprintln!("full picture: {}x{}", full.width, full.height);
        }
        let grant = crate::updater::block_on(async {
            open(token.clone()).await.map_err(|failure| failure.text())
        })
        .expect("open");
        let folder = std::env::temp_dir().join(format!("flexspeak-live-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("saved");
        let stop = AtomicBool::new(false);
        crate::updater::block_on(async {
            save(&token, grant, &path, &stop, &|_, _| {})
                .await
                .map_err(|failure| failure.text())
        })
        .expect("save");
        let saved = std::fs::metadata(&path).unwrap().len();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(saved, fetched.size);
        eprintln!("saved {saved} bytes");
    }
}
