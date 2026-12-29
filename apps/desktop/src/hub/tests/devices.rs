//! Devices that are missing, go, come back or are chosen, and an audio thread that panics.

use super::*;

const WHOLE: Devices = Devices {
    ends: Ends {
        microphone: true,
        output: true,
    },
    trouble: None,
};

/// As Windows words it when a headset has just gone.
fn gone() -> cpal::Error {
    cpal::Error::with_message(
        cpal::ErrorKind::DeviceNotAvailable,
        "OS Error -2004287484 (os error -2004287484)",
    )
}

#[test]
fn without_a_microphone_everyone_is_heard_until_one_comes() {
    let (mut rig, sockets) = rig_on(&[], &["Speakers"], &defaults(Default::default()));
    let missing = Devices {
        ends: Ends {
            microphone: false,
            output: true,
        },
        trouble: Some(Trouble {
            problem: Problem::NoMicrophone,
            what: "No microphone is connected".into(),
            so: "You hear everyone, but nobody hears you.".into(),
            cause: None,
        }),
    };
    assert_eq!(rig.devices(), missing);
    let (line, _voice) = rig.line(1);
    for packet in talking_packets(40) {
        line.hear(ClientId(42), packet, Playback::default())
            .unwrap();
    }
    assert!(rig.heard(20) > 0.0);
    // It is looked for, and what plays goes on until there is one.
    let now = rig.run(Instant::now(), 2 * RETRY);
    assert_eq!(rig.devices(), missing);
    assert_eq!(opened(&sockets), [on(None, "Speakers")]);
    lock(&sockets.0).inputs.push("USB");
    rig.run(now, 2 * RETRY);
    assert_eq!(rig.devices(), WHOLE);
    assert_eq!(
        opened(&sockets),
        [on(None, "Speakers"), on("USB", "Speakers")]
    );
}

#[test]
fn a_microphone_that_goes_ends_what_you_say_and_nothing_you_hear() {
    let (mut rig, sockets) = rig_on(&["USB"], &["Speakers"], &defaults(Default::default()));
    let (line, mut voice) = rig.line(1);
    let now = rig.run(Instant::now(), SETTLE);
    rig.speak();
    rig.speak();
    drain(&mut voice);
    for packet in talking_packets(40) {
        line.hear(ClientId(42), packet, Playback::default())
            .unwrap();
    }
    lock(&sockets.0).inputs.clear();
    rig.core.engine().fail(true);
    rig.step(now);
    assert_eq!(drain(&mut voice), [Vec::<u8>::new()], "it ends there");
    assert!(rig.heard(20) > 0.0, "and they talk on");
    assert_eq!(rig.devices(), WHOLE, "not told before it is settled");
    rig.run(now, SETTLING + 2 * TICK);
    assert_eq!(
        rig.trouble().map(|(problem, _)| problem),
        Some(Problem::NoMicrophone)
    );
    assert!(!rig.devices().ends.microphone && rig.devices().ends.output);
    assert_eq!(opened(&sockets), [on("USB", "Speakers")], "never reopened");
}

#[test]
fn a_microphone_kept_from_us_leaves_the_playback_alone_and_is_tried_again() {
    let sockets = Sockets::default();
    let kept = cpal::Error::new(cpal::ErrorKind::PermissionDenied);
    *lock(&sockets.0) = Plugged {
        inputs: vec!["USB"],
        outputs: vec!["Speakers"],
        refused: vec![("USB", kept)],
        ..Plugged::default()
    };
    let mut rig = rig(Default::default());
    rig.core = Core::closed(
        rig.shared.clone(),
        rig.hub.clone(),
        &defaults(Default::default()),
        Opener::new(sockets.clone()).unwrap(),
    );
    rig.core.open_first();
    let (problem, text) = rig.trouble().unwrap();
    assert_eq!(problem, Problem::NoMicrophone);
    assert!(
        text.contains("doesn't let Flexspeak use a microphone"),
        "{text}"
    );
    let now = rig.run(Instant::now(), 3 * RETRY);
    assert_eq!(opened(&sockets), [on(None, "Speakers")]);
    // Allowed again, as in Windows' privacy settings.
    lock(&sockets.0).refused.clear();
    rig.run(now, 2 * RETRY);
    assert_eq!(rig.devices(), WHOLE);
    assert_eq!(opened(&sockets).last(), Some(&on("USB", "Speakers")));
}

