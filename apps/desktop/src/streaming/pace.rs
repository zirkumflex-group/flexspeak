//! What a running share sends and when, worked out from the clock and the connection's numbers
//! alone. Nothing here touches a device or a connection.
// Linux neither watches nor shares.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]

use super::publishing::{Quality, Struggle};
use std::time::{Duration, Instant};

/// One block of shared sound, as WebRTC takes it.
pub const BLOCK: Duration = Duration::from_millis(10);
/// How long the capture may give nothing before silence takes its place. Its blocks come
/// unevenly, and silence put where one is only late would be heard as a hole.
const LATE: Duration = Duration::from_millis(30);
/// The most silence sent at once. After a longer pause (the computer slept) the viewer starts
/// afresh rather than being sent all of it.
const CATCH_UP: u32 = 10;

/// Keeps a share's sound in step with the clock. The sound's timestamps count what was sent,
/// so where nothing plays silence has to go out, or whatever plays next arrives late.
///
/// Sound itself goes out as it was captured, whatever the clock says: a sound card's clock is
/// never quite this computer's, and the viewer's player stretches the difference away.
#[derive(Debug, Default)]
pub struct SoundClock {
    /// Up to when sound or silence has gone out.
    covered: Option<Instant>,
    /// Silence is standing in for the capture.
    silent: bool,
}

impl SoundClock {
    /// `blocks` of sound are about to go out: how many blocks of silence belong before them.
    pub fn sound(&mut self, now: Instant, blocks: u32) -> u32 {
        let missing = match self.covered.replace(now) {
            Some(covered) if self.silent => {
                Self::blocks(now.saturating_duration_since(covered)).saturating_sub(blocks)
            }
            _ => 0,
        };
        self.silent = false;
        missing.min(CATCH_UP)
    }

    /// The capture gave nothing: how many blocks of silence are due.
    pub fn silence(&mut self, now: Instant) -> u32 {
        let covered = *self.covered.get_or_insert(now);
        let behind = now.saturating_duration_since(covered);
        if !self.silent && behind < LATE {
            return 0;
        }
        self.silent = true;
        let due = Self::blocks(behind);
        if due > CATCH_UP {
            self.covered = Some(now);
            return CATCH_UP;
        }
        self.covered = Some(covered + BLOCK * due);
        due
    }

    fn blocks(time: Duration) -> u32 {
        (time.as_millis() / BLOCK.as_millis()) as u32
    }
}

/// How long the same picture goes out at the full rate after it last changed. An encoder needs
/// a few tries at a picture to make it sharp.
const SHARPEN: Duration = Duration::from_millis(1500);
/// The longest the same picture waits to go out again after that. A gap much longer counts as
/// a freeze where it is watched, and a viewer who asks for a whole picture waits this long.
const STILL: Duration = Duration::from_millis(150);

/// When a share's next picture goes out. Windows gives one only when the screen changes, while
/// encoders expect a steady stream, so the last one is sent again meanwhile.
#[derive(Debug)]
pub struct Pictures {
    interval: Duration,
    last: Option<Instant>,
    /// Whether that one was new, so the next new one is due about now.
    last_new: bool,
    /// When the picture last changed, or something needed it at the full rate.
    changed: Instant,
}

impl Pictures {
    pub fn new(interval: Duration, now: Instant) -> Self {
        Self {
            interval,
            last: None,
            last_new: false,
            changed: now,
        }
    }

    /// Back to the full rate: a viewer joined or needs a whole picture, or the quality changed.
    pub fn wake(&mut self, now: Instant) {
        self.changed = now;
    }

    pub fn set_interval(&mut self, interval: Duration, now: Instant) {
        self.interval = interval;
        self.wake(now);
    }

    /// Whether a picture may go out now, `new` or the last one again.
    pub fn due(&self, new: bool, now: Instant) -> bool {
        let Some(last) = self.last else {
            return true;
        };
        // In quarters of the interval, a little less than meant, so a check that comes a moment
        // early isn't put off to the next one.
        let quarters = if new {
            // Closer together, WebRTC drops one of the two to keep the frame rate.
            return now.saturating_duration_since(last) >= self.interval * 3 / 5;
        } else if now.saturating_duration_since(self.changed) < SHARPEN {
            if self.last_new { 6 } else { 3 }
        } else {
            let steps = (STILL.as_micros() / self.interval.as_micros().max(1)).max(1) as u32;
            steps * 4 - 1
        };
        now.saturating_duration_since(last) >= self.interval * quarters / 4
    }

    /// One went out.
    pub fn sent(&mut self, new: bool, now: Instant) {
        self.last = Some(now);
        self.last_new = new;
        if new {
            self.changed = now;
        }
    }
}

