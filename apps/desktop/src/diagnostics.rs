//! The app's own record of what it did, kept on disk so a problem can be looked into after it
//! happened, by a person or by an agent.
//!
//! Every run of the client writes one log in the logs folder (`folder`), one JSON object per
//! line: `ts`, `level`, `target`, `src`, `thread`, then the event's message as `msg` and its
//! fields under their own names. A run's log is gzipped once it is finished, so the folder holds
//! `flexspeak-<started>-<part>.jsonl` for the running app and `….jsonl.gz` for earlier runs.
//! The oldest go when the folder passes `KEEP_BYTES` or a file passes `KEEP_DAYS`.
//!
//! Normally only Flexspeak's own information and every crate's warnings are written. Debug
//! logging (Settings > Error Log) adds Flexspeak's debug events, what you click and choose, and
//! the voice and streaming libraries' information, until it is turned off again. `RUST_LOG`
//! overrides both when set.
//!
//! A panic, and on Windows a native crash, is written with its location before the app goes.
//! The first line of every run says what the app and the computer are (`session start`); the
//! last says it closed normally (`session end`), so a log without one ended in a crash or kill.

use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use tracing::{Event, Level, Metadata, Subscriber, field::Field, subscriber::Interest};
use tracing_log::NormalizeEvent;
use tracing_subscriber::{
    EnvFilter, Layer,
    layer::{self, Context, Filter, SubscriberExt},
    registry::LookupSpan,
    util::SubscriberInitExt,
};

/// Raised with each change to the line format, so a reader can tell which one a file has.
const FORMAT: u32 = 1;
/// What the file gets normally.
const NORMAL: &str = "warn,flexspeak=info,ts_bookkeeping=error";
/// What the file gets with debug logging on.
const DEBUG: &str = "info,flexspeak=debug,tsclientlib=info,tsproto=info,\
                     ts_bookkeeping=error";
/// What a terminal gets, where there is one.
const TERMINAL: &str = "flexspeak=info,tsclientlib=warn,tsproto=warn";
/// A part this big is closed and gzipped, and the run goes on in the next.
const PART_BYTES: u64 = 32 * 1024 * 1024;
/// The logs folder is kept under this, oldest first out; the running log always stays.
const KEEP_BYTES: u64 = 256 * 1024 * 1024;
/// Older logs go regardless of size.
const KEEP_DAYS: u64 = 30;
/// A finished-looking log modified more recently than this may still be written by an app
/// that is closing, such as the copy an update replaces, so it is gzipped on a later start.
const SETTLED: Duration = Duration::from_secs(10 * 60);
/// Lines waiting for the writer. A burst beyond this is counted and dropped, never waited for:
/// the audio and UI threads log too.
const QUEUE: usize = 16_384;
/// A diagnostics bundle takes logs newest first up to this much.
const BUNDLE_BYTES: u64 = 64 * 1024 * 1024;

static DEBUG_ON: AtomicBool = AtomicBool::new(false);
static ENV_OVERRIDE: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static SINK: OnceLock<SyncSender<Message>> = OnceLock::new();
static CURRENT: OnceLock<PathBuf> = OnceLock::new();

enum Message {
    Line(String),
    Flush(SyncSender<()>),
    /// Stops writing and removes this run's log.
    Discard(SyncSender<()>),
}

/// Where the logs go: beside settings.json, in `logs`. `NATIVE_VOICE_LOGS` moves them.
pub fn folder() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NATIVE_VOICE_LOGS") {
        return Some(PathBuf::from(path));
    }
    directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .map(|dirs| dirs.data_local_dir().join("logs"))
}

/// The running app's log, when it writes one.
pub fn current() -> Option<&'static Path> {
    CURRENT.get().map(PathBuf::as_path)
}

/// Sets up logging for this process. `file` is false for previews and command-line tools,
/// which don't write a log; `debug` is the saved debug-logging choice; `terminal` prints to
/// stderr as well, for a tool run from a terminal.
pub fn init(file: bool, debug: bool, terminal: bool) {
    DEBUG_ON.store(debug, Ordering::Relaxed);
    let env = std::env::var("RUST_LOG")
        .ok()
        .filter(|v| !v.trim().is_empty());
    ENV_OVERRIDE.store(env.is_some(), Ordering::Relaxed);
    let parse = |fallback: &str| {
        env.as_deref()
            .and_then(|env| EnvFilter::try_new(env).ok())
            .unwrap_or_else(|| EnvFilter::new(fallback))
    };
    let sink = file.then(|| start_writer().map_err(|error| format!("{error:#}")));
    let file_layer = match &sink {
        Some(Ok(())) => Some(JsonLines.with_filter(Switchable {
            normal: parse(NORMAL),
            debug: parse(DEBUG),
        })),
        _ => None,
    };
    // A release on Windows has no console, so there is nobody to print to.
    let terminal = terminal || cfg!(debug_assertions) || !cfg!(windows) || env.is_some();
    let terminal_layer = terminal.then(|| {
        tracing_subscriber::fmt::layer()
            .with_writer(io::stderr)
            .with_filter(parse(TERMINAL))
    });
    let _ = tracing_subscriber::registry()
        .with(file_layer)
        .with(terminal_layer)
        .try_init();
    install_crash_hooks();
    match sink {
        Some(Ok(())) => session_start(debug),
        Some(Err(error)) => tracing::warn!("The log file can't be written: {error}"),
        None => {}
    }
}

