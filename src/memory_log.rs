//! The process's memory in the log: a line every minute, at once when it jumps or a watch or
//! share starts or ends, and where the big blocks are once it gets large. In November 2026 a
//! session grew to 3+ GB held natively (libwebrtc, dav1d, capture or the GPU driver, not the Rust
//! heap), and the log had no figures to say when or alongside what; these lines are for that.
//!
//! Everything here is cheap: the per-second check reads one counter, and the walk over the
//! address space runs only when memory crosses a mark.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

const TARGET: &str = "flexspeak::memory";
const MIB: u64 = 1 << 20;
/// A line at least this often.
const EVERY: Duration = Duration::from_secs(60);
/// A line at once when committed memory moved this much since the last one.
const JUMP: u64 = 64 * MIB;
/// Where the big blocks are, first at this much committed memory, then every step above it.
const FIRST_MAP: u64 = 1024 * MIB;
const MAP_STEP: u64 = 512 * MIB;
/// Below this, a jump doesn't also map the blocks; starting up alone passes it.
const MAP_ON_JUMP: u64 = 512 * MIB;

/// Quick-share source checks since the last line, and how many of them failed. Each one opens
/// screen capture, which on some systems fails over and over.
static QUICK_CHECKS: AtomicU32 = AtomicU32::new(0);
static QUICK_FAILURES: AtomicU32 = AtomicU32::new(0);

pub fn quick_check(ok: bool) {
    QUICK_CHECKS.fetch_add(1, Ordering::Relaxed);
    if !ok {
        QUICK_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}

/// What the app is doing, logged with the figures. No names or titles, only what kind of thing.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Activity {
    /// Each watched stream: codec, decoder, size and frame rate.
    pub watches: Vec<String>,
    /// Each running share: its kind and status, such as "Screen · Hardware AV1 · Fast capture".
    pub shares: Vec<String>,
    /// The window is in the tray or minimized.
    pub unseen: bool,
}

pub struct Watch {
    next: Instant,
    logged_commit: Option<u64>,
    next_map: u64,
    counts: (usize, usize),
}

impl Watch {
    pub fn new(now: Instant) -> Self {
        Self {
            next: now,
            logged_commit: None,
            next_map: FIRST_MAP,
            counts: (0, 0),
        }
    }

    /// Once a second, whether or not the window shows.
    pub fn tick(&mut self, now: Instant, activity: &Activity) {
        let commit = commit();
        let counts = (activity.watches.len(), activity.shares.len());
        let reason = if self.logged_commit.is_none() {
            "start"
        } else if counts != self.counts {
            "activity"
        } else if let (Some(commit), Some(logged)) = (commit, self.logged_commit)
            && commit.abs_diff(logged) >= JUMP
        {
            "jump"
        } else if now >= self.next {
            "minute"
        } else {
            return;
        };
        self.counts = counts;
        self.next = now + EVERY;
        let figures = Figures::sample();
        self.logged_commit = figures.commit.or(commit).or(Some(0));
        log(reason, &figures, activity);
        if let Some(commit) = figures.commit {
            let crossed = commit >= self.next_map;
            if crossed || (reason == "jump" && commit >= MAP_ON_JUMP) {
                map(reason);
            }
            if crossed {
                self.next_map = (commit / MAP_STEP + 1) * MAP_STEP;
            }
        }
    }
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
        watches = activity.watches.join("; "),
        shares = activity.shares.join("; "),
        unseen = activity.unseen,
        quick_checks = QUICK_CHECKS.swap(0, Ordering::Relaxed),
        quick_failures = QUICK_FAILURES.swap(0, Ordering::Relaxed),
        "memory"
    );
}

/// Where committed memory sits: private, mapped (GPU shared memory shows here) and loaded
/// modules, and the sizes of the largest private blocks with how many of each. A block size
/// that keeps coming back in growing numbers is what leaks.
fn map(reason: &str) {
    let Some(map) = Map::walk() else {
        return;
    };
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
    /// Private blocks under 1 MiB, together.
    small: u64,
    /// The private block sizes of 1 MiB and more holding the most memory, largest total first.
    largest: Vec<(u64, u32)>,
}

impl Map {
    /// The busiest block sizes from (size, count) pairs, at most eight.
    fn largest(blocks: impl IntoIterator<Item = u64>) -> (u64, Vec<(u64, u32)>) {
        let mut small = 0;
        let mut sizes = std::collections::HashMap::<u64, u32>::new();
        for size in blocks {
            if size < MIB {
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
            8192,
            2 * MIB,
        ];
        let (small, largest) = Map::largest(blocks);
        assert_eq!(small, 12288);
        assert_eq!(
            largest,
            vec![(16_576_512, 3), (33_554_432, 1), (2 * MIB, 1)]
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
        let figures = Figures::sample();
        assert!(figures.commit.is_some_and(|bytes| bytes > 0));
        assert!(figures.threads.is_some_and(|threads| threads > 0));
        assert!(figures.handles.is_some_and(|handles| handles > 0));
        let map = Map::walk().unwrap();
        assert!(map.private > 0 && map.image > 0);
    }
}