/// The least a viewer's connection is taken to carry, in bit/s. libwebrtc takes one late packet
/// for a full line and cuts its estimate to what it just sent, which for a still screen is next
/// to nothing. The picture that moves next then came through at two or four frames a second
/// until the estimate had climbed back.
const FLOOR: u64 = 600_000;
/// How much more than a moving picture needs an untroubled line is taken to carry once its
/// estimate was [`PROVEN`] times that. The estimate falls just as wrongly on a line that took
/// 7 Mbit/s a moment ago, up to 150 times an hour, and [`FLOOR`] is too little for a large picture.
const SPARE: f64 = 1.1;
const PROVEN: u64 = 2;
/// How much a round trip may grow, beside doubling, before such a line gives that up. Of 483 sharp
/// falls in the logs up to 24 December 2026 all but 12 came with less, and all but 21 with nothing
/// lost.
const UNEASY: Duration = Duration::from_millis(100);
/// What a line that is full is still taken to carry beside the sound, in bit/s. With nothing at
/// all libwebrtc went down to 30 kbit/s, where one lost packet is a tenth of them, and the
/// picture stood still for 10 to 20 seconds on a line that carried 5 Mbit/s right after.
const LAST_FLOOR: u64 = 200_000;
/// What a pixel of a picture needs at least, in bits, to look like more than a smear.
const BITS_PER_PIXEL: f64 = 0.015;
/// How a picture gives way, step by step: the share of the frame rate with "Keep It Sharp", and
/// how many times smaller each side is with "Keep It Smooth".
const STEPS: [(f64, f64); 4] = [(1.0, 1.0), (0.5, 1.5), (0.25, 2.0), (1.0 / 6.0, 3.0)];
/// The frame rate never gives way below this.
const LEAST_FPS: f64 = 5.0;
/// Readings in a row before a picture gives way, and before it takes a step back.
const WORSE: u32 = 3;
const BETTER: u32 = 5;
/// Readings in a row before the full frame rate is back at once, on a line without trouble that
/// has this many times what it needs. There the longer wait only kept the picture slow.
const PLENTY: u32 = 2;
const PLENTY_OF: f64 = 2.0;
/// Readings in a row that make a line full, and that a full line then has to be fine for before
/// it gets its floor back, if it carries that much by now. That wait doubles each time, up to
/// the limit.
const FULL: u32 = 3;
const CLEAR: u32 = 15;
const CLEAR_MAX: u32 = 240;
/// After how many readings an estimate that fell by half is measured anew, and when the fall is
/// taken for what the connection carries now.
const MEASURE: [u32; 3] = [1, 2, 4];
const GIVE_UP: u32 = 6;

/// How one viewer's video does, read every two seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// What the encoder may use, and what it did, in bit/s.
    pub target: f64,
    pub sent: f64,
    /// The share of packets lost since the last report, 0 to 1.
    pub lost: f64,
    pub round_trip: Duration,
}

/// What one viewer's connection gets out of the share's quality.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub fps: f64,
    /// How many times smaller each side of the picture is.
    pub shrink: f64,
    /// The least its connection is taken to carry, in bit/s. Without one, libwebrtc's own.
    pub floor: Option<u64>,
}

/// What a reading calls for.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Next {
    /// The limits changed.
    pub changed: bool,
    /// The rate to measure the connection at, in bit/s.
    pub measure: Option<u64>,
}

/// One viewer's connection over time. A step is taken only once several readings agree, and
/// back more slowly still, so a hiccup changes nothing and the picture doesn't seesaw.
#[derive(Debug)]
pub struct Line {
    step: usize,
    /// Readings in a row that called for less, and the mildest step among them.
    worse: (u32, usize),
    /// Readings in a row that had room for more, and the most careful step among them.
    better: (u32, usize),
    /// Readings in a row without trouble and with plenty of room for the full frame rate.
    plenty: u32,
    /// The line is full, so little holds its estimate up.
    full: bool,
    /// Readings in a row against what `full` says.
    turning: u32,
    /// How many of those it takes to give the floor back.
    clear: u32,
    /// The least a line that proved to carry far more is taken to carry, in bit/s, until its
    /// first trouble.
    proven: Option<u64>,
    /// For comparing with a line that has only the usual floor.
    #[cfg(test)]
    pub(super) usual_floor: bool,
    /// The shortest round trip so far, which a full line's queue adds to.
    shortest: Option<Duration>,
    /// The most the encoder was given before the estimate fell, in bit/s.
    best: f64,
    /// Readings since then.
    fallen: u32,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            step: 0,
            worse: (0, 0),
            better: (0, 0),
            plenty: 0,
            full: false,
            turning: 0,
            clear: CLEAR,
            proven: None,
            #[cfg(test)]
            usual_floor: false,
            shortest: None,
            best: 0.0,
            fallen: 0,
        }
    }
}