/// Turns debug logging on or off for the rest of the run.
pub fn set_debug(on: bool) {
    if DEBUG_ON.swap(on, Ordering::Relaxed) != on {
        tracing::info!(target: "flexspeak::session", debug = on, "debug logging changed");
    }
}

/// Whether debug logging is switched on.
pub fn debug() -> bool {
    DEBUG_ON.load(Ordering::Relaxed)
}

/// Whether debug lines may be written, for work that only they need. Not `tracing::enabled!`:
/// that says yes here even while the switch is off, and the line logged next goes missing.
pub fn debug_lines() -> bool {
    debug() || env_override()
}

/// Whether `RUST_LOG` decides what is written, so the switch does nothing.
pub fn env_override() -> bool {
    ENV_OVERRIDE.load(Ordering::Relaxed)
}

/// Writes out what is waiting, waiting at most `limit`.
pub fn flush(limit: Duration) {
    let Some(sink) = SINK.get() else {
        return;
    };
    if std::thread::current().name() == Some("log-writer") {
        return;
    }
    let (done, wait) = mpsc::sync_channel(1);
    if sink.try_send(Message::Flush(done)).is_ok() {
        let _ = wait.recv_timeout(limit);
    }
}

/// Gzips earlier runs' logs and removes the oldest, on a thread of its own. Only the one
/// client that runs does this, never a second launch or `--probe` beside it.
pub fn tidy_later() {
    if SINK.get().is_some() {
        std::thread::Builder::new()
            .name("log-tidy".into())
            .spawn(tidy)
            .ok();
    }
}

/// Removes this run's log, for a launch that only brought the running window forward and has
/// nothing worth keeping.
pub fn discard() {
    let Some(sink) = SINK.get() else {
        return;
    };
    let (done, wait) = mpsc::sync_channel(1);
    if sink.send(Message::Discard(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
}

/// Written once: Rune's quit hook and Windows ending the session can both reach it.
static ENDED: AtomicBool = AtomicBool::new(false);
/// Why the run is ending, when something other than a quit ends it.
static END_REASON: OnceLock<&'static str> = OnceLock::new();

/// Says why the run is about to end, for its `session end` line. The first reason stays.
pub fn ending_because(reason: &'static str) {
    END_REASON.set(reason).ok();
}

/// The last line of a run that closed normally, written once. Rune ends the process as soon as
/// the app has quit, without returning from `run` (`rune::fast_exit`), so `main` hands this to
/// that hook; code after `run` only runs on an orderly or failed exit.
pub fn session_end() {
    if ENDED.swap(true, Ordering::AcqRel) {
        return;
    }
    let reason = END_REASON.get().copied().unwrap_or("quit");
    tracing::info!(target: "flexspeak::session", reason, "session end");
    flush(Duration::from_secs(2));
}

fn session_start(debug_logging: bool) {
    let (cpu, cores, memory_mb) = match sysinfo::System::new() {
        Ok(mut system) => {
            system.refresh_memory();
            system.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
            let cpu = system
                .cpus()
                .first()
                .map(|cpu| cpu.brand().trim().to_owned())
                .unwrap_or_default();
            (
                cpu,
                system.cpus().len(),
                system.total_memory() / (1024 * 1024),
            )
        }
        Err(_) => (String::new(), 0, 0),
    };
    let build = option_env!("NATIVE_VOICE_BUILD_NUMBER").unwrap_or("development");
    let args: Vec<String> = std::env::args().skip(1).collect();
    tracing::info!(
        target: "flexspeak::session",
        format = FORMAT,
        version = env!("CARGO_PKG_VERSION"),
        build,
        os = sysinfo::System::long_os_version().unwrap_or_default(),
        kernel = sysinfo::System::kernel_long_version().unwrap_or_default(),
        arch = std::env::consts::ARCH,
        opus = audiopus::version(),
        cpu,
        cores,
        memory_mb,
        exe = %std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        args = ?args,
        pid = std::process::id(),
        debug_logging,
        rust_log = std::env::var("RUST_LOG").unwrap_or_default(),
        "session start"
    );
}

/// Logs a panic, with its place and a backtrace, before the usual report; and on Windows a
/// native crash, which runs no Rust code at all otherwise.
fn install_crash_hooks() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(not text)".into());
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!(
            target: "flexspeak::crash",
            panic_thread = thread,
            location,
            backtrace = %backtrace,
            stack = stack(),
            "panic: {message}"
        );
        flush(Duration::from_secs(1));
        previous(info);
    }));
    #[cfg(windows)]
    native::install();
}

