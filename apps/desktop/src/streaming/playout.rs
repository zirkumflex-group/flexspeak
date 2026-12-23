//! One watched stream's sound on its way from libwebrtc to the playback mix.
//!
//! libwebrtc hands over 10 ms of sound every 10 ms by the computer's clock. The mixer takes 10 ms
//! whenever the sound card has played as much, by a clock of its own. The two never quite agree,
//! so what is queued between them grows or shrinks by some milliseconds an hour at best and
//! hundreds at worst, and neither side can tell. The queue here holds [`TARGET`] instead: it is
//! read a little faster or slower ([`Pace`]), so slowly steered that nobody can hear it, and
//! nothing plays before that much has arrived. When it runs dry or overflows all the same, as
//! after a stall, what was playing dies away over [`FADE`] and what follows fades in, and it is
//! counted for the log.
// Only the Mac, Windows and iPhone receivers have sound to queue.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
    allow(dead_code)
)]

use std::{collections::VecDeque, sync::LazyLock};

const RATE: f32 = 48_000.0;
/// Frames in a millisecond.
const MS: f32 = RATE / 1000.0;

/// What is left in the queue after each block the mixer takes, as long as sound arrives evenly:
/// two of the 10 ms pieces it comes in, from a timer that is often half a piece late, less what
/// the interpolation looks ahead.
const TARGET: f32 = 20.0 * MS - (TAPS / 2) as f32;
/// The most the target grows to, where sound arrives, or is taken, in larger lumps.
const MOST: f32 = 60.0 * MS;
/// How deep the dips are taken to be until they are known: the timer behind the arrivals can be
/// that late.
const FIRST_DIP: f32 = 10.0 * MS;
/// How much stays queued at the deepest dip lately seen: when the two clocks drift past each
/// other, a whole 10 ms piece suddenly arrives after the block it used to arrive before.
const MARGIN: f32 = 12.0 * MS;
/// This far over the target the queue skips ahead: reading it down would take half a minute.
const SKIP: f32 = 60.0 * MS;
/// The most it ever holds, for when nobody takes any.
const CAP: usize = 250 * MS as usize;

/// How long whatever is cut off dies away, in frames: 5 ms.
const FADE: usize = 240;
/// Frames kept behind the reading place: what the interpolation reaches back to, and what a
/// fade plays backwards when nothing is left to play on.
const HISTORY: usize = 256;

/// The queue's level is averaged over this many seconds, so the pitch follows the clocks and not
/// the arrival of single blocks.
const SMOOTHING: f32 = 2.5;
/// How much of what is too much or too little is made up for in a second.
const PULL: f32 = 0.05;
/// The furthest from its true speed the sound is played: 0.3%, a twentieth of a semitone.
const MOST_BEND: f32 = 0.003;
/// How fast that may change, in a second: 0.05%, under a hundredth of a semitone.
const BEND_RATE: f32 = 0.0005;
/// A dip is forgotten over about this many seconds.
const DIP_MEMORY: f32 = 120.0;

/// Decides how fast the queue is read, from what each block leaves in it.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// Frames left after a block, averaged over [`SMOOTHING`].
    level: f32,
    /// How far under that average single blocks left it: taken at once, let go slowly.
    dip: f32,
    /// How much faster than recorded the sound plays; negative is slower.
    bend: f32,
}

impl Default for Pace {
    fn default() -> Self {
        let mut pace = Self {
            level: 0.0,
            dip: FIRST_DIP,
            bend: 0.0,
        };
        pace.start();
        pace
    }
}

impl Pace {
    /// What should be left after a block, in frames.
    fn target(&self) -> f32 {
        (self.dip + MARGIN).clamp(TARGET, MOST)
    }

    /// Sound starts, or starts again, with the target queued.
    fn start(&mut self) {
        self.level = self.target();
        self.bend = 0.0;
    }

    /// A block of `frames` was played and left `left` frames in the queue.
    fn played(&mut self, left: f32, frames: usize) {
        let seconds = frames as f32 / RATE;
        self.level += (left - self.level) * seconds / SMOOTHING;
        self.dip = (self.level - left).max(self.dip * (1.0 - seconds / DIP_MEMORY));
        let wanted = (self.level - self.target()) * PULL / RATE;
        let step = BEND_RATE * seconds;
        self.bend += (wanted.clamp(-MOST_BEND, MOST_BEND) - self.bend).clamp(-step, step);
    }

