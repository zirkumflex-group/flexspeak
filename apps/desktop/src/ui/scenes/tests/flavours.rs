//! Adding a can: picking a flavour, searching, and a flavour's own page.

use super::*;

#[test]
fn a_flavour_picked_and_then_cancelled_adds_nothing() {
    let mut rt = runtime(monster_board, (1100.0, 1500.0));
    settle(&mut rt);
    let before = rt.state.monster.cans.len();
    click(&mut rt, "monster-line-juice");
    click(&mut rt, "monster-flavour-khaotic");
    click(&mut rt, "add-can-cancel");
    assert!(rt.find("add-can-confirm").is_none());
    assert_eq!(rt.state.monster.cans.len(), before);
    assert!(rt.state.monster.reveal.is_none());
    // The line is still there, to pick the one beside it.
    assert!(rt.find("monster-flavour-khaotic").is_some());
}

#[test]
fn tapping_a_flavour_adds_a_can_of_it_and_opens_its_card() {
    use crate::monster::Beat;
    let mut rt = runtime(monster_board, (1100.0, 1500.0));
    settle(&mut rt);
    let before = rt.state.monster.cans.len();
    click(&mut rt, "monster-line-juice");
    click(&mut rt, "monster-flavour-khaotic");
    assert_eq!(rt.state.monster.cans.len(), before, "it asks first");
    assert!(rt.find("add-can-confirm").is_some());
    assert!(
        rt.find("add-can-sleep").is_some(),
        "it says where sleep-ready goes"
    );
    click(&mut rt, "add-can-confirm");
    assert!(rt.find("add-can-confirm").is_none());
    assert_eq!(rt.state.monster.cans.len(), before + 1);
    let added = rt.state.monster.cans.last().unwrap().clone();
    assert_eq!(added.flavour, "khaotic");
    assert!(added.at > 0, "saved with when it was drunk");
    // Its can stands in the cabinet, which covers the flavours: nothing more to tap.
    assert_eq!(beat(&rt), Some(Beat::Clues));
    let covered = |rt: &Runtime<App>| {
        let elements = rt.elements();
        let beside = |e: &&rune::ElementInfo| e.key.as_deref() == Some("monster-beside");
        elements.iter().find(beside).is_some_and(|e| e.inert)
    };
    assert!(covered(&rt));
    // A press goes straight to the card, the next one to the end.
    click(&mut rt, "monster-stage");
    assert_eq!(beat(&rt), Some(Beat::Card));
    click(&mut rt, "monster-stage");
    assert_eq!(beat(&rt), None);
    assert!(!covered(&rt), "the flavours are back");
    assert!(rt.state.ui.monster.line.is_none(), "the likely ones");
    let identity = added.identity();
    assert!(rt.find(&format!("showcase-{identity}")).is_some());
    assert!(rt.find(&format!("card-{identity}")).is_some());
    assert_eq!(rt.state.monster.cans.len(), before + 1, "added once");
}

#[test]
fn a_few_likely_flavours_are_offered_and_your_usual_one_comes_first() {
    for width in [760.0, 1100.0, 2560.0] {
        let mut rt = runtime(monster_usual, (width, 1500.0));
        settle(&mut rt);
        let offered = offered(&rt);
        assert_eq!(offered[0], "ultra-white", "{width}");
        assert!((3..=5).contains(&offered.len()), "{width}: {offered:?}");
    }
    // Someone new is offered what is on most shelves.
    let mut rt = runtime(monster_empty, (1100.0, 1500.0));
    settle(&mut rt);
    assert!((3..=5).contains(&offered(&rt).len()));
}

#[test]
fn every_flavour_is_in_its_line_and_a_search_looks_through_all_of_them() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    let mut listed = std::collections::BTreeSet::new();
    for (line, count) in crate::monster::facts::lines() {
        click(&mut rt, &format!("monster-line-{}", line.to_lowercase()));
        let offered = offered(&rt);
        assert_eq!(offered.len(), count, "{line}");
        listed.extend(offered);
    }
    assert_eq!(listed.len(), crate::monster::flavours().len());
    click(&mut rt, "monster-line-yours");
    assert_eq!(offered(&rt)[0], "ultra-white");

    // A search leaves the line it was typed in, and picking a line ends it.
    click(&mut rt, "monster-line-java");
    deliver(&mut rt, crate::Message::MonsterSearch("lh44".into()));
    settle(&mut rt);
    assert_eq!(offered(&rt), ["lh44"]);
    click(&mut rt, "monster-line-juice");
    assert!(rt.state.monster.query.is_empty());
    assert!(rt.find("monster-flavour-khaotic").is_some());
}