/// Where this thread is, innermost first, each as a file and how far into it. A release has no
/// names in its backtraces; with the build number this is enough to find the functions.
fn stack() -> String {
    #[cfg(windows)]
    return native::stack(None);
    #[cfg(not(windows))]
    String::new()
}

#[cfg(windows)]
mod native {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HMODULE, MAX_PATH};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        CONTEXT, EXCEPTION_POINTERS, RtlCaptureContext, RtlLookupFunctionEntry, RtlVirtualUnwind,
        SetUnhandledExceptionFilter, UNW_FLAG_NHANDLER,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

    /// Lets Windows go on to its own crash handling.
    const CONTINUE_SEARCH: i32 = 0;

    pub fn install() {
        // SAFETY: `filter` is a plain function that lives as long as the process.
        unsafe {
            SetUnhandledExceptionFilter(Some(filter));
        }
    }

    unsafe extern "system" fn filter(pointers: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows passes valid exception pointers to an unhandled-exception filter.
        let (code, address) = unsafe {
            match pointers.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) {
                Some(record) => (
                    record.ExceptionCode as u32,
                    record.ExceptionAddress as usize,
                ),
                None => (0, 0),
            }
        };
        let (module, offset) = module_of(address);
        tracing::error!(
            target: "flexspeak::crash",
            code = format!("{code:#010x}"),
            address = format!("{address:#x}"),
            module,
            offset = format!("{offset:#x}"),
            crash_thread = std::thread::current().name().unwrap_or("unnamed"),
            system_free_mb = crate::memory::free().map(|bytes| bytes >> 20),
            "native crash"
        );
        super::flush(Duration::from_secs(1));
        // A line of its own, after the one above is safe: walking a damaged stack may crash too.
        // SAFETY: the same pointers; the context is that of the thread that crashed, this one.
        let context = unsafe { pointers.as_ref().and_then(|p| p.ContextRecord.as_ref()) };
        tracing::error!(target: "flexspeak::crash", stack = stack(context), "native crash stack");
        super::flush(Duration::from_secs(1));
        CONTINUE_SEARCH
    }

    /// Frames written at most; a stack that overflowed has thousands.
    const FRAMES: usize = 48;

    /// Windows wants a context at a multiple of 16, which the binding's type doesn't ask for.
    #[repr(C, align(16))]
    struct Registers(CONTEXT);

    /// The way to `from`, or to here, as `Flexspeak.exe+0x4a4d611` for each frame.
    pub fn stack(from: Option<&CONTEXT>) -> String {
        // SAFETY: the context is a copy of our own, or filled in for this very thread. Windows
        // unwinds it with the function tables of the modules loaded, reading this thread's stack.
        unsafe {
            let mut registers = Registers(from.copied().unwrap_or_default());
            let context = &mut registers.0;
            if from.is_none() {
                RtlCaptureContext(context);
            }
            let mut frames = Vec::with_capacity(FRAMES);
            while context.Rip != 0 && frames.len() < FRAMES {
                let (module, offset) = module_of(context.Rip as usize);
                let file = module.rsplit('\\').next().unwrap_or_default();
                frames.push(format!("{file}+{offset:#x}"));
                let mut image = 0;
                let entry = RtlLookupFunctionEntry(context.Rip, &mut image, std::ptr::null_mut());
                let before = context.Rsp;
                if entry.is_null() {
                    // A function without a frame of its own: only the way back is on the stack.
                    // After a jump into nowhere that is all there is to go by, too.
                    if !on_this_stack(context.Rsp) {
                        break;
                    }
                    context.Rip = *(context.Rsp as *const u64);
                    context.Rsp += 8;
                } else {
                    let (mut data, mut frame) = (std::ptr::null_mut(), 0);
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        image,
                        context.Rip,
                        entry,
                        context,
                        &mut data,
                        &mut frame,
                        std::ptr::null_mut(),
                    );
                }
                if context.Rsp <= before {
                    break;
                }
            }
            frames.join(" ")
        }
    }

    /// Whether a value can be read at this address of the thread's own stack.
    fn on_this_stack(address: u64) -> bool {
        let (mut low, mut high) = (0, 0);
        // SAFETY: plain out values, filled in for this thread.
        unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
        address.is_multiple_of(8) && address >= low as u64 && address + 8 <= high as u64
    }

    /// The file the crashing code is from, and how far into it, which with the build number
    /// is enough to find the function.
    fn module_of(address: usize) -> (String, usize) {
        let mut module: HMODULE = std::ptr::null_mut();
        // SAFETY: the address is only looked up, never read; the out pointer is valid.
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &mut module,
            )
        };
        if found == 0 {
            return (String::new(), 0);
        }
        let mut name = [0u16; MAX_PATH as usize];
        // SAFETY: the buffer's length is passed with it.
        let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
        let name = String::from_utf16_lossy(&name[..length as usize]);
        (name, address.wrapping_sub(module as usize))
    }
}

/// Normal or debug, switched at run time without rebuilding the subscriber.
struct Switchable {
    normal: EnvFilter,
    debug: EnvFilter,
}

