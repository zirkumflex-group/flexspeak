//! Problem reports: what went wrong in the runs before this one, sent to the Flexspeak backend
//! once you said yes to it.
//!
//! A minute after a launch the finished runs' logs ([`crate::diagnostics`]) are read, and every
//! run that crashed, was cut off or showed a problem becomes a [`Run`]. Only its numbers, codes
//! and places in the code go in. A problem's own words name people, servers and devices, so
//! they stay here, and so does everything said in a log line apart from a panic's message, which
//! is stripped of whatever could be a name first.
//!
//! What is sent isn't tied to an account: no session goes with it, and the number that tells
//! this computer from others is made up for this and used for nothing else.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use chrono::{DateTime, FixedOffset, Local};
use flexspeak_api::{
    problem,
    report::{Crash, End, LIST, REPORT_RUNS, Run, SendReports, Step, TEXT, Trouble, Warning},
    usage::Day,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::{backend_api, diagnostics};

/// After a launch, so an app that closes as this one opens has written its last line.
const FIRST: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// A backend that is older than this app knows nothing of reports yet.
const NOT_OFFERED: Duration = Duration::from_secs(6 * 60 * 60);
/// The last lines of a run that count as what led to its end.
const TRAIL: usize = 40;
const WARNINGS: usize = 30;
/// A run that goes on longer than this after a panic wasn't ended by it.
const ENDED_BY_IT: i64 = 10;

/// Sending what went wrong, for the app.
#[derive(Default)]
pub struct Reports {
    due: Option<Instant>,
    /// There while reports are read and sent. Dropped when you turn them off in between, which
    /// stops the [`Job`] at the other end.
    going: Option<watch::Sender<()>>,
    done: bool,
}

/// What is kept between runs, in `reports.json` beside the settings while reports are on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// 32 hex digits made up for this.
    device: String,
    /// When you said yes, in Unix seconds. Nothing from before is looked at.
    since: i64,
    /// The start of the last run that was looked at, as in its log's name.
    seen: String,
}

/// One look through the logs, on its way.
pub struct Job {
    state: PathBuf,
    logs: PathBuf,
    /// This run's own log, which isn't over.
    current: Option<PathBuf>,
    go: watch::Receiver<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Every finished run was looked at, and what there was to send is sent.
    Done,
    /// Something is left for later: the server couldn't be reached, or a log is still in use.
    Later,
    NotOffered,
}

fn state_file(settings: &Path) -> PathBuf {
    settings.with_file_name("reports.json")
}

impl Reports {
    /// Your answer. Yes starts with this run; no forgets the number this computer had.
    pub fn choose(&mut self, settings: &Path, on: bool) {
        let state = state_file(settings);
        self.going = None;
        self.due = None;
        self.done = false;
        let changed = if on {
            Kept::load_or_start(&state).map(drop)
        } else {
            match fs::remove_file(&state) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        };
        if let Err(error) = changed {
            tracing::warn!(target: "flexspeak::reports", "can't write reports.json: {error:#}");
        }
    }

    /// The work that is due, if any: once a launch, and again when it didn't work out.
    pub fn due(&mut self, settings: &Path, now: Instant) -> Option<Job> {
        if self.done || self.going.is_some() || now < *self.due.get_or_insert(now + FIRST) {
            return None;
        }
        let (going, go) = watch::channel(());
        self.going = Some(going);
        Some(Job {
            state: state_file(settings),
            logs: diagnostics::folder()?,
            current: diagnostics::current().map(Path::to_path_buf),
            go,
        })
    }

    #[cfg(test)]
    pub fn under_way(&self) -> bool {
        self.going.is_some()
    }

    pub fn sent(&mut self, outcome: Outcome, now: Instant) {
        // Turned off since, and maybe on again: that one starts by itself.
        if self.going.take().is_none() {
            return;
        }
        match outcome {
            Outcome::Done => self.done = true,
            Outcome::Later => self.due = Some(now + AGAIN),
            Outcome::NotOffered => self.due = Some(now + NOT_OFFERED),
        }
    }
}