#[test]
fn escape_empties_a_search_before_it_leaves_the_page() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    click(&mut rt, "monster-search");
    typed(&mut rt, "berry");
    assert_eq!(rt.state.monster.query, "berry");
    assert!(rt.find("monster-flavour-viking-berry").is_some());
    assert!(rt.find("monster-flavour-ultra-white").is_none());
    // The keyboard stays in the field, for another word.
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.monster.query.is_empty());
    typed(&mut rt, "gold");
    assert_eq!(rt.state.monster.query, "gold");
    // With the keyboard elsewhere it is still the search that goes first.
    let (x, y) = rt.find("monster-figures").unwrap();
    click_at(&mut rt, x, y);
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.monster.query.is_empty());
    assert_eq!(rt.state.tab, Tab::Monster);
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.tab, Tab::Home);
}

#[test]
fn a_search_narrows_the_flavours_and_enter_adds_the_first() {
    let mut rt = runtime(monster_search, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-flavour-ultra-gold").is_some());
    assert!(rt.find("monster-flavour-original").is_none());
    let first = crate::monster::favourites(&rt.state.monster.cans, "ultra")[0].0;
    let before = rt.state.monster.cans.len();
    click(&mut rt, "monster-search");
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert_eq!(rt.state.monster.confirming, Some(first), "it asks first");
    click(&mut rt, "add-can-confirm");
    settle(&mut rt);
    assert_eq!(rt.state.monster.cans.len(), before + 1);
    assert!(rt.state.ui.monster_search.text.is_empty(), "done with it");
    assert_eq!(
        rt.state.monster.cans.last().unwrap().flavour,
        crate::monster::flavours()[first].id
    );

    let mut rt = runtime(monster_search_none, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-no-match").is_some());
    // The way on is right there, and Enter doesn't take it unasked.
    assert_eq!(offered(&rt), [crate::monster::OTHER]);
    click(&mut rt, "monster-search");
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!(rt.state.monster.confirming, None);
    click(&mut rt, "monster-flavour-other");
    let other = crate::monster::flavour_index(crate::monster::OTHER);
    assert_eq!(rt.state.monster.confirming, Some(other));
}

#[test]
fn a_flavour_found_by_another_name_lists_its_names_on_the_i() {
    let mut rt = runtime(monster_search_alias, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("monster-flavour-lewis-hamilton").is_some());
    assert!(rt.find("monster-flavour-lh44").is_some());
    assert!(rt.find("monster-flavour-original").is_none());
    let (x, y) = rt.find("monster-aka-lewis-hamilton").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.step_headless(5.0);
    let tip = rt.help_tooltip().map(|(tip, _)| tip.to_owned());
    assert!(
        tip.as_deref()
            .is_some_and(|tip| tip.contains("Full Throttle")),
        "{tip:?}"
    );
}

#[test]
fn dragging_the_large_can_spins_it_without_choosing_anything() {
    use crate::monster::Rarity;
    let mut rt = runtime(monster_board, (1100.0, 1500.0));
    settle(&mut rt);
    let shown = format!("showcase-{}", can_rolling(Rarity::Legendary));
    let (x, y) = rt.find(&shown).unwrap();
    let before = format!("{:?}", rt.state.ui.can_spin);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 80.0, y + 30.0);
    rt.pointer_up(x + 80.0, y + 30.0);
    settle(&mut rt);
    assert_ne!(format!("{:?}", rt.state.ui.can_spin), before);
    assert!(rt.find(&shown).is_some(), "the same card is still up");
    assert!(rt.state.monster.reveal.is_none());
}

#[test]
fn back_climbs_out_of_a_flavour_one_level_at_a_time() {
    use crate::monster::{Section, flavour_by_id};
    let mut rt = runtime(monster_board, (1100.0, 1500.0));
    settle(&mut rt);
    click(&mut rt, "monster-tab-flavours");
    settle(&mut rt);
    assert_eq!(rt.state.monster.section, Section::Flavours);
    scroll_into_view(&mut rt, "monster-scroll-flavours", "flavour-ultra-gold");
    click(&mut rt, "flavour-ultra-gold");
    settle(&mut rt);
    let (gold, _) = flavour_by_id("ultra-gold").unwrap();
    assert_eq!(rt.state.monster.section, Section::Flavour(gold));
    assert!(rt.find("variant-Legendary").is_some());

    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert_eq!(rt.state.monster.section, Section::Flavours);
    click(&mut rt, "back");
    settle(&mut rt);
    assert_eq!(rt.state.monster.section, Section::Overview);
    assert_eq!(rt.state.tab, Tab::Monster);
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert_eq!(rt.state.tab, Tab::Home);
}

#[test]
fn a_most_drunk_flavour_lights_its_days_and_opens_its_page() {
    use crate::monster::{Section, flavour_by_id};
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    hover(&mut rt, "legend-viking-berry");
    assert_eq!(rt.state.ui.monster.lit, Some("viking-berry"));
    hover(&mut rt, "monster-figures");
    assert_eq!(rt.state.ui.monster.lit, None);
    click(&mut rt, "legend-viking-berry");
    let (index, _) = flavour_by_id("viking-berry").unwrap();
    assert_eq!(rt.state.monster.section, Section::Flavour(index));
    assert_eq!(rt.state.ui.monster.lit, None);
}

#[test]
fn the_days_of_the_year_are_named_as_people_say_them() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    let tips: Vec<String> = rt.elements().into_iter().filter_map(|e| e.help).collect();
    let some = |with: &str| tips.iter().any(|tip| tip.starts_with(with));
    assert!(some("Today: ") && some("Yesterday: "));
    assert!(!tips.iter().any(|tip| tip.contains(", Today")));
    assert!(tips.iter().any(|tip| tip.ends_with(" on Sundays")));
    // Every older day has its weekday.
    assert!(some("Mon, ") && some("Sun, "));
}