impl Switchable {
    fn active(&self) -> &EnvFilter {
        if DEBUG_ON.load(Ordering::Relaxed) {
            &self.debug
        } else {
            &self.normal
        }
    }
}

impl<S> Filter<S> for Switchable {
    fn enabled(&self, meta: &Metadata<'_>, cx: &layer::Context<'_, S>) -> bool {
        <EnvFilter as Filter<S>>::enabled(self.active(), meta, cx)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        let normal = <EnvFilter as Filter<S>>::callsite_enabled(&self.normal, meta);
        let debug = <EnvFilter as Filter<S>>::callsite_enabled(&self.debug, meta);
        if normal.is_never() && debug.is_never() {
            Interest::never()
        } else if normal.is_always() && debug.is_always() {
            Interest::always()
        } else {
            // Asked per event, so the switch takes effect straight away.
            Interest::sometimes()
        }
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        let normal = <EnvFilter as Filter<S>>::max_level_hint(&self.normal);
        let debug = <EnvFilter as Filter<S>>::max_level_hint(&self.debug);
        Some(normal?.max(debug?))
    }
}

/// What libwebrtc warns of though nothing is wrong, by source file and words. These were nearly
/// every warning and error in the log and hid the few that mattered.
const HARMLESS: [(&str, &str); 14] = [
    // It tries its STUN and TURN servers from every adapter, a virtual machine's too, which
    // leads nowhere (streaming/adapters.rs). A connection that fails has lines of its own.
    ("stun_port.cc", "UDP send of"),
    ("stun_port.cc", "Binding request timed out"),
    ("connection.cc", "Failed to send STUN ping"),
    ("physical_socket_server.cc", "got FD_CONNECT_BIT error"),
    ("physical_socket_server.cc", "OPT_DSCP not supported"),
    // Our own wishes, noticed.
    ("sdp_munging_detector.cc", "SDP munging"),
    ("video_receive_stream2.cc", "Multiple playout delays set"),
    (
        "goog_cc_network_control.cc",
        "start bitrate smaller than min",
    ),
    // How it is built.
    ("webrtc_video_engine.cc", "duplicate codecs"),
    ("input_volume_stats_reporter.cc", "Will not log any"),
    (
        "jsep_transport_controller.cc",
        "the JsepTransport doesn't exist",
    ),
    // An adapter without a screen, asked for the sources to share.
    ("dxgi_adapter_duplicator.cc", "Cannot initialize any"),
    ("dxgi_duplicator_controller.cc", "Failed to initialize"),
    (
        "dxgi_duplicator_controller.cc",
        "Count of references reaches zero",
    ),
];

/// Whether this is one of those lines, as "(stun_port.cc:124): Binding request timed out …".
fn harmless(target: &str, message: &str) -> bool {
    target == "libwebrtc"
        && message
            .strip_prefix('(')
            .and_then(|message| message.split_once(':'))
            .is_some_and(|(file, text)| {
                HARMLESS
                    .iter()
                    .any(|(from, words)| *from == file && text.contains(words))
            })
}

/// An event's message alone.
#[derive(Default)]
struct Said(String);

impl tracing::field::Visit for Said {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        }
    }
}

/// The level an event is written with, or `None` to leave it out: a harmless line is only a
/// detail for debugging.
fn level_of(event: &Event<'_>, debug: bool) -> Option<Level> {
    let normalized = event.normalized_metadata();
    let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
    if meta.target() == "libwebrtc" {
        let mut message = Said::default();
        event.record(&mut message);
        if harmless(meta.target(), &message.0) {
            return debug.then_some(Level::DEBUG);
        }
    }
    Some(*meta.level())
}

/// Writes each event as one line of JSON for the writer thread.
struct JsonLines;

/// One event as a line of JSON, newline included.
fn format_line<S>(event: &Event<'_>, level: Level, ctx: &Context<'_, S>) -> String
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let normalized = event.normalized_metadata();
    let meta = normalized.as_ref().unwrap_or_else(|| event.metadata());
    let mut line = String::with_capacity(256);
    line.push_str("{\"ts\":\"");
    let _ = write!(
        line,
        "{}",
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z")
    );
    line.push_str("\",\"level\":\"");
    line.push_str(level_name(level));
    line.push_str("\",\"target\":");
    push_string(&mut line, meta.target());
    if let (Some(file), Some(number)) = (meta.file(), meta.line()) {
        line.push_str(",\"src\":");
        push_string(&mut line, &format!("{file}:{number}"));
    }
    line.push_str(",\"thread\":");
    let current = std::thread::current();
    match current.name() {
        Some(name) => push_string(&mut line, name),
        None => push_string(&mut line, &format!("{:?}", current.id())),
    }
    if let Some(scope) = ctx.event_scope(event) {
        let names: Vec<&str> = scope.from_root().map(|span| span.name()).collect();
        if !names.is_empty() {
            line.push_str(",\"spans\":");
            push_string(&mut line, &names.join(">"));
        }
    }
    event.record(&mut Fields(&mut line));
    line.push_str("}\n");
    line
}