impl Kept {
    fn load(state: &Path) -> Option<Self> {
        let kept: Self = serde_json::from_str(&fs::read_to_string(state).ok()?).ok()?;
        flexspeak_api::report::is_hex(&kept.device, 32).then_some(kept)
    }

    /// What is kept, or a new start from now on when there is nothing.
    fn load_or_start(state: &Path) -> Result<Self> {
        if let Some(kept) = Self::load(state) {
            return Ok(kept);
        }
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
        let kept = Self {
            device: hex(&bytes),
            since: Local::now().timestamp(),
            seen: String::new(),
        };
        kept.save(state)?;
        Ok(kept)
    }

    fn save(&self, state: &Path) -> Result<()> {
        fs::write(state, serde_json::to_string(self)?)
            .with_context(|| format!("Cannot write {}", state.display()))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether they were turned off since the job was given out.
fn stopped(go: &watch::Receiver<()>) -> bool {
    go.has_changed().is_err()
}

/// Looks through the finished runs and sends what went wrong in them.
pub async fn run(job: Job, server: backend_api::Server) -> Outcome {
    let (state, mut go) = (job.state.clone(), job.go.clone());
    let found = match tokio::task::spawn_blocking(move || job.look()).await {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            tracing::warn!(target: "flexspeak::reports", "can't read the logs: {error:#}");
            return Outcome::Later;
        }
        Err(_) => return Outcome::Done,
    };
    if stopped(&go) {
        return Outcome::Done;
    }
    if !found.send.runs.is_empty() {
        let sent = tokio::select! {
            sent = server.send_reports(&found.send) => sent,
            _ = go.changed() => return Outcome::Done,
        };
        match sent {
            // In full, so anyone can see in their own log what went out.
            Ok(()) => tracing::info!(
                target: "flexspeak::reports",
                sent = serde_json::to_string(&found.send).unwrap_or_default(),
                "problem reports sent"
            ),
            Err(refused) if refused.error == problem::NOT_FOUND => return Outcome::NotOffered,
            // It won't like them better the next time.
            Err(refused) if refused.error == problem::INVALID => {
                tracing::warn!(target: "flexspeak::reports", "the server refused the reports");
            }
            Err(_) => return Outcome::Later,
        }
    }
    // Not if they were turned off meanwhile: that removed the file.
    if !stopped(&go)
        && let Some(kept) = Kept::load(&state)
    {
        let kept = Kept {
            seen: found.seen,
            ..kept
        };
        if let Err(error) = kept.save(&state) {
            tracing::warn!(target: "flexspeak::reports", "can't write reports.json: {error:#}");
        }
    }
    if found.more {
        Outcome::Later
    } else {
        Outcome::Done
    }
}

struct Found {
    send: SendReports,
    seen: String,
    /// A log is still being written by an app that closes, so it is for later.
    more: bool,
}

impl Job {
    fn look(&self) -> Result<Found> {
        let kept = Kept::load_or_start(&self.state)?;
        let mut found = Found {
            send: SendReports {
                device: kept.device.clone(),
                runs: Vec::new(),
            },
            seen: kept.seen.clone(),
            more: false,
        };
        let current = (self.current.as_deref()).and_then(|path| Some(started(path)?.to_owned()));
        let mut runs: BTreeMap<String, BTreeMap<String, PathBuf>> = BTreeMap::new();
        for path in diagnostics::log_files(&self.logs) {
            let (Some(started), Some(name)) = (started(&path), name(&path)) else {
                continue;
            };
            if started > kept.seen.as_str() && current.as_deref().is_none_or(|now| started < now) {
                // Both are there for a moment while a log is gzipped: the plain one is whole.
                let part = name.trim_end_matches(".gz").to_owned();
                let parts = runs.entry(started.to_owned()).or_default();
                if !parts.get(&part).is_some_and(|known| known.exists()) || !name.ends_with(".gz") {
                    parts.insert(part, path);
                }
            }
        }
        for (started, parts) in runs {
            if parts.values().any(|path| diagnostics::in_use(path)) {
                found.more = true;
                break;
            }
            let mut reader = Reader::new(kept.since);
            for path in parts.values() {
                // A log that can't be read, or stops halfway, still counts for what it holds.
                let _ = reader.read(path);
            }
            let id = hex(&Sha256::digest(format!("{} {started}", kept.device)))[..16].to_owned();
            found.send.runs.extend(reader.report(id));
            found.seen = started;
        }
        let old = found.send.runs.len().saturating_sub(REPORT_RUNS);
        found.send.runs.drain(..old);
        Ok(found)
    }
}

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

/// When the run of this log began, as in `flexspeak-20261224-101500-01.jsonl.gz`.
fn started(log: &Path) -> Option<&str> {
    let name = name(log)?;
    let started = name.strip_prefix("flexspeak-")?.get(..15)?;
    (name.ends_with(".jsonl") || name.ends_with(".jsonl.gz")).then_some(started)
}

/// Takes in one run's log line by line and keeps what a report has.
struct Reader {
    since: i64,
    start: Map<String, Value>,
    first: Option<DateTime<FixedOffset>>,
    last: Option<DateTime<FixedOffset>>,
    ended: bool,
    crash: Option<(DateTime<FixedOffset>, Crash)>,
    trail: VecDeque<(DateTime<FixedOffset>, String)>,
    memory: BTreeMap<String, u64>,
    watches: u32,
    shares: u32,
    problems: BTreeMap<String, (BTreeSet<String>, u32)>,
    /// The server's own names for why it refused something, by what that was, until the problem
    /// it became comes along: that one says it in words.
    refused: BTreeMap<String, BTreeSet<String>>,
    /// The system's number for what went wrong with a file, until the problem it became.
    file: Option<(DateTime<FixedOffset>, i64)>,
    warnings: BTreeMap<(String, bool), u32>,
    /// A warning or an error of the app's own, not of a library.
    own: bool,
}

impl Reader {
    fn new(since: i64) -> Self {
        Self {
            since,
            start: Map::new(),
            first: None,
            last: None,
            ended: false,
            crash: None,
            trail: VecDeque::new(),
            memory: BTreeMap::new(),
            watches: 0,
            shares: 0,
            problems: BTreeMap::new(),
            refused: BTreeMap::new(),
            file: None,
            warnings: BTreeMap::new(),
            own: false,
        }
    }

