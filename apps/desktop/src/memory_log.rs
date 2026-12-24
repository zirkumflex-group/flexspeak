//! The process's memory in the log: a line every minute, at once when it jumps or a watch or
//! share starts or ends, and where the big blocks are while it is large. In November 2026 a
//! session grew to 3+ GB held natively (libwebrtc, dav1d, capture or the GPU driver, not the Rust
//! heap), one 16,576,512-byte block at a time, and the log had no figures to say when or alongside
//! what; these lines are for that.
//!
//! The per-second check reads one counter. The full sample and the walk over the address space
//! run only when a line is written: once a minute, or on a jump, at most every few seconds.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

const TARGET: &str = "flexspeak::memory";
const MIB: u64 = 1 << 20;
/// A line at least this often.
const EVERY: Duration = Duration::from_secs(60);
/// Above this much committed memory the app is past its usual size: jumps count from one leaked
/// block, and the big blocks are mapped with every line.
const LARGE: u64 = 256 * MIB;
/// A line at once when committed memory moved this much since the last one; the smaller step
/// applies above [`LARGE`], under the 16 MB block the November growth came in.
const JUMP: u64 = 64 * MIB;
const LARGE_JUMP: u64 = 12 * MIB;
/// Jump lines at most this often.
const JUMP_GAP: Duration = Duration::from_secs(10);
/// Blocks smaller than this are counted together; only larger sizes are listed.
const BLOCK: u64 = 4 * MIB;

/// Quick-share source checks since the last line. Each one opens screen capture, which on some
/// systems fails inside libwebrtc every time (its DXGI warnings in the log) and falls back.
static QUICK_CHECKS: AtomicU32 = AtomicU32::new(0);

pub fn quick_check() {
    QUICK_CHECKS.fetch_add(1, Ordering::Relaxed);
}

/// What the app is doing, logged with the figures. No names or titles, only what kind of thing.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Activity {
    /// Each watched stream: its phase, codec, decoder, size and frame rate.
    pub watches: Vec<String>,
    /// Each running share: its kind and status, such as "screen · Public · Hardware AV1".
    pub shares: Vec<String>,
    /// The window is in the tray or minimized.
    pub unseen: bool,
}

pub struct Watch {
    next: Instant,
    last: Option<Instant>,
    logged_commit: Option<u64>,
    counts: (usize, usize),
    /// The thread that samples and writes; a full sample takes tens of milliseconds, too long
    /// for the window's thread.
    lines: Option<std::sync::mpsc::Sender<(&'static str, Activity)>>,
}

impl Watch {
    pub fn new(now: Instant) -> Self {
        Self {
            next: now,
            last: None,
            logged_commit: None,
            counts: (0, 0),
            lines: spawn_writer(),
        }
    }

