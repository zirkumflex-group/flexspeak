//! Your own voice: which servers get it, from which word on, and when it counts as talking.

use super::*;

#[test]
fn in_the_microphone_test_you_hear_yourself_and_no_sounds() {
    let open = Open {
        loopback: true,
        ..defaults(Default::default())
    };
    let (mut rig, sockets) = rig_on(&["USB"], &["Speakers"], &open);
    let (_line, _voice) = rig.line(1);
    lock(&rig.shared.sounds).push(Chime {
        id: 1,
        urgent: false,
        samples: vec![0.5; RATE],
    });
    rig.tick();
    rig.core.engine().drain_playback();
    assert!(!rig.core.sounding());
    rig.speak();
    rig.speak();
    let played = rig.core.engine().drain_playback();
    assert!(played.iter().flatten().any(|value| value.abs() > 0.1));

    // It needs both ends, and says which one is missing.
    lock(&sockets.0).inputs.clear();
    let now = rig.run(Instant::now(), SETTLE);
    rig.core.engine().fail(true);
    rig.run(now, 2 * SETTLING);
    assert_eq!(
        rig.trouble().unwrap().1,
        "No microphone is connected. The microphone test needs one."
    );
    lock(&sockets.0).outputs.clear();
    rig.core.engine().fail(false);
    rig.run(now + 2 * SETTLING, 2 * SETTLING);
    assert_eq!(
        rig.trouble().unwrap().1,
        "No headphones or speakers are connected. The microphone test needs something to \
         play your voice through."
    );
}

#[test]
fn your_voice_is_measured_while_muted_and_only_when_asked_for() {
    let (mut rig, sockets) = rig_on(&["USB"], &["Speakers"], &defaults(Default::default()));
    let (line, mut voice) = rig.line(1);
    line.can_send.store(false, Ordering::Release);
    let now = rig.run(Instant::now(), SETTLE);
    for _ in 0..5 {
        rig.speak();
    }
    assert_eq!(rig.hub.voice_level(), None);
    rig.hub.measure_voice(true);
    for _ in 0..5 {
        rig.speak();
    }
    // A sine at 0.3 of full scale.
    let level = rig.hub.voice_level().unwrap();
    assert!((level + 13.5).abs() < 0.5, "{level}");
    assert_eq!(rig.hub.voice_level(), None, "nothing since");
    assert!(drain(&mut voice).is_empty(), "nobody hears it");
    // Without the microphone there is nothing to show.
    lock(&sockets.0).inputs.clear();
    rig.core.engine().fail(true);
    rig.step(now);
    rig.step(now);
    assert!(rig.hub.voice_level().unwrap() < -190.0);
}

#[test]
fn what_you_say_is_counted_once_and_a_breath_doesnt_end_it() {
    let count = TalkCount::default();
    let mut phrase = Phrase::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    phrase.hear(0, at(0), &count);
    phrase.hear(1, at(0), &count);
    phrase.hear(2, at(1000), &count);
    // A pause this long starts something new.
    phrase.hear(1, at(2600), &count);
    let hub = AudioHub {
        talk: count,
        ..Default::default()
    };
    let talked = Talked {
        ms: 80,
        phrases: 2,
        longest_ms: 1040,
    };
    assert_eq!(hub.talked(), talked);
    assert_eq!(hub.talked(), Talked::default(), "asked once");
}

