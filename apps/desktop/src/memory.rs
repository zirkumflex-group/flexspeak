//! The app's own memory, counted as it is taken and given back, and how much the computer has
//! left to give.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering},
};

pub struct TrackedAllocator {
    live: AtomicU64,
    peak: AtomicU64,
}

impl TrackedAllocator {
    const fn new() -> Self {
        Self {
            live: AtomicU64::new(0),
            peak: AtomicU64::new(0),
        }
    }

    fn add(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        #[cfg(test)]
        thread_delta(bytes as i64);
        let live = self
            .live
            .fetch_add(bytes as u64, Ordering::Relaxed)
            .saturating_add(bytes as u64);
        if live > self.peak.load(Ordering::Relaxed) {
            self.peak.fetch_max(live, Ordering::Relaxed);
        }
    }

    fn sub(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        #[cfg(test)]
        thread_delta(-(bytes as i64));
        self.live.fetch_sub(bytes as u64, Ordering::Relaxed);
    }

    fn snapshot(&self) -> HeapUsage {
        HeapUsage {
            live: self.live.load(Ordering::Relaxed),
            peak: self.peak.load(Ordering::Relaxed),
        }
    }
}

// SAFETY: Every allocation operation is forwarded unchanged to System. The
// bookkeeping uses only non-allocating, non-panicking atomic operations and
// never reads or modifies the allocation's contents or alignment.
unsafe impl GlobalAlloc for TrackedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.add(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            self.add(layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe {
            System.dealloc(ptr, layout);
        }
        self.sub(layout.size());
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(ptr, layout, size) };
        if !result.is_null() {
            if size >= layout.size() {
                self.add(size - layout.size());
            } else {
                self.sub(layout.size() - size);
            }
        }
        result
    }
}

#[global_allocator]
static ALLOCATOR: TrackedAllocator = TrackedAllocator::new();

#[derive(Debug, Clone, Copy, Default)]
pub struct HeapUsage {
    pub live: u64,
    pub peak: u64,
}

pub fn snapshot() -> HeapUsage {
    ALLOCATOR.snapshot()
}

/// How much more memory this process can still be given: what the whole computer has left,
/// page file included. `None` where the system doesn't say.
pub fn free() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is owned here and its size is set.
        let read = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        read.then_some(status.ullAvailPageFile)
    }
    #[cfg(not(windows))]
    None
}

/// Whether `bytes` more can be had right now. For large blocks that libwebrtc allocates, which
/// ends the whole app when it is refused one: on 2026-12-24 a browser took all the memory there
/// was for two seconds, twice, and a shared screen's next picture was the end each time.
pub fn room_for(bytes: usize) -> bool {
    // Asking for the block would settle it as well, but then the memory log takes the block for
    // a jump now and then. A test's limit counts only for its own process, which `free` misses.
    if !cfg!(test) && free().is_some_and(|free| free >= bytes as u64) {
        return true;
    }
    // Windows may still enlarge its page file for whoever asks. Not through `ALLOCATOR`, whose
    // peak would count it.
    let Ok(layout) = Layout::from_size_align(bytes.max(1), 16) else {
        return false;
    };
    // SAFETY: the layout isn't empty; the block is given back at once with the same layout.
    unsafe {
        let block = std::hint::black_box(System.alloc(layout));
        if block.is_null() {
            return false;
        }
        System.dealloc(block, layout);
    }
    true
}

// Tests run in parallel, so a test that bounds its own allocations counts only its thread's.
// The const-initialised cell needs no allocation and no destructor, and `try_with` never panics.
#[cfg(test)]
thread_local! {
    static THREAD_LIVE: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn thread_delta(bytes: i64) {
    let _ = THREAD_LIVE.try_with(|live| live.set(live.get() + bytes));
}

/// Bytes this thread has allocated and not freed (test builds only).
#[cfg(test)]
pub fn thread_live() -> i64 {
    THREAD_LIVE
        .try_with(std::cell::Cell::get)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocator_tracks_alignment_zeroing_growth_shrink_and_free() {
        // A private counter avoids interference from allocations by other tests.
        let allocator = TrackedAllocator::new();
        let layout = Layout::from_size_align(128, 64).unwrap();
        unsafe {
            let mut ptr = allocator.alloc_zeroed(layout);
            assert!(!ptr.is_null());
            assert_eq!(ptr as usize % 64, 0);
            assert!(
                std::slice::from_raw_parts(ptr, 128)
                    .iter()
                    .all(|byte| *byte == 0)
            );
            ptr.write_bytes(42, 128);
            ptr = allocator.realloc(ptr, layout, 512);
            assert!(!ptr.is_null());
            assert_eq!(allocator.snapshot().live, 512);
            assert_eq!(allocator.snapshot().peak, 512);
            assert!(
                std::slice::from_raw_parts(ptr, 128)
                    .iter()
                    .all(|byte| *byte == 42)
            );
            let large = Layout::from_size_align(512, 64).unwrap();
            ptr = allocator.realloc(ptr, large, 64);
            assert!(!ptr.is_null());
            assert_eq!(allocator.snapshot().live, 64);
            allocator.dealloc(ptr, Layout::from_size_align(64, 64).unwrap());
        }
        assert_eq!(allocator.snapshot().live, 0);
        assert_eq!(allocator.snapshot().peak, 512);
    }
}
