use super::super::publishing::Preset;
use super::*;

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[test]
fn silence_keeps_the_sound_in_step_and_never_lands_inside_it() {
    let start = Instant::now();
    let mut clock = SoundClock::default();
    let mut sent = 0_u32;
    // A capture that comes unevenly: nothing for a tick or two, then two or three blocks.
    for tick in 0..300_u64 {
        let now = start + ms(tick * 10);
        let blocks = match tick % 5 {
            0 => 2,
            1 | 4 => 0,
            2 => 1,
            _ => 2,
        };
        if blocks == 0 {
            assert_eq!(clock.silence(now), 0, "late is not silent");
        } else {
            assert_eq!(clock.sound(now, blocks), 0);
            sent += blocks;
        }
    }
    assert_eq!(sent, 300);
    // Then nothing plays for two seconds. Silence covers it to within the 30 ms it waits.
    let quiet = start + ms(3000);
    let mut silence = 0;
    for tick in 0..200_u64 {
        silence += clock.silence(quiet + ms(tick * 10));
    }
    assert!((196..=201).contains(&silence), "{silence}");
    // Sound again: nothing is missing before it, so its first block is on time.
    let gap = clock.sound(quiet + ms(2000), 1);
    assert!(gap <= 1, "{gap}");
    assert_eq!(clock.silence(quiet + ms(2010)), 0, "it plays again");
}

#[test]
fn sound_resumes_where_the_clock_is() {
    let start = Instant::now();
    let mut clock = SoundClock::default();
    assert_eq!(clock.silence(start), 0);
    assert_eq!(clock.silence(start + ms(20)), 0);
    assert_eq!(clock.silence(start + ms(30)), 3);
    // The next check comes 25 ms later with one block of sound: one is still missing.
    assert_eq!(clock.sound(start + ms(55), 1), 1);
    // A slow sound card: a block every 10.02 ms for a minute. Nothing is put in between.
    let play = start + ms(60);
    for block in 0..6000_u64 {
        assert_eq!(
            clock.sound(play + Duration::from_micros(block * 10_020), 1),
            0
        );
    }
    // The computer slept for an hour: a moment of silence, not an hour of it.
    let woke = play + Duration::from_secs(3600);
    assert_eq!(clock.silence(woke), CATCH_UP);
    assert_eq!(clock.silence(woke + ms(10)), 1);
}

/// Runs `Pictures` on a grid of video ticks and returns when it sent something.
fn run(
    pictures: &mut Pictures,
    start: Instant,
    ticks: std::ops::Range<u32>,
    interval: Duration,
    new: impl Fn(u32) -> bool,
) -> Vec<Duration> {
    let mut sent = Vec::new();
    for tick in ticks {
        let now = start + interval * tick;
        let new = new(tick);
        if pictures.due(new, now) {
            pictures.sent(new, now);
            sent.push(interval * tick);
        }
    }
    sent
}

#[test]
fn a_still_picture_is_sent_at_the_full_rate_and_then_rests() {
    for fps in [60_u32, 30, 24, 15, 5] {
        let interval = Duration::from_secs(1) / fps;
        let start = Instant::now();
        let mut pictures = Pictures::new(interval, start);
        // Two seconds of motion: every picture goes out.
        let moving = run(&mut pictures, start, 0..2 * fps, interval, |_| true);
        assert_eq!(moving.len() as u32, 2 * fps, "{fps} fps");
        // Then still for ten seconds.
        let still = run(&mut pictures, start, 2 * fps..12 * fps, interval, |_| false);
        let sharpening = still.iter().filter(|at| **at < ms(3400)).count() as f64;
        assert!(
            sharpening >= f64::from(fps) * 1.4 - 2.0,
            "{fps} fps: {sharpening} pictures to sharpen with"
        );
        let resting: Vec<_> = still.iter().filter(|at| **at >= ms(5000)).collect();
        let gap = *resting[1] - *resting[0];
        assert!(gap <= STILL.max(interval) + ms(1), "{fps} fps: {gap:?}");
        assert!(
            resting.len() as f64 <= (7.0 / gap.as_secs_f64()).ceil() + 1.0
                && (fps < 15 || resting.len() < 7 * 9),
            "{fps} fps: {} in seven seconds",
            resting.len()
        );
        // No gap WebRTC would call a freeze: three times the usual one, or 150 ms more.
        let usual = interval.max(ms(16));
        let longest = still
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .max()
            .unwrap();
        assert!(
            longest < (usual * 3).max(usual + ms(150)) + usual,
            "{longest:?}"
        );
        // A change goes out at once, and so does the full rate that follows it.
        let now = start + interval * (12 * fps - 1) + interval;
        assert!(pictures.due(true, now) || interval < ms(1));
        pictures.sent(true, now);
        assert!(pictures.due(false, now + interval * 3 / 2));
    }
}

