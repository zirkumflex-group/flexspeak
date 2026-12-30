//! A can being opened, up to its card.

use super::*;

#[test]
fn a_flavour_tapped_online_opens_its_card_when_the_server_answers() {
    use crate::monster::{Answer, Effect, Rarity, api};
    let mut rt = runtime(monster_signed_in, (1100.0, 1500.0));
    settle(&mut rt);
    let before = rt.state.monster.cans.len();
    click(&mut rt, "monster-line-juice");
    click(&mut rt, "monster-flavour-khaotic");
    assert!(rt.state.monster.sent.is_empty(), "it asks first");
    click(&mut rt, "add-can-confirm");
    let [Effect::Add(add)] = &rt.state.monster.sent[..] else {
        panic!("{:?}", rt.state.monster.sent)
    };
    assert_eq!(add.flavour, "khaotic");
    assert_eq!(
        rt.state.monster.cans.len(),
        before,
        "nothing until it answers"
    );
    // While it's out, another tap waits.
    click(&mut rt, "monster-flavour-khaotic");
    assert!(rt.find("add-can-confirm").is_none());
    assert_eq!(rt.state.monster.sent.len(), 1);
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Added(Ok(api::Can {
            id: 999,
            flavour: "khaotic".into(),
            at: crate::clock::timestamp(),
            rarity: Rarity::Rare,
            seed: 5,
            legacy: false,
        }))),
    );
    settle(&mut rt);
    assert_eq!(rt.state.monster.cans.len(), before + 1);
    assert!(rt.state.monster.reveal.is_some(), "it opens");
    assert!(
        rt.state.ui.monster.line.is_none(),
        "back to what is likely next"
    );

    // A refusal shows the server's words, adds nothing and leaves the flavour in reach.
    let mut rt = runtime(monster_signed_in, (1100.0, 1500.0));
    settle(&mut rt);
    deliver(&mut rt, crate::Message::MonsterSearch("khaotic".into()));
    settle(&mut rt);
    click(&mut rt, "monster-flavour-khaotic");
    click(&mut rt, "add-can-confirm");
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Added(Err(api::Problem {
            error: api::problem::SLOW_DOWN.into(),
            message: "Too many cans at once. Wait a minute.".into(),
            tries_left: None,
        }))),
    );
    settle(&mut rt);
    assert_eq!(rt.state.monster.cans.len(), before);
    assert!(rt.find("monster-notice").is_some());
    assert!(rt.state.monster.reveal.is_none());
    assert_eq!(rt.state.monster.query, "khaotic");
    assert!(rt.find("monster-flavour-khaotic").is_some());
}

#[test]
fn nothing_on_the_page_gives_a_card_away_before_it_shows() {
    use crate::monster::Beat;
    let named = |rt: &Runtime<App>| {
        let can = rt.state.monster.cans.last().unwrap();
        let name = format!("Legendary {}, can {}", can.flavour().name, can.number());
        let is_it = |e: &&rune::ElementInfo| e.label.as_deref() == Some(name.as_str());
        rt.elements()
            .iter()
            .filter(|e| !e.exiting)
            .filter(is_it)
            .count()
    };
    let counts = |rt: &Runtime<App>, cans: usize| {
        let label = format!("{cans} cans");
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.label.as_deref() == Some(label.as_str()))
    };
    for beat in Beat::ALL {
        let mut rt = runtime(monster_opening_legendary, (1100.0, 1500.0));
        rt.state.monster.reveal.as_mut().unwrap().beat = beat;
        rt.invalidate();
        settle(&mut rt);
        let total = rt.state.monster.cans.len();
        let identity = rt.state.monster.cans.last().unwrap().identity();
        assert!(
            rt.find("monster-notice").is_none(),
            "'Legendary card added'"
        );
        assert!(
            rt.find(&format!("card-{identity}")).is_none(),
            "in the grid"
        );
        // The cabinet itself says it with the card, and not before.
        let caption = rt.find(&format!("stage-caption-{identity}"));
        assert_eq!(caption.is_some(), beat.face_up());
        assert_eq!(rt.find("stage-clues").is_some(), beat.face_up());
        assert_eq!(
            named(&rt),
            usize::from(beat.face_up()),
            "to a screen reader"
        );
        assert!(counts(&rt, total - 1), "not counted yet");
    }

    let mut rt = runtime(monster_opening_card, (1100.0, 1500.0));
    rt.state.monster.advance_reveal();
    rt.invalidate();
    settle(&mut rt);
    let total = rt.state.monster.cans.len();
    let identity = rt.state.monster.cans.last().unwrap().identity();
    assert!(rt.find("monster-notice").is_some());
    assert!(rt.find(&format!("card-{identity}")).is_some());
    assert!(rt.find(&format!("stage-caption-{identity}")).is_some());
    assert!(named(&rt) > 0);
    assert!(counts(&rt, total));
}

