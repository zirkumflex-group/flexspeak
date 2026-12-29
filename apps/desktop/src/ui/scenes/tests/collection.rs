//! The cards you have: the cabinet, the album, the viewer and the figures above them.

use super::*;

#[test]
fn the_pointer_over_a_card_is_remembered_and_forgotten_when_it_leaves() {
    use crate::monster::Rarity;
    let mut rt = runtime(monster_board, (1100.0, 1500.0));
    settle(&mut rt);
    let key = format!("card-{}", can_rolling(Rarity::Mythic));
    scroll_into_view(&mut rt, "monster-scroll-overview", &key);
    let (x, y) = rt.find(&key).unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.can_hover.as_deref(), Some(key.as_str()));
    rt.pointer_move(5.0, 5.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.can_hover, None);
}

#[test]
fn the_viewer_steps_through_the_cards_and_escape_only_closes_it() {
    use crate::monster::{Section, flavour_by_id};
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    let newest = rt.state.monster.cans.last().unwrap().clone();
    let first = format!("card-{}", newest.identity());
    let open = |rt: &mut Runtime<App>| {
        scroll_into_view(rt, "monster-scroll-overview", &first);
        click(rt, &first);
        assert!(viewer_open(rt));
    };
    let at = |rt: &Runtime<App>| rt.state.ui.monster.viewing.as_ref().unwrap().at;
    open(&mut rt);
    let last = rt.state.ui.monster.viewing.as_ref().unwrap().among.len() - 1;
    assert_eq!(at(&rt), 0);
    key(&mut rt, rune::Key::Right, false);
    assert_eq!(at(&rt), 1);
    click(&mut rt, "viewer-back");
    key(&mut rt, rune::Key::Left, false);
    assert_eq!(at(&rt), last, "round to the other end");
    click(&mut rt, "viewer-on");
    assert_eq!(at(&rt), 0);
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.state.ui.monster.viewing.is_none());
    assert_eq!(rt.state.tab, Tab::Monster);
    // The arrow keys are the page's again.
    key(&mut rt, rune::Key::Right, false);
    assert!(rt.state.ui.monster.viewing.is_none());

    // Watching it open again happens in the cabinet, which comes into view for it.
    open(&mut rt);
    click(&mut rt, "viewer-replay");
    assert!(!viewer_open(&rt));
    assert_eq!(beat(&rt), Some(crate::monster::Beat::Clues));
    let ([_, y, _, h], _) = rt.presented("monster-stage").unwrap();
    assert!(y >= 0.0 && y + h <= 1500.0, "{y} to {}", y + h);
    click(&mut rt, "monster-stage");
    click(&mut rt, "monster-stage");

    open(&mut rt);
    click(&mut rt, "viewer-flavour");
    let (index, _) = flavour_by_id(&newest.flavour).unwrap();
    assert_eq!(rt.state.monster.section, Section::Flavour(index));
    assert!(!viewer_open(&rt));
}

#[test]
fn the_collection_shows_a_page_of_cards_at_a_time() {
    use crate::monster::PAGE;
    let mut rt = runtime(monster_board, (900.0, 2600.0));
    settle(&mut rt);
    assert!(rt.state.monster.cans.len() > PAGE);
    assert_eq!(cards(&rt), PAGE);
    scroll_into_view(&mut rt, "monster-scroll-overview", "monster-more");
    click(&mut rt, "monster-more");
    assert_eq!(cards(&rt), PAGE * 2);
    // Coming back to the page starts over: every card on it costs something to draw.
    deliver(
        &mut rt,
        crate::Message::MonsterShow(crate::monster::Section::Flavours),
    );
    deliver(
        &mut rt,
        crate::Message::MonsterShow(crate::monster::Section::Overview),
    );
    settle(&mut rt);
    assert_eq!(cards(&rt), PAGE);
}