#[test]
fn whoever_joins_a_still_share_gets_the_full_rate() {
    let interval = ms(33);
    let start = Instant::now();
    let mut pictures = Pictures::new(interval, start);
    pictures.sent(true, start);
    let late = start + Duration::from_secs(60);
    pictures.sent(false, late);
    assert!(!pictures.due(false, late + interval), "it rests");
    pictures.wake(late + interval);
    assert!(pictures.due(false, late + interval));
    pictures.sent(false, late + interval);
    assert!(pictures.due(false, late + interval * 2));
    // A new picture ready between two ticks goes out there, but not on the last one's heels.
    assert!(!pictures.due(true, late + interval + ms(15)));
    assert!(pictures.due(true, late + interval + ms(20)));
    // And the last one isn't sent again while the next is only a little late.
    pictures.sent(true, late + interval * 2);
    assert!(!pictures.due(false, late + interval * 3));
    assert!(pictures.due(false, late + interval * 4));
}

const QHD: u32 = 2560 * 1440;
/// Small enough that no line gets a higher floor for it.
const HD: u32 = 1280 * 720;

fn reading(target_kbps: f64) -> Reading {
    Reading {
        target: target_kbps * 1000.0,
        sent: target_kbps * 900.0,
        lost: 0.0,
        round_trip: ms(30),
    }
}

#[test]
fn the_floor_stays_under_what_was_picked_and_leaves_a_line_that_is_full() {
    let line = Line::default();
    let quality = Quality::default();
    assert_eq!(line.limits(quality).floor, Some(FLOOR));
    let small = Quality {
        video_kbps: 250,
        audio_kbps: 32,
        ..quality
    };
    assert_eq!(line.limits(small).floor, Some(211_500));
    // Enough for the sound and a picture that still moves.
    let low = Some(quality.audio_bitrate() + LAST_FLOOR);
    assert!(low < Some(FLOOR));

    for full in [
        Reading {
            lost: 0.12,
            ..reading(470.0)
        },
        // Nothing lost, but the packets wait longer and longer in the router.
        Reading {
            round_trip: ms(900),
            ..reading(470.0)
        },
    ] {
        let mut line = Line::default();
        line.read(reading(5000.0), quality, HD, false);
        // A burst of loss that is over again leaves it alone.
        assert!(!line.read(full, quality, HD, false).changed);
        assert!(!line.read(full, quality, HD, false).changed);
        assert!(!line.read(reading(5000.0), quality, HD, false).changed);
        assert!(!line.read(full, quality, HD, false).changed);
        assert!(!line.read(full, quality, HD, false).changed);
        assert!(
            line.read(full, quality, HD, false).changed,
            "a third in a row"
        );
        assert_eq!(line.limits(quality).floor, low);
        // Half a minute without trouble gives it back; the next time takes twice as long.
        for wait in [CLEAR, CLEAR * 2] {
            for _ in 1..wait {
                assert!(!line.read(reading(900.0), quality, HD, false).changed);
            }
            assert!(line.read(reading(900.0), quality, HD, false).changed);
            assert_eq!(line.limits(quality).floor, Some(FLOOR));
            for _ in 0..FULL {
                line.read(full, quality, HD, false);
            }
            assert_eq!(line.limits(quality).floor, low);
        }
    }
}