    /// The queue ran dry, a deeper dip than it could show. What is held next time covers it.
    fn ran_dry(&mut self) {
        self.dip = (self.dip.max(self.level) + 10.0 * MS).min(MOST);
    }
}

/// How many frames around a place in between two make up its value.
const TAPS: usize = 16;
/// The places in between two frames there are weights for; others are a mix of two of them.
const PHASES: usize = 128;

type Kernel = [[f32; TAPS]; PHASES + 1];

/// A windowed sinc (Kaiser, beta 6). The reading place drifts through every fraction of a frame
/// each second or so, and simpler interpolation would take the treble down and bring it back
/// each time; this one keeps it whole up to 18 kHz.
static KERNEL: LazyLock<Box<Kernel>> = LazyLock::new(|| {
    fn bessel(x: f64) -> f64 {
        let (mut sum, mut term) = (1.0, 1.0);
        for n in 1..32 {
            term *= (x / (2.0 * f64::from(n))).powi(2);
            sum += term;
        }
        sum
    }
    let half = TAPS as f64 / 2.0;
    let mut kernel = Box::new([[0.0; TAPS]; PHASES + 1]);
    for (phase, taps) in kernel.iter_mut().enumerate() {
        let weights: [f64; TAPS] = std::array::from_fn(|tap| {
            let x = tap as f64 - (half - 1.0) - phase as f64 / PHASES as f64;
            let sinc = if x.abs() < 1e-9 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            sinc * bessel(6.0 * (1.0 - (x / half).powi(2)).max(0.0).sqrt())
        });
        // Each place weighs the same, so a steady level stays steady.
        let sum: f64 = weights.iter().sum();
        *taps = weights.map(|weight| (weight / sum) as f32);
    }
    kernel
});

/// The value at `at`, which lies far enough inside `queue`.
fn sample(queue: &[[f32; 2]], kernel: &Kernel, at: f64) -> [f32; 2] {
    let whole = at as usize;
    let between = (at - whole as f64) as f32 * PHASES as f32;
    if between == 0.0 {
        return queue[whole];
    }
    let phase = (between as usize).min(PHASES - 1);
    let part = between - phase as f32;
    let frames = queue[whole + 1 - TAPS / 2..]
        .first_chunk::<TAPS>()
        .expect("enough frames around the place");
    let mut value = [0.0; 2];
    for ((frame, a), b) in frames.iter().zip(&kernel[phase]).zip(&kernel[phase + 1]) {
        let weight = a + (b - a) * part;
        value[0] += frame[0] * weight;
        value[1] += frame[1] * weight;
    }
    value
}

/// What the queue did since the watch began, for the log.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Report {
    /// Times it ran dry and was silent until enough had arrived again.
    pub holes: u32,
    /// Times it had grown too long and skipped ahead.
    pub skips: u32,
    /// How long sound waits in it, on average.
    pub queue_ms: f32,
}

/// The queue itself.
#[derive(Debug)]
pub struct Playout {
    /// [`HISTORY`] frames already played, then what is to come.
    queue: VecDeque<[f32; 2]>,
    /// Where in it reading goes on.
    at: f64,
    playing: bool,
    pace: Pace,
    /// The gain the last frame was played at, which the next block's moves on from.
    gain: f32,
    /// The rest of what was cut off, dying away, still to be added to the mix.
    ending: VecDeque<[f32; 2]>,
    /// The block being played, before its gain.
    block: Vec<[f32; 2]>,
    /// Whether the mixer has taken any since it last overflowed: with no sound device it
    /// takes none, and what goes then is nobody's loss.
    taken: bool,
    holes: u32,
    skips: u32,
}

impl Default for Playout {
    fn default() -> Self {
        Self {
            queue: VecDeque::from(vec![[0.0; 2]; HISTORY]),
            at: HISTORY as f64,
            playing: false,
            pace: Pace::default(),
            gain: 0.0,
            ending: VecDeque::new(),
            block: Vec::new(),
            taken: false,
            holes: 0,
            skips: 0,
        }
    }
}