#[test]
fn with_nothing_to_play_through_the_connection_stands_and_sound_comes_with_an_output() {
    let (mut rig, sockets) = rig_on(&["USB"], &[], &defaults(Default::default()));
    let (_line, _voice) = rig.line(1);
    let (problem, text) = rig.trouble().unwrap();
    assert_eq!(problem, Problem::NoOutput);
    assert_eq!(
        text,
        "No headphones or speakers are connected. You can read and watch, but you hear \
         nobody and nobody hears you."
    );
    let ends = Ends {
        microphone: true,
        output: false,
    };
    assert_eq!(rig.devices().ends, ends);
    let now = rig.run(Instant::now(), 2 * RETRY);
    lock(&sockets.0).outputs.push("Headphones");
    rig.run(now, 2 * RETRY);
    assert_eq!(rig.devices(), WHOLE);
    assert_eq!(opened(&sockets), [on("USB", "Headphones")]);
}

#[test]
fn sound_follows_the_systems_default_only_while_nothing_is_chosen() {
    let chosen = |input: Option<&str>, output: Option<&str>| Open {
        input: input.map(device),
        output: output.map(device),
        ..defaults(Default::default())
    };
    let both = (&["Webcam", "Arctis"], &["Speakers", "Arctis"]);
    let moved = |open: &Open| {
        let (mut rig, sockets) = rig_on(both.0, both.1, open);
        let (line, _voice) = rig.line(1);
        let now = rig.run(Instant::now(), LOOK_BACK / 2);
        for packet in talking_packets(40) {
            line.hear(ClientId(42), packet, Playback::default())
                .unwrap();
        }
        rig.core.engine().play(Chime {
            id: 1,
            urgent: false,
            samples: vec![0.1; 6 * RATE],
        });
        rig.heard(4);
        // The headset becomes the default.
        lock(&sockets.0).inputs.reverse();
        lock(&sockets.0).outputs.reverse();
        rig.run(now, 2 * LOOK_BACK);
        assert_eq!(rig.devices(), WHOLE);
        assert!(rig.core.sounding(), "a sound under way goes on there");
        let looks = lock(&sockets.0).looks;
        (opened(&sockets), looks)
    };
    let (opened, _) = moved(&chosen(None, None));
    assert_eq!(
        opened,
        [on("Webcam", "Speakers"), on("Arctis", "Arctis")],
        "once, both together"
    );
    let (opened, _) = moved(&chosen(Some("Webcam"), None));
    assert_eq!(opened, [on("Webcam", "Speakers"), on("Webcam", "Arctis")]);
    let (opened, looks) = moved(&chosen(Some("Webcam"), Some("Speakers")));
    assert_eq!(opened, [on("Webcam", "Speakers")]);
    assert_eq!(looks, 2, "there is nothing to look for either");
}

#[test]
fn a_lost_headset_is_told_once_and_in_plain_words() {
    let open = Open {
        input: Some(device("Arctis Mic")),
        output: Some(device("Arctis")),
        ..defaults(Default::default())
    };
    let (mut rig, sockets) = rig_on(&["Arctis Mic", "Webcam"], &["Arctis", "Speakers"], &open);
    let mut now = rig.run(Instant::now(), SETTLE);
    // Pulled out: the system goes on listing it for a moment.
    lock(&sockets.0).refused = vec![("Arctis", gone()), ("Arctis Mic", gone())];
    rig.core.engine().fail(false);
    let mut told = vec![];
    for left in [2, 1, 0] {
        for _ in 0..40 {
            rig.step(now);
            now += TICK;
            if told.last() != Some(&rig.devices()) {
                told.push(rig.devices());
            }
        }
        let mut plugged = lock(&sockets.0);
        if left == 2 {
            plugged.outputs.remove(0);
        } else if left == 1 {
            plugged.inputs.remove(0);
        }
    }
    assert_eq!(
        told,
        [WHOLE],
        "nothing is said while that changes by the moment"
    );
    for _ in 0..500 {
        rig.step(now);
        now += TICK;
        if told.last() != Some(&rig.devices()) {
            told.push(rig.devices());
        }
    }
    let [_, last] = &told[..] else {
        panic!("{told:#?}");
    };
    let trouble = last.trouble.as_ref().unwrap();
    assert_eq!(last.ends, Ends::default());
    assert_eq!(trouble.problem, Problem::OutputAway);
    assert_eq!(
        trouble.text(),
        "“Arctis” and “Arctis Mic” aren't connected. Flexspeak uses “Speakers” and “Webcam” \
         until they're back."
    );
    // Back in, it is used again without a word.
    *lock(&sockets.0) = Plugged {
        inputs: vec!["Arctis Mic", "Webcam"],
        outputs: vec!["Arctis", "Speakers"],
        ..Plugged::default()
    };
    rig.run(now, 2 * LOOK_BACK);
    assert_eq!(rig.devices(), WHOLE);
    assert_eq!(opened(&sockets), [on("Arctis Mic", "Arctis")]);
}