#[test]
fn a_line_that_carried_much_more_keeps_a_floor_the_picture_can_move_at() {
    let quality = Preset::Quality.quality();
    let mut line = Line::default();
    // Not before it has shown it.
    assert!(!line.read(reading(2500.0), quality, QHD, true).changed);
    assert_eq!(line.limits(quality).floor, Some(FLOOR));
    assert!(line.read(reading(5200.0), quality, QHD, true).changed);
    let higher = line.limits(quality).floor.unwrap();
    assert!((1_900_000..2_100_000).contains(&higher), "{higher}");
    // The estimate falls to that for no reason, for as long as it likes: the picture keeps
    // its rate, and the floor holds.
    let fallen = reading((higher - quality.audio_bitrate()) as f64 / 1000.0);
    for _ in 0..30 {
        assert!(!line.read(fallen, quality, QHD, true).changed);
    }
    assert_eq!(line.limits(quality).floor, Some(higher));
    assert!((line.limits(quality).fps - 36.0).abs() < 1e-9);
    // Now the line itself gets worse: the first sign of it takes the higher floor away.
    for worse in [
        Reading {
            lost: 0.12,
            ..reading(1000.0)
        },
        // A single packet in fifty, or a queue of a fifth of a second, is early enough.
        Reading {
            lost: 0.02,
            ..reading(1000.0)
        },
        Reading {
            round_trip: ms(200),
            ..reading(1000.0)
        },
    ] {
        assert!(line.read(worse, quality, QHD, true).changed);
        assert_eq!(line.limits(quality).floor, Some(FLOOR));
        assert!(!line.read(reading(1000.0), quality, QHD, true).changed);
        assert_eq!(line.limits(quality).floor, Some(FLOOR));
        line.read(reading(5200.0), quality, QHD, true);
        assert_eq!(line.limits(quality).floor, Some(higher));
    }
    // A quality picked lower meanwhile has its own limit at once, and a small picture needs
    // no more than any line gets.
    let low = Quality {
        video_kbps: 1000,
        ..quality
    };
    assert_eq!(line.limits(low).floor, Some(most_floor(low)));
    let mut line = Line::default();
    line.read(reading(5200.0), quality, 1280 * 720, true);
    assert_eq!(line.limits(quality).floor, Some(FLOOR));
}

#[test]
fn a_line_too_weak_for_the_floor_is_measured_and_not_flooded_again() {
    let quality = Quality::default();
    let mut line = Line::default();
    let full = Reading {
        lost: 0.12,
        ..reading(300.0)
    };
    for _ in 0..FULL {
        line.read(full, quality, QHD, false);
    }
    let low = quality.audio_bitrate() + LAST_FLOOR;
    assert_eq!(line.limits(quality).floor, Some(low));
    assert!(low < 350_000, "what this line carries");
    // Without the full floor it does fine at what it carries, so it stays without.
    let measured: Vec<_> = (1..=CLEAR * 4)
        .filter(|_| {
            let next = line.read(reading(350.0), quality, QHD, false);
            assert!(!next.changed);
            assert!(next.measure.is_none_or(|rate| rate == 2 * FLOOR));
            next.measure.is_some()
        })
        .collect();
    assert_eq!(measured, [CLEAR, CLEAR * 2, CLEAR * 4]);
    // One of those finds room, and the floor is back at once.
    assert!(line.read(reading(1000.0), quality, QHD, false).changed);
    assert_eq!(line.limits(quality).floor, Some(FLOOR));
    // A cap picked low is no weak line.
    let small = Quality {
        video_kbps: 250,
        audio_kbps: 128,
        ..quality
    };
    let mut line = Line::default();
    for _ in 0..FULL {
        line.read(full, small, QHD, false);
    }
    for _ in 0..CLEAR {
        line.read(reading(250.0), small, QHD, false);
    }
    assert_eq!(line.limits(small).floor, Some(floor(small)));
}