impl<S> Layer<S> for JsonLines
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let Some(sink) = SINK.get() else {
            return;
        };
        let Some(level) = level_of(event, debug_lines()) else {
            return;
        };
        let mut line = format_line(event, level, &ctx);
        let dropped = DROPPED.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            let note = format!(
                "{{\"ts\":\"{}\",\"level\":\"WARN\",\"target\":\"flexspeak::diagnostics\",\"msg\":\"lines dropped: the writer fell behind\",\"dropped\":{dropped}}}\n",
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z")
            );
            line.insert_str(0, &note);
        }
        match sink.try_send(Message::Line(line)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                DROPPED.fetch_add(dropped + 1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARN",
        Level::INFO => "INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

fn push_string(line: &mut String, value: &str) {
    match serde_json::to_string(value) {
        Ok(quoted) => line.push_str(&quoted),
        Err(_) => line.push_str("\"\""),
    }
}

/// The keys every line starts with. A field of the same name is written with a `_` before it.
const RESERVED: [&str; 7] = ["ts", "level", "target", "src", "thread", "spans", "msg"];

/// An event's fields as `,"name":value`. The message is `msg`; the `log` crate's own
/// bookkeeping fields are left out, as `target` and `src` already say it.
struct Fields<'a>(&'a mut String);

impl Fields<'_> {
    fn key(&mut self, field: &Field) -> bool {
        let name = field.name();
        if name.starts_with("log.") {
            return false;
        }
        self.0.push(',');
        if name == "message" {
            push_string(self.0, "msg");
        } else if RESERVED.contains(&name) {
            push_string(self.0, &format!("_{name}"));
        } else {
            push_string(self.0, name);
        }
        self.0.push(':');
        true
    }
}

impl tracing::field::Visit for Fields<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        if self.key(field) {
            push_string(self.0, value);
        }
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        if self.key(field) {
            self.0.push_str(if value { "true" } else { "false" });
        }
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        if self.key(field) {
            let _ = write!(self.0, "{value}");
        }
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        if self.key(field) {
            let _ = write!(self.0, "{value}");
        }
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        if self.key(field) {
            if value.is_finite() {
                let _ = write!(self.0, "{value}");
            } else {
                push_string(self.0, &value.to_string());
            }
        }
    }
    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        if self.key(field) {
            push_string(self.0, &format!("{value:#}"));
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if self.key(field) {
            push_string(self.0, &format!("{value:?}"));
        }
    }
}

/// Opens this run's first part and starts the thread that writes to it.
fn start_writer() -> Result<()> {
    let folder = folder().context("Cannot locate the logs folder")?;
    fs::create_dir_all(&folder).with_context(|| format!("Cannot create {}", folder.display()))?;
    let started = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let (path, file) = open_part(&folder, &started, 1)?;
    let _ = CURRENT.set(path.clone());
    let (sink, lines) = mpsc::sync_channel(QUEUE);
    std::thread::Builder::new()
        .name("log-writer".into())
        .spawn(move || write_lines(lines, folder, started, path, file))
        .context("Cannot start the log writer")?;
    let _ = SINK.set(sink);
    Ok(())
}

fn open_part(folder: &Path, started: &str, part: u32) -> Result<(PathBuf, File)> {
    let mut path = folder.join(format!("flexspeak-{started}-{part:02}.jsonl"));
    let open = |path: &Path| OpenOptions::new().write(true).create_new(true).open(path);
    let file = match open(&path) {
        Ok(file) => file,
        // Two starts in one second: the process ID tells them apart.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            path = folder.join(format!(
                "flexspeak-{started}-{part:02}-{}.jsonl",
                std::process::id()
            ));
            open(&path)?
        }
        Err(error) => return Err(error.into()),
    };
    Ok((path, file))
}

