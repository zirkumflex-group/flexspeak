//! Zips a folder dropped on the chat (#130), so it can go to Zirkumflex Files as one file.
//! `chat_files` decides when; this walks the folder and writes the zip.
//!
//! Files are cut into [`BLOCK`]s that several threads read and compress at once, while one
//! writes them in order. A folder of thousands of small files and one huge file both keep every
//! thread busy that way, and memory stays at a few blocks a thread whatever the folder holds.
//! The `zip` crate can't do this: it compresses a file on one thread, or holds it in memory
//! whole. So the zip's own records are written here ([`Archive`]); the tests read them back with
//! that crate. A block that doesn't shrink (video, pictures, other zips) is stored as it is after
//! a look at a few places in it. The threads run below normal priority, so a call, a stream or a game
//! goes first.

use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    },
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Datelike, Local, Timelike};
use flate2::{Compress, Compression, Crc, FlushCompress, Status};

use crate::file_words::why;

/// How much of a file is read and compressed in one go.
const BLOCK: usize = 1024 * 1024;
/// How far back deflate can point. A block gets this much of the file before it to point into,
/// so cutting a file up costs next to nothing in size.
const WINDOW: usize = 32 * 1024;
/// How much is tried at each of [`PROBES`] places in a block, to see whether it shrinks at all.
const PROBE: usize = 16 * 1024;
const PROBES: usize = 4;
/// The most threads that compress. Each brings its own buffers, and a disk gives no more.
const WORKERS: usize = 8;
/// From this size on, a file's record has room for 64-bit sizes: a little under 4 GiB, since
/// data that doesn't shrink grows by a few bytes a block.
const BIG: u64 = 4_000_000_000;
/// The largest value of a zip's 32-bit fields; it says the real one is in the 64-bit record.
const FULL: u32 = u32::MAX;

// ---- what is in the folder ----

/// What a folder holds: the files in it, at any depth, and their bytes together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub files: u64,
    pub bytes: u64,
}

/// One thing the zip gets.
#[derive(Debug)]
struct Found {
    path: PathBuf,
    /// Its path in the zip, from the folder on: `/` between the parts, and at the end of a
    /// folder's.
    name: String,
    /// A file's size as its folder lists it. The file itself may have grown since.
    size: u64,
    modified: Option<SystemTime>,
    /// Its Unix permissions and type; 0 elsewhere.
    mode: u32,
}

impl Found {
    fn is_folder(&self) -> bool {
        self.name.ends_with('/')
    }
}

/// Every file under a folder, a folder's own files before its subfolders', each by name, so the
/// first few a zip's preview shows are the ones at the top. Folders come up only when they are
/// empty. Links and junctions are left out: they can lead anywhere, back up as well.
struct Walk {
    /// Folders still to read, the next one last, with their paths in the zip.
    folders: Vec<(PathBuf, String)>,
    files: std::vec::IntoIter<Found>,
}

impl Walk {
    fn new(folder: &Path) -> Self {
        Self {
            folders: vec![(folder.to_owned(), String::new())],
            files: Vec::new().into_iter(),
        }
    }

    /// Reads one folder: its files are next, and its subfolders wait after them.
    fn read(&mut self, folder: &Path, inside: &str) -> io::Result<()> {
        let mut files = Vec::new();
        let mut folders = Vec::new();
        let mut empty = true;
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            empty = false;
            let kind = entry.file_type()?;
            // A backslash can be in a name on Unix, and would be a folder on Windows.
            let name = entry.file_name().to_string_lossy().replace('\\', "_");
            let name = format!("{inside}{name}");
            if kind.is_dir() {
                folders.push((entry.path(), name + "/"));
            } else if kind.is_file() {
                // On Windows this comes with the listing, without a look at the file.
                let meta = entry.metadata()?;
                files.push(Found {
                    path: entry.path(),
                    name,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                    mode: mode(&meta),
                });
            }
        }
        if empty && !inside.is_empty() {
            let meta = std::fs::metadata(folder)?;
            files.push(Found {
                path: folder.to_owned(),
                name: inside.to_owned(),
                size: 0,
                modified: meta.modified().ok(),
                mode: mode(&meta),
            });
        }
        files.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        folders.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        self.files = files.into_iter();
        self.folders.append(&mut folders);
        Ok(())
    }
}

impl Iterator for Walk {
    type Item = Result<Found, Failure>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(found) = self.files.next() {
                return Some(Ok(found));
            }
            let (folder, inside) = self.folders.pop()?;
            if let Err(error) = self.read(&folder, &inside) {
                return Some(Err(Failure::unreadable(&folder, &error)));
            }
        }
    }
}

#[cfg(unix)]
fn mode(meta: &std::fs::Metadata) -> u32 {
    std::os::unix::fs::MetadataExt::mode(meta)
}

#[cfg(not(unix))]
fn mode(_: &std::fs::Metadata) -> u32 {
    0
}

/// Counts what a folder holds, telling `on_progress` along the way. It stops early once there
/// is more than `most` bytes, and once nobody holds `wanted` any more: the folder was taken out
/// of the message box, so nobody hears the answer either.
pub fn count(
    folder: &Path,
    most: u64,
    wanted: &Weak<()>,
    on_progress: &dyn Fn(Count),
) -> Result<Count, Failure> {
    let mut count = Count::default();
    let mut paced = Paced::new();
    for found in Walk::new(folder) {
        let found = found?;
        if !found.is_folder() {
            count.files += 1;
            count.bytes = count.bytes.saturating_add(found.size);
        }
        if count.bytes > most || wanted.strong_count() == 0 {
            break;
        }
        if paced.due() {
            on_progress(count);
        }
    }
    Ok(count)
}