#[test]
fn the_systems_own_words_for_a_failure_are_for_the_log_alone() {
    let (mut rig, sockets) = rig_on(&["USB"], &["Arctis"], &defaults(Default::default()));
    let now = rig.run(Instant::now(), SETTLE);
    lock(&sockets.0).refused = vec![("Arctis", gone())];
    rig.core.engine().fail(false);
    rig.run(now, 2 * SETTLING);
    let trouble = rig.devices().trouble.unwrap();
    assert_eq!(
        trouble.text(),
        "“Arctis” can't be used right now. You can read and watch, but you hear nobody and \
         nobody hears you."
    );
    assert!(trouble.cause.unwrap().contains("os error -2004287484"));
}

#[test]
fn a_headset_that_comes_back_in_two_parts_isnt_missing_half_in_between() {
    let (mut rig, sockets) = rig_on(&[], &[], &defaults(Default::default()));
    let mut now = rig.run(Instant::now(), RETRY / 2);
    lock(&sockets.0).outputs.push("Arctis");
    let mut told = vec![rig.trouble().map(|(problem, _)| problem)];
    for tick in 0..500 {
        if tick == 200 {
            lock(&sockets.0).inputs.push("Arctis Mic");
        }
        rig.step(now);
        now += TICK;
        let trouble = rig.trouble().map(|(problem, _)| problem);
        if told.last() != Some(&trouble) {
            told.push(trouble);
        }
    }
    assert_eq!(told, [Some(Problem::NoOutput), None]);
}

#[test]
fn a_choice_takes_over_without_a_gap_and_the_last_of_several_wins() {
    let (mut rig, sockets) = rig_on(
        &["Webcam", "USB"],
        &["Speakers", "Arctis", "Monitor"],
        &defaults(Default::default()),
    );
    let now = Instant::now();
    let choose = |output: &str| Retune {
        input: Some(device("USB")),
        output: Some(device(output)),
        processing: Default::default(),
        transmission: Default::default(),
    };
    rig.core.retune(choose("Arctis"));
    assert!(rig.core.engine.is_some(), "what runs plays on meanwhile");
    rig.core.retune(choose("Monitor"));
    rig.step(now);
    let first = on("Webcam", "Speakers");
    assert_eq!(
        opened(&sockets),
        [first, on("USB", "Arctis"), on("USB", "Monitor")]
    );
    assert_eq!(
        rig.shared.output.lock().unwrap().as_ref().unwrap().id,
        "Monitor"
    );
    // The same again changes nothing.
    rig.core.retune(choose("Monitor"));
    assert!(rig.core.looking.is_none());

    // Where only one gets in at a time, the old one makes room for it.
    lock(&sockets.0).busy = 2;
    rig.core.retune(choose("Speakers"));
    rig.step(now);
    assert_eq!(opened(&sockets).last(), Some(&on("USB", "Speakers")));
    assert_eq!(rig.devices(), WHOLE);
}

