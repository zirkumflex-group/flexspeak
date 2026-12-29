//! The caffeine chart and the levels beside names.

use super::*;

#[test]
fn the_caffeine_chart_shows_on_your_board_and_rests_without_recent_cans() {
    let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-caffeine-chart").is_some());
    assert!(rt.find("monster-caffeine-now").is_some());

    let mut rt = runtime(monster_empty, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-caffeine").is_some());
    assert!(
        rt.find("monster-caffeine-chart").is_none(),
        "one quiet line"
    );

    let mut rt = runtime(monster_person, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(
        rt.find("monster-caffeine").is_none(),
        "not on someone else's"
    );
}

#[test]
fn the_pointer_reads_a_level_off_the_caffeine_chart_and_leaving_puts_it_away() {
    let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-caffeine-reading").is_none());
    let (x, y) = rt.find("monster-caffeine-chart").expect("the chart");
    rt.pointer_move(x + 60.0, y);
    settle(&mut rt);
    assert!(rt.find("monster-caffeine-reading").is_some());
    let now = chrono::Utc::now().timestamp();
    let read = rt.state.ui.caffeine_hover.expect("a moment");
    assert!(read > now && read < now + 18 * 3600, "{}", read - now);
    // Moving along it reads another moment.
    rt.pointer_move(x + 120.0, y);
    settle(&mut rt);
    assert!(rt.state.ui.caffeine_hover.expect("a moment") > read);
    let (off_x, off_y) = rt.find("monster-caffeine-about").expect("the heading");
    rt.pointer_move(off_x, off_y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.caffeine_hover, None);
    assert!(rt.find("monster-caffeine-reading").is_none());
}

#[test]
fn a_can_tried_on_the_caffeine_chart_can_be_moved_and_taken_away_again() {
    let mut rt = runtime(monster_caffeine, (1400.0, 1500.0));
    settle(&mut rt);
    let hint = "Click to try a can";
    assert!(says(&rt, hint));
    let cans = rt.state.monster.cans.len();
    let (x, y) = rt.find("monster-caffeine-chart").unwrap();
    let ([left, _, width, _], _) = rt.presented("monster-caffeine-chart").unwrap();
    let hours = |rt: &Runtime<App>| {
        let plan = rt.state.ui.monster.plan.expect("a can on the chart");
        (plan - chrono::Utc::now().timestamp()) as f32 / 3600.0
    };

    // The chart goes from six hours ago to eighteen ahead, so its middle is six from now.
    click_at(&mut rt, x, y);
    assert!((hours(&rt) - 6.0).abs() < 0.2, "{}", hours(&rt));
    assert!(rt.find("monster-caffeine-plan").is_some());
    assert!(says(&rt, "A can at "), "what it would do");
    assert!(!says(&rt, hint));
    // Another press moves it, and so does dragging it along.
    click_at(&mut rt, x + width / 8.0, y);
    assert!((hours(&rt) - 9.0).abs() < 0.2, "{}", hours(&rt));
    rt.pointer_down(x + width / 8.0, y);
    rt.pointer_move(x + width / 6.0, y);
    rt.pointer_move(x + width / 4.0, y);
    rt.pointer_up(x + width / 4.0, y);
    settle(&mut rt);
    assert!((hours(&rt) - 12.0).abs() < 0.2, "{}", hours(&rt));
    // A press on it takes it away.
    click_at(&mut rt, x + width / 4.0, y);
    assert_eq!(rt.state.ui.monster.plan, None);

    // What is behind you is only read: there is no trying a can in the past.
    click_at(&mut rt, left + width / 8.0, y);
    assert_eq!(rt.state.ui.monster.plan, None);

    // Clear takes it away too, and so does Escape, before it leaves the page.
    click_at(&mut rt, x, y);
    click(&mut rt, "monster-caffeine-plan-clear");
    assert_eq!(rt.state.ui.monster.plan, None);
    click_at(&mut rt, x, y);
    let (off_x, off_y) = rt.find("monster-figures").unwrap();
    rt.pointer_move(off_x, off_y);
    settle(&mut rt);
    for _ in 0..2 {
        if rt.state.ui.monster.plan.is_some() {
            key(&mut rt, rune::Key::Escape, false);
        }
    }
    assert_eq!(rt.state.ui.monster.plan, None);
    assert_eq!(rt.state.tab, Tab::Monster);

    // The keyboard does the same: along the chart, down with Enter, and away again.
    click_at(&mut rt, x, y);
    click_at(&mut rt, x, y);
    assert_eq!(rt.state.ui.monster.plan, None);
    key(&mut rt, rune::Key::Home, false);
    key(&mut rt, rune::Key::Right, false);
    key(&mut rt, rune::Key::Enter, false);
    assert!((hours(&rt) - 0.25).abs() < 0.05, "{}", hours(&rt));
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!(rt.state.ui.monster.plan, None);

    // It is only ever a try, and it doesn't outlive the page.
    click_at(&mut rt, x, y);
    click(&mut rt, "monster-tab-flavours");
    assert_eq!(rt.state.ui.monster.plan, None);
    assert_eq!(rt.state.monster.cans.len(), cans);
}

#[test]
fn pointing_at_a_flavour_shows_what_a_can_of_it_now_would_do() {
    let mut rt = runtime(monster_caffeine, (1400.0, 1500.0));
    settle(&mut rt);
    assert!(!says(&rt, "A can now"));
    let first = format!("monster-flavour-{}", offered(&rt)[0]);
    hover(&mut rt, &first);
    assert!(says(&rt, "A can now"));
    hover(&mut rt, "monster-figures");
    assert!(!says(&rt, "A can now"));
    assert_eq!(rt.state.ui.monster.offered, None);
}

#[test]
fn the_switches_under_the_caffeine_chart_turn_the_extras_off() {
    let mut rt = runtime(monster_caffeine, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.state.caffeine.beside_names && rt.state.caffeine.low_notice);
    assert!(rt.find("monster-caffeine-warn").is_none(), "folded away");
    click(&mut rt, "monster-caffeine-options-toggle");
    assert!(rt.find("monster-caffeine-low").is_some(), "the level");
    click(&mut rt, "monster-caffeine-warn");
    assert!(!rt.state.caffeine.low_notice);
    assert!(rt.find("monster-caffeine-low").is_none());
    click(&mut rt, "monster-caffeine-names");
    assert!(!rt.state.caffeine.beside_names);
    click(&mut rt, "monster-caffeine-options-toggle");
    assert!(rt.find("monster-caffeine-names").is_none(), "folded again");
    // The gear is there without any caffeine too.
    let mut rt = runtime(monster_empty, (1100.0, 1500.0));
    settle(&mut rt);
    click(&mut rt, "monster-caffeine-options-toggle");
    assert!(rt.find("monster-caffeine-names").is_some());
}

#[test]
fn caffeine_shows_beside_names_until_it_is_turned_off() {
    let mut rt = runtime(caffeine_names, (900.0, 790.0));
    settle(&mut rt);
    for member in 1..=3 {
        assert!(
            rt.find(&format!("member-caffeine-{member}")).is_some(),
            "member {member}"
        );
    }
    let mut rt = runtime(
        |s| {
            caffeine_names(s);
            s.caffeine.beside_names = false;
        },
        (900.0, 790.0),
    );
    settle(&mut rt);
    assert!(rt.find("member-caffeine-1").is_none());
    assert!(rt.find("member-caffeine-2").is_none());
}

/// The options open where they were asked for, not under the chart and out of the window.
#[test]
fn the_caffeine_options_open_over_the_chart_in_sight() {
    let mut rt = runtime(monster_caffeine, (1180.0, 790.0));
    settle(&mut rt);
    let toggle = "monster-caffeine-options-toggle";
    scroll_into_view(&mut rt, "monster-scroll-overview", toggle);
    click(&mut rt, toggle);
    let head = rect(&rt, toggle);
    let options = rect(&rt, "monster-caffeine-options");
    let chart = rect(&rt, "monster-caffeine-chart");
    assert!(options[1] >= head[1] + head[3] && options[1] < head[1] + head[3] + 30.0);
    assert!(options[1] + options[3] <= chart[1]);

    // In the smallest window too, where the sliders can be on its last line.
    let mut rt = runtime(monster_caffeine, crate::MIN_SIZE);
    settle(&mut rt);
    click(&mut rt, toggle);
    let ([_, top, _, height], _) = rt.presented("monster-caffeine-options").unwrap();
    assert!(top >= 0.0 && top + height <= crate::MIN_SIZE.1, "{top}");
}

/// The hint shows in a window of the usual size, and leaves the longest line whole.
#[test]
fn the_chart_says_that_a_click_tries_a_can() {
    let mut rt = runtime(monster_caffeine, (1180.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "Click to try a can"));
    let line = |e: &rune::ElementInfo| {
        let text = e.text.as_deref().unwrap_or_default();
        text.contains("dangerously low from")
    };
    let all = rt.elements();
    let line = all.iter().find(|e| line(e)).expect("both parts of it");
    assert!(!line.text_cut, "{:?}", line.text);
}

/// Without the cans there is no level to head, and the page offers another try.
#[test]
fn an_unknown_collection_has_no_caffeine_panel_and_can_be_asked_for_again() {
    use crate::monster::{Answer, Effect, api};
    let mut rt = runtime(monster_unreachable, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("monster-caffeine").is_none());
    click(&mut rt, "monster-try-again");
    assert!(rt.state.monster.sent.contains(&Effect::Cans));
    assert!(rt.find("monster-try-again").is_none(), "it is under way");
    let cans = api::Cans { cans: Vec::new() };
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Cans(Ok(cans))),
    );
    settle(&mut rt);
    assert!(rt.find("monster-notice").is_none());
    assert!(rt.find("monster-caffeine").is_some());
}