#[test]
fn the_collection_stacks_filters_and_sorts_its_cards() {
    use crate::monster::Rarity;
    let mut rt = runtime(monster_usual, (1400.0, 2600.0));
    settle(&mut rt);
    let cans = rt.state.monster.cans.clone();
    let kinds: std::collections::BTreeSet<_> = cans
        .iter()
        .map(|can| (can.flavour_index(), can.rarity()))
        .collect();
    assert_eq!(cards(&rt), kinds.len(), "those alike in one stack");
    click(&mut rt, "monster-every-1");
    assert_eq!(cards(&rt), cans.len().min(crate::monster::PAGE));
    let rare = cans
        .iter()
        .filter(|can| can.rarity() == Rarity::Rare)
        .count();
    click(&mut rt, "monster-rarity-rare");
    assert_eq!(cards(&rt), rare);
    click(&mut rt, "monster-rarity-all");
    click(&mut rt, "monster-order-1");
    // The rarest leads.
    let first = rt
        .elements()
        .iter()
        .filter(|e| !e.exiting)
        .find_map(|e| Some(e.key.as_deref()?.strip_prefix("card-can-")?.to_owned()))
        .unwrap();
    let best = crate::monster::best(&cans).unwrap().rarity();
    let lead = cans.iter().find(|can| can.id.to_string() == first).unwrap();
    assert_eq!(lead.rarity(), best);
}

#[test]
fn the_album_filters_and_searches_its_shelves() {
    let mut rt = runtime(monster_album, (1400.0, 2600.0));
    settle(&mut rt);
    let places = |rt: &Runtime<App>| {
        rt.elements()
            .iter()
            .filter(|e| !e.exiting && e.role == "button")
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("flavour-"))
            })
            .count()
    };
    let all = crate::monster::flavours().len();
    let found = crate::monster::standing(&rt.state.monster.cans).flavours;
    assert_eq!(places(&rt), all);
    click(&mut rt, "monster-album-1");
    assert_eq!(places(&rt), found);
    click(&mut rt, "monster-album-2");
    assert_eq!(places(&rt), all - found);
    click(&mut rt, "monster-album-0");

    click(&mut rt, "monster-album-search");
    typed(&mut rt, "berry");
    assert!(rt.find("flavour-viking-berry").is_some());
    assert!(rt.find("flavour-ultra-white").is_none());
    typed(&mut rt, "zzz");
    assert_eq!(places(&rt), 0);
    assert!(rt.find("monster-album-none").is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(places(&rt), all, "Escape empties it first");
    assert_eq!(rt.state.monster.section, crate::monster::Section::Flavours);
}

/// In a small window the figures would fill the page before there is anything to do on it.
#[test]
fn with_little_room_adding_a_can_comes_before_the_figures() {
    let tops = |size| {
        let mut rt = runtime(monster_usual, size);
        settle(&mut rt);
        ["monster-add", "monster-figures"].map(|key| rect(&rt, key)[1])
    };
    let [add, figures] = tops(crate::MIN_SIZE);
    assert!(add < figures && add < crate::MIN_SIZE.1);
    let [add, figures] = tops((1400.0, 1500.0));
    assert!(figures < add);
}

#[test]
fn an_empty_collection_has_no_figures_until_the_first_can() {
    for size in [crate::MIN_SIZE, (1400.0, 900.0)] {
        let mut rt = runtime(monster_empty, size);
        settle(&mut rt);
        assert!(rt.find("monster-figures").is_none());
        assert!(rt.find("monster-add").is_some());
        deliver(&mut rt, crate::Message::MonsterAdd(0));
        settle(&mut rt);
        assert!(rt.state.monster.reveal.is_some());
        // They are there before the card is out, which stays where it is as they count it.
        assert!(rt.find("monster-figures").is_some());
        assert!(says(&rt, "None yet"));
        let stage = rect(&rt, "monster-stage")[1];
        for _ in 0..10 {
            deliver(&mut rt, crate::Message::MonsterRevealTick);
        }
        settle(&mut rt);
        assert!(rt.state.monster.reveal.is_none());
        assert!(!says(&rt, "None yet"));
        assert_eq!(rect(&rt, "monster-stage")[1], stage, "{size:?}");
    }
}