/// Lets something through a few times a second: progress worth drawing. Nothing at first, so
/// what is done at once shows no progress at all.
struct Paced(Instant);

impl Paced {
    fn new() -> Self {
        Self(Instant::now())
    }

    fn due(&mut self) -> bool {
        let due = self.0.elapsed() >= Duration::from_millis(250);
        if due {
            self.0 = Instant::now();
        }
        due
    }
}

// ---- the zip ----

/// A folder's zip, ready to send.
#[derive(Debug, Clone)]
pub struct Zipped {
    /// The zip, which has no other way in: it is gone from the disk with the last copy of this.
    pub file: Arc<File>,
    pub size: u64,
    /// What went into it.
    pub held: Count,
    /// How long it took, for the log.
    pub took: Duration,
}

/// Why there is no count, or no zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Taken off meanwhile.
    Stopped,
    /// What went wrong, in words fit to show, which can name a file; and its kind, for the log,
    /// which can't.
    Broke(String, io::ErrorKind),
}

impl Failure {
    fn unreadable(path: &Path, error: &io::Error) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str());
        Self::Broke(
            format!("{} can't be read: {}.", name.to_string_lossy(), why(error)),
            error.kind(),
        )
    }

    fn unwritable(error: &io::Error) -> Self {
        let words = match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                "There isn't enough room on this computer to zip it.".into()
            }
            _ => format!("The zip can't be written: {}.", why(error)),
        };
        Self::Broke(words, error.kind())
    }
}

/// Where zips are written: beside the app's settings and logs.
fn place() -> io::Result<PathBuf> {
    directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .map(|dirs| dirs.data_local_dir().join("zips"))
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// A new file in `place` that the system deletes once it is closed, however the app ends. Only
/// a power cut can leave one behind, so any others there are cleared first; one in use stays.
fn scratch(place: &Path) -> io::Result<File> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(place)?;
    for left in std::fs::read_dir(place)?.flatten() {
        let _ = std::fs::remove_file(left.path());
    }
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = place.join(format!("{}-{number}.zip", std::process::id()));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE,
        };
        // Temporary: a zip that fits in spare memory is never written out to the disk.
        options
            .share_mode(0)
            .attributes(FILE_ATTRIBUTE_TEMPORARY)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    // An open file without a name lasts until it is closed.
    #[cfg(unix)]
    let _ = std::fs::remove_file(&path);
    Ok(file)
}

/// Zips what `folder` holds now, on this thread and several more, all below normal priority from
/// here on. `on_progress` hears the bytes read so far a few times a second. It gives up once the
/// zip is over `most` bytes: the answer is then a zip that size, for the caller to turn away.
pub fn zip(
    folder: &Path,
    most: u64,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64),
) -> Result<Zipped, Failure> {
    step_back();
    let file = place()
        .and_then(|place| scratch(&place))
        .map_err(|error| Failure::unwritable(&error))?;
    let workers = std::thread::available_parallelism()
        .map_or(1, |cores| cores.get() / 2)
        .clamp(1, WORKERS);
    zip_into(file, folder, most, workers, cancel, on_progress)
}

fn zip_into(
    file: File,
    folder: &Path,
    most: u64,
    workers: usize,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64),
) -> Result<Zipped, Failure> {
    let (jobs, queue) = channel::<Job>();
    let queue = Mutex::new(queue);
    std::thread::scope(|scope| {
        let started = (0..workers)
            .filter(|_| {
                std::thread::Builder::new()
                    .name("flexspeak-zip".into())
                    .spawn_scoped(scope, || {
                        step_back();
                        work(&queue);
                    })
                    .is_ok()
            })
            .count();
        if started == 0 {
            return Err(Failure::Broke(
                "The app couldn't start zipping it. Try again.".into(),
                io::ErrorKind::Other,
            ));
        }
        // The workers end once `jobs` is dropped with the line, however this ends.
        let mut line = Line {
            jobs,
            parts: VecDeque::new(),
            busy: 0,
            most_busy: started * 2,
            zip: Archive::new(file),
            open: None,
            held: Count::default(),
            cancel,
            on_progress,
            paced: Paced::new(),
            started: Instant::now(),
        };
        for found in Walk::new(folder) {
            if line.zip.at > most {
                break;
            }
            line.add(found?)?;
        }
        line.finish()
    })
}

/// Lets everything else on this computer go first, until this thread ends.
fn step_back() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // Safety: it changes only the calling thread's priority.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
    #[cfg(target_os = "macos")]
    // Safety: it changes only the calling thread's scheduling class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// Something for a worker to read and compress, and where its answer goes.
struct Job {
    what: What,
    done: SyncSender<io::Result<Piece>>,
}

enum What {
    /// A file expected to fit in one block.
    Whole(PathBuf),
    /// Part of a bigger one.
    Block {
        file: Arc<File>,
        at: u64,
        length: usize,
        last: bool,
    },
}

/// A block as the zip holds it.
struct Piece {
    data: Vec<u8>,
    /// Whether `data` is deflated. Only a whole file can be stored outright.
    deflated: bool,
    crc: Crc,
    size: u64,
    /// A file that was to fit in one block and no longer does; nothing else here counts then.
    grown: Option<File>,
}