fn write_lines(
    lines: Receiver<Message>,
    folder: PathBuf,
    started: String,
    path: PathBuf,
    file: File,
) {
    let mut out = BufWriter::with_capacity(64 * 1024, file);
    let mut written = 0u64;
    let mut dirty = false;
    let mut part = 1;
    let mut path = path;
    loop {
        match lines.recv_timeout(Duration::from_secs(1)) {
            Ok(Message::Line(line)) => {
                if out.write_all(line.as_bytes()).is_ok() {
                    written += line.len() as u64;
                    dirty = true;
                }
                if written >= PART_BYTES {
                    let _ = out.flush();
                    part += 1;
                    match open_part(&folder, &started, part) {
                        Ok((next, file)) => {
                            let done = std::mem::replace(&mut path, next);
                            out = BufWriter::with_capacity(64 * 1024, file);
                            written = 0;
                            std::thread::spawn(move || compress(&done));
                        }
                        // Carries on in the full part rather than losing lines.
                        Err(_) => written = 0,
                    }
                }
            }
            Ok(Message::Flush(done)) => {
                let _ = out.flush();
                dirty = false;
                let _ = done.try_send(());
            }
            Ok(Message::Discard(done)) => {
                drop(out);
                let _ = fs::remove_file(&path);
                let _ = done.try_send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {
                if dirty {
                    let _ = out.flush();
                    dirty = false;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = out.flush();
                return;
            }
        }
    }
}

/// Gzips a finished log beside itself and removes the original.
fn compress(path: &Path) -> Result<()> {
    let target = path.with_extension("jsonl.gz");
    let partial = path.with_extension("jsonl.gz.partial");
    {
        let mut input = File::open(path)?;
        let output = File::create(&partial)?;
        let mut encoder =
            flate2::write::GzEncoder::new(BufWriter::new(output), flate2::Compression::new(6));
        io::copy(&mut input, &mut encoder)?;
        encoder.finish()?.flush()?;
    }
    fs::rename(&partial, &target)?;
    fs::remove_file(path)?;
    Ok(())
}

/// Gzips earlier runs' logs and removes the oldest beyond the limits.
fn tidy() {
    let Some(folder) = folder() else {
        return;
    };
    let current = current().map(Path::to_path_buf);
    let now = SystemTime::now();
    for entry in logs(&folder) {
        let settled = now
            .duration_since(entry.modified)
            .is_ok_and(|age| age >= SETTLED);
        if entry.path.extension().is_some_and(|e| e == "jsonl")
            && Some(&entry.path) != current.as_ref()
            && settled
            && !in_use(&entry.path)
            && let Err(error) = compress(&entry.path)
        {
            tracing::debug!("Couldn't gzip {}: {error:#}", entry.path.display());
        }
        // Left behind by a gzip that didn't finish.
        if entry.path.extension().is_some_and(|e| e == "partial") && settled {
            let _ = fs::remove_file(&entry.path);
        }
    }
    let mut total = 0u64;
    for entry in logs(&folder).into_iter().rev() {
        if Some(&entry.path) == current.as_ref() {
            continue;
        }
        total += entry.size;
        let old = now
            .duration_since(entry.modified)
            .is_ok_and(|age| age > Duration::from_secs(KEEP_DAYS * 24 * 60 * 60));
        if total > KEEP_BYTES || old {
            let _ = fs::remove_file(&entry.path);
        }
    }
}

/// Whether another process still has `path` open, such as a `--probe` beside the client.
#[cfg(windows)]
pub fn in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // No sharing at all: it opens only when nobody else has it open.
    OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .is_err()
}

#[cfg(not(windows))]
pub fn in_use(_: &Path) -> bool {
    false
}

struct LogFile {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

/// Where the logs in `folder` are, oldest first.
pub fn log_files(folder: &Path) -> Vec<PathBuf> {
    logs(folder).into_iter().map(|log| log.path).collect()
}

/// The logs in `folder`, oldest first: their names start with when the run started.
fn logs(folder: &Path) -> Vec<LogFile> {
    let mut found: Vec<LogFile> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("flexspeak-") && name.contains(".jsonl"))
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some(LogFile {
                path: entry.path(),
                size: meta.len(),
                modified: meta.modified().ok()?,
            })
        })
        .collect();
    found.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()));
    found
}

/// What a diagnostics bundle carries besides the logs, gathered on the UI thread.
pub struct Report {
    /// The settings file's path, read and stripped of secrets in the bundle.
    pub settings: Option<PathBuf>,
    /// The app's state worth seeing at a glance: devices, servers, streams.
    pub state: serde_json::Value,
    /// The Error Log as Settings shows it.
    pub errors: String,
}

/// Zips the recent logs, the settings without secrets, the app's state and the Error Log into
/// the Downloads folder (or the logs folder without one), and returns where.
pub fn save_bundle(report: Report) -> Result<PathBuf> {
    flush(Duration::from_secs(2));
    let folder = folder().context("Cannot locate the logs folder")?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let place = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| folder.clone());
    let path = place.join(format!("flexspeak-diagnostics-{stamp}.zip"));
    let file = File::create(&path).with_context(|| format!("Cannot create {}", path.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let mut taken = 0u64;
    for entry in logs(&folder).into_iter().rev() {
        if taken >= BUNDLE_BYTES {
            break;
        }
        taken += entry.size;
        let Some(name) = entry.path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let gz = name.ends_with(".gz");
        zip.start_file(format!("logs/{name}"), if gz { stored } else { deflated })?;
        // The running log is copied as it is now; it may end mid-line.
        io::copy(&mut File::open(&entry.path)?, &mut zip)?;
    }

    let settings = match report.settings.as_deref().map(fs::read_to_string) {
        Some(Ok(text)) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(mut value) => {
                redact(&mut value);
                serde_json::to_string_pretty(&value)?
            }
            Err(error) => format!("settings.json doesn't parse: {error}"),
        },
        Some(Err(error)) => format!("settings.json can't be read: {error}"),
        None => "No settings file.".into(),
    };
    zip.start_file("settings.json", deflated)?;
    zip.write_all(settings.as_bytes())?;

    let about = serde_json::json!({
        "format": FORMAT,
        "saved": chrono::Local::now().to_rfc3339(),
        "version": env!("CARGO_PKG_VERSION"),
        "build": option_env!("NATIVE_VOICE_BUILD_NUMBER"),
        "os": sysinfo::System::long_os_version().ok(),
        "arch": std::env::consts::ARCH,
        "debug_logging": DEBUG_ON.load(Ordering::Relaxed),
        "log": current(),
        "state": report.state,
    });
    zip.start_file("state.json", deflated)?;
    zip.write_all(serde_json::to_string_pretty(&about)?.as_bytes())?;

    zip.start_file("errors.txt", deflated)?;
    zip.write_all(report.errors.as_bytes())?;
    zip.finish()?;
    tracing::info!(path = %path.display(), "diagnostics saved");
    Ok(path)
}

