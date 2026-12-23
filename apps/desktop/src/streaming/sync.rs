//! Keeps a watched stream's picture with its sound.
//!
//! libwebrtc does that, within 30 ms, up to where it hands both over, by what the publisher says
//! about when each was recorded. From there the picture is on the screen almost at once, while
//! the sound still has to get through the queue of its stream, the one before the sound card and
//! the device itself. So libwebrtc is told how long that takes. It also is slow: it starts some
//! ten seconds in, once the publisher has dated both, and takes twenty more to catch up with a
//! stall on the line, which leaves sound waiting for longer.
//!
//! So the picture is made to wait as long as the sound does, all the way to the ear. It waits in
//! libwebrtc's buffer, still compressed, which takes next to no memory. What libwebrtc still has
//! to make up for is only how much later one of them arrives than the other.
//!
//! It does so by delaying the sound for a late picture, and that delay must not count here: the
//! picture would wait for the sound and the sound for the picture. A test that steered by how far
//! apart the two are had the stream 600 ms behind after 20 s.
//!
//! A stream that is silent has nothing to wait for, and its picture comes as soon as it can.
// Only the Mac, Windows and iPhone receivers have anything to keep together.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]

use std::time::{Duration, Instant};

/// What libwebrtc doesn't count of the sound's way, whoever sends it: a packet of 20 ms is dated
/// when its second half comes in, Opus looks 6.5 ms ahead, and the 10 ms handed over together
/// count as played from their end on.
const UNCOUNTED: f64 = 21.0;
/// From a picture's delivery to when it is seen, the window's next frame and the screen's, is
/// about 20 ms. libwebrtc leaves 10 for it.
const PICTURE_WAY: f64 = 10.0;
/// libwebrtc doesn't count a picture's wait and a sound's from quite the same moment: a picture
/// told to wait as long as the sound came this much after it in the flash and beep test.
const COUNTED_LATER: f64 = 12.0;
/// The most the way to the ear is taken to be, for a device that says something odd.
const MOST_WAY: f64 = 400.0;
/// How long a stream may be quiet before its picture stops waiting. Long enough for a pause in
/// a film: each time it starts anew, the first moment of sound is late.
const QUIET: Duration = Duration::from_secs(30);
/// A change of the wait that isn't worth moving the picture for.
const CLOSE: f64 = 8.0;
/// A wait that is too short by this much is made up for at once, as after a stall. Other steps
/// are taken by halves, a picture that jumps being worse, unless the sound's wait keeps falling.
const FAR: f64 = 40.0;
/// The most the picture is made to wait.
const MOST_HOLD: f64 = 1500.0;

/// What libwebrtc is to be told.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Told {
    /// How much longer sound takes from there to the ear than the picture to the eye.
    pub way: Duration,
    /// The least a picture waits, or `None` for no longer than libwebrtc sees fit.
    pub hold: Option<Duration>,
}

/// How much longer sound takes from libwebrtc to the ear than the picture to the eye.
fn way(to_ear: f64) -> f64 {
    (to_ear + UNCOUNTED - PICTURE_WAY).clamp(0.0, MOST_WAY)
}

#[derive(Debug, Default)]
pub struct Together {
    heard: Option<Instant>,
    /// The way libwebrtc was last told.
    way: f64,
    /// The least the picture waits, `None` until it first did.
    hold: Option<f64>,
    /// How long the sound waited at the last look, and how much less that was than before.
    last: f64,
    fell: f64,
}

impl Together {
    /// Sound came that somebody hears. Whether it is the first after a quiet time, so that the
    /// picture had better start waiting now.
    pub fn heard(&mut self, now: Instant) -> bool {
        self.heard.replace(now).is_none()
    }

    /// Once a second. `waited` is how long sound waited in libwebrtc's buffer, without what it
    /// waited there for the picture, and `to_ear` how long it takes from there to the ear, in
    /// milliseconds.
    pub fn next(&mut self, now: Instant, waited: f64, to_ear: f64) -> Told {
        let quiet = |at: Instant| now.saturating_duration_since(at) >= QUIET;
        if self.heard.is_none_or(quiet) {
            *self = Self::default();
            return Told::default();
        }
        self.way = way(to_ear);
        let as_long = (waited + self.way - COUNTED_LATER).clamp(0.0, MOST_HOLD);
        // After a stall the sound catches up by some 35 ms a second, for up to 20 seconds. What is
        // told now is for the second to come, so a picture that only followed would be late by
        // twice that, and early sound is what people notice first.
        let fell = (self.last - as_long).max(0.0);
        let falling = fell.min(self.fell);
        (self.last, self.fell) = (as_long, fell);
        let next = (as_long - falling).max(0.0);
        let hold = match self.hold {
            Some(hold) if (next - hold).abs() < CLOSE => hold,
            Some(hold) if falling < CLOSE && next - hold < FAR => (hold + next) / 2.0,
            _ => next,
        };
        self.hold = Some(hold);
        let ms = |ms: f64| Duration::from_millis(ms.round() as u64);
        Told {
            way: ms(self.way),
            hold: Some(ms(hold)),
        }
    }