impl Playout {
    pub fn report(&self) -> Report {
        let queued = if self.playing {
            // Halfway between one arrival and the next.
            self.pace.level + 5.0 * MS
        } else {
            self.ahead().max(0.0) as f32
        };
        Report {
            holes: self.holes,
            skips: self.skips,
            queue_ms: queued / MS,
        }
    }

    /// Frames that can be read from here on.
    fn ahead(&self) -> f64 {
        self.queue.len() as f64 - (TAPS / 2) as f64 - self.at
    }

    /// Adds what arrived, 16-bit stereo.
    pub fn push(&mut self, pcm: &[i16]) {
        let frames = pcm.as_chunks::<2>().0;
        self.queue.extend(
            frames
                .iter()
                .map(|frame| frame.map(|s| f32::from(s) / 32768.0)),
        );
        if self.ahead() > CAP as f64 {
            self.skips += u32::from(std::mem::take(&mut self.taken) && self.playing);
            self.cut();
            self.playing = false;
            self.drop_to(self.pace.target() + 10.0 * MS);
        }
    }

    /// Reads on from where only `frames` are left ahead.
    fn drop_to(&mut self, frames: f32) {
        self.at += (self.ahead() - f64::from(frames)).max(0.0).floor();
        self.forget();
    }

    /// Lets go of what lies further back than anything needs.
    fn forget(&mut self) {
        let played = (self.at as usize).saturating_sub(HISTORY);
        self.queue.drain(..played);
        self.at -= played as f64;
    }

    /// Whatever plays stops here, and what it would have gone on with dies away.
    fn cut(&mut self) {
        if !self.playing || self.gain == 0.0 {
            return;
        }
        // With nothing to go on with, the last of what was played runs backwards: the wave has
        // no edge, and no click.
        let on = self.ahead() >= FADE as f64;
        let queue = &*self.queue.make_contiguous();
        for n in 0..FADE {
            let at = if on {
                self.at + n as f64
            } else {
                self.at - 1.0 - n as f64
            };
            let gain = self.gain * (1.0 - (n + 1) as f32 / (FADE + 1) as f32);
            let [left, right] = sample(queue, &KERNEL, at).map(|s| s * gain);
            match self.ending.get_mut(n) {
                Some(frame) => *frame = [frame[0] + left, frame[1] + right],
                None => self.ending.push_back([left, right]),
            }
        }
        self.gain = 0.0;
    }

    /// Ends the sound and forgets what is queued. The last of it dies away in the blocks mixed
    /// after this.
    pub fn stop(&mut self) {
        self.cut();
        *self = Self {
            ending: std::mem::take(&mut self.ending),
            holes: self.holes,
            skips: self.skips,
            pace: self.pace,
            ..Self::default()
        };
    }

    /// Forgets everything about the last watch, whose sound may still be dying away.
    pub fn begin(&mut self) {
        self.stop();
        *self = Self {
            ending: std::mem::take(&mut self.ending),
            ..Self::default()
        };
    }

    /// Adds what is left of a sound that was cut off.
    pub fn fade_out(&mut self, stereo: &mut [f32]) {
        let frames = self.ending.len().min(stereo.len() / 2);
        for (frame, [left, right]) in stereo
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(self.ending.drain(..frames))
        {
            frame[0] += left;
            frame[1] += right;
        }
    }

    /// Whether a block of `frames` can be played: starts once enough is queued, skips ahead when
    /// far too much is, and stops when too little is.
    fn ready(&mut self, frames: usize) -> bool {
        self.taken = true;
        let wanted = self.pace.target() + frames as f32;
        if !self.playing {
            if self.ahead() < f64::from(wanted) {
                return false;
            }
            self.playing = true;
            self.gain = 0.0;
            self.pace.start();
            // More than enough arrived while it waited, and nobody has heard any of it.
            self.drop_to(wanted);
        } else if self.ahead() > f64::from(wanted + SKIP) {
            self.skips += 1;
            self.cut();
            self.pace.start();
            self.drop_to(wanted);
        } else if self.ahead() < frames as f64 * (1.0 + f64::from(self.pace.bend)) {
            self.holes += 1;
            self.cut();
            self.playing = false;
            self.pace.ran_dry();
        }
        self.playing
    }