/// Blanks every value that would let someone in (passwords, sessions, tokens and keys), and
/// the body weight given for the caffeine estimate, which is no one else's business.
fn redact(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                let key = key.to_ascii_lowercase();
                let secret = [
                    "password", "session", "token", "secret", "identity", "private", "weight",
                ]
                .iter()
                .any(|word| key.contains(word));
                let filled = match value {
                    serde_json::Value::String(text) => !text.is_empty(),
                    serde_json::Value::Null => false,
                    _ => true,
                };
                if secret && filled {
                    *value = serde_json::Value::String("(removed)".into());
                } else {
                    redact(value);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With debug logging off, whatever the server said was logged next to nothing: asking
    /// whether to log the message it came in cost the line about it.
    #[test]
    fn a_message_kept_out_of_the_log_takes_no_line_with_it() {
        use std::sync::{Arc, Mutex};
        struct Note(Arc<Mutex<Vec<String>>>);
        impl<S: Subscriber> Layer<S> for Note {
            fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
                let target = event.metadata().target().to_owned();
                self.0.lock().unwrap().push(target);
            }
        }
        let lines = Arc::default();
        let filter = Switchable {
            normal: EnvFilter::new(NORMAL),
            debug: EnvFilter::new(DEBUG),
        };
        let layer = Note(Arc::clone(&lines)).with_filter(filter);
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
            for _ in 0..3 {
                crate::trace_message(&crate::Message::UsageTick);
                tracing::info!(target: "flexspeak::connection", "connected");
            }
        });
        assert_eq!(*lines.lock().unwrap(), ["flexspeak::connection"; 3]);
    }

    /// A native crash leaves its place, the way there and the memory left in the log. The crash
    /// happens in a copy of this test program, which runs only this test, with `LOGS` set.
    #[cfg(windows)]
    #[test]
    fn a_native_crash_says_where_it_was() {
        const LOGS: &str = "NATIVE_VOICE_LOGS";
        const CHILD: &str = "FLEXSPEAK_CRASH_TEST";
        if std::env::var_os(CHILD).is_some() {
            use windows_sys::Win32::System::Diagnostics::Debug::{
                DebugBreak, SEM_NOGPFAULTERRORBOX, SetErrorMode,
            };
            init(true, false, false);
            // SAFETY: no report or dump for this one; then the crash that is wanted.
            unsafe {
                SetErrorMode(SEM_NOGPFAULTERRORBOX);
                DebugBreak();
            }
            return;
        }
        let folder = std::env::temp_dir().join(format!("flexspeak-crash-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "diagnostics::tests::a_native_crash_says_where_it_was",
            ])
            .env(CHILD, "1")
            .env(LOGS, &folder)
            .env_remove("RUST_LOG")
            .output()
            .unwrap();
        assert!(!ended.status.success());
        let log = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
        let lines = fs::read_to_string(log.path())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|line| line["target"] == "flexspeak::crash")
            .collect::<Vec<_>>();
        fs::remove_dir_all(&folder).unwrap();
        let [crash, stack] = lines.as_slice() else {
            panic!("{lines:?}");
        };
        assert_eq!(crash["code"], "0x80000003");
        assert!(
            crash["system_free_mb"]
                .as_u64()
                .is_some_and(|free| free > 0)
        );
        let exe = std::env::current_exe().unwrap();
        let exe = exe.file_name().unwrap().to_string_lossy().into_owned();
        let stack = stack["stack"]
            .as_str()
            .unwrap()
            .split(' ')
            .collect::<Vec<_>>();
        // From the system's own breakpoint through this test down to where its thread began.
        assert!(
            stack[0].to_lowercase().starts_with("kernelbase.dll+0x"),
            "{stack:?}"
        );
        assert!(
            stack.iter().filter(|at| at.starts_with(&exe)).count() > 3,
            "{stack:?}"
        );
        assert!(
            stack.last().unwrap().starts_with("ntdll.dll+0x"),
            "{stack:?}"
        );
    }

    #[test]
    fn redact_blanks_secrets_and_keeps_the_rest() {
        let mut value = serde_json::json!({
            "nickname": "Jan",
            "backend_session": "sealed",
            "servers": [{"address": "ts.example", "password": "sealed", "name": "A"},
                        {"address": "b", "password": ""}],
            "keybinds": {"toggle_mute": "F1"},
            "caffeine_weight_kg": 82,
            "settings_sync_version": 4
        });
        redact(&mut value);
        assert_eq!(value["nickname"], "Jan");
        assert_eq!(value["backend_session"], "(removed)");
        assert_eq!(value["servers"][0]["password"], "(removed)");
        assert_eq!(value["servers"][0]["address"], "ts.example");
        assert_eq!(value["servers"][1]["password"], "");
        assert_eq!(value["keybinds"]["toggle_mute"], "F1");
        assert_eq!(value["caffeine_weight_kg"], "(removed)");
        assert_eq!(value["settings_sync_version"], 4);
    }

    #[test]
    fn events_are_written_as_json_lines() {
        use std::sync::{Arc, Mutex};
        struct Capture(Arc<Mutex<Vec<String>>>);
        impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Capture {
            fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
                let level = level_of(event, true).unwrap();
                self.0.lock().unwrap().push(format_line(event, level, &ctx));
            }
        }
        let lines = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(Capture(lines.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("connect");
            let _entered = span.enter();
            tracing::warn!(count = 3, ratio = 0.5, ok = true, who = ?"Jan", level = 7, "hello \"there\"");
        });
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(value["level"], "WARN");
        assert_eq!(value["msg"], "hello \"there\"");
        assert_eq!(value["count"], 3);
        assert_eq!(value["ratio"], 0.5);
        assert_eq!(value["ok"], true);
        assert_eq!(value["who"], "\"Jan\"");
        assert_eq!(value["spans"], "connect");
        assert_eq!(value["_level"], 7);
        assert!(value["src"].as_str().unwrap().contains("diagnostics.rs"));
        assert!(lines[0].starts_with("{\"ts\":\""));
    }

    /// libwebrtc's lines as they are in real logs. What says nothing is wrong isn't a warning,
    /// and what may be stays one.
    #[test]
    fn harmless_webrtc_lines_are_kept_for_debugging_only() {
        for line in [
            "(stun_port.cc:124): Binding request timed out from 192.168.56.x:55707 (1)",
            "(stun_port.cc:560): Port[4f:0:1:0:host:Net[Hyper-V:172.25.16.x/20:Ethernet:id=1]]: \
             UDP send of 20 bytes to host turn.teamspeak.com:3478 (34.79.37.x:3478) failed with \
             error 10051",
            "(connection.cc:935): Conn[4a:1:Net[VirtualBox:192.168.56.x/24:Ethernet:id=2]:a:1:0:\
             host:udp:192.168.56.x:52708->b:1:1685921535:srflx:udp:176.198.77.x:51|C--I|-|0|0|7|-]\
             : Failed to send STUN ping  err=-1 id=67474b6b",
            "(physical_socket_server.cc:790): Socket::OPT_DSCP not supported.",
        ] {
            assert!(harmless("libwebrtc", line), "{line}");
            assert!(!harmless("flexspeak", line));
        }
        for line in [
            "(video_receive_stream2.cc:863): Failed to decode frame. Return code: -1, SSRC: 7",
            "(srtp_transport.cc:201): Failed to unprotect RTP packet: size=1112, seqnum=5",
            "(connection.cc:1021): Failed to parse a STUN message",
            "Binding request timed out",
            "",
        ] {
            assert!(!harmless("libwebrtc", line), "{line}");
        }
        use std::sync::{Arc, Mutex};
        struct Levels(bool, Arc<Mutex<Vec<Option<Level>>>>);
        impl<S: Subscriber> Layer<S> for Levels {
            fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
                self.1.lock().unwrap().push(level_of(event, self.0));
            }
        }
        for (debug, expected) in [
            (false, [None, Some(Level::WARN)]),
            (true, [Some(Level::DEBUG), Some(Level::WARN)]),
        ] {
            let levels = Arc::default();
            let layer = Levels(debug, Arc::clone(&levels));
            tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
                let line = "(physical_socket_server.cc:790): Socket::OPT_DSCP not supported.";
                tracing::warn!(target: "libwebrtc", "{}", line);
                tracing::warn!(target: "libwebrtc", "{}", "(a.cc:1): Failed to decode frame");
            });
            assert_eq!(*levels.lock().unwrap(), expected);
        }
    }

    #[test]
    fn compress_replaces_the_log_with_a_gzip_of_it() {
        let dir = std::env::temp_dir().join(format!("flexspeak-log-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("flexspeak-20260101-000000-01.jsonl");
        fs::write(&path, "{\"msg\":\"a\"}\n".repeat(1000)).unwrap();
        compress(&path).unwrap();
        assert!(!path.exists());
        let gz = dir.join("flexspeak-20260101-000000-01.jsonl.gz");
        let mut text = String::new();
        io::Read::read_to_string(
            &mut flate2::read::GzDecoder::new(File::open(&gz).unwrap()),
            &mut text,
        )
        .unwrap();
        assert_eq!(text.lines().count(), 1000);
        assert!(fs::metadata(&gz).unwrap().len() < 200);
        let listed = logs(&dir);
        assert_eq!(listed.len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