#[test]
fn your_voice_counts_once_for_two_servers_and_not_while_nobody_hears_it() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (one, _one) = rig.line(1);
    let (two, _two) = rig.line(2);
    for _ in 0..50 {
        rig.speak();
    }
    let talked = rig.hub.talked();
    assert!((800..=1000).contains(&talked.ms), "{talked:?}");
    assert_eq!(talked.phrases, 1);
    for line in [&one, &two] {
        line.can_send.store(false, Ordering::Release);
        line.can_whisper.store(false, Ordering::Release);
    }
    rig.speak();
    rig.hub.talked();
    for _ in 0..20 {
        rig.speak();
    }
    assert_eq!(rig.hub.talked(), Talked::default());

    // Heard again, but with nothing said into a microphone that is always on.
    one.can_send.store(true, Ordering::Release);
    for _ in 0..25 {
        for _ in 0..FRAME {
            rig.core.engine().push_mic(0.001);
        }
        rig.tick();
    }
    rig.hub.talked();
    for _ in 0..25 {
        for _ in 0..FRAME {
            rig.core.engine().push_mic(0.001);
        }
        rig.tick();
    }
    assert_eq!(rig.hub.talked(), Talked::default());
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn talking_while_muted_is_noticed_when_asked_for_and_nobody_else_is_heard() {
    /// Two seconds of a voice at the microphone, with someone else heard meanwhile or not.
    fn talk(rig: &mut Rig, line: &Line, other: bool) -> bool {
        let mut packets = talking_packets(if other { 100 } else { 0 }).into_iter();
        for frame in 0..100 {
            if let Some(packet) = packets.next() {
                line.hear(ClientId(42), packet, Playback::default())
                    .unwrap();
            }
            for sample in 0..FRAME {
                let at = (frame * FRAME + sample) as f32 / RATE as f32 * std::f32::consts::TAU;
                let value = (at * 180.0).sin() * 0.12 + (at * 540.0).sin() * 0.04;
                rig.core.engine().push_mic(value);
            }
            rig.tick();
            rig.core.engine().drain_playback();
        }
        rig.hub.talked_while_muted()
    }
    let mut rig = rig(crate::transmission::Settings::default());
    let (line, _voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    line.can_send.store(false, Ordering::Release);
    assert!(!talk(&mut rig, &line, false), "nobody asked");
    rig.hub.listen_while_muted(true);
    assert!(talk(&mut rig, &line, false));
    assert!(!rig.hub.talked_while_muted(), "said once");
    // Loudspeakers would bring back what others say.
    assert!(!talk(&mut rig, &line, true));
    // With push-to-talk, only what is said with the key held is meant for anybody.
    *line.incoming.lock().unwrap() = AudioHandler::new();
    rig.core.transmission.mode = crate::transmission::Mode::PushToTalk;
    rig.core.open.transmission = rig.core.transmission;
    assert!(!talk(&mut rig, &line, false));
    rig.core.ptt.store(true, Ordering::Release);
    assert!(talk(&mut rig, &line, false));
    // Unmuted, everyone hears it and there is nothing to notice.
    line.can_send.store(true, Ordering::Release);
    assert!(!talk(&mut rig, &line, false));
}

#[test]
fn everyone_you_are_unmuted_for_hears_you_whichever_server_is_on_screen() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (_a, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    let (muted, mut c) = rig.line(3);
    muted.can_send.store(false, Ordering::Release);
    // The one on screen may be the one you are muted on, and there may be none.
    for shown in [Some(SessionId(1)), Some(SessionId(3)), None] {
        rig.hub.set_active(shown);
        rig.speak();
        rig.speak();
        let (to_a, to_b) = (drain(&mut a), drain(&mut b));
        assert!(voice_in(&to_a) && voice_in(&to_b), "{shown:?}");
        assert_eq!(to_a, to_b, "nothing was interrupted by looking elsewhere");
        assert!(to_a.iter().all(|packet| !packet.is_empty()));
        assert!(drain(&mut c).is_empty(), "you are muted there");
    }
}

#[test]
fn muting_one_server_mid_speech_ends_it_there_and_nowhere_else() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line_a, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    rig.speak();
    rig.speak();
    drain(&mut a);
    drain(&mut b);
    line_a.can_send.store(false, Ordering::Release);
    rig.speak();
    rig.speak();
    assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
    let to_b = drain(&mut b);
    assert!(voice_in(&to_b) && to_b.iter().all(|packet| !packet.is_empty()));
}