fn work(queue: &Mutex<Receiver<Job>>) {
    let mut press = Press::default();
    loop {
        let job = queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .recv();
        let Ok(job) = job else {
            return;
        };
        let piece = match job.what {
            What::Whole(path) => press.whole(&path),
            What::Block {
                file,
                at,
                length,
                last,
            } => press.block(&file, at, length, last),
        };
        // Nobody waits for it once the zip was given up.
        let _ = job.done.send(piece);
    }
}

/// One thread's compressors and the buffer it reads into, used again for every block.
struct Press {
    raw: Vec<u8>,
    deflate: Compress,
    probe: Compress,
}

impl Default for Press {
    fn default() -> Self {
        Self {
            raw: Vec::new(),
            deflate: Compress::new(Compression::default(), false),
            probe: Compress::new(Compression::fast(), false),
        }
    }
}

impl Press {
    /// Reads and compresses a small file. One that shrinks by nothing is stored.
    fn whole(&mut self, path: &Path) -> io::Result<Piece> {
        let mut file = File::open(path)?;
        self.raw.clear();
        (&mut file)
            .take(BLOCK as u64 + 1)
            .read_to_end(&mut self.raw)?;
        let grown = (self.raw.len() > BLOCK).then_some(file);
        let mut data = Vec::new();
        let deflated = grown.is_none() && self.deflate(0, true, &mut data);
        if grown.is_none() && !deflated {
            data.extend_from_slice(&self.raw);
        }
        Ok(self.piece(0, data, deflated, grown))
    }

    /// Reads and compresses part of a file. Every part ends on a whole byte, so they follow each
    /// other as one deflate stream.
    fn block(&mut self, file: &File, at: u64, length: usize, last: bool) -> io::Result<Piece> {
        let before = at.min(WINDOW as u64);
        self.raw.resize(before as usize + length, 0);
        read_at(file, &mut self.raw, at - before)?;
        let before = before as usize;
        let mut data = Vec::new();
        if !self.deflate(before, last, &mut data) {
            store(&self.raw[before..], last, &mut data);
        }
        Ok(self.piece(before, data, true, None))
    }

    /// What was read, from `before` on, as `data` holds it.
    fn piece(&self, before: usize, data: Vec<u8>, deflated: bool, grown: Option<File>) -> Piece {
        let raw = &self.raw[before..];
        let mut crc = Crc::new();
        crc.update(raw);
        Piece {
            data,
            deflated,
            crc,
            size: raw.len() as u64,
            grown,
        }
    }

    /// Deflates what was read into `data`, from `before` on, with what is ahead of that to point
    /// into; false, with `data` empty, when it saves nothing.
    fn deflate(&mut self, before: usize, last: bool, data: &mut Vec<u8>) -> bool {
        let (window, raw) = self.raw.split_at(before);
        // Trying a little of a big block costs next to nothing beside compressing it all in vain.
        // One place that shrinks is enough: a file can hold pictures and text.
        if raw.len() > PROBE * PROBES * 2 {
            let shrinks = raw.chunks(raw.len().div_ceil(PROBES)).any(|part| {
                let sample = &part[..PROBE.min(part.len())];
                run(&mut self.probe, &[], sample, FlushCompress::Finish, data);
                let shrank = data.len() < sample.len() / 100 * 98;
                data.clear();
                shrank
            });
            if !shrinks {
                return false;
            }
        }
        let flush = if last {
            FlushCompress::Finish
        } else {
            FlushCompress::Sync
        };
        run(&mut self.deflate, window, raw, flush, data);
        let shrank = data.len() < raw.len();
        if !shrank {
            data.clear();
        }
        shrank
    }
}

/// Runs `input`, which follows `window`, through a compressor from its start, to the end of the
/// stream or, with [`FlushCompress::Sync`], to a whole byte.
fn run(
    compress: &mut Compress,
    window: &[u8],
    input: &[u8],
    flush: FlushCompress,
    output: &mut Vec<u8>,
) {
    compress.reset();
    if !window.is_empty() {
        // Without it the block only comes out larger.
        let _ = compress.set_dictionary(window);
    }
    output.reserve(input.len() / 2 + 1024);
    loop {
        let from = compress.total_in() as usize;
        // It fails only when called out of order, which the reset rules out.
        let status = compress.compress_vec(&input[from..], output, flush);
        debug_assert!(status.is_ok());
        // Room to spare means it had nothing more to write.
        let done = match flush {
            FlushCompress::Finish => matches!(status, Ok(Status::StreamEnd) | Err(_)),
            _ => {
                compress.total_in() as usize == input.len() && output.len() < output.capacity()
                    || status.is_err()
            }
        };
        if done {
            return;
        }
        output.reserve(input.len() / 4 + 1024);
    }
}

/// Writes bytes as they are into a deflate stream: runs of up to 65,535, each led by whether it
/// is the last and its length twice, the second time inverted.
fn store(raw: &[u8], last: bool, data: &mut Vec<u8>) {
    let runs = raw.len().div_ceil(0xffff);
    data.reserve(raw.len() + runs * 5);
    for (n, part) in raw.chunks(0xffff).enumerate() {
        let length = part.len() as u16;
        data.push(u8::from(last && n + 1 == runs));
        data.extend_from_slice(&length.to_le_bytes());
        data.extend_from_slice(&(!length).to_le_bytes());
        data.extend_from_slice(part);
    }
}