#[test]
fn escape_finishes_an_opening_before_it_leaves_the_page() {
    use crate::monster::Beat;
    let mut rt = runtime(monster_opening_legendary, (1100.0, 1500.0));
    settle(&mut rt);
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(beat(&rt), Some(Beat::Card), "the card, at once");
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(beat(&rt), None);
    assert_eq!(rt.state.tab, Tab::Monster);
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.tab, Tab::Home);
}

/// Adds a can and lets the clock run to the end of its opening, calling `each` every frame.
fn open_a_can(rt: &mut Runtime<App>, mut each: impl FnMut(&Runtime<App>)) -> f32 {
    rt.poll = Some(crate::ui::polling::poll);
    settle(rt);
    let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    deliver(rt, crate::Message::MonsterAdd(khaotic));
    let mut took = 0.0;
    while rt.state.monster.reveal.is_some() {
        assert!(took < 20.0, "still at {:?}", beat(rt));
        rt.step_headless(1.0 / 60.0);
        took += 1.0 / 60.0;
        each(rt);
    }
    took
}

#[test]
fn an_opening_runs_by_itself_and_ends_with_its_card_in_the_cabinet() {
    use crate::monster::Beat;
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    let mut beats = Vec::new();
    let took = open_a_can(&mut rt, |rt| {
        beats.extend(beat(rt).filter(|beat| beats.last() != Some(beat)));
    });
    assert_eq!(beats, Beat::ALL);
    let can = rt.state.monster.cans.last().unwrap().clone();
    let whole: u32 = Beat::ALL.map(|beat| beat.millis(can.rarity())).iter().sum();
    assert!(
        (took - whole as f32 / 1000.0).abs() < 0.3,
        "{took} of {whole} ms"
    );
    settle(&mut rt);
    assert!(rt.find(&format!("showcase-{}", can.identity())).is_some());
    assert!(rt.find("stage-drink").is_none());
    assert!(rt.find("monster-replay").is_some());
    // And it stays at rest: nothing starts over.
    for _ in 0..240 {
        rt.step_headless(1.0 / 60.0);
        assert_eq!(beat(&rt), None);
    }
}

#[test]
fn an_opening_is_one_card_from_its_can_to_the_cabinet() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    let mut shown = false;
    open_a_can(&mut rt, |rt| {
        let identity = rt.state.monster.cans.last().unwrap().identity();
        let own = format!("showcase-{identity}");
        // Never a second copy fading in over the first, as when an element is replaced.
        let elements = rt.elements();
        let cards = |e: &&rune::ElementInfo| e.key.as_deref() == Some(own.as_str());
        assert_eq!(elements.iter().filter(cards).count(), 1);
        shown |= beat(rt).is_some_and(|beat| beat.face_up());
    });
    assert!(shown);
}