    /// Once a second, whether or not the window shows.
    pub fn tick(&mut self, now: Instant, activity: &Activity) {
        let commit = commit();
        let counts = (activity.watches.len(), activity.shares.len());
        let jumped = |logged: u64, commit: u64| {
            let step = if commit.max(logged) >= LARGE {
                LARGE_JUMP
            } else {
                JUMP
            };
            commit.abs_diff(logged) >= step
        };
        let reason = if self.logged_commit.is_none() {
            "start"
        } else if counts != self.counts {
            "activity"
        } else if let (Some(commit), Some(logged)) = (commit, self.logged_commit)
            && jumped(logged, commit)
            && self.last.is_none_or(|last| now >= last + JUMP_GAP)
        {
            "jump"
        } else if now >= self.next {
            "minute"
        } else {
            return;
        };
        self.counts = counts;
        self.next = now + EVERY;
        self.last = Some(now);
        self.logged_commit = commit.or(Some(0));
        if let Some(lines) = &self.lines {
            let _ = lines.send((reason, activity.clone()));
        }
    }
}

fn spawn_writer() -> Option<std::sync::mpsc::Sender<(&'static str, Activity)>> {
    let (tx, rx) = std::sync::mpsc::channel::<(&'static str, Activity)>();
    std::thread::Builder::new()
        .name("flexspeak-memory".into())
        .spawn(move || {
            // The block sizes the last map listed, so an unchanged map isn't written again.
            let mut mapped = Vec::new();
            while let Ok((reason, activity)) = rx.recv() {
                let figures = Figures::sample();
                log(reason, &figures, &activity);
                if figures.commit.is_some_and(|commit| commit >= LARGE)
                    && let Some(map) = Map::walk()
                    && map.largest != mapped
                {
                    log_map(reason, &map);
                    mapped = map.largest;
                }
            }
        })
        .inspect_err(|error| tracing::warn!(target: TARGET, "No memory lines: {error}"))
        .ok()?;
    Some(tx)
}

fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(MIB)
}

fn log(reason: &str, figures: &Figures, activity: &Activity) {
    let heap = crate::memory::snapshot();
    tracing::info!(
        target: TARGET,
        reason,
        commit_mb = figures.commit.map(mib),
        peak_commit_mb = figures.peak_commit.map(mib),
        working_set_mb = figures.working_set.map(mib),
        private_working_set_mb = figures.private_working_set.map(mib),
        heap_mb = mib(heap.live),
        heap_peak_mb = mib(heap.peak),
        gpu_local_mb = figures.gpu_local.map(mib),
        gpu_shared_mb = figures.gpu_shared.map(mib),
        handles = figures.handles,
        threads = figures.threads,
        gdi = figures.gdi,
        user = figures.user,
        system_free_mb = crate::memory::free().map(|bytes| bytes / MIB),
        watches = activity.watches.join("; "),
        shares = activity.shares.join("; "),
        unseen = activity.unseen,
        quick_checks = QUICK_CHECKS.swap(0, Ordering::Relaxed),
        "memory"
    );
}

/// Where committed memory sits: private, mapped (GPU shared memory shows here) and loaded
/// modules, and the sizes of the largest private blocks with how many of each. Written when
/// that list changes, so a block size whose count keeps rising is what leaks.
fn log_map(reason: &str, map: &Map) {
    let largest = map
        .largest
        .iter()
        .map(|(size, count)| format!("{size} B x{count}"))
        .collect::<Vec<_>>()
        .join(", ");
    tracing::info!(
        target: TARGET,
        reason,
        private_mb = mib(map.private),
        mapped_mb = mib(map.mapped),
        image_mb = mib(map.image),
        small_private_mb = mib(map.small),
        largest,
        "memory map"
    );
}

/// The process's own figures; `None` where the system doesn't say.
#[derive(Debug, Default)]
struct Figures {
    /// Private committed memory: what Task Manager calls commit size, and what grows in a leak
    /// even while Windows pages it out of the working set.
    commit: Option<u64>,
    peak_commit: Option<u64>,
    working_set: Option<u64>,
    private_working_set: Option<u64>,
    /// GPU memory this process uses, on the card and in shared system memory.
    gpu_local: Option<u64>,
    gpu_shared: Option<u64>,
    handles: Option<u32>,
    threads: Option<u32>,
    gdi: Option<u32>,
    user: Option<u32>,
}

#[derive(Debug, Default)]
struct Map {
    private: u64,
    mapped: u64,
    image: u64,
    /// Private blocks under [`BLOCK`], together.
    small: u64,
    /// The private block sizes from [`BLOCK`] up holding the most memory, largest total first.
    largest: Vec<(u64, u32)>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Map {
    /// Small blocks' total, and the busiest larger block sizes with counts, at most eight.
    fn largest(blocks: impl IntoIterator<Item = u64>) -> (u64, Vec<(u64, u32)>) {
        let mut small = 0;
        let mut sizes = std::collections::HashMap::<u64, u32>::new();
        for size in blocks {
            if size < BLOCK {
                small += size;
            } else {
                *sizes.entry(size).or_default() += 1;
            }
        }
        let mut largest = sizes.into_iter().collect::<Vec<_>>();
        largest.sort_by_key(|(size, count)| std::cmp::Reverse((size * u64::from(*count), *size)));
        largest.truncate(8);
        (small, largest)
    }
}

#[cfg(windows)]
fn commit() -> Option<u64> {
    counters().map(|info| info.PrivateUsage as u64)
}

#[cfg(windows)]
fn counters() -> Option<windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX2> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::GetCurrentProcess,
    };
    let mut info = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: GetCurrentProcess is a valid pseudo-handle; the buffer and size match EX2.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut info as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            info.cb,
        )
    };
    (ok != 0).then_some(info)
}

#[cfg(windows)]
impl Figures {
    fn sample() -> Self {
        use windows_sys::Win32::System::Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
            GetProcessHandleCount,
        };
        let mut figures = Self::default();
        if let Some(info) = counters() {
            figures.commit = Some(info.PrivateUsage as u64);
            figures.peak_commit = Some(info.PeakPagefileUsage as u64);
            figures.working_set = Some(info.WorkingSetSize as u64);
            // Older Windows fills only the EX prefix and leaves this zero.
            figures.private_working_set =
                Some(info.PrivateWorkingSetSize as u64).filter(|bytes| *bytes > 0);
        }
        // SAFETY: GetCurrentProcess is a valid pseudo-handle; the count is a plain out value.
        unsafe {
            let process = GetCurrentProcess();
            let mut handles = 0;
            if GetProcessHandleCount(process, &mut handles) != 0 {
                figures.handles = Some(handles);
            }
            figures.gdi = Some(GetGuiResources(process, GR_GDIOBJECTS));
            figures.user = Some(GetGuiResources(process, GR_USEROBJECTS));
        }
        figures.threads = threads();
        if let Some((local, shared)) = gpu() {
            figures.gpu_local = Some(local);
            figures.gpu_shared = Some(shared);
        }
        figures
    }
}

