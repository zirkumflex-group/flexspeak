//! The computer's sound: its blocks, and an output that goes or fails.

use super::*;

#[test]
fn system_audio_keeps_stereo_and_surround_center_without_invalid_samples() {
    assert_eq!(stereo_sample(&[0.75_f32, -0.25]), [0.75, -0.25]);
    assert_eq!(stereo_sample(&[0.5_f32]), [0.5, 0.5]);
    assert_eq!(stereo_sample(&[f32::NAN, f32::INFINITY]), [0.0, 0.0]);
    assert_eq!(stereo_sample::<f32>(&[]), [0.0, 0.0]);
    let close = |got: [f32; 2], want: [f32; 2]| {
        got.iter()
            .zip(want)
            .all(|(got, want)| (got - want).abs() < 1e-6)
    };
    // Stereo sound on a surround output keeps its two sides and its loudness.
    for channels in [3, 4, 5, 6, 7, 8] {
        let mut frame = vec![0.0_f32; channels];
        (frame[0], frame[1]) = (0.75, -0.25);
        assert!(close(stereo_sample(&frame), [0.75, -0.25]), "{channels}");
    }
    // The centre goes to both sides, the back and the sides to theirs, all at -3 dB,
    // and the subwoofer nowhere.
    const HALF: f32 = FRAC_1_SQRT_2 * 0.5;
    assert!(close(
        stereo_sample(&[0.0_f32, 0.0, 0.5, 1.0, 0.0, 0.0]),
        [HALF, HALF]
    ));
    assert!(close(stereo_sample(&[0.0_f32, 0.0, 0.5, 0.0]), [HALF, 0.0]));
    for (channel, want) in [
        (4, [HALF, 0.0]),
        (5, [0.0, HALF]),
        (6, [HALF, 0.0]),
        (7, [0.0, HALF]),
    ] {
        let mut frame = [0.0_f32; 8];
        frame[channel] = 0.5;
        assert!(close(stereo_sample(&frame), want), "{channel}");
    }
    assert_eq!(
        stereo_sample(&[1.0_f32; 8]),
        [1.0, 1.0],
        "never past full scale"
    );
}