    fn read(&mut self, log: &Path) -> Result<()> {
        let file = File::open(log)?;
        let mut lines: Box<dyn BufRead> = if log.extension().is_some_and(|e| e == "gz") {
            Box::new(BufReader::new(flate2::read::GzDecoder::new(file)))
        } else {
            Box::new(BufReader::new(file))
        };
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line)? > 0 {
            if let Ok(line) = serde_json::from_slice(&line) {
                self.line(line);
            }
            line.clear();
        }
        Ok(())
    }

    fn line(&mut self, line: Map<String, Value>) {
        let text = |key: &str| line.get(key).and_then(Value::as_str).unwrap_or_default();
        let Ok(at) = DateTime::parse_from_rfc3339(text("ts")) else {
            return;
        };
        let (target, said) = (text("target"), text("msg"));
        if target == "flexspeak::session" && said == "session start" {
            self.start = line;
            self.first = Some(at);
            return;
        }
        if at.timestamp() < self.since {
            return;
        }
        self.last = Some(at);
        let place = match target {
            // Every line of it comes from the one place that passes them on; its own words begin
            // with where it is, as "(stun_port.cc:124): …".
            "libwebrtc" => (said.strip_prefix('('))
                .and_then(|said| said.split_once(')'))
                .map(|(at, _)| at)
                .and_then(source_line),
            _ => source_line(text("src")),
        };
        match (target, said) {
            ("flexspeak::session", "session end") => self.ended = true,
            ("flexspeak::memory", "memory") => {
                let count = |key| text(key).split("; ").filter(|one| !one.is_empty()).count();
                (self.watches, self.shares) = (count("watches") as u32, count("shares") as u32);
                self.memory = numbers(&line);
            }
            // Told in plain words, without the system's number for it (`file_words.rs`).
            (_, "a file couldn't be read or written") => {
                self.file = (line.get("code").and_then(Value::as_i64)).map(|code| (at, code));
            }
            ("flexspeak::connection", "request refused") => {
                let codes = self.refused.entry(word(text("source"))).or_default();
                codes.extend(known_codes(text("error")));
            }
            ("flexspeak::crash", "native crash") => {
                let module = module(text("module"), self.exe());
                self.crash = Some((
                    at,
                    Crash {
                        code: code(text("code")),
                        thread: word(text("crash_thread")),
                        place: format!("{module}+{}", code(text("offset"))),
                        message: String::new(),
                        stack: Vec::new(),
                    },
                ));
                if let Some(free) = line.get("system_free_mb").and_then(Value::as_u64) {
                    self.memory.insert("system_free_mb".into(), free);
                }
                return;
            }
            ("flexspeak::crash", "native crash stack") => {
                let stack = stack(text("stack"), self.exe());
                if let Some((_, crash)) = &mut self.crash {
                    crash.stack = stack;
                }
                return;
            }
            ("flexspeak::crash", _) => {
                self.crash = Some((
                    at,
                    Crash {
                        code: "panic".into(),
                        thread: word(text("panic_thread")),
                        place: source_line(text("location")).unwrap_or_default(),
                        message: nameless(said.strip_prefix("panic: ").unwrap_or(said)),
                        stack: stack(text("stack"), self.exe()),
                    },
                ));
                return;
            }
            _ => {}
        }
        let error = text("level") == "ERROR";
        if error || text("level") == "WARN" {
            if target == "flexspeak::alerts" {
                let source = word(text("source"));
                let refused = self.refused.remove(&source).unwrap_or_default();
                // The file it is about failed just before.
                let file = (self.file.take())
                    .filter(|(failed, _)| (at - *failed).num_seconds() < 5)
                    .map(|(_, code)| format!("os error {code}"));
                let (codes, times) = self.problems.entry(source).or_default();
                codes.extend(refused);
                codes.extend(file);
                codes.extend(known_codes(text("detail")));
                *times += 1;
            } else if !text("source").is_empty() && !text("error").is_empty() {
                // What was behind a problem that is told in plain words, without its codes. The
                // problem itself has a line of its own, and only that one counts.
                let (codes, _) = self.problems.entry(word(text("source"))).or_default();
                codes.extend(known_codes(text("error")));
            } else if let Some(place) = &place {
                *self.warnings.entry((place.clone(), error)).or_default() += 1;
                self.own |= target.starts_with("flexspeak");
            }
        }
        if let Some(place) = place {
            if (self.trail.back()).is_some_and(|(_, last)| *last == place) {
                self.trail.pop_back();
            }
            if self.trail.len() == TRAIL {
                self.trail.pop_front();
            }
            self.trail.push_back((at, place));
        }
    }

