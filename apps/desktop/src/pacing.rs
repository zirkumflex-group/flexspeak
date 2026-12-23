//! How fast a file sent in chat may go up while you are on a voice server.
//!
//! An upload at full speed fills the queue in front of a home's uplink, and every voice packet
//! waits its turn behind it: a few hundred milliseconds on many routers, more than the listeners'
//! buffers take. The server's ping passes the same queue, so it shows when that happens.
//! [`Pace`] slows the upload down as the ping rises above what it usually is, and speeds it up
//! again once it is back. Without a connection an upload goes as fast as it can.
//!
//! The ping can rise for other reasons, someone else's download or a far server among them. An
//! upload slows down for those too, but never below [`FLOOR`], and a ping that stays up all the
//! same becomes the usual one.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const KIB: f64 = 1024.0;
/// How far above the usual the ping may go, in milliseconds. Voice packets come out of the
/// listeners' buffers in time well past that.
const RISE: f64 = 30.0;
/// A ping this much above that halves the speed; a smaller rise takes less off.
const HALVES: f64 = 100.0;
/// Bytes a second an upload always gets.
const FLOOR: f64 = 32.0 * KIB;
/// What the first upload next to a call starts with, as nothing is known of the line yet.
const START: f64 = 256.0 * KIB;
/// The most a step up adds, as a share of the speed.
const STEP_UP: f64 = 0.25;
/// Near the speed at which the ping last rose, the first step up is this small, and each one
/// after it adds as much again.
const CAREFUL: f64 = 0.0025;
const NEAR: f64 = 0.9;
/// The pings the usual one is found among: a quarter of them were lower.
const USUAL: Duration = Duration::from_secs(30);
/// Steps come with the reports of a call, one a second; two calls' reports don't double them.
const STEP: Duration = Duration::from_millis(900);
/// So many steps at [`FLOOR`] with the ping still up, and it isn't the upload that raises it.
const NOT_OURS: u32 = 10;
/// A call that hasn't reported for this long is over. One that drops and comes back does so
/// sooner, and is better off with a line that isn't full.
const OVER: Duration = Duration::from_secs(60);
/// After this long without an upload the line may be another one: start over.
const FORGET: Duration = Duration::from_secs(600);
/// What an upload hands over at once, unpaced; next to a call, what goes in [`SLICE`].
pub const PIECE: usize = 64 * 1024;
const SMALLEST: f64 = 4.0 * KIB;
const SLICE: f64 = 0.02;
/// How much an upload that fell behind may catch up on.
const LATE: Duration = Duration::from_millis(50);

/// The speed all uploads share next to the calls that are on.
#[derive(Default)]
pub struct Pace(Mutex<Line>);

struct Line {
    calls: HashMap<u64, Call>,
    /// Bytes a second.
    rate: f64,
    /// The speed at which the ping last rose.
    full: Option<f64>,
    /// Steps up since close to it.
    careful: u32,
    /// A step down was just made, and the ping doesn't show it yet.
    settling: bool,
    /// How far up the ping was at the last step.
    up: f64,
    /// Steps at [`FLOOR`] with the ping up.
    floored: u32,
    stepped: Option<Instant>,
    /// Bytes handed over since the last step, and since when they were counted.
    handed: usize,
    counted: Option<Instant>,
    /// When the next piece may go.
    due: Option<Instant>,
    /// When the last piece was asked for.
    used: Option<Instant>,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            calls: HashMap::new(),
            rate: START,
            full: None,
            careful: 0,
            settling: false,
            up: 0.0,
            floored: 0,
            stepped: None,
            handed: 0,
            counted: None,
            due: None,
            used: None,
        }
    }
}

/// One server you are connected to.
struct Call {
    pings: VecDeque<(Instant, f64)>,
    /// It has stopped answering, which a full line can cause as well.
    silent: bool,
    heard: Instant,
}

impl Call {
    /// How far the ping is above the usual, in milliseconds.
    fn up(&self) -> f64 {
        let mut pings: Vec<f64> = self.pings.iter().map(|(_, ping)| *ping).collect();
        pings.sort_by(f64::total_cmp);
        let up = match (pings.get(pings.len() / 4), self.pings.back()) {
            (Some(usual), Some((_, now))) => now - usual,
            _ => 0.0,
        };
        if self.silent { up.max(2.0 * RISE) } else { up }
    }
}