    /// Adds the next of it to `stereo`. `gain` gets the sound as it will be played but for its
    /// gain, may still limit it, and says what the gain is; the change from the last block's runs
    /// across this one.
    pub fn mix(&mut self, stereo: &mut [f32], gain: impl FnOnce(&mut [f32]) -> f32) {
        let frames = stereo.len() / 2;
        let ready = frames > 0 && self.ready(frames);
        self.fade_out(stereo);
        if !ready {
            return;
        }
        let step = 1.0 + f64::from(self.pace.bend);
        let queue = &*self.queue.make_contiguous();
        let kernel = &**KERNEL;
        self.block.clear();
        self.block
            .extend((0..frames).map(|n| sample(queue, kernel, self.at + n as f64 * step)));
        self.at += frames as f64 * step;
        self.pace.played(self.ahead() as f32, frames);
        self.forget();

        let to = gain(self.block.as_flattened_mut());
        let change = (to - self.gain) / frames as f32;
        let from = self.gain;
        for (n, (frame, [left, right])) in stereo
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(&self.block)
            .enumerate()
        {
            let gain = from + change * (n + 1) as f32;
            frame[0] += left * gain;
            frame[1] += right * gain;
        }
        self.gain = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: usize = 480;

    /// Spreads out like noise, the same on every run.
    struct Noise(u32);
    impl Noise {
        /// Between 0 and 1.
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            f64::from(self.0) / f64::from(u32::MAX)
        }
    }

    /// What hours of watching did to the pace, without the samples: the queue is only a number.
    #[derive(Debug, Default)]
    struct Run {
        holes: u32,
        skips: u32,
        /// The queue after a block, in ms, once settled.
        least: f32,
        most: f32,
        mean: f32,
        /// The largest change of speed within any second, and how far it strayed from what the
        /// clocks ask for, as shares of the true speed.
        change: f32,
        stray: f32,
    }

    /// Plays `hours` with the sound card `ppm` faster than the computer's clock. Sound arrives
    /// 10 ms at a time, each up to `late` ms after its turn, or at the next tick of a timer that
    /// runs every `timer` ms if that is not 0. The first block is taken `phase` ms after the
    /// first arrival is due.
    fn watch(ppm: f64, hours: f64, late: f64, timer: f64, phase: f64) -> Run {
        let mut noise = Noise(0x9e37_79b9);
        let mut pace = Pace::default();
        let mut run = Run {
            least: f32::MAX,
            ..Run::default()
        };
        // Times in seconds by the computer's clock; frames as the queue would hold them.
        let block = BLOCK as f64;
        let every = 0.01 / (1.0 + ppm * 1e-6);
        let mut queue = 0.0;
        let mut playing = false;
        let mut arrival = 0u64;
        // The speed at each block of the last second.
        let mut second = [0f32; 100];
        let mut sum = 0.0;
        let blocks = (hours * 360_000.0) as u64;
        let mut due = noise.next() * late / 1000.0;
        for n in 0..blocks {
            let now = n as f64 * every + phase / 1000.0;
            while due <= now {
                queue += block;
                arrival += 1;
                let turn = arrival as f64 * 0.01;
                due = if timer > 0.0 {
                    (turn / (timer / 1000.0)).ceil() * timer / 1000.0
                } else {
                    turn + noise.next() * late / 1000.0
                };
            }
            // As `Playout::ready` has it.
            let wanted = f64::from(pace.target()) + block;
            if !playing || queue > wanted + f64::from(SKIP) {
                if queue < wanted {
                    continue;
                }
                run.skips += u32::from(playing);
                playing = true;
                queue = wanted;
                pace.start();
            }
            let step = 1.0 + f64::from(pace.bend);
            if queue < block * step {
                run.holes += 1;
                playing = false;
                pace.ran_dry();
                continue;
            }
            queue -= block * step;
            pace.played(queue as f32, BLOCK);
            let before = std::mem::replace(&mut second[(n % 100) as usize], pace.bend);
            run.change = run.change.max((pace.bend - before).abs());
            // The first two minutes find the clocks' difference.
            if n > 12_000 {
                run.least = run.least.min(queue as f32 / MS);
                run.most = run.most.max(queue as f32 / MS);
                // The card asks for less each second the faster it runs.
                run.stray = run.stray.max((pace.bend + ppm as f32 * 1e-6).abs());
                sum += queue / f64::from(MS);
            }
        }
        run.mean = (sum / blocks.saturating_sub(12_001) as f64) as f32;
        run
    }

