//! Whispers: who gets them, and that nobody else does.

use super::*;

fn whisper(server: u64, name: &str) -> Option<Going> {
    let target = Target::Person {
        id: 7,
        uid: name.into(),
    };
    Some(Going {
        server,
        target: Arc::new(target),
    })
}

/// What arrived: for whom, or `None` for the channel, and whether it is voice or an end.
fn arrived(voice: &mut mpsc::Receiver<Voice>) -> Vec<(Option<String>, bool)> {
    let mut all: Vec<_> = std::iter::from_fn(|| voice.try_recv().ok())
        .map(|voice| {
            let to = voice.to.map(|to| match &*to {
                Target::Person { uid, .. } => uid.clone(),
                other => format!("{other:?}"),
            });
            (to, !voice.data.is_empty())
        })
        .collect();
    all.dedup();
    all
}

fn to(name: &str) -> Option<String> {
    Some(name.into())
}

#[test]
fn a_whisper_reaches_them_alone_down_to_its_last_word() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (_a, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    let start = Instant::now();
    rig.speak_at(start);
    rig.speak_at(start);
    arrived(&mut a);
    arrived(&mut b);
    rig.core.whisper.set(whisper(1, "mara"), None);
    rig.speak_at(start);
    rig.speak_at(start);
    assert_eq!(arrived(&mut a), [(None, false), (to("mara"), true)]);
    // The other server, where you are unmuted too, hears that you stopped and no more.
    assert_eq!(arrived(&mut b), [(None, false)]);
    // Let go: what is still on its way was said to them.
    rig.core.whisper.set(None, None);
    for at in [Duration::ZERO, HINDSIGHT / 2, HINDSIGHT - TICK] {
        rig.speak_at(start + at);
        assert_eq!(arrived(&mut a), [(to("mara"), true)], "{at:?}");
        assert_eq!(arrived(&mut b), []);
    }
    rig.speak_at(start + HINDSIGHT);
    rig.speak_at(start + HINDSIGHT);
    assert_eq!(arrived(&mut a), [(to("mara"), false), (None, true)]);
    assert_eq!(arrived(&mut b), [(None, true)]);
}

#[test]
fn a_whisper_opens_push_to_talk_and_its_tail_stays_with_them() {
    let release = 2 * HINDSIGHT;
    let mut rig = rig(crate::transmission::Settings {
        mode: crate::transmission::Mode::PushToTalk,
        ptt_release_ms: release.as_millis() as u16,
        ..Default::default()
    });
    let (_a, mut a) = rig.line(1);
    let start = Instant::now();
    rig.speak_at(start);
    assert_eq!(arrived(&mut a), [], "no key is held");
    rig.core.whisper.set(whisper(1, "mara"), None);
    rig.core.tick(start).unwrap();
    rig.speak_at(start);
    rig.speak_at(start);
    assert_eq!(arrived(&mut a), [(to("mara"), true)]);
    rig.core.whisper.set(None, None);
    rig.speak_at(start + TICK);
    rig.speak_at(start + release);
    rig.speak_at(start + release + 2 * TICK);
    rig.speak_at(start + release + 3 * TICK);
    assert_eq!(
        arrived(&mut a),
        [(to("mara"), true), (to("mara"), false)],
        "the channel hears none of it"
    );
}

#[test]
fn a_whisper_nobody_can_get_is_said_to_nobody() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (_a, mut a) = rig.line(1);
    let (_b, mut b) = rig.line(2);
    let start = Instant::now();
    rig.speak_at(start);
    rig.speak_at(start);
    arrived(&mut a);
    arrived(&mut b);
    for server in [0, 1] {
        let target = Arc::new(Target::Nobody);
        rig.core.whisper.set(Some(Going { server, target }), None);
        for tick in 0..5 {
            rig.speak_at(start + tick * TICK);
        }
        let (to_a, to_b) = (arrived(&mut a), arrived(&mut b));
        assert!(to_a.iter().chain(&to_b).all(|(_, voice)| !voice));
    }
}

#[test]
fn from_one_whisper_to_the_next_the_last_words_go_to_neither() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (_a, mut a) = rig.line(1);
    let start = Instant::now();
    rig.speak_at(start);
    rig.core.whisper.set(whisper(1, "mara"), None);
    let later = start + HINDSIGHT;
    rig.speak_at(later);
    rig.speak_at(later);
    arrived(&mut a);
    rig.core.whisper.set(whisper(1, "theo"), None);
    rig.speak_at(later);
    rig.speak_at(later + HINDSIGHT - TICK);
    assert_eq!(arrived(&mut a), [(to("mara"), false)]);
    rig.speak_at(later + HINDSIGHT);
    assert_eq!(arrived(&mut a), [(to("theo"), true)]);
}

#[test]
fn a_channel_that_keeps_you_quiet_doesnt_keep_a_whisper_in() {
    let mut rig = rig(crate::transmission::Settings::default());
    let (line, mut a) = rig.line(1);
    line.can_send.store(false, Ordering::Release);
    rig.speak();
    rig.speak();
    assert_eq!(arrived(&mut a), []);
    rig.core.whisper.set(whisper(1, "mara"), None);
    rig.speak();
    rig.speak();
    rig.speak();
    assert_eq!(arrived(&mut a), [(to("mara"), true)]);
    // Muted, it does.
    line.can_whisper.store(false, Ordering::Release);
    rig.speak();
    rig.speak();
    assert_eq!(arrived(&mut a), [(to("mara"), false)]);
}