impl Pace {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What a call's connection is like right now. Comes once a second while it is connected.
    pub fn report(&self, call: u64, ping_ms: Option<f64>, silent: bool, now: Instant) {
        let mut line = self.line();
        let entry = line.calls.entry(call).or_insert_with(|| Call {
            pings: VecDeque::new(),
            silent,
            heard: now,
        });
        entry.heard = now;
        entry.silent = silent;
        if let Some(ping) = ping_ms {
            entry.pings.push_back((now, ping));
        }
        while entry
            .pings
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > USUAL)
        {
            entry.pings.pop_front();
        }
        line.step(now);
    }

    /// You left that server.
    pub fn hung_up(&self, call: u64) {
        self.line().calls.remove(&call);
    }

    /// How large the next piece of an upload is, and how long it waits before it goes.
    pub fn next(&self, now: Instant) -> (usize, Duration) {
        let mut line = self.line();
        line.calls
            .retain(|_, call| now.saturating_duration_since(call.heard) < OVER);
        if line.calls.is_empty() {
            line.handed = 0;
            line.due = None;
            return (PIECE, Duration::ZERO);
        }
        let idle = line.used.replace(now);
        if idle.is_some_and(|at| now.saturating_duration_since(at) > FORGET) {
            (line.rate, line.full, line.careful) = (START, None, 0);
        }
        // Between 4 KiB and [`PIECE`].
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let piece = (line.rate * SLICE).clamp(SMALLEST, PIECE as f64) as usize;
        if line.handed == 0 {
            line.counted = Some(now);
        }
        line.handed += piece;
        let start = line
            .due
            .map_or(now, |due| due.max(now.checked_sub(LATE).unwrap_or(now)));
        line.due = Some(start + Duration::from_secs_f64(piece as f64 / line.rate));
        (piece, start.saturating_duration_since(now))
    }
}