/// The frame rate `step` leaves of `fps`.
fn fps_at(fps: f64, step: usize) -> f64 {
    (fps * STEPS[step].0).max(LEAST_FPS.min(fps))
}

/// The least a line that isn't full is taken to carry of a share of `quality`, in bit/s.
fn floor(quality: Quality) -> u64 {
    FLOOR.min(most_floor(quality))
}

/// No floor takes more than this of what was picked.
fn most_floor(quality: Quality) -> u64 {
    (quality.bitrate() + quality.audio_bitrate()) * 3 / 4
}

/// What the sound and a picture of `pixels` that moves at its full rate take, in bit/s.
fn enough(quality: Quality, pixels: u32) -> u64 {
    (need(quality, pixels, 0) * SPARE) as u64 + quality.audio_bitrate()
}

/// What `step` needs in bit/s to be worth sending. A cap picked low is what the person wanted,
/// so a picture doesn't give way before well under it.
fn need(quality: Quality, pixels: u32, step: usize) -> f64 {
    let fps = f64::from(quality.fps());
    let full = (f64::from(pixels) * fps * BITS_PER_PIXEL).min(quality.bitrate() as f64 / 3.0);
    match quality.struggle {
        Struggle::Sharpness => full * fps_at(fps, step) / fps,
        Struggle::Smoothness => full / STEPS[step].1.powi(2),
    }
}

/// The fullest step a video of `rate` bit/s is worth sending at.
fn step_for(quality: Quality, pixels: u32, rate: f64) -> usize {
    (0..STEPS.len())
        .find(|step| rate >= need(quality, pixels, *step))
        .unwrap_or(STEPS.len() - 1)
}

impl Line {
    /// Takes a reading into account; what follows from it. `pixels` is the size of the share's
    /// picture. With `adapts` off the picture is left as it is, for one that libwebrtc already
    /// shrinks by itself.
    pub fn read(&mut self, reading: Reading, quality: Quality, pixels: u32, adapts: bool) -> Next {
        let before = (self.step, self.full, self.proven);
        let (troubled, mut measure) = self.follow_queue(&reading, quality);
        // Until the connection is up the encoder gets nothing, which says nothing of the line.
        if reading.target > 0.0 {
            self.follow_proof(&reading, quality, pixels);
            let fell = self.follow_estimate(reading.target, quality, troubled);
            measure = measure.or(fell);
            if adapts {
                self.follow_rate(&reading, quality, pixels, troubled);
            } else {
                self.step = 0;
            }
        }
        Next {
            changed: before != (self.step, self.full, self.proven),
            measure,
        }
    }

    /// A line that loses packets, or holds them back ever longer, carries less than it is sent.
    /// Then the floor would only flood it, and would again on one that is fine only without it,
    /// so all it keeps is enough for the sound and a slow picture.
    /// Such a line is measured instead, less and less often as each time takes some of the
    /// picture, and gets the floor back once it carries it. Whether this reading shows trouble,
    /// and what to measure the line at.
    fn follow_queue(&mut self, reading: &Reading, quality: Quality) -> (bool, Option<u64>) {
        let mut queued = false;
        if !reading.round_trip.is_zero() {
            let shortest = self.shortest.map_or(reading.round_trip, |shortest| {
                shortest.min(reading.round_trip)
            });
            self.shortest = Some(shortest);
            queued = reading.round_trip > shortest * 3 + Duration::from_millis(300);
        }
        let troubled = reading.lost > 0.05 || queued;
        if troubled == self.full {
            self.turning = 0;
            return (troubled, None);
        }
        self.turning += 1;
        if !self.full {
            if self.turning >= FULL {
                self.turning = 0;
                self.full = true;
            }
        } else if self.turning >= self.clear {
            let floor = floor(quality);
            if reading.target + quality.audio_bitrate() as f64 >= floor as f64 {
                self.turning = 0;
                self.clear = (self.clear * 2).min(CLEAR_MAX);
                self.full = false;
            } else if self.turning.is_multiple_of(self.clear)
                && (self.turning / self.clear).is_power_of_two()
            {
                return (troubled, Some(floor * 2));
            }
        }
        (troubled, None)
    }

    /// Whether the line has shown that it carries a moving picture with much to spare. Kept while
    /// the estimate falls with nothing lost or held back, which says nothing of the line, and
    /// gone with the first reading that is even a little uneasy: on a line that did get worse
    /// every second of this floor stops the picture, and several viewers may share one upload.
    fn follow_proof(&mut self, reading: &Reading, quality: Quality, pixels: u32) {
        let enough = enough(quality, pixels);
        let usual = self.shortest.unwrap_or_default() * 2 + UNEASY;
        if self.full || reading.lost > 0.01 || reading.round_trip > usual {
            self.proven = None;
        } else if reading.target as u64 + quality.audio_bitrate() >= PROVEN * enough {
            self.proven = Some(enough).filter(|enough| *enough > floor(quality));
        }
        #[cfg(test)]
        if self.usual_floor {
            self.proven = None;
        }
    }

