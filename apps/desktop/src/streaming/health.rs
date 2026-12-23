//! Whether a watched stream is in trouble, and whose side it is on.
//!
//! The receiver turns its WebRTC counters into a [`Media`] reading once a second (see
//! [`Tracker`]). The view then lays that beside the TeamSpeak connection health of both ends
//! ([`attribute`]): stream video goes straight between the two clients, so the server links are
//! only a proxy for each side's network, and trouble neither of them explains is put between
//! the two.
// Only the Mac and Windows receivers read stream stats; elsewhere the tracker goes unused.
#![cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]

use crate::usage::Health;
use std::time::{Duration, Instant};

/// What the picture's own counters say, already held steady.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Media {
    #[default]
    Good,
    /// The connection dropped and is trying to recover.
    Reconnecting,
    /// Nothing at all has arrived for a while, though the connection hasn't noticed yet.
    Silent,
    /// The connection is alive but no video arrives: the streamer's picture stopped.
    Paused,
    /// Video arrives with loss or freezes.
    Choppy,
    /// Video freezes for want of frames: far fewer than usual arrive, and what does arrive is
    /// whole and on time.
    Sparse,
    /// Video arrives whole, but this computer drops frames or decodes too slowly.
    Decoding,
}

/// Running totals from one stats report. Only differences between reports are used.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counters {
    pub video_packets: u64,
    pub packets_lost: i64,
    pub frames_received: u64,
    pub frames_decoded: u64,
    pub frames_dropped: u64,
    pub freezes: u32,
    /// Lost packets asked for again.
    pub nacks: u32,
    /// Keyframes asked of the streamer (PLI and FIR), which this end does when what arrived
    /// can't be decoded.
    pub keyframe_requests: u32,
    pub decode_seconds: f64,
    /// Everything that arrived on the connection: media, control reports and keepalives.
    pub link_packets: u64,
}

/// How long a worse reading must last before it shows.
const SHOW_AFTER: Duration = Duration::from_secs(2);
/// How long the stream must read Good again before trouble clears.
const CLEAR_AFTER: Duration = Duration::from_secs(4);
/// How long without video, with the connection still alive, before the picture counts as paused.
const PAUSED_AFTER: Duration = Duration::from_secs(3);
/// Control reports and keepalives arrive every few seconds at most.
const LINK_QUIET: Duration = Duration::from_secs(6);
/// Loss above this share of the packets in a second reads as choppy.
const CHOPPY_LOSS: f64 = 0.03;
/// Dropping more than this share of received frames reads as a decoder that can't keep up.
const DROPPED_SHARE: f64 = 0.1;
/// Receiving less than this share of the usual frames reads as fewer being sent.
const SPARSE_SHARE: f64 = 0.7;
/// The usual frame rate is an average over about this long, while nothing is wrong.
const USUAL_OVER: f64 = 10.0;

/// Holds a stream's [`Media`] reading steady from one stats report to the next.
#[derive(Debug, Clone, Default)]
pub struct Tracker {
    last: Option<Counters>,
    last_video: Option<Instant>,
    last_link: Option<Instant>,
    shown: Media,
    /// A different reading and when it began.
    pending: Option<(Media, Instant)>,
    /// When the last report was read, and the frames a second that arrive when all is well.
    last_read: Option<Instant>,
    usual_fps: Option<f64>,
    /// Frames the last reading missed, which may only be late.
    missing: f64,
    /// When frames were last late or lost, not left out.
    held_up: Option<Instant>,
}