impl Line {
    fn step(&mut self, now: Instant) {
        let passed = |since: Option<Instant>| since.map(|at| now.saturating_duration_since(at));
        let Some(counted) = passed(self.counted).filter(|_| self.handed > 0) else {
            // Without an upload, what the ping does says nothing about its speed.
            self.settling = false;
            return;
        };
        if counted < STEP / 2 || passed(self.stepped).is_some_and(|last| last < STEP) {
            return;
        }
        let taken = self.handed as f64 / counted.as_secs_f64();
        self.stepped = Some(now);
        self.handed = 0;
        let up = self.calls.values().map(Call::up).fold(0.0, f64::max);
        let falling = up < self.up * 0.9;
        self.up = up;
        if std::mem::take(&mut self.settling) {
            return;
        }
        if up >= RISE {
            if self.rate <= FLOOR {
                self.floored += 1;
                if self.floored >= NOT_OURS {
                    self.floored = 0;
                    for call in self.calls.values_mut() {
                        let last = call.pings.pop_back();
                        call.pings.clear();
                        call.pings.extend(last);
                    }
                }
            }
            if !falling {
                let full = self.rate.min(taken);
                self.full = Some(full);
                self.careful = 0;
                self.settling = true;
                self.rate = (full * (1.0 - up / (2.0 * HALVES)).max(0.5)).max(FLOOR);
            }
            return;
        }
        self.floored = 0;
        // Held up by something else, a slower line or an answer it waits for: more wouldn't help.
        if taken < 0.7 * self.rate {
            return;
        }
        let calm = 1.0 - up / RISE;
        match self.full {
            Some(full) if self.rate >= NEAR * full => {
                self.careful += 1;
                self.rate *= 1.0 + (CAREFUL * f64::from(self.careful)).min(STEP_UP) * calm;
            }
            full => {
                let faster = self.rate * (1.0 + STEP_UP * calm);
                self.rate = full.map_or(faster, |full| faster.min(NEAR * full));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An uplink with a queue in front of it, an upload that keeps it as busy as it may, and a
    /// server whose pings go through the same queue. It all runs on a clock of its own.
    struct Uplink {
        pace: Pace,
        start: Instant,
        ms: u64,
        /// Bytes a second it carries, and how many its queue holds.
        carries: f64,
        room: f64,
        /// The ping without a queue.
        far: f64,
        queue: f64,
        /// Handed over by the upload but not in the queue yet, as the system's buffer holds it.
        buffered: f64,
        due: u64,
        size: usize,
        through: f64,
        ping: Option<f64>,
        under_way: Option<(u64, f64)>,
        waits: Vec<f64>,
    }

    impl Uplink {
        fn new(mbit: f64, room_kib: f64) -> Self {
            Self {
                pace: Pace::default(),
                start: Instant::now(),
                ms: 0,
                carries: mbit * 125_000.0,
                room: room_kib * KIB,
                far: 20.0,
                queue: 0.0,
                buffered: 0.0,
                due: 0,
                size: 0,
                through: 0.0,
                ping: None,
                under_way: None,
                waits: Vec::new(),
            }
        }

        fn now(&self) -> Instant {
            self.start + Duration::from_millis(self.ms)
        }

        /// Runs for `seconds` and says which share of the line was used, and how long a voice
        /// packet waited in the queue, the shortest wait first.
        fn run(&mut self, seconds: u64, upload: bool) -> (f64, Vec<f64>) {
            self.through = 0.0;
            self.waits.clear();
            let until = self.ms + seconds * 1000;
            while self.ms < until {
                self.ms += 1;
                while upload && self.due <= self.ms && self.buffered < 512.0 * KIB {
                    // The piece asked for last time goes now, and the next one is asked for.
                    self.buffered += self.size as f64;
                    let (size, wait) = self.pace.next(self.now());
                    self.size = size;
                    self.due = self.ms + u64::try_from(wait.as_millis()).unwrap();
                }
                let carried = self.carries / 1000.0;
                let enters = self
                    .buffered
                    .min((self.room - self.queue).max(0.0) + carried);
                self.buffered -= enters;
                self.queue += enters;
                let leaves = self.queue.min(carried);
                self.queue -= leaves;
                self.through += leaves;
                let wait = self.queue / carried;
                self.waits.push(wait);

                // A ping a second, averaged as the connection's is, and a report a second.
                if self.ms.is_multiple_of(1000) {
                    self.under_way = Some((self.ms + (self.far + wait) as u64, self.far + wait));
                }
                if let Some((_, ping)) = self.under_way.filter(|(at, _)| *at <= self.ms) {
                    self.under_way = None;
                    self.ping = Some(self.ping.map_or(ping, |last| f64::midpoint(last, ping)));
                }
                if self.ms % 1000 == 500 {
                    self.pace.report(1, self.ping, false, self.now());
                }
            }
            let mut waits = self.waits.clone();
            waits.sort_by(f64::total_cmp);
            (self.through / (self.carries * seconds as f64), waits)
        }
    }

    #[test]
    fn an_upload_next_to_a_call_leaves_the_queue_short_and_still_uses_the_line() {
        for (mbit, room) in [(2.4, 256.0), (10.0, 256.0), (10.0, 1024.0), (40.0, 1024.0)] {
            let mut line = Uplink::new(mbit, room);
            line.run(10, false);
            // Finding out how much the line carries takes a moment.
            line.run(30, true);
            let (used, waits) = line.run(120, true);
            let most = waits[waits.len() * 95 / 100];
            assert!(used > 0.8, "{mbit} Mbit/s: {used:.2} of the line used");
            assert!(most < 100.0, "{mbit} Mbit/s: {most:.0} ms behind the queue");
            // Unpaced, the queue would be full all the time.
            assert!(waits[waits.len() / 2] < 20.0);
        }
    }

    #[test]
    fn without_a_call_nothing_waits() {
        let pace = Pace::default();
        let start = Instant::now();
        for _ in 0..1000 {
            assert_eq!(pace.next(start), (PIECE, Duration::ZERO));
        }
        // A call begins: from then on pieces are smaller and spread out.
        pace.report(1, Some(20.0), false, start);
        let mut now = start;
        let mut sent = 0;
        while now < start + Duration::from_secs(10) {
            let (piece, wait) = pace.next(now);
            assert!(piece < PIECE);
            sent += piece;
            now += wait;
        }
        assert!((sent as f64 / 10.0 / START - 1.0).abs() < 0.05, "{sent}");
        // It ends, or is never heard of again.
        pace.report(2, Some(20.0), false, now);
        pace.hung_up(1);
        assert!(pace.next(now).0 < PIECE, "the other one is still on");
        assert_eq!(pace.next(now + OVER), (PIECE, Duration::ZERO));
    }

    #[test]
    fn a_ping_that_is_up_for_another_reason_never_stops_an_upload() {
        let mut line = Uplink::new(40.0, 256.0);
        line.run(60, true);
        // The way to the server got longer. For the upload that looks like a full line at first.
        line.far = 400.0;
        for _ in 0..30 {
            let (used, _) = line.run(1, true);
            assert!(used * line.carries >= FLOOR * 0.9, "{used}");
        }
        // Then it is the usual ping, and the upload speeds up again.
        line.run(60, true);
        let (used, _) = line.run(60, true);
        assert!(used > 0.7, "{used:.2} of the line used");

        // A server that answers nothing slows it down to the least, and no further.
        let pace = Pace::default();
        let start = Instant::now();
        let mut now = start;
        let mut sent = 0;
        let mut report = start;
        while now < start + Duration::from_secs(120) {
            if now >= report {
                pace.report(1, None, true, now);
                report += Duration::from_secs(1);
            }
            let (piece, wait) = pace.next(now);
            assert!(wait <= Duration::from_millis(200), "{wait:?}");
            sent += piece;
            now += wait;
        }
        assert!(sent as f64 >= 120.0 * FLOOR);
    }

    #[test]
    fn what_is_known_of_the_line_is_kept_for_the_next_file_but_not_for_long() {
        let mut line = Uplink::new(40.0, 1024.0);
        line.run(5, false);
        line.run(60, true);
        let learnt = line.pace.line().rate;
        assert!(learnt > 4.0 * START);
        line.run(30, false);
        let size = line.pace.next(line.now()).0;
        assert!((line.pace.line().rate - learnt).abs() < 1.0);
        assert!(size > 16 * 1024);
        line.run(660, false);
        line.pace.next(line.now());
        assert!((line.pace.line().rate - START).abs() < 1.0);
    }
}
