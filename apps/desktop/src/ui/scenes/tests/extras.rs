//! Settings › Extras, and what its switches take out of the window and bring back.

use super::*;

const LARGE: (f32, f32) = (1100.0, 900.0);

#[test]
fn a_switch_brings_its_page_and_its_menu_entries_and_takes_them_away() {
    let mut rt = runtime(settings_extras_new, LARGE);
    settle(&mut rt);
    assert!(rt.find("nav-Extras").is_some());
    for page in ["nav-Whisper", "nav-Friends"] {
        assert!(rt.find(page).is_none(), "{page}");
    }
    assert!(rt.find("Monster").is_none(), "the title bar's can");
    for (switch, page) in [
        ("extra-whisper", "nav-Whisper"),
        ("extra-friends", "nav-Friends"),
    ] {
        click(&mut rt, switch);
        settle(&mut rt);
        assert!(rt.find(page).is_some(), "{page}");
        assert_eq!(rt.state.settings_page, Some(SettingsPage::Extras));
    }
    click(&mut rt, "extra-monster");
    settle(&mut rt);
    assert!(rt.find("Monster").is_some());
    // Its button leads out of Settings, to the page.
    click(&mut rt, "extra-monster-open");
    settle(&mut rt);
    assert!(rt.state.settings_page.is_none() && rt.state.tab == crate::Tab::Monster);

    // The gear comes back to where you were.
    click(&mut rt, "Settings");
    settle(&mut rt);
    click(&mut rt, "extra-whisper");
    settle(&mut rt);
    assert!(rt.find("nav-Whisper").is_none());
    assert!(rt.find("extra-whisper-open").is_none());
}

#[test]
fn an_extra_that_is_off_is_found_at_its_switch() {
    let mut rt = runtime(settings_extras_search, LARGE);
    settle(&mut rt);
    click(&mut rt, "result-0");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Extras));
    let (key, _) = rt.state.ui.settings_target.clone().unwrap();
    assert_eq!(key, "row-extras-whisper");
    assert!(rt.find("extra-whisper").is_some());
}

#[test]
fn sharing_can_be_switched_off_there_and_after_monster_too() {
    use crate::monster::Effect;
    let mut rt = runtime(settings_extras, LARGE);
    settle(&mut rt);
    click(&mut rt, "extras-share");
    settle(&mut rt);
    assert_eq!(rt.state.monster.sent, [Effect::Hide(true)]);
    assert!(rt.state.monster.hidden);
    click(&mut rt, "extra-monster");
    settle(&mut rt);
    assert!(rt.find("extras-share").is_some(), "others still see it");
    // Nobody without an account has anything to share.
    fn signed_out(s: &mut App) {
        settings_extras(s);
        s.monster.session = None;
    }
    let mut rt = runtime(signed_out, LARGE);
    settle(&mut rt);
    assert!(rt.find("extra-monster").is_some());
    assert!(rt.find("extras-share").is_none());
}

#[test]
fn without_whispering_no_menu_offers_it() {
    fn on(s: &mut App) {
        connected(s);
        s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
    }
    fn off(s: &mut App) {
        on(s);
        s.extras = Default::default();
    }
    for (scene, there) in [(on as fn(&mut App), true), (off, false)] {
        let mut rt = runtime(scene, LARGE);
        settle(&mut rt);
        assert!(rt.find("member-menu-message").is_some());
        assert_eq!(rt.find("member-menu-whisper").is_some(), there);
    }
}

/// The switch went back by itself: the page says why, until it is tried again or left.
#[test]
fn a_share_switch_the_server_refused_says_why() {
    use crate::monster::{Answer, api};
    let mut rt = runtime(settings_extras, LARGE);
    settle(&mut rt);
    let refuse = |rt: &mut Runtime<App>| {
        click(rt, "extras-share");
        assert!(rt.state.monster.hidden);
        let problem = api::Problem {
            error: "offline".into(),
            message: "Can't reach the Flexspeak server.".into(),
            tries_left: None,
        };
        let answer = Answer::Hidden(true, Err(problem));
        deliver(rt, crate::Message::MonsterAnswer(answer));
        settle(rt);
        assert!(!rt.state.monster.hidden);
        assert!(rt.find("extras-share-problem").is_some());
    };
    refuse(&mut rt);
    click(&mut rt, "extras-share");
    assert!(rt.find("extras-share-problem").is_none());
    rt.state.monster.hidden = false;
    rt.invalidate();
    settle(&mut rt);
    refuse(&mut rt);
    deliver(&mut rt, crate::Message::CloseSettings);
    assert!(rt.state.monster.hiding_problem.is_none());
}