#[test]
fn another_way_to_transmit_applies_before_the_devices_have_opened_for_it() {
    let (mut rig, _sockets) = rig_on(&["USB"], &["Speakers"], &defaults(Default::default()));
    let (_line, mut voice) = rig.line(1);
    rig.speak();
    rig.speak();
    assert!(voice_in(&drain(&mut voice)));
    let push_to_talk = crate::transmission::Settings {
        mode: crate::transmission::Mode::PushToTalk,
        ..Default::default()
    };
    rig.core.retune(Retune {
        input: None,
        output: None,
        processing: Default::default(),
        transmission: push_to_talk,
    });
    rig.speak();
    assert_eq!(drain(&mut voice), [Vec::<u8>::new()]);
    let now = Instant::now();
    rig.step(now);
    assert_eq!(rig.core.transmission, push_to_talk);
    rig.speak();
    assert!(drain(&mut voice).is_empty(), "the key is up");
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_moved_threshold_reaches_the_open_devices_and_those_that_are_opening() {
    let voice = |voice_threshold_db| crate::transmission::Settings {
        mode: crate::transmission::Mode::VoiceActivation,
        voice_threshold_db,
        ..Default::default()
    };
    let (mut rig, sockets) = rig_on(&["USB"], &["Speakers"], &defaults(voice(-40)));
    let moved = |input: Option<DeviceChoice>, threshold| Retune {
        input,
        output: None,
        processing: Default::default(),
        transmission: voice(threshold),
    };
    rig.core.retune(moved(None, -30));
    assert!(rig.core.looking.is_none(), "nothing to open");
    assert_eq!(rig.core.transmission, voice(-30));
    rig.core.retune(moved(Some(device("USB")), -30));
    rig.core.retune(moved(Some(device("USB")), -20));
    rig.step(Instant::now());
    assert_eq!(rig.core.transmission, voice(-20));
    assert_eq!(opened(&sockets).len(), 2, "opened once for the two changes");
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_way_to_transmit_chosen_and_taken_back_leaves_the_one_you_had() {
    use crate::transmission::Mode;
    let way = |mode| crate::transmission::Settings {
        mode,
        ..Default::default()
    };
    let had = way(Mode::VoiceActivation);
    let (mut rig, _sockets) = rig_on(&["USB"], &["Speakers"], &defaults(had));
    for mode in [Mode::Continuous, Mode::VoiceActivation] {
        rig.core.retune(Retune {
            input: None,
            output: None,
            processing: Default::default(),
            transmission: way(mode),
        });
    }
    // The devices for the first choice are open by now, and it would let everything through.
    rig.run(Instant::now(), SETTLE);
    assert_eq!(rig.core.transmission, had);
    assert!(rig.core.engine().tune_transmission(had), "it runs that way");
}

#[test]
fn the_handler_can_be_shared_with_the_device_thread() {
    fn sendable<T: Send + Sync>() {}
    sendable::<Mutex<AudioHandler>>();
}

/// What `panic!` does, without the report.
fn unwind() -> ! {
    std::panic::resume_unwind(Box::new("in a test"))
}

#[test]
fn a_panic_on_the_audio_thread_starts_the_audio_over_and_ends_nothing() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line, mut voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    for packet in talking_packets(10) {
        line.hear(ClientId(42), packet, Playback::default())
            .unwrap();
    }
    let surfaces = rig.core.surfaces.clone();
    let generation = surfaces.get(0).begin();
    rig.speak();
    // As much as has to be queued before any of it plays.
    surfaces.get(0).publish_audio(generation, &[16384; 4 * 960]);
    assert!(drain(&mut voice).iter().all(|packet| !packet.is_empty()));

    // In the middle of the mix, with every lock held that it holds then.
    let now = Instant::now();
    rig.core.guarded(now, |core, _| {
        let shared = core.shared.clone();
        let lines = lock(&shared.lines);
        let _incoming = lock(&lines[0].incoming);
        let _talkers = lock(&lines[0].talkers);
        core.surfaces.mix_audio(&mut [0.0; 960], |_, _, _| unwind());
    });
    assert!(rig.core.engine.is_none());
    let Some((Problem::NoOutput, text)) = rig.trouble() else {
        panic!("nothing was said");
    };
    assert!(text.contains("You stay connected"), "{text}");
    assert!(lock(&line.incoming).get_queues().is_empty());
    assert!(lock(&line.talkers).is_empty());
    assert_eq!(rig.core.next_attempt, now + RETRY);

    // The connection, the window and the stream carry on as before.
    let packet = talking_packets(1).remove(0);
    line.hear(ClientId(42), packet, Playback::default())
        .unwrap();
    surfaces.get(0).publish_audio(generation, &[8192; 4 * 960]);
    let mut mixed = [0.0; 960];
    surfaces.mix_audio(&mut mixed, |_, _, _| {});
    let loudest = mixed.iter().copied().fold(0.0, f32::max);
    assert!(
        (loudest - 0.25).abs() < 0.001,
        "only what came since: {loudest}"
    );
    // And whoever heard you talk is told that you stopped.
    rig.core.guarded(now, Core::step);
    assert_eq!(drain(&mut voice), [Vec::<u8>::new()]);
}

#[test]
fn a_panic_that_comes_back_waits_longer_each_time() {
    let mut rig = rig(crate::transmission::Settings::default());
    let start = Instant::now();
    // Ten minutes of ticks in which opening the devices works and the next moment panics.
    let mut panics = 0;
    for tick in 0..60_000 {
        rig.core.guarded(start + tick * TICK, |core, now| {
            if now >= core.next_attempt {
                let engine = AudioEngine::without_devices(core.transmission).unwrap();
                core.engine = Some(Box::new(engine));
                core.opened_at = now;
            }
            if core.engine.is_some() {
                panics += 1;
                unwind();
            }
        });
    }
    assert!((10..50).contains(&panics), "{panics}");
    // The same without devices, where nothing says when to try again.
    let start = start + 60_000 * TICK;
    let mut panics = 0;
    for tick in 0..60_000 {
        rig.core.guarded(start + tick * TICK, |_, _| {
            panics += 1;
            unwind();
        });
    }
    assert!((10..50).contains(&panics), "{panics}");

    // A single one after a long call: the devices are back at once.
    let engine = AudioEngine::without_devices(rig.core.transmission).unwrap();
    rig.core.engine = Some(Box::new(engine));
    rig.core.paused = false;
    rig.core.opened_at = start;
    let now = start + CALM;
    rig.core.guarded(now, |_, _| unwind());
    assert_eq!(rig.core.next_attempt, now);
    assert_eq!(rig.core.backoff, RETRY);
}