/// WebRTC takes blocks of exactly 10 ms, whatever the sound card's own rate makes of them.
#[test]
fn shared_sound_leaves_in_whole_blocks_at_any_rate() {
    for rate in [48_000_u32, 44_100, 96_000, 32_000] {
        let (mut capture, (queue, errors)) = recording(None, rate);
        let mut blocks = 0;
        let mut heard = 0.0_f32;
        // Two seconds in uneven pieces.
        let mut given = 0_u32;
        for piece in 0..200_u32 {
            let count = rate / 100 + [7, 0, 13, 1][piece as usize % 4];
            for _ in 0..count {
                let at = given as f32 / rate as f32;
                let tone = (at * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                queue.push([tone, -tone]).unwrap();
                given += 1;
            }
            while let Some((frame, peak)) = capture.next(true).unwrap() {
                let frame = frame.expect("someone hears it");
                assert_eq!((frame.data.len(), frame.samples_per_channel), (960, 480));
                assert!(frame.data.as_chunks::<2>().0.iter().all(|[l, r]| *l == -*r));
                blocks += 1;
                heard = heard.max(peak);
            }
        }
        let seconds = f64::from(given) / f64::from(rate);
        assert!(
            (f64::from(blocks) - seconds * 100.0).abs() < 5.0,
            "{rate} Hz: {blocks} blocks for {seconds} s"
        );
        assert!((0.45..=0.51).contains(&heard), "{heard}");
        // Nobody listens: measured only, and what was left over isn't kept for later.
        while queue.pop().is_some() {}
        for _ in 0..rate / 50 {
            queue.push([0.25, 0.0]).unwrap();
        }
        let (frame, peak) = capture.next(false).unwrap().expect("a block to measure");
        assert!(frame.is_none() && peak == 0.25);
        errors.push("gone".into()).unwrap();
        assert_eq!(capture.next(true).unwrap_err().to_string(), "gone");
    }
}

/// The publisher's tick as far as sound goes, for `seconds` from `now`.
fn play(sound: &mut Sound<Rack>, now: &mut Instant, seconds: u64, said: &mut Vec<Output>) {
    for _ in 0..seconds * 10 {
        *now += Duration::from_millis(100);
        sound.look(*now, said);
        while let Some(capture) = &mut sound.capture {
            match capture.next(true) {
                Ok(Some(_)) => sound.heard(said),
                Ok(None) => break,
                Err(error) => sound.lose(error, *now, said),
            }
        }
    }
}

#[test]
fn a_lost_output_costs_the_share_its_sound_for_a_while_and_nothing_else() {
    let rack = Rack::default();
    rack.plug(&["speakers", "headset"]);
    let mut now = Instant::now();
    let mut said = Vec::new();
    let mut sound = Sound::new(rack.clone(), Some(output("mic-headset")));
    sound.set(Some(output("headset")), now, &mut said);
    assert_eq!(told(&mut said), ["on"]);
    assert_eq!(rack.opened(), [("headset".into(), false)]);

    // The headset turns off and another output is there: heard again without a word.
    rack.plug(&["speakers"]);
    rack.pull();
    play(&mut sound, &mut now, 2, &mut said);
    assert_eq!(rack.opened(), [("speakers".into(), false)]);
    // Once the headset is back, within half a minute, it is recorded again.
    rack.plug(&["speakers", "headset"]);
    play(&mut sound, &mut now, 35, &mut said);
    assert_eq!(rack.opened(), [("headset".into(), false)]);
    assert!(told(&mut said).is_empty());

    // Nothing is left to record: one warning, however long it lasts.
    rack.plug(&[]);
    rack.pull();
    play(&mut sound, &mut now, 60, &mut said);
    assert_eq!(told(&mut said), ["off", "System audio stopped: it is gone"]);
    assert!(sound.capture.is_none() && rack.opened().is_empty());
    // It comes back by itself, which shows once it has lasted: nothing plays yet.
    rack.plug(&["headset"]);
    play(&mut sound, &mut now, 31, &mut said);
    assert_eq!(rack.opened(), [("headset".into(), false)]);
    assert!(told(&mut said).is_empty());
    play(&mut sound, &mut now, 10, &mut said);
    assert_eq!(told(&mut said), ["on"]);

    // Turned off, nothing looks for it any more.
    sound.set(None, now, &mut said);
    play(&mut sound, &mut now, 60, &mut said);
    assert!(told(&mut said).is_empty() && rack.opened().is_empty());
}

#[test]
fn an_output_that_fails_as_soon_as_it_opens_is_not_tried_for_ever() {
    let rack = Rack::default();
    rack.plug(&["headset"]);
    rack.0.borrow_mut().broken = true;
    let mut now = Instant::now();
    let mut said = Vec::new();
    let mut sound = Sound::new(rack.clone(), None);
    sound.set(Some(output("headset")), now, &mut said);
    // Nobody hears anything, and the button has to say so within seconds.
    play(&mut sound, &mut now, 3, &mut said);
    let failed = "System audio stopped: OS Error -2004287484";
    assert_eq!(told(&mut said), ["on", "off", failed]);
    play(&mut sound, &mut now, 57, &mut said);
    assert!((3..10).contains(&rack.opened().len()));
    play(&mut sound, &mut now, 1200, &mut said);
    assert!(rack.opened().len() < 25);
    assert!(told(&mut said).is_empty(), "said once");
    // It works again, and a press on the sound button finds that out.
    rack.0.borrow_mut().broken = false;
    assert!(sound.configure(Some(output("headset")), true, now, &mut said));
    play(&mut sound, &mut now, 60, &mut said);
    assert_eq!(told(&mut said), ["on"]);
    assert_eq!(rack.opened().len(), 1);
}

/// A new recording that delivers sound works. After several that broke off at once, only
/// one that lasts does.
#[test]
fn sound_that_comes_back_counts_once_it_is_heard() {
    let rack = Rack::default();
    let mut now = Instant::now();
    let mut said = Vec::new();
    let mut sound = Sound::new(rack.clone(), None);
    sound.set(Some(output("headset")), now, &mut said);
    assert_eq!(told(&mut said)[0], "off");
    rack.plug(&["headset"]);
    play(&mut sound, &mut now, 1, &mut said);
    assert_eq!(rack.opened().len(), 1);
    assert!(told(&mut said).is_empty(), "nothing plays yet");
    rack.sing();
    play(&mut sound, &mut now, 1, &mut said);
    assert_eq!(told(&mut said), ["on"]);

    // It sounds for a moment each time and breaks off again.
    for _ in 0..5 {
        rack.pull();
        while rack.opened().is_empty() {
            play(&mut sound, &mut now, 1, &mut said);
        }
        rack.sing();
        play(&mut sound, &mut now, 1, &mut said);
    }
    let broken = "System audio stopped: OS Error -2004287484";
    assert_eq!(told(&mut said), ["off", broken], "no going back and forth");
    play(&mut sound, &mut now, 10, &mut said);
    assert_eq!(told(&mut said), ["on"]);
}

/// A share that asks for sound always hears whether it goes out: its button waits for
/// that. Moving a slider doesn't open the output, however often.
#[test]
fn every_change_is_answered_and_only_a_press_tries_again() {
    let rack = Rack::default();
    let now = Instant::now();
    let mut said = Vec::new();
    let mut sound = Sound::new(rack.clone(), None);
    let headset = Some(output("headset"));
    assert!(sound.configure(headset.clone(), false, now, &mut said));
    assert_eq!(told(&mut said)[0], "off");
    rack.plug(&["headset"]);
    for _ in 0..20 {
        assert!(!sound.configure(headset.clone(), false, now, &mut said));
        assert_eq!(told(&mut said), ["off"]);
    }
    assert!(rack.opened().is_empty());
    assert!(sound.configure(headset.clone(), true, now, &mut said));
    assert_eq!(told(&mut said), ["on"]);
    assert_eq!(rack.opened().len(), 1);
    // It works, so there is nothing to try again.
    assert!(!sound.configure(headset, true, now, &mut said));
    assert_eq!(told(&mut said), ["on"]);
    assert!(rack.opened().is_empty());
    assert!(sound.configure(None, false, now, &mut said));
    assert!(!sound.configure(None, true, now, &mut said));
    assert!(told(&mut said).is_empty() && sound.capture.is_none());
}

#[test]
fn a_share_never_records_the_output_the_call_moved_to() {
    let rack = Rack::default();
    rack.plug(&["speakers", "headset"]);
    let mut now = Instant::now();
    let mut said = Vec::new();
    // The game plays on the speakers and the call in the headset.
    let mut sound = Sound::new(rack.clone(), Some(output("headset")));
    sound.set(Some(output("speakers")), now, &mut said);
    assert_eq!(rack.opened(), [("speakers".into(), false)]);
    // The headset goes, and the call moves to the speakers too: recorded without it.
    rack.plug(&["speakers"]);
    sound.voice_moved(Some(output("speakers")), now);
    play(&mut sound, &mut now, 1, &mut said);
    assert_eq!(rack.opened(), [("speakers".into(), true)]);
    assert_eq!(told(&mut said), ["on"], "and nothing to warn about");
    // Back in the headset, every other app is still recorded, so nothing starts again.
    sound.voice_moved(Some(output("headset")), now);
    play(&mut sound, &mut now, 40, &mut said);
    assert!(rack.opened().is_empty() && told(&mut said).is_empty());
}

#[test]
fn sound_that_never_started_says_so_and_a_press_or_a_new_output_tries_again() {
    let rack = Rack::default();
    let mut now = Instant::now();
    let mut said = Vec::new();
    let mut sound = Sound::new(rack.clone(), None);
    sound.set(Some(output("headset")), now, &mut said);
    let failed = "System audio could not be turned on: it is gone";
    assert_eq!(told(&mut said), ["off", failed]);
    // It has stopped looking by now.
    play(&mut sound, &mut now, 1200, &mut said);
    rack.plug(&["headset"]);
    play(&mut sound, &mut now, 60, &mut said);
    assert!(told(&mut said).is_empty() && rack.opened().is_empty());
    // The call found an output again, so the share may, too.
    sound.voice_moved(Some(output("headset")), now);
    play(&mut sound, &mut now, 11, &mut said);
    assert_eq!(told(&mut said), ["on"]);
    assert_eq!(rack.opened(), [("headset".into(), true)]);
}