    /// Two clocks that disagree used to end in a 10 ms hole or skip every few minutes. Now the
    /// queue stays where it belongs for hours, and the speed strays by less than 0.04% and moves
    /// by at most 0.05% a second: people notice a pitch that is off by about 0.3% at best.
    #[test]
    fn clocks_that_disagree_leave_no_hole_no_skip_and_a_steady_pitch() {
        for (n, ppm) in [-100.0, -26.0, 0.0, 20.0, 50.0, 100.0]
            .into_iter()
            .enumerate()
        {
            for (late, timer) in [(1.0, 0.0), (12.0, 0.0), (0.0, 15.6)] {
                let run = watch(ppm, 3.0, late, timer, n as f64 * 1.9);
                println!("{ppm:+} ppm, up to {late} ms late, timer {timer} ms: {run:?}");
                assert_eq!((run.holes, run.skips), (0, 0), "{ppm} ppm");
                assert!(run.least > 4.0 && run.most < 45.0, "{ppm} ppm: {run:?}");
                assert!((15.0..=30.0).contains(&run.mean), "{ppm} ppm: {run:?}");
                assert!(run.change < 0.000_6, "{ppm} ppm: {run:?}");
                assert!(run.stray < 0.000_4, "{ppm} ppm: {run:?}");
            }
        }
    }

    /// Sound that comes in lumps larger than the target finds the queue it needs by itself.
    #[test]
    fn lumpy_arrival_gets_a_longer_queue_instead_of_holes() {
        let run = watch(30.0, 1.0, 0.0, 40.0, 3.0);
        println!("{run:?}");
        assert!(run.holes <= 3, "a few to learn from: {run:?}");
        assert_eq!(run.skips, 0);
        assert!(run.mean < 60.0, "{run:?}");
    }

    /// Both channels of a sine at `place` seconds, the right one quieter.
    fn tone(place: usize) -> [i16; 2] {
        let wave = (std::f64::consts::TAU * 997.0 * place as f64 / 48_000.0).sin();
        [(wave * 16_000.0) as i16, (wave * 8_000.0) as i16]
    }

    fn push_tone(playout: &mut Playout, from: usize, frames: usize) {
        let pcm: Vec<i16> = (from..from + frames).flat_map(tone).collect();
        playout.push(&pcm);
    }

    fn block(playout: &mut Playout, gain: f32) -> Vec<f32> {
        let mut stereo = vec![0.0; BLOCK * 2];
        playout.mix(&mut stereo, |_| gain);
        stereo
    }

    /// The largest bend of the wave from one frame to the next, over what the tone itself has at
    /// full gain. A cut or a jump of the gain is many times that.
    fn edge(samples: &[f32]) -> f32 {
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let own = (std::f32::consts::TAU * 997.0 / 48_000.0).powi(2) * 16_000.0 / 32_768.0;
        left.windows(3)
            .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
            .fold(0.0, f32::max)
            / own
    }

    #[test]
    fn a_drifting_clock_plays_every_wave_whole() {
        let mut playout = Playout::default();
        let (mut sent, mut played) = (0, Vec::new());
        // The card is 0.1% fast, ten times what a bad one is: 101 blocks for each 100 every ten
        // seconds.
        for n in 0..3000 {
            push_tone(&mut playout, sent, BLOCK);
            sent += BLOCK;
            played.extend(block(&mut playout, 1.0));
            if n % 1000 == 999 {
                played.extend(block(&mut playout, 1.0));
            }
        }
        let report = playout.report();
        assert_eq!((report.holes, report.skips), (0, 0));
        assert!(playout.pace.bend < -0.0002, "{:?}", playout.pace);
        let start = played.iter().position(|s| *s != 0.0).unwrap();
        // The first block fades in.
        let steady = &played[start / 2 * 2 + 2 * BLOCK..];
        assert!(edge(steady) < 1.1, "{}", edge(steady));
        let peak = steady.iter().fold(0f32, |peak, s| peak.max(s.abs()));
        assert!((peak - 16_000.0 / 32_768.0).abs() < 0.002, "{peak}");
    }