/// Fills `buffer` from `at` on, whoever else reads the same file.
fn read_at(file: &File, buffer: &mut [u8], at: u64) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_exact_at(file, buffer, at);
    #[cfg(windows)]
    {
        let mut filled = 0;
        while filled < buffer.len() {
            let from = at + filled as u64;
            match std::os::windows::fs::FileExt::seek_read(file, &mut buffer[filled..], from) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(read) => filled += read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// What goes into the zip next, in order, while the workers are ahead with it.
enum Part {
    Folder(Found),
    Whole(Found, Receiver<io::Result<Piece>>),
    /// A bigger file starts; its blocks follow, then its end.
    Start(Found, u64),
    Block(Receiver<io::Result<Piece>>),
    End,
}

/// Hands the folder's files to the workers and writes what they return, in order.
struct Line<'a> {
    jobs: Sender<Job>,
    parts: VecDeque<Part>,
    /// The parts a worker has, or that wait to be written: `most_busy` at once, so memory holds
    /// that many blocks at most.
    busy: usize,
    most_busy: usize,
    zip: Archive<File>,
    /// The bigger file being written.
    open: Option<(Found, Open)>,
    held: Count,
    cancel: &'a AtomicBool,
    on_progress: &'a dyn Fn(u64),
    paced: Paced,
    started: Instant,
}

impl Line<'_> {
    fn add(&mut self, found: Found) -> Result<(), Failure> {
        if found.is_folder() {
            self.parts.push_back(Part::Folder(found));
            // Nobody works on it, but a folder of nothing else shouldn't pile up.
            if self.busy == 0 {
                self.write()?;
            }
            return Ok(());
        }
        if found.size <= BLOCK as u64 {
            let piece = self.ask(What::Whole(found.path.clone()))?;
            self.parts.push_back(Part::Whole(found, piece));
            return Ok(());
        }
        let unreadable = |error| Failure::unreadable(&found.path, &error);
        let file = File::open(&found.path).map_err(unreadable)?;
        // The folder's listing can be behind; the open file knows.
        let size = file.metadata().map_err(unreadable)?.len();
        let file = Arc::new(file);
        self.parts.push_back(Part::Start(found, size));
        let mut at = 0;
        loop {
            let length = (size - at).min(BLOCK as u64);
            let last = at + length == size;
            let piece = self.ask(What::Block {
                file: file.clone(),
                at,
                length: length as usize,
                last,
            })?;
            self.parts.push_back(Part::Block(piece));
            at += length;
            if last {
                break;
            }
        }
        self.parts.push_back(Part::End);
        Ok(())
    }

    /// Gives the workers something to do, once there is room for what comes back.
    fn ask(&mut self, what: What) -> Result<Receiver<io::Result<Piece>>, Failure> {
        while self.busy >= self.most_busy {
            self.write()?;
        }
        let (done, piece) = sync_channel(1);
        // The workers listen for as long as `jobs` is there.
        let _ = self.jobs.send(Job { what, done });
        self.busy += 1;
        Ok(piece)
    }

    /// Writes the next part, waiting for its worker.
    fn write(&mut self) -> Result<(), Failure> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Failure::Stopped);
        }
        let full = |error: io::Error| Failure::unwritable(&error);
        match self.parts.pop_front() {
            Some(Part::Folder(found)) => self.zip.whole(&found, false, 0, 0, &[]).map_err(full)?,
            Some(Part::Whole(found, piece)) => {
                let piece = self.take(&piece, &found)?;
                if let Some(file) = piece.grown {
                    return self.grown(found, &file);
                }
                self.zip
                    .whole(
                        &found,
                        piece.deflated,
                        piece.crc.sum(),
                        piece.size,
                        &piece.data,
                    )
                    .map_err(full)?;
                self.held.files += 1;
                self.wrote(piece.size);
            }
            Some(Part::Start(found, size)) => {
                let open = self.zip.start(&found, size).map_err(full)?;
                self.open = Some((found, open));
            }
            Some(Part::Block(piece)) => {
                // Start came before it.
                if let Some((found, mut open)) = self.open.take() {
                    let piece = self.take(&piece, &found)?;
                    self.zip.append(&mut open, &piece).map_err(full)?;
                    self.open = Some((found, open));
                    self.wrote(piece.size);
                }
            }
            Some(Part::End) => {
                if let Some((found, open)) = self.open.take() {
                    self.zip.end(&found, open).map_err(full)?;
                    self.held.files += 1;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// Waits for a worker's answer about `found`.
    fn take(
        &mut self,
        piece: &Receiver<io::Result<Piece>>,
        found: &Found,
    ) -> Result<Piece, Failure> {
        self.busy -= 1;
        piece
            .recv()
            // The worker went down with it.
            .unwrap_or_else(|_| Err(io::ErrorKind::Other.into()))
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => Failure::Broke(
                    "A file in it changed while it was being zipped. Try again.".into(),
                    error.kind(),
                ),
                _ => Failure::unreadable(&found.path, &error),
            })
    }

    /// Writes a file that was listed as small and isn't, here rather than by the workers: they
    /// are ahead with what comes after it, and it happens to a log or a download at most.
    fn grown(&mut self, found: Found, file: &File) -> Result<(), Failure> {
        let unreadable = |error| Failure::unreadable(&found.path, &error);
        let full = |error: io::Error| Failure::unwritable(&error);
        let size = file.metadata().map_err(unreadable)?.len();
        let mut press = Press::default();
        let mut open = self.zip.start(&found, size).map_err(full)?;
        let mut at = 0;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Stopped);
            }
            let length = (size - at).min(BLOCK as u64);
            let last = at + length == size;
            let piece = press
                .block(file, at, length as usize, last)
                .map_err(unreadable)?;
            self.zip.append(&mut open, &piece).map_err(full)?;
            self.wrote(length);
            at += length;
            if last {
                break;
            }
        }
        self.zip.end(&found, open).map_err(full)?;
        self.held.files += 1;
        Ok(())
    }

    fn wrote(&mut self, bytes: u64) {
        self.held.bytes += bytes;
        if self.paced.due() {
            (self.on_progress)(self.held.bytes);
        }
    }

    fn finish(mut self) -> Result<Zipped, Failure> {
        while !self.parts.is_empty() {
            self.write()?;
        }
        let (file, size) = self
            .zip
            .finish()
            .map_err(|error| Failure::unwritable(&error))?;
        Ok(Zipped {
            file: Arc::new(file),
            size,
            held: self.held,
            took: self.started.elapsed(),
        })
    }
}