/// This process's threads, from a snapshot of the system's.
#[cfg(windows)]
fn threads() -> Option<u32> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
    };
    let pid = std::process::id();
    // SAFETY: The snapshot handle is checked and closed; the entry's size is set before use.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..std::mem::zeroed()
        };
        let mut count = 0;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                count += 1;
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(count)
    }
}

/// GPU memory this process uses on every hardware adapter: on the card, and shared system
/// memory, as DXGI reports it per process.
#[cfg(windows)]
fn gpu() -> Option<(u64, u64)> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
        IDXGIFactory1,
    };
    use windows_core::Interface;
    // SAFETY: DXGI calls on COM interfaces the factory hands out; out structures are owned here.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let (mut local, mut shared) = (0, 0);
        let mut index = 0;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let Ok(adapter) = adapter.cast::<IDXGIAdapter3>() else {
                continue;
            };
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                .is_ok()
            {
                local += info.CurrentUsage;
            }
            if adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut info)
                .is_ok()
            {
                shared += info.CurrentUsage;
            }
        }
        Some((local, shared))
    }
}

#[cfg(windows)]
impl Map {
    /// One pass over this process's address space, by allocation: a block is everything one
    /// VirtualAlloc reserved and has committed.
    fn walk() -> Option<Self> {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery,
        };
        let mut map = Self::default();
        let mut blocks = std::collections::HashMap::<usize, u64>::new();
        let mut address = 0usize;
        loop {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: VirtualQuery only describes the address; the out structure is owned here.
            let size = unsafe {
                VirtualQuery(
                    address as *const _,
                    &mut info,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if size == 0 || info.RegionSize == 0 {
                break;
            }
            if info.State == MEM_COMMIT {
                let bytes = info.RegionSize as u64;
                match info.Type {
                    MEM_PRIVATE => {
                        map.private += bytes;
                        *blocks.entry(info.AllocationBase as usize).or_default() += bytes;
                    }
                    MEM_MAPPED => map.mapped += bytes,
                    MEM_IMAGE => map.image += bytes,
                    _ => {}
                }
            }
            let Some(next) = (info.BaseAddress as usize).checked_add(info.RegionSize) else {
                break;
            };
            address = next;
        }
        (map.small, map.largest) = Self::largest(blocks.into_values());
        Some(map)
    }
}

#[cfg(not(windows))]
fn commit() -> Option<u64> {
    None
}

#[cfg(not(windows))]
impl Figures {
    fn sample() -> Self {
        Self::default()
    }
}

#[cfg(not(windows))]
impl Map {
    fn walk() -> Option<Self> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busiest_block_sizes_come_first() {
        let blocks = [
            16_576_512,
            16_576_512,
            16_576_512,
            33_554_432,
            4096,
            2 * MIB,
            6 * MIB,
        ];
        let (small, largest) = Map::largest(blocks);
        assert_eq!(small, 4096 + 2 * MIB);
        assert_eq!(
            largest,
            vec![(16_576_512, 3), (33_554_432, 1), (6 * MIB, 1)]
        );
    }

    #[test]
    fn a_watch_logs_at_start_and_then_waits() {
        let now = Instant::now();
        let mut watch = Watch::new(now);
        let idle = Activity::default();
        watch.tick(now, &idle);
        assert!(watch.logged_commit.is_some());
        assert_eq!(watch.next, now + EVERY);
        // A watch starting logs at once, not a minute later.
        let watching = Activity {
            watches: vec!["AV1 dav1d 2560x1440 30 fps".into()],
            ..Activity::default()
        };
        watch.tick(now + Duration::from_secs(1), &watching);
        assert_eq!(watch.counts, (1, 0));
        assert_eq!(watch.next, now + Duration::from_secs(1) + EVERY);
    }

    #[cfg(windows)]
    #[test]
    fn the_process_has_figures_and_a_map() {
        let started = Instant::now();
        let figures = Figures::sample();
        let sampled = started.elapsed();
        let map = Map::walk().unwrap();
        // It runs on the UI thread with each line.
        eprintln!("sample {sampled:?}, map {:?}", started.elapsed() - sampled);
        assert!(figures.commit.is_some_and(|bytes| bytes > 0));
        assert!(figures.threads.is_some_and(|threads| threads > 0));
        assert!(figures.handles.is_some_and(|handles| handles > 0));
        assert!(map.private > 0 && map.image > 0);
    }
}