    #[test]
    fn nothing_plays_before_the_queue_is_filled() {
        let mut playout = Playout::default();
        let mut waited = 0;
        while !playout.playing {
            push_tone(&mut playout, waited * BLOCK, BLOCK);
            let mixed = block(&mut playout, 1.0);
            assert!(playout.playing || mixed.iter().all(|s| *s == 0.0));
            waited += 1;
        }
        assert_eq!(waited, 4, "22 ms to keep and 10 to play");
        assert!((playout.ahead() as f32 - playout.pace.target()).abs() < 1.0);
    }

    /// Runs the tone until it plays, and returns where it goes on.
    fn playing(playout: &mut Playout) -> usize {
        for n in 0..10 {
            push_tone(playout, n * BLOCK, BLOCK);
            block(playout, 1.0);
        }
        assert!(playout.playing);
        10 * BLOCK
    }

    #[test]
    fn a_stall_dies_away_and_fades_back_in() {
        let mut playout = Playout::default();
        let mut sent = playing(&mut playout);
        let mut heard = Vec::new();
        for _ in 0..5 {
            heard.extend(block(&mut playout, 1.0));
        }
        assert_eq!(playout.report().holes, 1, "counted once, however long");
        for _ in 0..8 {
            push_tone(&mut playout, sent, BLOCK);
            sent += BLOCK;
            heard.extend(block(&mut playout, 1.0));
        }
        assert!(playout.playing);
        assert_eq!(playout.report().holes, 1);
        assert!(
            playout.pace.target() > TARGET,
            "the next one that long finds more queued"
        );
        // A hard cut at a peak would be hundreds.
        assert!(edge(&heard) < 20.0, "{}", edge(&heard));
    }

    #[test]
    fn a_burst_skips_ahead_without_an_edge() {
        let mut playout = Playout::default();
        let sent = playing(&mut playout);
        let before = block(&mut playout, 1.0);
        push_tone(&mut playout, sent, 11 * BLOCK);
        let after = block(&mut playout, 1.0);
        assert_eq!(playout.report().skips, 1);
        assert!((playout.ahead() as f32 - playout.pace.target()).abs() < 2.0);
        let across = [before, after].concat();
        assert!(edge(&across) < 20.0, "{}", edge(&across));

        // With no device nobody takes any: it stays bounded, and that is no fault to count.
        let mut idle = Playout::default();
        for n in 0..200 {
            push_tone(&mut idle, n * BLOCK, BLOCK);
        }
        assert!(idle.ahead() <= CAP as f64);
        assert_eq!(idle.report().skips, 0);
    }

    #[test]
    fn a_change_of_gain_and_a_stop_leave_no_step() {
        let mut playout = Playout::default();
        let mut sent = playing(&mut playout);
        let mut heard = Vec::new();
        for gain in [1.0, 0.0, 0.0, 1.0, 0.25, 0.25, 1.0] {
            push_tone(&mut playout, sent, BLOCK);
            sent += BLOCK;
            heard.extend(block(&mut playout, gain));
        }
        playout.stop();
        assert!(!playout.playing);
        let last = block(&mut playout, 1.0);
        assert!(last[..200].iter().any(|s| *s != 0.0), "it dies away");
        assert!(last[2 * FADE..].iter().all(|s| *s == 0.0), "within 5 ms");
        heard.extend(last);
        assert!(edge(&heard) < 5.0, "{}", edge(&heard));
        assert!(block(&mut playout, 1.0).iter().all(|s| *s == 0.0));
    }

    /// The reading place wanders through every fraction of a frame, so each has to pass the
    /// treble alike.
    #[test]
    fn the_treble_passes_alike_wherever_the_reading_place_lies() {
        for frequency in [1_000.0, 10_000.0, 16_000.0, 18_000.0] {
            let wave = |at: f64| (std::f64::consts::TAU * frequency * at / 48_000.0).sin() as f32;
            let queue: Vec<[f32; 2]> = (0..400).map(|n| [wave(f64::from(n)); 2]).collect();
            let mut worst = 0f32;
            for n in 0..2_000 {
                let at = 100.0 + f64::from(n) * 0.1003;
                worst = worst.max((sample(&queue, &KERNEL, at)[0] - wave(at)).abs());
            }
            assert!(worst < 0.02, "{frequency} Hz is off by {worst}");
        }
    }
}