#[test]
fn a_flavour_page_counts_only_that_flavours_rarities_and_marks_the_rest_missing() {
    let mut rt = runtime(monster_flavour_new, (1100.0, 1500.0));
    settle(&mut rt);
    for rarity in crate::monster::Rarity::ALL {
        assert!(
            rt.find(&format!("variant-{}", rarity.name())).is_none(),
            "no card to show"
        );
        assert!(
            rt.find(&format!("variant-empty-{}", rarity.name()))
                .is_some(),
            "an empty slot instead"
        );
    }
}

#[test]
fn pressing_a_card_on_a_flavour_page_opens_it_and_can_put_it_in_the_cabinet() {
    // Tall enough that the oldest card, last in the grid, is on screen to press.
    let mut rt = runtime(monster_flavour, (1100.0, 3200.0));
    settle(&mut rt);
    let (gold, _) = crate::monster::flavour_by_id("ultra-gold").unwrap();
    let of_it = |can: &&crate::monster::Can| can.flavour_index() == gold;
    let oldest = rt.state.monster.cans.iter().find(of_it).unwrap().identity();
    assert!(rt.find(&format!("showcase-{oldest}")).is_none());
    click(&mut rt, &format!("card-{oldest}"));
    assert!(viewer_open(&rt));
    assert!(rt.find("viewer-flavour").is_none(), "its page is this one");
    click(&mut rt, "viewer-feature");
    assert!(!viewer_open(&rt));
    assert!(rt.find(&format!("showcase-{oldest}")).is_some());
}

#[test]
fn what_went_wrong_beside_add_a_can_stays_inside_its_panel() {
    for scene in [monster_unreachable as fn(&mut App), monster_import_failed] {
        for size in [crate::MIN_SIZE, (1000.0, 790.0), (1400.0, 900.0)] {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            let panel = rect(&rt, "monster-add");
            let search = rect(&rt, "monster-search");
            let [x, y, w, h] = rect(&rt, "monster-notice");
            assert!(x >= panel[0] && x + w <= panel[0] + panel[2], "{size:?}");
            assert!(w > 100.0 && h > 0.0 && y >= panel[1], "{size:?}");
            let clear = x + w <= search[0] || y + h <= search[1];
            assert!(clear, "over the search field at {size:?}");
        }
    }
}

/// A can that wasn't added from here says so here, and the album says why its count is unknown.
#[test]
fn what_went_wrong_is_told_on_the_page_it_went_wrong_on() {
    use crate::monster::{Answer, Section, api, flavour_by_id};
    let mut rt = runtime(monster_signed_in, (1180.0, 790.0));
    let (gold, _) = flavour_by_id("ultra-gold").unwrap();
    rt.state.monster.section = Section::Flavour(gold);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("monster-notice").is_none());
    let refused = api::Problem {
        error: api::problem::SLOW_DOWN.into(),
        message: "Too many cans at once. Wait a minute.".into(),
        tries_left: None,
    };
    let answer = Answer::Added(Err(refused));
    deliver(&mut rt, crate::Message::MonsterAnswer(answer));
    settle(&mut rt);
    assert!(says(&rt, "Too many cans at once."));
    assert!(rt.find("monster-try-again").is_none(), "Add a Can is there");

    let mut rt = runtime(monster_flavours_unreachable, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("monster-try-again").is_some());
}

/// At the size the window starts with, nothing of the page is cut off below an empty space.
#[test]
fn a_flavours_rarities_stand_beside_its_cabinet_in_a_window_of_the_usual_size() {
    let mut rt = runtime(monster_flavour, (1180.0, 790.0));
    settle(&mut rt);
    let (stage, places) = (rect(&rt, "monster-stage"), rect(&rt, "flavour-rarities"));
    assert!(places[0] >= stage[0] + stage[2], "{stage:?} {places:?}");
    assert!(places[1] + places[3] <= 790.0, "{places:?}");
}