    /// How much later than its picture the sound reaches the ear, when libwebrtc says `behind`
    /// by what it was last told.
    pub fn behind(&self, behind: f64, to_ear: f64) -> f64 {
        behind + way(to_ear) - self.way
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EAR: f64 = 77.0;

    fn ms(duration: Option<Duration>) -> f64 {
        duration.unwrap_or_default().as_secs_f64() * 1000.0
    }

    /// What the picture waits second by second while sound waits `waited`, in milliseconds.
    fn waits(waited: impl IntoIterator<Item = f64>) -> Vec<f64> {
        let start = Instant::now();
        let mut together = Together::default();
        (0..)
            .zip(waited)
            .map(|(second, waited)| {
                let now = start + Duration::from_secs(second);
                together.heard(now);
                ms(together.next(now, waited, EAR).hold) - way(EAR) + COUNTED_LATER
            })
            .collect()
    }

    #[test]
    fn the_picture_waits_as_long_as_the_sound_from_the_first_look() {
        assert_eq!(waits([40.0; 60]), [40.0; 60]);
        // Sound that waits now a little longer, now a little less, moves nothing.
        let uneven = (0..60).map(|n| 40.0 + f64::from(n % 3) * 3.0);
        assert_eq!(waits(uneven), [40.0; 60]);
    }

    #[test]
    fn after_a_stall_the_picture_waits_at_once_and_comes_back_with_the_sound() {
        let stall = [
            40.0, 340.0, 340.0, 300.0, 220.0, 140.0, 60.0, 40.0, 40.0, 40.0, 40.0,
        ];
        let picture = waits(stall);
        assert_eq!(picture[..3], stall[..3]);
        for (n, (picture, sound)) in picture.iter().zip(stall).enumerate() {
            assert!(
                (picture - sound).abs() <= 80.0,
                "{n}: {picture} for {sound}"
            );
        }
        assert!((picture[10] - 40.0).abs() <= CLOSE);
    }

    #[test]
    fn the_picture_keeps_up_while_the_sound_catches_up() {
        // As measured after this computer had stalled: 36 ms less each second.
        let sound: Vec<_> = (0..40)
            .map(|n| (700.0 - 36.0 * f64::from(n)).max(100.0))
            .collect();
        let picture = waits(sound.iter().copied());
        // What is told at one look counts until the next.
        for (n, (picture, sound)) in picture.iter().zip(&sound[1..]).enumerate().skip(2) {
            let early = picture - sound;
            assert!(
                (-40.0..=CLOSE).contains(&early),
                "{n}: {picture} for {sound}"
            );
        }
        assert!((picture[25] - 100.0).abs() <= CLOSE);
    }

    #[test]
    fn a_silent_stream_does_not_wait_and_neither_does_one_gone_quiet() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut together = Together::default();
        assert_eq!(together.next(start, 40.0, EAR), Told::default());
        assert!(
            together.heard(start) && !together.heard(start),
            "news only once"
        );
        assert!(together.next(at(29), 40.0, EAR).hold.is_some());
        assert_eq!(together.next(at(30), 40.0, EAR), Told::default());
        assert!(together.heard(at(40)), "the next sound is news again");
        assert!(together.next(at(40), 40.0, EAR).hold.is_some());
    }

    #[test]
    fn a_device_that_says_something_odd_does_not_hold_the_picture_for_long() {
        let mut together = Together::default();
        together.heard(Instant::now());
        let told = together.next(Instant::now(), 9_000.0, 60_000.0);
        assert!(ms(Some(told.way)) <= MOST_WAY && ms(told.hold) <= MOST_HOLD);
    }

    #[test]
    fn what_is_reported_counts_the_whole_way() {
        let now = Instant::now();
        let mut together = Together::default();
        // Nothing told yet: all of the way is missing from what libwebrtc says.
        assert_eq!(together.behind(3.0, EAR), 3.0 + way(EAR));
        together.heard(now);
        together.next(now, 40.0, EAR);
        assert_eq!(together.behind(3.0, EAR), 3.0);
        // Another output device since.
        assert_eq!(together.behind(3.0, EAR + 100.0), 103.0);
    }
}