#[test]
fn a_server_unmuted_mid_speech_hears_nothing_said_before() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (_a, mut a) = rig.line(1);
    let (line_b, mut b) = rig.line(2);
    line_b.can_send.store(false, Ordering::Release);
    let start = Instant::now() + HINDSIGHT;
    rig.speak_at(start - HINDSIGHT);
    rig.speak_at(start - TICK);
    line_b.can_send.store(true, Ordering::Release);
    drain(&mut a);
    for at in [Duration::ZERO, HINDSIGHT / 2, HINDSIGHT - TICK] {
        rig.speak_at(start + at);
        assert!(voice_in(&drain(&mut a)));
        assert!(drain(&mut b).is_empty(), "{at:?}");
    }
    rig.speak_at(start + HINDSIGHT);
    assert!(voice_in(&drain(&mut b)));
    // Changing over at once is no different: the microphone never closed in between.
    line_b.can_send.store(false, Ordering::Release);
    rig.speak_at(start + HINDSIGHT);
    drain(&mut b);
    _a.can_send.store(false, Ordering::Release);
    line_b.can_send.store(true, Ordering::Release);
    rig.speak_at(start + HINDSIGHT);
    assert!(drain(&mut b).is_empty());
    // With everyone muted in between it did, and nothing is left from before.
    line_b.can_send.store(false, Ordering::Release);
    rig.speak_at(start + HINDSIGHT);
    line_b.can_send.store(true, Ordering::Release);
    rig.speak_at(start + HINDSIGHT);
    rig.speak_at(start + HINDSIGHT);
    assert!(voice_in(&drain(&mut b)));
}

#[test]
fn servers_unmuted_together_hear_you_from_the_first_word() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line_a, mut a) = rig.line(1);
    let (line_b, mut b) = rig.line(2);
    line_a.can_send.store(false, Ordering::Release);
    line_b.can_send.store(false, Ordering::Release);
    let start = Instant::now();
    rig.speak_at(start);
    // The second server's own thread gets to the same key press a little later.
    line_a.can_send.store(true, Ordering::Release);
    rig.speak_at(start + TICK);
    line_b.can_send.store(true, Ordering::Release);
    for tick in 2..5 {
        rig.speak_at(start + tick * TICK);
    }
    assert!(voice_in(&drain(&mut a)));
    assert!(voice_in(&drain(&mut b)), "not held back");
}

#[test]
fn a_server_that_hears_you_says_so_and_a_muted_one_does_not() {
    let mut rig = rig(crate::transmission::Settings::default());
    let link = |rig: &Rig, line: &Arc<Line>, voice| Link {
        hub: rig.hub.clone(),
        shared: rig.shared.clone(),
        line: line.clone(),
        voice,
        description: String::new(),
    };
    let (a, voice_a) = rig.line(1);
    let (b, voice_b) = rig.line(2);
    let (a, b) = (link(&rig, &a, voice_a), link(&rig, &b, voice_b));
    b.set_can_send(false, false);
    rig.hub.set_active(Some(SessionId(2)));
    rig.speak();
    rig.speak();
    assert!(a.transmitting() && !b.transmitting());
    b.set_can_send(true, true);
    a.set_can_send(false, false);
    rig.speak();
    assert!(!a.transmitting() && b.transmitting());
}

#[test]
fn the_end_of_an_utterance_waits_for_a_full_queue() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    rig.speak();
    rig.speak();
    // A connection that has stalled.
    while line
        .voice
        .try_send(Voice {
            codec: CodecType::OpusVoice,
            data: vec![1],
            to: None,
        })
        .is_ok()
    {}
    line.can_send.store(false, Ordering::Release);
    rig.tick();
    assert!(lock(&line.speech).owed.is_some());
    drain(&mut a);
    drain(&mut b);
    rig.speak();
    assert!(lock(&line.speech).owed.is_none());
    assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
    assert!(voice_in(&drain(&mut b)), "the other server never noticed");
}