#[test]
fn a_collection_still_on_its_way_is_not_called_empty() {
    for (scene, says_why) in [
        (monster_loading as fn(&mut App), "Loading your collection…"),
        (monster_unreachable, "Can't reach the Flexspeak server"),
    ] {
        let mut rt = runtime(scene, (1400.0, 1500.0));
        settle(&mut rt);
        assert!(says(&rt, says_why));
        for wrong in [
            "None yet",
            "Your first",
            "kept here",
            "No streak",
            "Not tried",
        ] {
            assert!(!says(&rt, wrong), "{wrong}");
        }
        let figure = |rt: &Runtime<App>, block: &str| {
            let elements = rt.elements();
            let at = elements
                .iter()
                .position(|e| e.key.as_deref() == Some(block))
                .unwrap();
            elements[at..].iter().find_map(|e| e.label.clone())
        };
        assert_eq!(figure(&rt, "figure-total").as_deref(), Some("– cans"));
        let row_from = |rt: &Runtime<App>| {
            let elements = rt.elements();
            let is_it = |e: &&rune::ElementInfo| e.key.as_deref() == Some("monster-top");
            elements.iter().find(is_it).unwrap().rect[1].round()
        };
        let before = row_from(&rt);
        // Its answer fills the figures in without moving what is under them.
        let cans: Vec<_> = scene_cans(2)
            .into_iter()
            .map(|can| crate::monster::api::Can {
                id: can.id,
                rarity: can.rarity(),
                flavour: can.flavour,
                at: can.at,
                seed: can.seed,
                legacy: false,
            })
            .collect();
        let count = cans.len();
        let answer = crate::monster::Answer::Cans(Ok(crate::monster::api::Cans { cans }));
        deliver(&mut rt, crate::Message::MonsterAnswer(answer));
        settle(&mut rt);
        assert_eq!(figure(&rt, "figure-total"), Some(format!("{count} cans")));
        assert_eq!(row_from(&rt), before);
        assert!(rt.find("monster-heatmap").is_some());
    }
}

/// What the cans add up to takes one line or two, by their number and the window's width.
#[test]
fn how_many_cans_there_are_moves_nothing_under_the_figures() {
    let mut all = sample_cans(3, 5);
    all.extend(all.clone());
    for width in [820.0, 1000.0, 1180.0, 1400.0] {
        let tops: Vec<_> = [1, 154, 155, 400]
            .into_iter()
            .map(|count| {
                let mut rt = runtime(monster_usual, (width, 1000.0));
                rt.state.monster.cans = all[..count].to_vec();
                rt.invalidate();
                settle(&mut rt);
                let shown = format!("{count} {}", if count == 1 { "can" } else { "cans" });
                let labels = rt.elements();
                assert!(labels.iter().any(|e| e.label.as_ref() == Some(&shown)));
                let words = rect(&rt, "figure-comparison");
                let top = rect(&rt, "monster-top")[1];
                assert!(words[1] + words[3] < top, "{count} cans at {width}");
                top.round()
            })
            .collect();
        assert!(tops.iter().all(|top| *top == tops[0]), "{width}: {tops:?}");
    }
}

#[test]
fn pressing_a_comparison_shows_the_next_one_until_it_comes_round() {
    let mut rt = runtime(monster_usual, (1400.0, 1500.0));
    settle(&mut rt);
    let said = |rt: &Runtime<App>| {
        let elements = rt.elements();
        let is_it = |e: &&rune::ElementInfo| e.key.as_deref() == Some("figure-comparison");
        elements.iter().find(is_it).and_then(|e| e.label.clone())
    };
    let first = said(&rt);
    assert!(first.is_some());
    let total = rt.state.monster.cans.len() as u32;
    let count = crate::monster::facts::adds_up_to(total).len();
    let mut heard = std::collections::BTreeSet::new();
    for _ in 0..count {
        heard.insert(said(&rt));
        click(&mut rt, "figure-comparison");
    }
    assert_eq!(heard.len(), count, "each of them once");
    assert_eq!(said(&rt), first);
}
