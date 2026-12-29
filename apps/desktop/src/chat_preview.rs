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

mod archives;
mod fetching;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub use fetching::{decode, fetch, fetch_full, open, save};
use fetching::{partial_path, save_name};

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
    /// Its line, to start over with. None once the file is gone.
    pub shared: Option<Shared>,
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
    pub shared: Shared,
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
            Err(_) => {
                self.attempts.insert(token.to_owned(), ATTEMPTS);
                Preview::Failed(Instant::now())
            }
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

    /// Whether a preview broke too often to be loaded again by itself.
    pub fn given_up(&self, token: &str) -> bool {
        matches!(self.entries.get(token), Some(Preview::Failed(_)))
            && self.attempts.get(token).copied().unwrap_or(0) >= ATTEMPTS
    }

    /// Loads a preview that was given up once more, because you asked. Returns the previews to
    /// start loading.
    pub fn again(&mut self, shared: &Shared, now: Instant) -> Vec<Job> {
        if !self.given_up(&shared.token) {
            return Vec::new();
        }
        self.attempts.remove(&shared.token);
        self.entries.insert(shared.token.clone(), Preview::Queued);
        self.waiting.push_back(Job {
            token: shared.token.clone(),
            kind: shared.kind(),
        });
        self.version += 1;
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
                shared: Some(shared.clone()),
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
                    download.shared = None;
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
                    if gone {
                        download.shared = None;
                    }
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
    pub fn open(&mut self, shared: &Shared) -> bool {
        let Some(Preview::Ready(ready)) = self.entries.get(&shared.token) else {
            return false;
        };
        let Shown::Image {
            thumbnail, natural, ..
        } = &ready.body
        else {
            return false;
        };
        self.viewer = Some(Viewer {
            shared: shared.clone(),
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
        if viewer.shared.token != token {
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

#[cfg(test)]
mod tests;
