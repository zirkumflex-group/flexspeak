//! What you hear: everybody's volume, who is evened out, and streams under a call.

use super::*;

#[test]
fn a_persons_volume_sets_how_loud_they_are_mixed() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    let mut heard_at = |gain: f32| {
        for packet in talking_packets(40) {
            let playback = Playback {
                gain,
                ..Playback::default()
            };
            a.hear(ClientId(42), packet, playback).unwrap();
        }
        let heard = rig.heard(30);
        *a.incoming.lock().unwrap() = AudioHandler::new();
        heard
    };
    let full = heard_at(1.0);
    assert!(full > 0.0);
    assert_eq!(heard_at(0.0), 0.0, "muted for you");
    let half = heard_at(0.5);
    assert!(half > 0.0 && half < full, "{half} against {full}");
}

#[test]
fn a_quiet_person_is_turned_up_only_while_evened_out_and_under_your_volume() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    // Three seconds of a voice 40 dB under full scale, then how loud the last second was.
    let mut heard_with = |client: u16, playback: Playback| {
        let mut last = 0.0;
        // A pause: their queue is gone, what was learned about them is not.
        *a.incoming.lock().unwrap() = AudioHandler::new();
        for (index, packet) in talking_packets_at(150, 0.01).into_iter().enumerate() {
            a.hear(ClientId(client), packet, playback).unwrap();
            let heard = rig.heard(2);
            if index >= 100 {
                last += heard;
            }
        }
        last
    };
    let plain = heard_with(1, Playback::default());
    let even = Playback {
        even_out: true,
        who: Some(7),
        ..Playback::default()
    };
    let evened = heard_with(2, even);
    assert!(evened > plain * 5.0, "{evened} against {plain}");
    // Your own volume for them still counts, and muting them still silences them.
    let halved = heard_with(2, Playback { gain: 0.5, ..even });
    assert!(
        (halved / evened - 0.5).abs() < 0.05,
        "{halved} against {evened}"
    );
    assert_eq!(heard_with(2, Playback { gain: 0.0, ..even }), 0.0);
    let talkers = a.talkers.lock().unwrap();
    assert!(talkers[&ClientId(2)].leveler.gain_db() > 15.0);
    assert_eq!(talkers[&ClientId(1)].leveler.gain_db(), 0.0);
}

#[test]
fn a_shout_of_someone_turned_up_stays_under_full_scale() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice) = rig.line(1);
    let even = Playback {
        even_out: true,
        ..Playback::default()
    };
    // They talk at 40 dB under full scale, then shout at half of it.
    let quiet = talking_packets_at(150, 0.01);
    let shout = talking_packets_at(200, 0.5).split_off(150);
    let mut loudest = 0f32;
    for (index, packet) in quiet.into_iter().chain(shout).enumerate() {
        a.hear(ClientId(42), packet, even).unwrap();
        for _ in 0..2 {
            rig.tick();
            let played = rig.core.engine().drain_playback();
            // The shout reaches the ear a few packets later; its first moment is let through.
            if index >= 156 {
                let peak = |peak: f32, sample: &f32| peak.max(sample.abs());
                loudest = played.iter().flatten().fold(loudest, peak);
            }
        }
    }
    assert!(lock(&a.talkers)[&ClientId(42)].leveler.gain_db() > 10.0);
    // −3 dBFS, which the limiter over everyone's sum leaves alone.
    assert!((0.6..0.75).contains(&loudest), "{loudest}");
}

#[test]
fn someone_new_on_a_client_id_is_measured_afresh() {
    let known = Mutex::default();
    let mut talker = Talker::default();
    let even = Playback {
        even_out: true,
        who: Some(1),
        ..Playback::default()
    };
    talker.set(even, &known);
    for _ in 0..300 {
        talker.heard(&mut [0.01; 960]);
    }
    assert!(talker.leveler.gain_db() > 10.0);
    let music = Playback {
        music: true,
        ..even
    };
    talker.set(music, &known);
    assert!(talker.leveler.gain_db() > 10.0, "the same person keeps it");
    let other = Playback {
        who: Some(2),
        ..even
    };
    talker.set(other, &known);
    assert_eq!(talker.leveler.gain_db(), 0.0);
    assert_eq!(talker.volume(), 1.0);
}