impl Tracker {
    /// Reads one stats report. `disconnected` is the connection's own state, which shows at once.
    pub fn update(&mut self, now: Instant, counters: Counters, disconnected: bool) -> Media {
        let previous = self.last.replace(counters);
        let reading = match previous {
            None => {
                self.last_video = Some(now);
                self.last_link = Some(now);
                self.last_read = Some(now);
                Media::Good
            }
            Some(previous) => self.read(now, previous, counters),
        };
        if disconnected {
            self.pending = None;
            self.shown = Media::Reconnecting;
            return self.shown;
        }
        // A recovered connection shows what it reads straight away.
        if reading == self.shown || self.shown == Media::Reconnecting {
            self.pending = None;
            self.shown = reading;
            return self.shown;
        }
        let hold = if reading == Media::Good {
            CLEAR_AFTER
        } else {
            SHOW_AFTER
        };
        // Frames late or never sent are one trouble with two names: which it was may take a
        // second reading to tell, and the wait goes on.
        let stutter = |media| matches!(media, Media::Choppy | Media::Sparse);
        let since = match self.pending {
            Some((pending, since)) if pending == reading => since,
            Some((pending, since)) if stutter(pending) && stutter(reading) => {
                self.pending = Some((reading, since));
                since
            }
            _ => {
                self.pending = Some((reading, now));
                now
            }
        };
        if now.saturating_duration_since(since) >= hold {
            self.shown = reading;
            self.pending = None;
        }
        self.shown
    }

    fn read(&mut self, now: Instant, previous: Counters, counters: Counters) -> Media {
        let video = counters
            .video_packets
            .saturating_sub(previous.video_packets);
        let link = counters.link_packets.saturating_sub(previous.link_packets);
        if video > 0 {
            self.last_video = Some(now);
        }
        if link > 0 || video > 0 {
            self.last_link = Some(now);
        }
        let since =
            |at: Option<Instant>| at.map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        let seconds = since(self.last_read.replace(now)).as_secs_f64();
        let missing = std::mem::take(&mut self.missing);
        if since(self.last_link) >= LINK_QUIET {
            return Media::Silent;
        }
        if since(self.last_video) >= PAUSED_AFTER {
            return Media::Paused;
        }
        let lost = (counters.packets_lost - previous.packets_lost).max(0) as f64;
        let expected = video as f64 + lost;
        if expected > 0.0 && lost / expected >= CHOPPY_LOSS {
            return Media::Choppy;
        }
        let received = counters
            .frames_received
            .saturating_sub(previous.frames_received);
        let decoded = counters
            .frames_decoded
            .saturating_sub(previous.frames_decoded);
        let dropped = counters
            .frames_dropped
            .saturating_sub(previous.frames_dropped);
        let decode_time = (counters.decode_seconds - previous.decode_seconds).max(0.0);
        // Frames arrive but none is decoded: the picture is frozen, usually waiting for a
        // keyframe after loss. The receiver counts the freeze only once it ends.
        if received > 0 && decoded == 0 {
            return Media::Choppy;
        }
        // Frames dropped while a keyframe was asked for couldn't be decoded for what was lost
        // before them, not for this computer.
        let keyframe_asked = counters.keyframe_requests > previous.keyframe_requests;
        // Decoding a second's frames took most of that second.
        let slow = decoded > 0 && decode_time >= 0.8;
        let dropping = received >= 5 && dropped as f64 / received as f64 >= DROPPED_SHARE;
        if dropping && keyframe_asked {
            return Media::Choppy;
        }
        if slow || dropping {
            return Media::Decoding;
        }
        let expected = self.usual_fps.map(|usual| usual * seconds);
        if counters.freezes > previous.freezes {
            let asked = keyframe_asked || counters.nacks > previous.nacks || lost > 0.0;
            // What was missing a moment ago comes in a burst now: it was held up on the way.
            let burst = missing > 0.0
                && expected.is_some_and(|usual| received as f64 - usual >= missing / 2.0);
            if let Some(usual) = expected
                && !asked
                && !burst
                && (received as f64) < usual * SPARSE_SHARE
            {
                self.missing = usual - received as f64;
                if self.held_up.is_none() || since(self.held_up) >= SHOW_AFTER {
                    return Media::Sparse;
                }
            } else {
                self.held_up = Some(now);
            }
            return Media::Choppy;
        }
        if seconds > 0.0 {
            let now = received as f64 / seconds;
            let usual = self.usual_fps.get_or_insert(now);
            *usual += (now - *usual) * (seconds / USUAL_OVER).min(1.0);
        }
        Media::Good
    }
}