// ---- the zip's records ----

/// Writes a zip: each file behind a header of its own, then the directory that lists them all.
/// Sizes and places past 4 GB, and more than 65,535 files, go in the ZIP64 records.
struct Archive<W: Write + Seek> {
    out: BufWriter<W>,
    /// How much is written, and so where the next thing goes.
    at: u64,
    directory: Vec<u8>,
    entries: u64,
}

/// A file being written block by block. Its header says how it came out only once it's done.
struct Open {
    /// Where its header is.
    header: u64,
    big: bool,
    crc: Crc,
    size: u64,
    packed: u64,
}

/// What a file's two records both say of it.
struct Record<'a> {
    found: &'a Found,
    deflated: bool,
    crc: u32,
    size: u64,
    packed: u64,
}

impl Record<'_> {
    /// The part the header and the directory share, from the version it takes to read the file
    /// to the length of its name. `big` leaves both sizes to the 64-bit field, and `wide` says
    /// there is one.
    fn shared(&self, big: bool, wide: bool) -> io::Result<Vec<u8>> {
        let name = u16::try_from(self.found.name.len())
            .map_err(|_| io::Error::other("a file's path is too long for a zip"))?;
        let (time, date) = dos_time(self.found.modified);
        let sizes = if big {
            [FULL; 2]
        } else {
            [self.packed as u32, self.size as u32]
        };
        let mut bytes = Vec::with_capacity(24);
        bytes.extend_from_slice(&if wide { 45u16 } else { 20 }.to_le_bytes());
        bytes.extend_from_slice(&0x0800u16.to_le_bytes()); // the name is UTF-8
        bytes.extend_from_slice(&if self.deflated { 8u16 } else { 0 }.to_le_bytes());
        bytes.extend_from_slice(&time.to_le_bytes());
        bytes.extend_from_slice(&date.to_le_bytes());
        bytes.extend_from_slice(&self.crc.to_le_bytes());
        bytes.extend_from_slice(&sizes[0].to_le_bytes());
        bytes.extend_from_slice(&sizes[1].to_le_bytes());
        bytes.extend_from_slice(&name.to_le_bytes());
        Ok(bytes)
    }

    /// The header ahead of the file's data.
    fn header(&self, big: bool) -> io::Result<Vec<u8>> {
        let mut bytes = b"PK\x03\x04".to_vec();
        bytes.extend_from_slice(&self.shared(big, big)?);
        let extra = if big {
            extra(&[self.size, self.packed])
        } else {
            Vec::new()
        };
        bytes.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        bytes.extend_from_slice(self.found.name.as_bytes());
        bytes.extend_from_slice(&extra);
        Ok(bytes)
    }

    /// Its line in the directory, for a header at `at`.
    fn line(&self, big: bool, at: u64) -> io::Result<Vec<u8>> {
        let far = at >= u64::from(FULL);
        let mut wide = Vec::new();
        if big {
            wide.extend([self.size, self.packed]);
        }
        if far {
            wide.push(at);
        }
        let extra = if wide.is_empty() {
            Vec::new()
        } else {
            extra(&wide)
        };
        let mut bytes = b"PK\x01\x02".to_vec();
        // Written as ZIP 4.5, on Unix where it has permissions to say.
        bytes.extend_from_slice(&[45, if self.found.mode == 0 { 0 } else { 3 }]);
        bytes.extend_from_slice(&self.shared(big, big || far)?);
        bytes.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&[0; 6]); // no comment, on this disk, nothing said of its kind
        let folder = u32::from(self.found.is_folder()) << 4;
        bytes.extend_from_slice(&((self.found.mode << 16) | folder).to_le_bytes());
        bytes.extend_from_slice(&if far { FULL } else { at as u32 }.to_le_bytes());
        bytes.extend_from_slice(self.found.name.as_bytes());
        bytes.extend_from_slice(&extra);
        Ok(bytes)
    }
}

