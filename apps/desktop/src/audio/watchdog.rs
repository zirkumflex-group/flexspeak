//! Sound that stopped by itself: a device whose callbacks no longer come.

#[cfg(target_os = "ios")]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(any(target_os = "ios", test))]
use std::time::{Duration, Instant};

use crossbeam_queue::ArrayQueue;

/// How long a stream may go without a callback before it counts as stopped. Callbacks come at
/// least every 100 ms, also while muted or silent.
#[cfg(any(target_os = "ios", test))]
const STALLED_AFTER: Duration = Duration::from_secs(2);

/// Notices streams that stopped without an error: a phone call that never says it is over, or
/// AirPods that drop out halfway through connecting, leave them open and silent for good.
#[cfg(any(target_os = "ios", test))]
pub(super) struct Watchdog {
    /// The callback counts last seen, the microphone's and the playback's, and when each grew.
    seen: [(u64, Instant); 2],
    /// The microphone has run since the devices opened. One that never starts is left alone,
    /// since opening the devices over and over for it would break up what is heard.
    captured: bool,
}

#[cfg(any(target_os = "ios", test))]
impl Watchdog {
    pub(super) fn new(counts: [u64; 2], now: Instant) -> Self {
        Self {
            seen: counts.map(|count| (count, now)),
            captured: false,
        }
    }

    pub(super) fn stalled(&mut self, counts: [u64; 2], now: Instant) -> bool {
        self.captured |= self.seen[0].0 != counts[0];
        for (seen, count) in self.seen.iter_mut().zip(counts) {
            if seen.0 != count {
                *seen = (count, now);
            }
        }
        let still =
            |index: usize| now.saturating_duration_since(self.seen[index].1) >= STALLED_AFTER;
        still(1) || (self.captured && still(0))
    }
}

/// How often the microphone's and the playback's callbacks have run.
#[cfg(target_os = "ios")]
pub(super) static CALLBACKS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

#[cfg(target_os = "ios")]
pub(super) fn callbacks() -> [u64; 2] {
    [
        CALLBACKS[0].load(Ordering::Relaxed),
        CALLBACKS[1].load(Ordering::Relaxed),
    ]
}

/// iOS keeps a stream running across route changes, such as AirPods connecting, and CPAL still
/// reports them as errors.
#[cfg(any(target_os = "ios", test))]
pub(super) fn is_route_change(kind: cpal::ErrorKind, text: &str) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::StreamInvalidated
    ) && text.contains("Audio route changed")
}

pub(crate) fn report_stream_error(error: cpal::Error, errors: &ArrayQueue<String>) {
    #[cfg(target_os = "ios")]
    if is_route_change(error.kind(), &error.to_string()) {
        return;
    }
    // CPAL continues the stream after an xrun; a dropped buffer is not a device failure.
    if error.kind() != cpal::ErrorKind::Xrun {
        let _ = errors.push(error.to_string());
    }
}