/// Adds up how long a stream's picture stood still. The receiver's own figure for it never
/// reaches the app, so this goes by the same rule: a gap between two frames is a freeze when it
/// is three times the usual one and at least 150 ms longer.
#[derive(Debug, Clone, Default)]
pub struct Stillness {
    last: Option<Instant>,
    /// The usual gap: the average over the last frames, up to [`Self::FRAMES`].
    usual: f64,
    frames: u32,
    seconds: f64,
}

impl Stillness {
    const FRAMES: u32 = 30;

    /// Whether `gap` seconds without a frame is a freeze.
    fn froze(&self, gap: f64) -> bool {
        self.frames > 0 && gap >= (3.0 * self.usual).max(self.usual + 0.15)
    }

    /// A frame was shown.
    pub fn frame(&mut self, now: Instant) {
        let Some(last) = self.last.replace(now) else {
            return;
        };
        let gap = now.saturating_duration_since(last).as_secs_f64();
        if self.froze(gap) {
            self.seconds += gap;
        }
        self.frames = (self.frames + 1).min(Self::FRAMES);
        self.usual += (gap - self.usual) / f64::from(self.frames);
    }

    /// Frames stop on purpose: the wait for the next one is no freeze.
    pub fn rest(&mut self) {
        self.last = None;
    }

    /// Seconds stood still so far, the freeze that goes on included.
    pub fn seconds(&self, now: Instant) -> f64 {
        let gap = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f64()
        });
        self.seconds + if self.froze(gap) { gap } else { 0.0 }
    }
}

/// Whose side a stream's trouble is on, as the viewer is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Your network: your own server connection is unstable as well.
    Yours,
    /// Your computer can't decode the stream fast enough.
    YourComputer,
    /// The streamer's network: their server connection is unstable as well.
    Streamers,
    /// The connection is alive but the streamer's picture stopped.
    StreamerPaused,
    /// What the streamer sends arrives whole, but it is far fewer pictures than usual.
    FewerPictures,
    /// Neither server connection explains it.
    Between,
}

/// A stream's trouble, if any, laid beside both ends' server connections. `reconnecting` tells
/// a dropped connection from one that only struggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Problem {
    pub trouble: Trouble,
    pub reconnecting: bool,
}

/// Puts a stream's trouble on a side. `ours` and `theirs` are the server connection health of
/// this client and of the streamer.
pub fn attribute(media: Media, ours: Health, theirs: Health) -> Option<Problem> {
    let network = |reconnecting| {
        let bad = |health| matches!(health, Health::Fair | Health::Poor);
        let rank = |health| match health {
            Health::Poor => 2,
            Health::Fair => 1,
            _ => 0,
        };
        let trouble = match (bad(ours), bad(theirs)) {
            (true, false) => Trouble::Yours,
            (false, true) => Trouble::Streamers,
            // Both struggle: the worse one is the likelier cause; a tie is yours, which you can
            // do something about.
            (true, true) if rank(theirs) > rank(ours) => Trouble::Streamers,
            (true, true) => Trouble::Yours,
            (false, false) => Trouble::Between,
        };
        Problem {
            trouble,
            reconnecting,
        }
    };
    match media {
        Media::Good => None,
        Media::Decoding => Some(Problem {
            trouble: Trouble::YourComputer,
            reconnecting: false,
        }),
        Media::Paused => Some(Problem {
            trouble: Trouble::StreamerPaused,
            reconnecting: false,
        }),
        Media::Reconnecting | Media::Silent => Some(network(true)),
        Media::Choppy => Some(network(false)),
        // Where a connection struggles, that is why less is sent through it. Otherwise nobody's
        // connection is to blame.
        Media::Sparse => {
            let mut problem = network(false);
            if problem.trouble == Trouble::Between {
                problem.trouble = Trouble::FewerPictures;
            }
            Some(problem)
        }
    }
}