/// The 64-bit field that follows a name.
fn extra(values: &[u64]) -> Vec<u8> {
    let mut bytes = vec![1, 0];
    bytes.extend_from_slice(&(values.len() as u16 * 8).to_le_bytes());
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// A time as zips keep it: this computer's, to two seconds, from 1980 to 2107.
fn dos_time(time: Option<SystemTime>) -> (u16, u16) {
    let Some(time) = time
        .map(DateTime::<Local>::from)
        .filter(|time| (1980..=2107).contains(&time.year()))
    else {
        return (0, (1 << 5) | 1);
    };
    let clock = (time.hour() << 11) | (time.minute() << 5) | (time.second() / 2);
    let day = ((time.year() as u32 - 1980) << 9) | (time.month() << 5) | time.day();
    (clock as u16, day as u16)
}

impl<W: Write + Seek> Archive<W> {
    fn new(out: W) -> Self {
        Self {
            out: BufWriter::with_capacity(BLOCK, out),
            at: 0,
            directory: Vec::new(),
            entries: 0,
        }
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }

    /// Writes a file that is all here, or an empty folder.
    fn whole(
        &mut self,
        found: &Found,
        deflated: bool,
        crc: u32,
        size: u64,
        data: &[u8],
    ) -> io::Result<()> {
        let record = Record {
            found,
            deflated,
            crc,
            size,
            packed: data.len() as u64,
        };
        let line = record.line(false, self.at)?;
        self.put(&record.header(false)?)?;
        self.put(data)?;
        self.directory.extend_from_slice(&line);
        self.entries += 1;
        Ok(())
    }

    /// Starts a file of `size` bytes whose blocks follow.
    fn start(&mut self, found: &Found, size: u64) -> io::Result<Open> {
        let open = Open {
            header: self.at,
            big: size >= BIG,
            crc: Crc::new(),
            size: 0,
            packed: 0,
        };
        let header = Self::record(found, &open).header(open.big)?;
        self.put(&header)?;
        Ok(open)
    }

    fn record<'a>(found: &'a Found, open: &Open) -> Record<'a> {
        Record {
            found,
            deflated: true,
            crc: open.crc.sum(),
            size: open.size,
            packed: open.packed,
        }
    }

    fn append(&mut self, open: &mut Open, piece: &Piece) -> io::Result<()> {
        self.put(&piece.data)?;
        open.crc.combine(&piece.crc);
        open.size += piece.size;
        open.packed += piece.data.len() as u64;
        Ok(())
    }

    /// Ends the file: its header is written over, now that its sizes are known.
    fn end(&mut self, found: &Found, open: Open) -> io::Result<()> {
        let record = Self::record(found, &open);
        self.out.seek(SeekFrom::Start(open.header))?;
        self.out.write_all(&record.header(open.big)?)?;
        self.out.seek(SeekFrom::Start(self.at))?;
        self.directory
            .extend_from_slice(&record.line(open.big, open.header)?);
        self.entries += 1;
        Ok(())
    }

    /// Writes the directory; returns the file and its size.
    fn finish(mut self) -> io::Result<(W, u64)> {
        let start = self.at;
        let directory = std::mem::take(&mut self.directory);
        self.put(&directory)?;
        let size = directory.len() as u64;
        let end = self.at;
        let entries = u16::try_from(self.entries).unwrap_or(u16::MAX);
        let small = |value: u64| u32::try_from(value).unwrap_or(FULL);
        if entries == u16::MAX || small(start) == FULL || small(size) == FULL {
            let mut wide = b"PK\x06\x06".to_vec();
            wide.extend_from_slice(&44u64.to_le_bytes()); // the length of the rest
            wide.extend_from_slice(&[45, 0, 45, 0]);
            wide.extend_from_slice(&[0; 8]); // all on one disk
            for value in [self.entries, self.entries, size, start] {
                wide.extend_from_slice(&value.to_le_bytes());
            }
            wide.extend_from_slice(b"PK\x06\x07\0\0\0\0");
            wide.extend_from_slice(&end.to_le_bytes());
            wide.extend_from_slice(&1u32.to_le_bytes());
            self.put(&wide)?;
        }
        let mut last = b"PK\x05\x06\0\0\0\0".to_vec();
        last.extend_from_slice(&entries.to_le_bytes());
        last.extend_from_slice(&entries.to_le_bytes());
        last.extend_from_slice(&small(size).to_le_bytes());
        last.extend_from_slice(&small(start).to_le_bytes());
        last.extend_from_slice(&[0; 2]);
        self.put(&last)?;
        let size = self.at;
        let file = self
            .out
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?;
        Ok((file, size))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A folder of its own for one test, removed with it, and so is the one beside it that
    /// [`zipped`] writes to.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("flexspeak-zip-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn scratch(&self) -> PathBuf {
            self.0.with_extension("scratch")
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            let _ = std::fs::remove_dir_all(self.scratch());
        }
    }

    /// Bytes that don't compress.
    fn noise(length: usize) -> Vec<u8> {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        })
        .flatten()
        .take(length)
        .collect()
    }

    /// Bytes that do, and differ from place to place.
    fn words(length: usize) -> Vec<u8> {
        (0u32..)
            .flat_map(|n| format!("line {n} of the raid log, pull {}\n", n / 7).into_bytes())
            .take(length)
            .collect()
    }

    fn zipped(folder: &Folder, most: u64) -> Result<Zipped, Failure> {
        let file = scratch(&folder.scratch()).unwrap();
        zip_into(file, &folder.0, most, 3, &AtomicBool::new(false), &|_| {})
    }

    /// What the `zip` crate finds in it: names and contents, each checked against its CRC.
    fn read(zipped: &Zipped) -> Vec<(String, Vec<u8>)> {
        let mut file = &*zipped.file;
        assert_eq!(file.metadata().unwrap().len(), zipped.size);
        file.rewind().unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        (0..archive.len())
            .map(|n| {
                let mut entry = archive.by_index(n).unwrap();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                assert_eq!(entry.size(), bytes.len() as u64);
                (entry.name().unwrap().into_owned(), bytes)
            })
            .collect()
    }

    #[test]
    fn a_folder_comes_back_out_of_its_zip_as_it_was() {
        let folder = Folder::new("whole");
        // Text and noise mixed in one file: some blocks deflate, others are stored.
        let mut mixed = words(BLOCK + 10);
        mixed.extend(noise(2 * BLOCK));
        mixed.extend(words(BLOCK / 2));
        let files = [
            ("Größe 名.txt", words(5_000)),
            ("a.bin", noise(700)),
            ("b.empty", Vec::new()),
            ("c.exact", words(BLOCK)),
            ("d.over", words(BLOCK + 1)),
            ("e.twice", noise(2 * BLOCK)),
            ("f.mixed", mixed),
            ("sub/deep/z.txt", b"deep".to_vec()),
            ("sub/y.txt", b"not so deep".to_vec()),
        ];
        for (name, bytes) in &files {
            folder.write(name, bytes);
        }
        std::fs::create_dir_all(folder.0.join("sub/nothing")).unwrap();

        let zipped = zipped(&folder, u64::MAX).unwrap();
        let bytes: u64 = files.iter().map(|(_, bytes)| bytes.len() as u64).sum();
        assert_eq!(zipped.held, Count { files: 9, bytes });
        assert!(zipped.size < bytes, "{} of {bytes}", zipped.size);
        let out = read(&zipped);
        let names: Vec<&str> = out.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Größe 名.txt",
                "a.bin",
                "b.empty",
                "c.exact",
                "d.over",
                "e.twice",
                "f.mixed",
                "sub/y.txt",
                "sub/deep/z.txt",
                "sub/nothing/",
            ],
            "a folder's files first, by name, and no path above it"
        );
        for (name, bytes) in &files {
            let (_, found) = out.iter().find(|(out, _)| out == name).unwrap();
            assert!(found == bytes, "{name} differs");
        }
    }

    #[test]
    fn a_folder_is_counted_and_its_links_are_left_out() {
        let folder = Folder::new("count");
        folder.write("a.txt", &[1; 300]);
        folder.write("sub/b.txt", &[2; 50]);
        let outside = Folder::new("outside");
        outside.write("secret.txt", &[3; 9]);
        #[cfg(windows)]
        let linked = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(folder.0.join("junction"))
            .arg(&outside.0)
            .output()
            .is_ok_and(|output| output.status.success());
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside.0, folder.0.join("junction")).is_ok();
        assert!(linked, "the test makes a link");

        let held = Arc::new(());
        let wanted = Arc::downgrade(&held);
        let whole = Count {
            files: 2,
            bytes: 350,
        };
        assert_eq!(count(&folder.0, 1000, &wanted, &|_| {}), Ok(whole));
        assert_eq!(zipped(&folder, u64::MAX).unwrap().held, whole);

        // Over the limit, the rest isn't looked at; taken out of the box, neither.
        let over = count(&folder.0, 299, &wanted, &|_| {}).unwrap();
        assert_eq!(over.files, 1);
        drop(held);
        let dropped = count(&folder.0, 1000, &wanted, &|_| {}).unwrap();
        assert_eq!(dropped.files, 1);

        let gone = count(&folder.0.join("gone"), 1000, &wanted, &|_| {});
        assert!(
            matches!(&gone, Err(Failure::Broke(why, io::ErrorKind::NotFound)) if why.starts_with("gone can't be read")),
            "{gone:?}"
        );
    }

    #[test]
    fn a_file_bigger_than_its_folder_said_is_zipped_whole() {
        let folder = Folder::new("grown");
        let bytes = words(2 * BLOCK + 5);
        folder.write("log.txt", &bytes);
        let (jobs, queue) = channel::<Job>();
        let queue = Mutex::new(queue);
        let zipped = std::thread::scope(|scope| {
            scope.spawn(|| work(&queue));
            let cancel = AtomicBool::new(false);
            let mut line = Line {
                jobs,
                parts: VecDeque::new(),
                busy: 0,
                most_busy: 2,
                zip: Archive::new(scratch(&folder.scratch()).unwrap()),
                open: None,
                held: Count::default(),
                cancel: &cancel,
                on_progress: &|_| {},
                paced: Paced::new(),
                started: Instant::now(),
            };
            let mut found = Walk::new(&folder.0).next().unwrap().unwrap();
            found.size = 12;
            line.add(found).unwrap();
            line.finish().unwrap()
        });
        assert_eq!(zipped.held.bytes, bytes.len() as u64);
        assert!(read(&zipped) == [("log.txt".to_owned(), bytes)]);
    }

    #[test]
    fn zipping_stops_when_told_and_past_the_limit() {
        let folder = Folder::new("stop");
        for n in 0..40 {
            folder.write(&format!("{n:02}.bin"), &noise(200_000));
        }
        let cancel = AtomicBool::new(true);
        let stopped = zip_into(
            scratch(&folder.scratch()).unwrap(),
            &folder.0,
            u64::MAX,
            2,
            &cancel,
            &|_| {},
        );
        assert_eq!(stopped.unwrap_err(), Failure::Stopped);

        let over = zipped(&folder, 1_000_000).unwrap();
        assert!(over.size > 1_000_000 && over.size < 3_000_000);
    }

    #[test]
    fn the_zip_is_gone_once_nobody_holds_it() {
        let place = Folder::new("gone");
        std::fs::write(place.0.join("left-by-a-power-cut.zip"), b"PK").unwrap();
        let mut file = scratch(&place.0).unwrap();
        file.write_all(b"held").unwrap();
        // A second one leaves the first alone, which is still in use.
        let second = scratch(&place.0).unwrap();
        file.rewind().unwrap();
        let mut held = String::new();
        file.read_to_string(&mut held).unwrap();
        assert_eq!(held, "held");
        drop((file, second));
        assert_eq!(std::fs::read_dir(&place.0).unwrap().count(), 0);
    }

    /// More files than a plain zip can count, and sizes past 32 bits, as other programs read
    /// them.
    #[test]
    fn a_zip_past_the_old_limits_uses_the_64_bit_records() {
        let found = |name: String| Found {
            path: PathBuf::new(),
            name,
            size: 0,
            modified: None,
            mode: 0,
        };
        let mut zip = Archive::new(Cursor::new(Vec::new()));
        for n in 0..70_000 {
            zip.whole(&found(format!("{n}")), false, 0, 0, &[]).unwrap();
        }
        let (bytes, size) = zip.finish().unwrap();
        assert_eq!(bytes.get_ref().len() as u64, size);
        let archive = zip::ZipArchive::new(bytes).unwrap();
        assert_eq!(archive.len(), 70_000);

        // A file listed as big keeps its sizes in the 64-bit field, however small it is.
        let mut zip = Archive::new(Cursor::new(Vec::new()));
        let big = found("big.bin".into());
        let mut open = zip.start(&big, BIG).unwrap();
        let mut press = Press {
            raw: words(9_000),
            ..Press::default()
        };
        let mut data = Vec::new();
        assert!(press.deflate(0, true, &mut data));
        let piece = press.piece(0, data, true, None);
        zip.append(&mut open, &piece).unwrap();
        zip.end(&big, open).unwrap();
        let (bytes, _) = zip.finish().unwrap();
        let mut archive = zip::ZipArchive::new(bytes).unwrap();
        let mut out = Vec::new();
        archive.by_index(0).unwrap().read_to_end(&mut out).unwrap();
        assert!(out == words(9_000));

        // A header past 4 GB is found through the same field.
        let far = 5_000_000_000;
        let record = Record {
            found: &big,
            deflated: false,
            crc: 0,
            size: 6_000_000_000,
            packed: 6_000_000_001,
        };
        let line = record.line(true, far).unwrap();
        let extra = &line[46 + big.name.len()..];
        assert_eq!(extra[..4], [1, 0, 24, 0]);
        let wide: Vec<u64> = extra[4..]
            .chunks(8)
            .map(|value| u64::from_le_bytes(value.try_into().unwrap()))
            .collect();
        assert_eq!(wide, [6_000_000_000, 6_000_000_001, far]);
    }

    /// Times a real folder against the `zip` crate's one thread, which `FLEXSPEAK_ZIP_ALONE`
    /// leaves out, and copies the zip to `FLEXSPEAK_ZIP_OUT`, to be opened with something else:
    /// `FLEXSPEAK_ZIP=<folder> cargo test --release … times_a_folder -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, of a folder named in FLEXSPEAK_ZIP"]
    fn times_a_folder() {
        let folder = PathBuf::from(std::env::var_os("FLEXSPEAK_ZIP").expect("a folder"));
        let place = Folder::new("times");
        let held = Arc::new(());
        let started = Instant::now();
        let counted = count(&folder, u64::MAX, &Arc::downgrade(&held), &|_| {}).unwrap();
        println!("{counted:?} in {:?}", started.elapsed());

        let file = scratch(&place.0).unwrap();
        let started = Instant::now();
        let never = AtomicBool::new(false);
        let zipped = zip_into(file, &folder, u64::MAX, WORKERS, &never, &|_| {}).unwrap();
        println!("here: {} bytes in {:?}", zipped.size, started.elapsed());
        if let Some(out) = std::env::var_os("FLEXSPEAK_ZIP_OUT") {
            (&*zipped.file).rewind().unwrap();
            io::copy(&mut &*zipped.file, &mut File::create(out).unwrap()).unwrap();
        }

        if std::env::var_os("FLEXSPEAK_ZIP_ALONE").is_none() {
            let started = Instant::now();
            let mut zip = zip::ZipWriter::new(BufWriter::new(scratch(&place.0).unwrap()));
            for found in Walk::new(&folder) {
                let found = found.unwrap();
                let options = zip::write::SimpleFileOptions::default().large_file(found.size > BIG);
                if !found.is_folder() {
                    zip.start_file(found.name, options).unwrap();
                    io::copy(&mut File::open(found.path).unwrap(), &mut zip).unwrap();
                }
            }
            let size = zip.finish().unwrap().stream_position().unwrap();
            println!("the zip crate: {size} bytes in {:?}", started.elapsed());
        }
    }
}