    /// The app's own file, which someone may have renamed.
    fn exe(&self) -> &str {
        let exe = self.start.get("exe").and_then(Value::as_str);
        exe.map(file_of).unwrap_or_default()
    }

    /// The report, if there is something to report.
    fn report(mut self, id: String) -> Option<Run> {
        let (first, last) = (self.first?, self.last?);
        self.problems.retain(|_, (_, times)| *times > 0);
        let text = |key: &str| {
            let text = self.start.get(key).and_then(Value::as_str);
            clean(text.unwrap_or_default())
        };
        // Developers' runs of `--probe` write logs too.
        if text("args").contains("--probe") {
            return None;
        }
        let number = |key: &str| self.start.get(key).and_then(Value::as_u64);
        let end = match &self.crash {
            _ if self.ended => End::Quit,
            Some((at, _)) if (last - *at).num_seconds() <= ENDED_BY_IT => End::Crashed,
            _ => End::Vanished,
        };
        // A stream ending is mostly someone else's doing, and is told as one more problem only.
        let wrong = end != End::Quit
            || self.crash.is_some()
            || self.own
            || self.problems.keys().any(|what| what != "StreamEnded");
        if !wrong {
            return None;
        }
        let mut warnings: Vec<Warning> = (self.warnings.into_iter())
            .map(|((at, error), times)| Warning { at, error, times })
            .collect();
        warnings.sort_by_key(|warning| std::cmp::Reverse((warning.error, warning.times)));
        warnings.truncate(WARNINGS);
        let trail = if end == End::Quit {
            Vec::new()
        } else {
            (self.trail.into_iter())
                .map(|(at, place)| Step {
                    seconds: (last - at).num_seconds().max(0) as u64,
                    at: place,
                })
                .collect()
        };
        let run = Run {
            id,
            day: Day::of(first.timestamp(), first.offset().local_minus_utc().into()),
            version: text("version"),
            build: text("build"),
            os: text("os"),
            arch: text("arch"),
            cpu: text("cpu"),
            cores: number("cores").unwrap_or(0).min(4096) as u32,
            memory_mb: number("memory_mb").unwrap_or(0),
            minutes: (last - first).num_minutes().max(0) as u64,
            end,
            crash: self.crash.map(|(_, crash)| crash),
            trail,
            memory: self.memory,
            watches: self.watches,
            shares: self.shares,
            problems: (self.problems.into_iter())
                .take(LIST)
                .map(|(what, (codes, times))| Trouble {
                    what,
                    codes: codes.into_iter().take(LIST).collect(),
                    times,
                })
                .collect(),
            warnings,
        };
        run.valid().then_some(run)
    }
}