#[test]
fn moving_between_voice_and_music_channels_keeps_the_devices_and_the_microphone() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line, mut voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    rig.tick();
    for codec in [CodecType::OpusMusic, CodecType::OpusVoice] {
        rig.speak();
        rig.speak();
        drain(&mut voice);
        *line.codec.lock().unwrap() = (codec, 7);
        // A failed tick is what closes and opens the devices again.
        rig.speak();
        rig.speak();
        let sent: Vec<_> = std::iter::from_fn(|| voice.try_recv().ok()).collect();
        assert!(sent.iter().any(|voice| !voice.data.is_empty()));
        assert!(
            sent.iter()
                .all(|voice| voice.data.is_empty() || voice.codec == codec),
            "{sent:?}"
        );
    }
    // A codec the encoder refuses leaves the last one in use.
    *line.codec.lock().unwrap() = (CodecType::SpeexWideband, 7);
    rig.speak();
    assert_eq!(lock(&line.speech).encoder.codec, CodecType::OpusVoice);
    assert!(drain(&mut voice).iter().any(|packet| !packet.is_empty()));
}

#[test]
fn packets_lost_on_the_way_to_a_server_turn_recovery_data_on_there() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _va) = rig.line(1);
    let (b, _vb) = rig.line(2);
    *lock(&b.loss) = Some(8.0);
    rig.tick();
    let recovering = |line: &Line| lock(&line.speech).encoder.recovering;
    assert!(!recovering(&a) && recovering(&b));
}

#[test]
fn push_to_talk_opens_every_unmuted_server_while_the_key_is_held() {
    let mut rig = rig(crate::transmission::Settings {
        mode: crate::transmission::Mode::PushToTalk,
        ptt_release_ms: 0,
        ..Default::default()
    });
    let (_a, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    let (muted, mut c) = rig.line(3);
    muted.can_send.store(false, Ordering::Release);
    rig.hub.set_active(Some(SessionId(2)));
    rig.speak();
    assert!(
        drain(&mut a).is_empty() && drain(&mut b).is_empty(),
        "key up"
    );
    rig.core.ptt.store(true, Ordering::Release);
    rig.tick();
    rig.speak();
    rig.speak();
    assert!(voice_in(&drain(&mut a)) && voice_in(&drain(&mut b)));
    rig.core.ptt.store(false, Ordering::Release);
    rig.tick();
    rig.speak();
    // The end, and nothing more.
    assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
    assert_eq!(drain(&mut b), [Vec::<u8>::new()]);
    assert!(drain(&mut c).is_empty());
}

#[test]
fn each_server_gets_the_codec_of_its_own_channel() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, mut va) = rig.line(1);
    let (b, mut vb) = rig.line(2);
    *lock(&a.codec) = (CodecType::OpusMusic, 10);
    *lock(&b.codec) = (CodecType::OpusVoice, 3);
    rig.speak();
    rig.speak();
    let sent = |voice: &mut mpsc::Receiver<Voice>| -> Vec<Voice> {
        std::iter::from_fn(|| voice.try_recv().ok()).collect()
    };
    let (to_a, to_b) = (sent(&mut va), sent(&mut vb));
    assert!(!to_a.is_empty() && to_a.len() == to_b.len());
    assert!(to_a.iter().all(|v| v.codec == CodecType::OpusMusic));
    assert!(to_b.iter().all(|v| v.codec == CodecType::OpusVoice));
    let size = |sent: &[Voice]| sent.iter().map(|v| v.data.len()).sum::<usize>();
    assert!(size(&to_a) > size(&to_b), "the higher quality costs more");
    // You move to a voice channel on one: only what you say there is cut in two.
    *lock(&a.codec) = (CodecType::OpusVoice, 7);
    rig.speak();
    let (to_a, to_b) = (sent(&mut va), sent(&mut vb));
    assert!(to_a[0].data.is_empty() && to_a.len() > 1);
    assert!(to_b.iter().all(|v| !v.data.is_empty()));
}