#[test]
fn someone_heard_before_starts_at_their_volume_on_another_connection() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (first, _voice) = rig.line(1);
    let even = Playback {
        even_out: true,
        who: Some(7),
        ..Playback::default()
    };
    for packet in talking_packets_at(150, 0.01) {
        first.hear(ClientId(42), packet, even).unwrap();
        rig.heard(2);
    }
    let [(7, level)] = rig.hub.known_levels()[..] else {
        panic!("{:?}", rig.hub.known_levels());
    };
    assert!((-50.0..-35.0).contains(&level), "{level}");

    // They come back under another client id, on a server joined since.
    let (second, _voice) = rig.line(2);
    let first_packet = |who: Option<u64>, even_out: bool, id: u16| {
        let packet = talking_packets_at(1, 0.01).remove(0);
        let playback = Playback {
            who,
            even_out,
            ..even
        };
        second.hear(ClientId(id), packet, playback).unwrap();
        lock(&second.talkers)[&ClientId(id)].leveler.gain_db()
    };
    assert!(first_packet(Some(7), true, 1) > 15.0);
    // Not while their volume is left alone, and nobody else in their place.
    assert_eq!(first_packet(Some(7), false, 2), 0.0);
    assert_eq!(first_packet(Some(8), true, 3), 0.0);
    assert_eq!(first_packet(None, true, 4), 0.0);
}

#[test]
fn the_people_heard_longest_ago_are_forgotten_first() {
    let mut known = KnownLevels::default();
    let most = KnownLevels::MOST as u64;
    for who in 0..most {
        known.keep(who, -20.0);
    }
    known.keep(0, -30.0);
    known.keep(most, -25.0);
    assert_eq!(known.0.len(), KnownLevels::MOST);
    assert_eq!(known.of(1), None);
    assert_eq!(known.of(0), Some(-30.0));
    assert_eq!(known.of(2), Some(-20.0));
    assert_eq!(
        known.0[KnownLevels::MOST - 2..],
        [(0, -30.0), (most, -25.0)]
    );
}

#[test]
fn a_deafened_server_stays_silent_while_others_play() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice_a) = rig.line(1);
    let (b, _voice_b) = rig.line(2);
    rig.hub.set_active(Some(SessionId(1)));
    b.silent.store(true, Ordering::Release);
    for packet in talking_packets(40) {
        b.incoming
            .lock()
            .unwrap()
            .handle_packet(ClientId(42), packet)
            .unwrap();
    }
    assert_eq!(rig.heard(30), 0.0, "a deafened server is not heard");
    // The same audio on a server you can hear.
    for packet in talking_packets(40) {
        a.incoming
            .lock()
            .unwrap()
            .handle_packet(ClientId(42), packet)
            .unwrap();
    }
    let heard = rig.heard(30);
    assert!(heard > 1.0, "the other server still plays: {heard}");
}

#[test]
fn clearing_one_server_leaves_the_other_servers_voices_alone() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice_a) = rig.line(1);
    let (b, _voice_b) = rig.line(2);
    rig.hub.set_active(Some(SessionId(1)));
    for packet in talking_packets(40) {
        a.incoming
            .lock()
            .unwrap()
            .handle_packet(ClientId(42), packet)
            .unwrap();
    }
    for packet in talking_packets(40) {
        b.incoming
            .lock()
            .unwrap()
            .handle_packet(ClientId(43), packet)
            .unwrap();
    }
    // What a deafen does to one server.
    *a.incoming.lock().unwrap() = AudioHandler::new();
    assert!(rig.heard(30) > 1.0, "the other server keeps playing");
    assert!(a.incoming.lock().unwrap().get_queues().is_empty());
}

#[test]
fn stream_audio_follows_the_active_server_only() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (a, _voice) = rig.line(1);
    rig.hub.set_active(Some(SessionId(1)));
    rig.tick();
    let generation = rig.core.surfaces.get(0).begin();
    let publish = |rig: &Rig| {
        let surface = rig.core.surfaces.get(0);
        surface.publish_audio(generation, &[8192; 10 * 960]);
    };
    publish(&rig);
    assert!(rig.heard(5) > 0.0);
    a.silent.store(true, Ordering::Release);
    // What was playing dies away, and what is on its way to the device comes out.
    rig.heard(5);
    publish(&rig);
    assert_eq!(
        rig.heard(5),
        0.0,
        "deafening the active server silences its streams"
    );
    rig.hub.set_active(None);
    a.silent.store(false, Ordering::Release);
    rig.tick();
    publish(&rig);
    assert_eq!(rig.heard(5), 0.0, "no active server, no stream audio");
}

#[test]
fn a_voice_lowers_the_streams_unless_it_is_a_bot_muted_or_not_asked_for() {
    // What streams are turned down to after a third of a second of someone talking.
    let lowered = |on: bool, playback: Playback| {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        rig.core.surfaces.set_lower(on);
        for packet in talking_packets(16) {
            a.hear(ClientId(42), packet, playback).unwrap();
            rig.heard(1);
        }
        rig.core.surfaces.lowered()
    };
    let person = Playback::default();
    assert!((lowered(true, person) - 0.316).abs() < 0.01, "10 dB down");
    assert_eq!(lowered(false, person), 1.0, "off");
    assert_eq!(
        lowered(
            true,
            Playback {
                bot: true,
                ..person
            }
        ),
        1.0
    );
    assert_eq!(
        lowered(
            true,
            Playback {
                gain: 0.0,
                ..person
            }
        ),
        1.0,
        "muted for you"
    );
}