/// The figures of a `memory` line by their names.
fn numbers(line: &Map<String, Value>) -> BTreeMap<String, u64> {
    line.iter()
        .filter_map(|(key, value)| Some((key.clone(), value.as_u64()?)))
        .take(LIST - 1)
        .collect()
}

/// A text the system gave, without control characters and not too long.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(TEXT)
        .collect()
}

/// A name from our own code, such as a thread's or a problem's kind.
fn word(text: &str) -> String {
    let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '(' | ')' | ' ');
    if text.len() <= 60 && text.chars().all(fits) {
        text.to_owned()
    } else {
        "?".into()
    }
}

/// A number as the crash lines have it, such as `0xc0000005`.
fn code(text: &str) -> String {
    let digits = text.strip_prefix("0x").unwrap_or_default();
    if !digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        text.to_owned()
    } else {
        "?".into()
    }
}

fn file_of(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// A program or library file by its name alone; the app's own always goes by the same one.
fn module(path: &str, exe: &str) -> String {
    let file = file_of(path);
    if !exe.is_empty() && file.eq_ignore_ascii_case(exe) {
        return "flexspeak.exe".into();
    }
    let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    if !file.is_empty() && file.len() <= 60 && file.chars().all(fits) {
        file.to_owned()
    } else {
        "?".into()
    }
}

/// The frames of a crash. They are parted by spaces, which a file's name can have as well.
fn stack(text: &str, exe: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let mut rest = text;
    while let Some((file, after)) = rest.split_once("+0x")
        && frames.len() < LIST
    {
        let (offset, next) = after.split_once(' ').unwrap_or((after, ""));
        frames.push(format!(
            "{}+{}",
            module(file, exe),
            code(&format!("0x{offset}"))
        ));
        rest = next;
    }
    frames
}

/// A source file and line without the way to it on the computer that built the app: from
/// `C:\…\checkouts\rune-c9b8\5a46d97\crates\paint\src\build.rs:119` it is
/// `rune-c9b8/5a46d97/crates/paint/src/build.rs:119`.
fn source_line(place: &str) -> Option<String> {
    let place = place.replace('\\', "/");
    let (file, line) = place.rsplit_once(':')?;
    let known = ["/checkouts/", "/index.crates.io-", "/library/"]
        .into_iter()
        .find_map(|folder| Some(file.split_once(folder)?.1));
    let own = ["apps/", "packages/", "vendor/"];
    let file = match known {
        // What follows is the rest of the registry's own name.
        Some(rest) if file.contains("/index.crates.io-") => rest.split_once('/')?.1,
        Some(rest) => rest,
        None if own.iter().any(|folder| file.starts_with(folder)) => file,
        None => file_of(file),
    };
    let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | '+');
    (line.parse::<u32>().is_ok() && file.len() <= 200 && file.chars().all(fits))
        .then(|| format!("{file}:{line}"))
}