#[test]
fn a_viewer_without_a_connection_yet_is_on_no_weak_line() {
    let quality = Preset::Quality.quality();
    // Until the two have found each other nothing goes out and nothing is estimated.
    let waiting = Reading {
        target: 0.0,
        sent: 0.0,
        lost: 0.0,
        round_trip: Duration::ZERO,
    };
    let mut line = Line::default();
    let first = line.limits(quality);
    for _ in 0..20 {
        assert_eq!(line.read(waiting, quality, QHD, true), Next::default());
    }
    assert_eq!(line.limits(quality), first);
    // Nor does a break later on count, for the picture or for the estimate.
    line.read(reading(5000.0), quality, QHD, true);
    for _ in 0..10 {
        assert_eq!(line.read(waiting, quality, QHD, true), Next::default());
    }
    assert_eq!(
        line.read(reading(400.0), quality, QHD, true).measure,
        Some(5_000_000)
    );
}

#[test]
fn an_estimate_that_falls_for_no_reason_is_measured_again() {
    let quality = Quality::default();
    let measured = |line: &mut Line, reading| {
        line.read(reading, quality, QHD, false)
            .measure
            .map(|rate| rate / 1000)
    };
    let mut line = Line::default();
    // Climbing at the start, and the ups and downs of a good connection.
    for rate in [300.0, 1200.0, 5000.0, 3800.0, 5000.0, 2600.0] {
        assert_eq!(measured(&mut line, reading(rate)), None, "{rate}");
    }
    // The fall: at once, and twice more if that didn't take.
    let found: Vec<_> = (0..12)
        .map(|_| measured(&mut line, reading(400.0)))
        .collect();
    assert_eq!(found[..4], [Some(5000), Some(5000), None, Some(5000)]);
    assert!(found[4..].iter().all(Option::is_none), "{found:?}");
    // Back to what it was, and it falls once more.
    assert_eq!(measured(&mut line, reading(4000.0)), None);
    assert_eq!(measured(&mut line, reading(400.0)), Some(4000));
    // Lost packets, or ones held back, say the line itself got worse.
    for worse in [
        Reading {
            lost: 0.12,
            ..reading(400.0)
        },
        Reading {
            round_trip: ms(900),
            ..reading(400.0)
        },
    ] {
        let mut line = Line::default();
        assert_eq!(measured(&mut line, reading(4000.0)), None);
        assert_eq!(measured(&mut line, worse), None);
        assert_eq!(measured(&mut line, reading(400.0)), None);
    }
    // A cap picked lower is no fall.
    let low = Quality {
        video_kbps: 1000,
        ..quality
    };
    let mut line = Line::default();
    line.read(reading(4000.0), quality, QHD, false);
    assert_eq!(line.read(reading(900.0), low, QHD, false).measure, None);
    assert_eq!(line.read(reading(900.0), low, QHD, false).measure, None);
}