impl Problem {
    /// A few words for the corner of the picture.
    pub fn label(self) -> &'static str {
        match (self.trouble, self.reconnecting) {
            (Trouble::StreamerPaused, _) => "Stream is paused",
            (Trouble::FewerPictures, _) => "Fewer pictures are being sent",
            (Trouble::YourComputer, _) => "Your computer is falling behind",
            (Trouble::Yours, false) => "Your connection is unstable",
            (Trouble::Yours, true) => "Reconnecting · your connection dropped",
            (Trouble::Streamers, false) => "Streamer's connection is unstable",
            (Trouble::Streamers, true) => "Reconnecting · streamer's connection dropped",
            (Trouble::Between, false) => "Stream is stuttering",
            (Trouble::Between, true) => "Reconnecting",
        }
    }

    /// What it means, for the tooltip.
    pub fn explanation(self) -> &'static str {
        match self.trouble {
            Trouble::StreamerPaused => {
                "The connection is fine, but no new picture is arriving. The streamer's window may be minimised or their capture stopped. Try: ask them to restore the window."
            }
            Trouble::FewerPictures => {
                "Nothing is lost on the way to you, but the streamer's app is sending fewer pictures than usual. It does that when it takes the connection for a slow one, or when their computer is busy. It usually recovers by itself within a few seconds."
            }
            Trouble::YourComputer => {
                "Video arrives, but this computer can't decode it fast enough, so frames are dropped. Try: watch fewer streams or close heavy apps."
            }
            Trouble::Yours => {
                "Your own connection to the server is unstable too, so the trouble is most likely on your side. Try: pause downloads, or use a cable instead of Wi-Fi."
            }
            Trouble::Streamers => {
                "The streamer's connection to the server is unstable too, so the trouble is most likely on their side. Try: ask them to pick the Performance preset."
            }
            Trouble::Between => {
                "Both connections to the server look fine, so the trouble is on the way between you and the streamer. Try: stop and watch again."
            }
        }
    }

    /// Whether it is serious: the picture has stopped rather than stutters.
    pub fn serious(self) -> bool {
        self.reconnecting || self.trouble == Trouble::StreamerPaused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flowing(at: u64) -> Counters {
        Counters {
            video_packets: at * 100,
            frames_received: at * 30,
            frames_decoded: at * 30,
            decode_seconds: at as f64 * 0.1,
            link_packets: at * 110,
            ..Counters::default()
        }
    }

    fn run(
        tracker: &mut Tracker,
        start: Instant,
        seconds: std::ops::Range<u64>,
        each: impl Fn(u64) -> Counters,
    ) -> Media {
        let mut shown = Media::Good;
        for second in seconds {
            shown = tracker.update(start + Duration::from_secs(second), each(second), false);
        }
        shown
    }

    #[test]
    fn steady_video_reads_good() {
        let mut tracker = Tracker::default();
        assert_eq!(
            run(&mut tracker, Instant::now(), 0..10, flowing),
            Media::Good
        );
    }

    #[test]
    fn video_stopping_on_a_live_connection_reads_as_paused_after_a_hold() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..5, flowing);
        // Only control reports arrive from second 5 on.
        let paused = |second: u64| Counters {
            link_packets: 500 + second,
            ..flowing(4)
        };
        assert_eq!(
            run(&mut tracker, start, 5..8, paused),
            Media::Good,
            "still within the hold"
        );
        assert_eq!(run(&mut tracker, start, 8..11, paused), Media::Paused);
        // Video comes back: trouble clears only after it has stayed good.
        assert_eq!(run(&mut tracker, start, 11..13, flowing), Media::Paused);
        assert_eq!(run(&mut tracker, start, 13..20, flowing), Media::Good);
    }

    #[test]
    fn nothing_arriving_at_all_reads_as_silent() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..5, flowing);
        assert_eq!(
            run(&mut tracker, start, 5..15, |_| flowing(4)),
            Media::Silent
        );
    }

    #[test]
    fn loss_freezes_and_slow_decoding_are_told_apart() {
        let start = Instant::now();
        let mut lossy = Tracker::default();
        let lost = |second: u64| Counters {
            packets_lost: second as i64 * 10,
            ..flowing(second)
        };
        assert_eq!(run(&mut lossy, start, 0..6, lost), Media::Choppy);

        let mut frozen = Tracker::default();
        let freezes = |second: u64| Counters {
            freezes: second as u32,
            ..flowing(second)
        };
        assert_eq!(run(&mut frozen, start, 0..6, freezes), Media::Choppy);

        let mut slow = Tracker::default();
        let dropping = |second: u64| Counters {
            frames_decoded: second * 20,
            frames_dropped: second * 10,
            ..flowing(second)
        };
        assert_eq!(run(&mut slow, start, 0..6, dropping), Media::Decoding);

        // The same drops while keyframes are asked for: what was lost before them, not this
        // computer.
        let mut waiting = Tracker::default();
        let asking = |second: u64| Counters {
            keyframe_requests: second as u32,
            ..dropping(second)
        };
        assert_eq!(run(&mut waiting, start, 0..6, asking), Media::Choppy);
    }

    /// Counters of a stream that flows at 30 fps for ten seconds and then as `frames` says of
    /// each second after, with a freeze in every one of them.
    fn starving(frames: &[u64]) -> impl Fn(u64) -> Counters + '_ {
        |second| {
            let after = second.saturating_sub(9) as usize;
            let received =
                flowing(second.min(9)).frames_received + frames[..after].iter().sum::<u64>();
            Counters {
                frames_received: received,
                frames_decoded: received,
                freezes: after as u32,
                ..flowing(second)
            }
        }
    }

    #[test]
    fn frames_never_sent_are_told_from_frames_held_up_on_the_way() {
        let start = Instant::now();
        let shown = |each: &dyn Fn(u64) -> Counters, seconds: u64| {
            let mut tracker = Tracker::default();
            run(&mut tracker, start, 0..seconds, each)
        };
        let few = [4, 3, 3, 4];
        assert_eq!(
            shown(&starving(&few), 12),
            Media::Good,
            "still within the hold"
        );
        assert_eq!(shown(&starving(&few), 14), Media::Sparse);
        // Asked for again, or lost for good: the way there is at fault.
        let asking = |second: u64| Counters {
            nacks: second as u32,
            ..starving(&few)(second)
        };
        assert_eq!(shown(&asking, 14), Media::Choppy);
        let losing = |second: u64| Counters {
            packets_lost: second as i64,
            ..starving(&few)(second)
        };
        assert_eq!(shown(&losing, 14), Media::Choppy);
        // They come all at once a second later: held up, not left out. The wait before it
        // shows doesn't start over for that.
        let late = [4, 56, 4, 56];
        assert_eq!(shown(&starving(&late), 14), Media::Choppy);
        // As many as ever, with a hitch in every second.
        assert_eq!(shown(&starving(&[29, 30, 31, 30]), 14), Media::Choppy);
    }

    #[test]
    fn a_stream_that_turns_slower_for_good_is_no_trouble() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..10, flowing);
        // Ten frames a second from here on; the receiver counts one freeze at the change.
        let slower = |second: u64| Counters {
            frames_received: 270 + (second - 9) * 10,
            frames_decoded: 270 + (second - 9) * 10,
            freezes: 1,
            ..flowing(second)
        };
        assert_eq!(run(&mut tracker, start, 10..40, slower), Media::Good);
        let usual = tracker.usual_fps.unwrap();
        assert!((usual - 10.0).abs() < 1.5, "{usual}");
    }

    #[test]
    fn a_still_picture_is_timed_while_it_lasts_and_after() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut still = Stillness::default();
        assert_eq!(still.seconds(at(5_000)), 0.0, "no picture yet");
        for n in 0..60 {
            still.frame(at(n * 33));
        }
        let last = 59 * 33;
        assert_eq!(still.seconds(at(last + 150)), 0.0, "a late frame is none");
        assert!(
            (still.seconds(at(last + 700)) - 0.7).abs() < 0.01,
            "still going on"
        );
        still.frame(at(last + 1_000));
        for n in 1..30 {
            still.frame(at(last + 1_000 + n * 33));
        }
        let end = last + 1_000 + 29 * 33;
        assert!((still.seconds(at(end)) - 1.0).abs() < 0.01);
        // Nobody sees it, so nothing is decoded: no freeze, however long.
        still.rest();
        assert!((still.seconds(at(end + 60_000)) - 1.0).abs() < 0.01);
        still.frame(at(end + 60_000));
        assert!((still.seconds(at(end + 60_010)) - 1.0).abs() < 0.01);
    }

    #[test]
    fn frames_arriving_without_any_decoded_read_as_frozen() {
        // A freeze is only counted once it ends; meanwhile packets and frames still arrive.
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..5, flowing);
        let stuck = |second: u64| Counters {
            frames_decoded: flowing(4).frames_decoded,
            decode_seconds: flowing(4).decode_seconds,
            ..flowing(second)
        };
        assert_eq!(
            run(&mut tracker, start, 5..7, stuck),
            Media::Good,
            "still within the hold"
        );
        assert_eq!(run(&mut tracker, start, 7..9, stuck), Media::Choppy);
        // A still screen sends no frames at all: that is a pause, not a freeze.
        let mut still = Tracker::default();
        run(&mut still, start, 0..5, flowing);
        let quiet = |second: u64| Counters {
            link_packets: 500 + second,
            ..flowing(4)
        };
        assert_eq!(run(&mut still, start, 5..11, quiet), Media::Paused);
    }

    #[test]
    fn a_single_bad_second_does_not_show() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..5, flowing);
        let blip = |second: u64| Counters {
            packets_lost: if second == 5 { 50 } else { 0 },
            ..flowing(second)
        };
        assert_eq!(run(&mut tracker, start, 5..12, blip), Media::Good);
    }

    #[test]
    fn a_dropped_connection_shows_at_once_and_clears_when_it_recovers() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        run(&mut tracker, start, 0..3, flowing);
        assert_eq!(
            tracker.update(start + Duration::from_secs(3), flowing(3), true),
            Media::Reconnecting
        );
        assert_eq!(
            tracker.update(start + Duration::from_secs(4), flowing(4), false),
            Media::Good
        );
    }

    #[test]
    fn trouble_goes_to_the_side_whose_server_connection_struggles() {
        use Health::*;
        let side = |media, ours, theirs| attribute(media, ours, theirs).map(|p| p.trouble);
        assert_eq!(side(Media::Good, Poor, Poor), None);
        assert_eq!(side(Media::Choppy, Poor, Good), Some(Trouble::Yours));
        assert_eq!(side(Media::Choppy, Good, Fair), Some(Trouble::Streamers));
        assert_eq!(side(Media::Choppy, Fair, Poor), Some(Trouble::Streamers));
        assert_eq!(side(Media::Choppy, Poor, Poor), Some(Trouble::Yours));
        assert_eq!(side(Media::Choppy, Good, Unknown), Some(Trouble::Between));
        assert_eq!(
            side(Media::Paused, Poor, Poor),
            Some(Trouble::StreamerPaused)
        );
        assert_eq!(
            side(Media::Decoding, Good, Poor),
            Some(Trouble::YourComputer)
        );
        // Fewer pictures on sound connections is nobody's connection.
        assert_eq!(
            side(Media::Sparse, Good, Good),
            Some(Trouble::FewerPictures)
        );
        assert_eq!(side(Media::Sparse, Poor, Good), Some(Trouble::Yours));
        assert_eq!(side(Media::Sparse, Good, Poor), Some(Trouble::Streamers));
        let fewer = attribute(Media::Sparse, Good, Unknown).unwrap();
        assert!(!fewer.serious() && !fewer.explanation().contains("Try:"));
        let dropped = attribute(Media::Silent, Good, Good).unwrap();
        assert!(dropped.reconnecting);
        assert_eq!(dropped.label(), "Reconnecting");
    }
}