    /// What to measure the connection at, in bit/s, if this reading calls for it. An estimate
    /// that fell by half with nothing lost and nothing held back is most likely wrong, and by
    /// itself climbs only a few percent a second while a moving picture uses all of it.
    fn follow_estimate(&mut self, target: f64, quality: Quality, troubled: bool) -> Option<u64> {
        let best = self.best.min(quality.bitrate() as f64);
        if troubled || self.fallen >= GIVE_UP {
            self.best = target;
        } else if target * 2.0 >= best {
            self.best = if self.fallen > 0 {
                target
            } else {
                best.max(target)
            };
        } else {
            self.fallen += 1;
            let measure = MEASURE.contains(&self.fallen) && best > 2.0 * FLOOR as f64;
            return measure.then_some(best as u64);
        }
        self.fallen = 0;
        None
    }

    fn follow_rate(&mut self, reading: &Reading, quality: Quality, pixels: u32, troubled: bool) {
        // Fewer frames are taken back at once. A smaller picture isn't: each change of size costs
        // a whole new one, so it is worth being sure.
        let plenty = self.step > 0
            && !troubled
            && quality.struggle == Struggle::Sharpness
            && reading.target >= PLENTY_OF * need(quality, pixels, 0);
        self.plenty = if plenty { self.plenty + 1 } else { 0 };
        if self.plenty >= PLENTY {
            self.step = 0;
            self.plenty = 0;
            (self.worse, self.better) = ((0, 0), (0, 0));
            return;
        }
        // A quiet picture that doesn't use what it is given is no worse for being given little.
        let short = reading.sent >= reading.target / 2.0;
        let down = step_for(quality, pixels, reading.target);
        // Some room to spare, so a step back holds.
        let up = step_for(quality, pixels, reading.target * 0.8);
        if down > self.step && short {
            let mildest = if self.worse.0 == 0 {
                down
            } else {
                self.worse.1.min(down)
            };
            self.worse = (self.worse.0 + 1, mildest);
            if self.worse.0 >= WORSE {
                self.step = mildest;
                self.worse = (0, 0);
            }
        } else {
            self.worse = (0, 0);
        }
        if up < self.step {
            self.better = (self.better.0 + 1, self.better.1.max(up));
            if self.better.0 >= BETTER {
                self.step = self.better.1;
                self.better = (0, 0);
            }
        } else {
            self.better = (0, 0);
        }
    }

    pub fn limits(&self, quality: Quality) -> Limits {
        // The quality may have been picked lower since.
        let proven = self.proven.unwrap_or(0).min(most_floor(quality));
        let mut least = floor(quality).max(proven);
        if self.full {
            least = least.min(quality.audio_bitrate() + LAST_FLOOR);
        }
        let fps = f64::from(quality.fps());
        let (fps, shrink) = match quality.struggle {
            // A little over the rate it is sent at while nothing gives way: libwebrtc drops a
            // picture that comes early, and new ones come when the screen changes.
            Struggle::Sharpness if self.step > 0 => (fps_at(fps, self.step), 1.0),
            Struggle::Sharpness => (fps * 1.2, 1.0),
            Struggle::Smoothness => (fps * 1.2, STEPS[self.step].1),
        };
        Limits {
            fps,
            shrink,
            floor: Some(least),
        }
    }
}

/// How long Windows takes to move what plays to another output, about.
const SETTLE: Duration = Duration::from_millis(500);
/// How long until each further look for a sound device that went away. Most return within
/// seconds; after the last, a change of output or a press on the sound button looks again.
const LOOKS: [u64; 22] = [
    1, 2, 4, 8, 15, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
];

/// When to look for a lost sound device next.
#[derive(Debug, Default)]
pub struct Looks {
    done: usize,
    next: Option<Instant>,
}

impl Looks {
    /// One at once.
    pub fn now(&mut self, now: Instant) {
        self.next = Some(now);
    }
    /// The first one, once the computer has had time to settle.
    pub fn soon(&mut self, now: Instant) {
        self.next = Some(now + SETTLE);
    }
    /// Another look, after one that found nothing.
    pub fn again(&mut self, now: Instant) {
        self.next = LOOKS
            .get(self.done)
            .map(|wait| now + Duration::from_secs(*wait));
        self.done += 1;
    }
    /// One found a device. Should it fail again soon, the next looks go on where these stopped.
    pub fn found(&mut self) {
        self.next = None;
    }
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_some_and(|next| now >= next)
    }
}

#[cfg(test)]
mod tests;