/// The codes in a problem's text: the system's (`os error 5`, `0x80070005`) and TeamSpeak's own
/// names (`ServerMaxclientsReached`). Nothing else of it, not even `0xDEAD`: that may be
/// somebody's name.
fn known_codes(detail: &str) -> Vec<String> {
    let words: Vec<&str> = detail
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut codes = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if let ["os", "error", number] = words[at..].get(..3).unwrap_or_default()
            && number.parse::<u32>().is_ok()
        {
            codes.push(format!("os error {number}"));
        }
        let word_low = word.to_ascii_lowercase();
        let digits = word_low.strip_prefix("0x").unwrap_or_default();
        // Windows' own begin with one of these: its errors, the sound's and the graphics card's.
        let system = ["80", "87", "88", "c0"]
            .iter()
            .any(|own| digits.starts_with(own));
        if system && digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            codes.push(word_low);
        }
        // Two words at least, so that nobody called "Undefined" is taken for one.
        let humps = word.bytes().filter(u8::is_ascii_uppercase).count();
        let name = Value::String((*word).to_owned());
        if humps > 1 && serde_json::from_value::<tsclientlib::TsError>(name).is_ok() {
            codes.push((*word).to_owned());
        }
    }
    codes
}

/// A panic's message without what could be a name, a path or an address: nothing in quotes, and
/// no word that isn't plain. Only its first line.
fn nameless(message: &str) -> String {
    /// In backticks in the standard library's own messages.
    const KEPT: [&str; 5] = [
        "Option::unwrap()",
        "Result::unwrap()",
        "Result::unwrap_err()",
        "None",
        "Err",
    ];
    let line = message.lines().next().unwrap_or_default();
    let mut plain = String::new();
    let mut rest = line;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c {
            '"' | '`' => Some(c),
            // Not the one in "didn't".
            '\'' if !before.is_alphanumeric() => Some(c),
            '“' | '„' => Some('”'),
            '«' => Some('»'),
            _ => None,
        };
        before = c;
        let Some(close) = close else {
            plain.push(c);
            rest = after;
            continue;
        };
        // One that never closes takes everything after it along.
        let mut end = after.len();
        let mut escaped = false;
        for (at, c) in after.char_indices() {
            if c == close && !escaped {
                end = at;
                break;
            }
            escaped = c == '\\' && !escaped;
        }
        let quoted = &after[..end];
        plain.push_str(if KEPT.contains(&quoted) {
            quoted
        } else {
            "…"
        });
        rest = after.get(end + close.len_utf8()..).unwrap_or_default();
    }
    // As in `Kind::Other`; an address has two colons in a row as well.
    let path = |word: &str| {
        word.split("::").all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && !part.contains(':')
                && !part.bytes().all(|b| b.is_ascii_hexdigit())
        })
    };
    let strange = |word: &str| {
        let inner = word.trim_matches(|c: char| c.is_ascii_punctuation());
        !KEPT.iter().any(|kept| word.contains(kept))
            && (word.contains(['\\', '/', '@'])
                || !word.is_ascii() && word != "…"
                || inner.contains('.') && inner.parse::<f64>().is_err()
                || inner.contains(':') && !path(inner))
    };
    let mut words = Vec::new();
    for word in plain.split_whitespace() {
        words.push(if strange(word) { "…" } else { word });
        // A folder's name can have spaces, so where a path ends is anybody's guess.
        let inner = word.trim_start_matches(|c: char| c.is_ascii_punctuation() && c != '/');
        if word.contains('\\') || word.contains(":/") || inner.starts_with('/') {
            break;
        }
    }
    words.join(" ").chars().take(200).collect()
}

#[cfg(test)]
mod tests;