#[test]
fn the_drink_lies_over_the_page_and_the_press_that_skips_goes_through_it() {
    let mut rt = runtime(monster_opening_legendary, (1100.0, 900.0));
    settle(&mut rt);
    let ([_, _, w, h], _) = rt.presented("stage-drink").unwrap();
    assert!(w > 1000.0 && h > 700.0, "{w} by {h}");
    assert!(rt.find("stage-light").is_some());
    click(&mut rt, "monster-stage");
    assert_eq!(beat(&rt), Some(crate::monster::Beat::Card));
    // At rest nothing of it is left.
    let mut rt = runtime(monster_usual, (1100.0, 900.0));
    settle(&mut rt);
    assert!(rt.find("stage-drink").is_none() && rt.find("stage-light").is_none());
}

#[test]
fn any_way_off_the_page_ends_an_opening_and_coming_back_finds_it_done() {
    type Leave = fn(&mut Runtime<App>);
    let ways: [(&str, Leave); 4] = [
        ("the back button", |rt| click(rt, "back")),
        ("another tab", |rt| click(rt, "monster-tab-flavours")),
        ("Settings", |rt| {
            deliver(rt, crate::Message::OpenSettings(crate::SettingsPage::Audio));
        }),
        ("the window put away", |rt| {
            rt.state.ui.unseen = true;
            deliver(rt, crate::Message::UsageTick);
            rt.state.ui.unseen = false;
        }),
    ];
    for (way, leave) in ways {
        for scene in [
            monster_opening_legendary as fn(&mut App),
            monster_opening_opened,
            monster_opening_card,
        ] {
            let mut rt = runtime(scene, (1100.0, 900.0));
            rt.poll = Some(crate::ui::polling::poll);
            settle(&mut rt);
            assert!(beat(&rt).is_some(), "{way}");
            let identity = rt.state.monster.selected.clone().unwrap();
            let cans = rt.state.monster.cans.len();
            leave(&mut rt);
            settle(&mut rt);
            assert_eq!(beat(&rt), None, "{way}");
            deliver(&mut rt, crate::Message::CloseSettings);
            deliver(&mut rt, crate::Message::ShowTab(Tab::Monster));
            deliver(
                &mut rt,
                crate::Message::MonsterShow(crate::monster::Section::Overview),
            );
            settle(&mut rt);
            assert_eq!(beat(&rt), None, "{way}: nothing left to run");
            assert!(rt.find(&format!("showcase-{identity}")).is_some(), "{way}");
            assert!(rt.find("stage-drink").is_none(), "{way}");
            assert_eq!(rt.state.monster.cans.len(), cans, "{way}");
            put_away(rt);
        }
    }
}

#[test]
fn a_card_opened_again_hides_nothing_and_adds_nothing() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    let cans = rt.state.monster.cans.len();
    let shown = rt.state.monster.featured().unwrap().identity();
    click(&mut rt, "monster-replay");
    assert_eq!(beat(&rt), Some(crate::monster::Beat::Clues));
    assert_eq!(rt.state.monster.counted().len(), cans, "you have seen it");
    assert!(rt.find(&format!("card-{shown}")).is_some());
    click(&mut rt, "monster-stage");
    click(&mut rt, "monster-stage");
    assert_eq!(beat(&rt), None);
    assert!(rt.find(&format!("showcase-{shown}")).is_some());
    assert_eq!(rt.state.monster.cans.len(), cans);

    // Another one seen again gives the cabinet back to the card that was put in it.
    let other = rt.state.monster.cans[0].identity();
    assert_ne!(other, shown);
    deliver(&mut rt, crate::Message::MonsterSelect(shown.clone()));
    deliver(&mut rt, crate::Message::MonsterReplay(other.clone()));
    settle(&mut rt);
    assert_eq!(rt.state.monster.featured().unwrap().identity(), other);
    click(&mut rt, "monster-stage");
    click(&mut rt, "monster-stage");
    assert_eq!(beat(&rt), None);
    assert!(rt.find(&format!("showcase-{shown}")).is_some());
}