#[test]
fn a_weak_line_gets_fewer_pictures_or_smaller_ones_and_only_after_a_while() {
    // Whether the picture is sent any differently after this reading.
    let gives = |line: &mut Line, reading, quality, adapts| {
        let picture = |line: &Line| (line.limits(quality).fps, line.limits(quality).shrink);
        let before = picture(line);
        line.read(reading, quality, QHD, adapts);
        before != picture(line)
    };
    let sharp = Quality {
        struggle: Struggle::Sharpness,
        ..Preset::Quality.quality()
    };
    assert_eq!((sharp.fps(), sharp.max_size()), (30, (2560, 1440)));
    let mut line = Line::default();
    assert!(!gives(&mut line, reading(5000.0), sharp, true));
    // The estimate falls for four seconds and recovers, as it does by mistake.
    assert!(!gives(&mut line, reading(470.0), sharp, true));
    assert!(!gives(&mut line, reading(470.0), sharp, true));
    assert!(!gives(&mut line, reading(3000.0), sharp, true));
    assert_eq!(line.limits(sharp).shrink, 1.0);
    assert!((line.limits(sharp).fps - 36.0).abs() < 1e-9);
    // It stays low: fewer pictures, every one with bits enough.
    for _ in 1..WORSE {
        assert!(!gives(&mut line, reading(900.0), sharp, true));
    }
    assert!(gives(&mut line, reading(900.0), sharp, true));
    assert_eq!(line.limits(sharp).fps, 15.0);
    assert_eq!(line.limits(sharp).shrink, 1.0);
    for _ in 0..WORSE {
        line.read(reading(300.0), sharp, QHD, true);
    }
    assert_eq!(line.limits(sharp).fps, 5.0);
    // Room again: back after ten seconds, once, to what held all the while.
    for _ in 1..BETTER {
        assert!(!gives(&mut line, reading(2500.0), sharp, true));
    }
    assert!(gives(&mut line, reading(2500.0), sharp, true));
    assert!((line.limits(sharp).fps - 36.0).abs() < 1e-9);
    // Plenty of room, and nothing lost on the way: back after four.
    for _ in 0..WORSE {
        line.read(reading(300.0), sharp, QHD, true);
    }
    assert_eq!(line.limits(sharp).fps, 5.0);
    let lossy = Reading {
        lost: 0.12,
        ..reading(5000.0)
    };
    for uneasy in [reading(5000.0), lossy, reading(5000.0)] {
        assert!(!gives(&mut line, uneasy, sharp, true));
    }
    assert!(gives(&mut line, reading(5000.0), sharp, true));
    assert!((line.limits(sharp).fps - 36.0).abs() < 1e-9);

    // The same line with a picture that keeps moving instead.
    let smooth = Quality {
        struggle: Struggle::Smoothness,
        ..sharp
    };
    let mut line = Line::default();
    for _ in 0..WORSE {
        line.read(reading(900.0), smooth, QHD, true);
    }
    let limits = line.limits(smooth);
    assert_eq!(limits.shrink, 1.5);
    assert!((limits.fps - 36.0).abs() < 1e-9);
    for _ in 1..BETTER {
        assert!(!gives(&mut line, reading(5000.0), smooth, true));
    }
    assert!(gives(&mut line, reading(5000.0), smooth, true));
    // A camera libwebrtc shrinks by itself is left to it.
    let mut line = Line::default();
    for _ in 0..10 {
        assert!(!gives(&mut line, reading(100.0), smooth, false));
    }
}

#[test]
fn a_quiet_picture_or_a_low_cap_is_no_weak_line() {
    let quality = Preset::Quality.quality();
    let mut line = Line::default();
    for _ in 0..20 {
        // A still screen uses next to nothing of what it could.
        let quiet = Reading {
            sent: 60_000.0,
            ..reading(470.0)
        };
        assert!(!line.read(quiet, quality, QHD, true).changed);
    }
    // 1 Mbit/s was picked, and the line carries it.
    let low = Quality {
        video_kbps: 1000,
        ..quality
    };
    for _ in 0..20 {
        assert!(!line.read(reading(1000.0), low, QHD, true).changed);
    }
    // Between two steps it settles rather than going back and forth.
    let mut changes = 0;
    for turn in 0..200 {
        let rate = if turn % 2 == 0 { 1500.0 } else { 1800.0 };
        changes += u32::from(line.read(reading(rate), quality, QHD, true).changed);
    }
    assert!(changes <= 1, "{changes} changes");
}

#[test]
fn a_lost_device_is_looked_for_less_and_less_and_not_for_ever() {
    let start = Instant::now();
    let mut looks = Looks::default();
    assert!(!looks.due(start), "nothing is missing");
    looks.again(start);
    let mut found = Vec::new();
    for second in 0..3600 {
        let now = start + Duration::from_secs(second);
        if looks.due(now) {
            found.push(second);
            looks.again(now);
        }
    }
    assert_eq!(found[..5], [1, 3, 7, 15, 30]);
    assert_eq!(found.len(), LOOKS.len());
    assert!(
        *found.last().unwrap() < 600,
        "it gives up within ten minutes"
    );
}
