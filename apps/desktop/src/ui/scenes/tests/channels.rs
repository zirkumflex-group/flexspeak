//! The channel list: joining, folding, what a row says, and where a dragged person lands.

use super::*;

/// The chevron lies over the channel's row, and a click on the row joins.
#[test]
fn a_channels_chevron_folds_it_without_joining() {
    let mut rt = runtime(evening, (1280.0, 800.0));
    settle(&mut rt);
    let ([x, y, _, _], _) = rt.presented("channel-1").unwrap();
    let press = |rt: &mut Runtime<App>, x: f32| {
        let y = y + theme::size::TREE_ROW / 2.0;
        rt.pointer_move(x, y);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    };
    press(&mut rt, x + crate::ui::home::FOLD / 2.0);
    assert!(rt.state.server().collapsed_channels.contains(&1));
    assert_eq!(rt.state.server().expected_channel, None);
    // The sidebar's margin before it counts too.
    press(&mut rt, x - crate::ui::home::ROW_EDGE + 1.0);
    assert!(!rt.state.server().collapsed_channels.contains(&1));
    assert_eq!(rt.state.server().expected_channel, None);
    press(&mut rt, x + 100.0);
    assert_eq!(rt.state.server().expected_channel, Some(1));
}

#[test]
fn a_channel_joins_on_a_click_and_offers_a_menu() {
    let mut rt = runtime(channel_tree, (900.0, 790.0));
    settle(&mut rt);
    let name = "channel-2/name";
    let (x, y) = rt.find(name).unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.channel_menu.map(|(open, _)| open), Some(2));
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.ui.channel_menu.is_none());
    assert_eq!(
        rt.state.server().expected_channel,
        None,
        "the menu didn't join"
    );
    click(&mut rt, name);
    assert_eq!(
        rt.state.server().expected_channel,
        Some(2),
        "one click joins"
    );
    // A spacer is a label: it never joins.
    let mut rt = runtime(channel_tree_spacers, (900.0, 790.0));
    settle(&mut rt);
    let (x, y) = rt.find("channel-101/name").expect("the spacer");
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!(rt.state.server().expected_channel, None);
}

/// A folded channel stands for everyone in it and in the channels under it.
#[test]
fn a_folded_channel_counts_the_people_in_the_channels_under_it() {
    let mut rt = runtime(channel_tree_folded_below, (900.0, 790.0));
    settle(&mut rt);
    let count = |rt: &Runtime<App>, id: u64| {
        label_in(rt, &format!("channel-{id}"), &[" people", " person"])
    };
    assert_eq!(
        count(&rt, 2).as_deref(),
        Some("3 people"),
        "none of its own"
    );
    assert_eq!(count(&rt, 5).as_deref(), Some("2 people"), "one of its own");
    assert_eq!(
        count(&rt, 7).as_deref(),
        Some("2 people"),
        "two levels down"
    );
    assert_eq!(count(&rt, 10), None, "nobody is in there");
    assert_eq!(count(&rt, 1), None, "its people show");
    assert!(rt.find("member-1").is_none());
    let tip = tooltip(&mut rt, "channel-7/name");
    assert!(tip.contains("\nYou're in one of its channels\n"), "{tip}");
    let tip = tooltip(&mut rt, "channel-2/name");
    assert!(!tip.contains("one of its channels"), "{tip}");

    // Someone leaves a channel that doesn't show itself.
    rt.state.server_mut().state.channels[3].members.clear();
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(count(&rt, 2).as_deref(), Some("2 people"));
    rt.state.server_mut().collapsed_channels.clear();
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(count(&rt, 2), None);
    assert!(rt.find("member-1").is_some());
}

/// The marks beside a name change while nothing else in that channel does, in any channel.
#[test]
fn what_stands_beside_someone_in_another_channel_is_up_to_date() {
    let mut rt = runtime(sharing, (900.0, 790.0));
    let shown = |rt: &mut Runtime<App>, key: &str| {
        rt.invalidate();
        settle(rt);
        rt.find(key).is_some()
    };
    let eye = "watches-you-4";
    assert!(!shown(&mut rt, eye));
    let watching = (4, "Ines".to_owned(), false);
    first_share(&mut rt.state).viewers.push(watching);
    assert!(shown(&mut rt, eye));
    let says = |rt: &Runtime<App>| label_in(rt, eye, &[""]).unwrap();
    assert!(says(&rt).starts_with("Connecting to your "));
    first_share(&mut rt.state).viewers[1].2 = true;
    assert!(shown(&mut rt, eye));
    assert!(says(&rt).starts_with("Watching your "));
    first_share(&mut rt.state).viewers.pop();
    assert!(!shown(&mut rt, eye));

    let caffeine = "member-caffeine-4";
    assert!(!shown(&mut rt, caffeine));
    let now = crate::clock::timestamp();
    rt.state.levels.set("uid-4", vec![now - 3600]);
    assert!(shown(&mut rt, caffeine));
    rt.state.caffeine.beside_names = false;
    assert!(!shown(&mut rt, caffeine));

    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 7,
    };
    let lit = crate::monster::Lit::new(card);
    rt.state.server_mut().unboxed.insert(4, lit);
    assert!(shown(&mut rt, "unboxed-glow-4"));
    rt.state.server_mut().unboxed.clear();
    assert!(!shown(&mut rt, "unboxed-glow-4"));
}

/// The name stays where it is between the menu and its About page, and Back leads back.
#[test]
fn about_channel_opens_in_the_menus_place() {
    let mut rt = runtime(channel_menu, (900.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    let (_, title) = rt.find("channel-menu-title").expect("the name");
    click(&mut rt, "channel-about");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::ChannelDescription(3))
    ));
    assert!(rt.find("channel-join").is_none() && says(&rt, "Loading…"));
    let (_, back) = rt.find("channel-about-back").expect("the name, with Back");
    assert!((title - back).abs() < 0.5, "{title} and {back}");
    let id = rt.state.active.unwrap();
    let words = client::Typed("[b]Bring[/b] food".into());
    let answer = client::Event::ChannelDescription {
        channel: 3,
        description: client::Description::Text(words),
    };
    deliver(&mut rt, crate::Message::Backend(id, answer));
    settle(&mut rt);
    assert!(says(&rt, "Bring food") && !says(&rt, "Loading…"));
    click(&mut rt, "channel-about-back");
    assert!(rt.state.ui.channel_menu.is_some() && rt.find("channel-join").is_some());

    // Left on the page, the next menu starts with its entries again.
    click(&mut rt, "channel-about");
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.state.ui.channel_menu.is_none());
    right_click(&mut rt, "channel-2/name");
    assert!(rt.find("channel-join").is_some());
}

/// Everything a channel says of itself has room in the smallest window: what is long scrolls.
#[test]
fn a_long_description_scrolls_inside_the_page() {
    let mut rt = runtime(channel_about_long, crate::MIN_SIZE);
    settle(&mut rt);
    for key in ["channel-about-back", "channel-description"] {
        let [x, y, w, h] = rect(&rt, key);
        let (width, height) = crate::MIN_SIZE;
        assert!(x >= 0.0 && x + w <= width, "{key}");
        assert!(y >= 0.0 && y + h <= height, "{key}");
    }
    let end = |rt: &Runtime<App>| {
        let rules = |text: &str| text.starts_with("1. Be kind");
        let elements = rt.elements();
        let words = elements
            .iter()
            .find(|e| e.text.as_deref().is_some_and(rules));
        let [_, y, _, h] = words.expect("the description").rect;
        y + h
    };
    let [x, y, w, h] = rect(&rt, "channel-description");
    assert!(end(&rt) > y + h, "it goes on below");
    for _ in 0..30 {
        rt.wheel(x + w / 2.0, y + h / 2.0, -60.0);
        settle(&mut rt);
    }
    assert!(end(&rt) <= y + h, "it can be read to its end");
}

/// A channel that turned you away for being full can't be joined, and says so where you
/// would.
#[test]
fn a_full_channel_says_so_where_you_would_join_it() {
    let mut rt = runtime(channel_menu_full, (900.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "It's full"));
    click(&mut rt, "channel-join");
    assert_eq!(rt.state.server().expected_channel, None);
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    let tip = tooltip(&mut rt, "channel-3/name");
    assert!(tip.ends_with("\n1 of 1 person\nIt's full"), "{tip}");
    click(&mut rt, "channel-3/name");
    assert_eq!(rt.state.server().expected_channel, None);
}

/// TeamSpeak can put people in a spacer, and they were missing from the tree there, you
/// among them.
#[test]
fn people_in_a_spacer_are_listed_under_it() {
    let mut rt = runtime(channel_tree_spacer_lobby, (900.0, 790.0));
    // From before the channel was made a spacer: nothing on the row could unfold it.
    rt.state.server_mut().collapsed_channels.insert(1);
    rt.invalidate();
    settle(&mut rt);
    let (_, label) = rt.find("channel-1/name").expect("the spacer");
    let (_, next) = rt.find("channel-101/name").expect("the spacer after it");
    for id in [1, 2, 3] {
        let (_, y) = rt
            .find(&format!("channel-1/members/member-{id}"))
            .expect("everyone in it");
        assert!(label < y && y < next, "member {id} at {y}");
    }
    assert!(rt.find("channel-6/members/member-6").is_some());
    right_click(&mut rt, "member-1");
    assert_eq!(rt.state.ui.member_menu.map(|(open, _)| open), Some(1));
}

/// The empty channels you can join are there from the start, a run of them as numbers, and
/// one click on any joins it. Those you can't join wait behind their label.
#[test]
fn a_large_servers_empty_channels_are_a_click_from_joined() {
    let mut rt = runtime(channel_tree_large, (900.0, 1390.0));
    settle(&mut rt);
    let there = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).is_some();
    // Lounges 1 to 4, the second with people in it.
    assert!((14..18).all(|lounge| there(&rt, lounge)));
    assert!(rt.find("channel-2/members/member-20").is_some(), "you");
    assert!(there(&rt, 4) && !there(&rt, 5), "the offices are closed");
    // Lounges 1 and 3 are numbers on one line, under the room with people.
    let at = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).unwrap();
    let (one, three, two) = (at(&rt, 14), at(&rt, 16), at(&rt, 15));
    assert!(one.1 == three.1 && one.0 < three.0 && two.1 < one.1);
    right_click(&mut rt, "channel-16/name");
    assert_eq!(rt.state.ui.channel_menu.map(|(id, _)| id), Some(16));
    rt.state.ui.channel_menu = None;
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "channel-16/name");
    assert_eq!(rt.state.server().expected_channel, Some(16));
}

#[test]
fn a_large_servers_label_opens_and_closes_its_section() {
    let mut rt = runtime(channel_tree_large, (900.0, 1390.0));
    settle(&mut rt);
    let there = |rt: &Runtime<App>, id: u64| rt.find(&format!("channel-{id}/name")).is_some();
    click(&mut rt, "channel-13/name");
    assert!(!there(&rt, 14) && there(&rt, 15), "people always show");
    assert!(there(&rt, 22), "the others stay open");
    assert_eq!(rt.state.server().expected_channel, None, "it joins nothing");
    click(&mut rt, "channel-13/name");
    assert!(there(&rt, 14));
    click(&mut rt, "channel-4/name");
    assert!(there(&rt, 5), "also those you can't join");

    // All of them at once, from the servers' menu.
    let _ = rt.state.update(crate::Message::ShowEmptyChannels(false));
    rt.invalidate();
    settle(&mut rt);
    assert!(!there(&rt, 5) && !there(&rt, 14));
    // That holds for a channel that empties later, too.
    for channel in &mut rt.state.server_mut().state.channels {
        channel.members.retain(|member| member.is_self);
    }
    rt.invalidate();
    settle(&mut rt);
    assert!(!there(&rt, 15));
    // Back to how it starts: the offices, which you can't join, stay closed.
    let _ = rt.state.update(crate::Message::ShowEmptyChannels(true));
    rt.invalidate();
    settle(&mut rt);
    assert!(there(&rt, 14) && !there(&rt, 5));
    // Seeing only your own channel's people, nothing says which are empty: none is left out.
    let _ = rt.state.update(crate::Message::ShowEmptyChannels(false));
    rt.state
        .server()
        .subscribe_all
        .store(false, std::sync::atomic::Ordering::Relaxed);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("channel-5/name").is_some());
}

#[test]
fn dragging_yourself_offers_only_what_you_may_join() {
    let mut rt = runtime(connected, (900.0, 790.0));
    settle(&mut rt);
    // The channel they would be dropped on, held over AFK, which is closed to you, and then
    // over the one with Ines in it.
    let mut offered = |who: &str| {
        let (x, y) = rt.find(who).expect(who);
        rt.pointer_move(x, y);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_down(x, y);
        let targets = ["channel-4", "channel-2"].map(|channel| {
            let (x, y) = rt.find(channel).expect(channel);
            rt.pointer_move(x, y);
            rt.step_headless(1.0 / 60.0);
            rt.step_headless(1.0 / 60.0);
            rt.state.ui.drag.as_ref().expect("dragging").target
        });
        // Let go over nothing, so that nobody goes anywhere.
        rt.pointer_move(880.0, 400.0);
        rt.step_headless(1.0 / 60.0);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_up(880.0, 400.0);
        settle(&mut rt);
        targets
    };
    assert_eq!(offered("member-1"), [None, Some(2)]);
    // Whether somebody else may go there, the server knows.
    assert_eq!(offered("member-2"), [Some(4), Some(2)]);
}

/// Crossing other rows on the way must not throw off where the drop lands.
#[test]
fn dragging_someone_targets_the_channel_under_the_cursor() {
    let mut rt = runtime(connected, (900.0, 790.0));
    settle(&mut rt);
    let (x, y) = rt.find("member-2").expect("Mara");
    let (past_x, past_y) = rt.find("member-3").expect("Theo");
    let (to_x, to_y) = rt.find("channel-2").expect("Raid night");
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_move(past_x, past_y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_move(to_x, to_y);
    rt.step_headless(1.0 / 60.0);
    rt.step_headless(1.0 / 60.0);
    let drag = rt.state.ui.drag.clone().expect("dragging");
    assert_eq!(drag.target, Some(2), "the channel under the cursor");
    assert!(
        (drag.at.0 - to_x).abs() < 1.0 && (drag.at.1 - to_y).abs() < 1.0,
        "the drag follows the cursor: {:?} against {:?}",
        drag.at,
        (to_x, to_y),
    );
    rt.pointer_up(to_x, to_y);
    settle(&mut rt);
    assert!(rt.state.ui.drag.is_none());
}

/// The menu says why you can't join, and offers nothing a server that isn't saved can't keep.
#[test]
fn a_channel_you_may_not_join_says_so_in_its_menu() {
    let mut rt = runtime(channel_menu_denied, (900.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "You don't have permission to join this channel"));
    assert!(rt.find("channel-default").is_none());
    let mut rt = runtime(channel_menu, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("channel-default").is_some());
    let spacer = |s: &mut App| {
        channel_tree_spacers(s);
        s.ui.channel_menu = Some((101, rune::PointerPress { x: 150.0, y: 170.0 }));
    };
    let mut rt = runtime(spacer, (900.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "You can't join this one yourself"));
}

/// Somebody the server doesn't let you move isn't picked up, and the pointer says so.
#[test]
fn dragging_someone_you_may_not_move_shows_it() {
    let mut rt = runtime(connected, (900.0, 790.0));
    let members = (rt.state.server_mut().state.channels.iter_mut()).flat_map(|c| &mut c.members);
    for member in members.filter(|member| member.id == 2) {
        member.can_move = Some(false);
    }
    rt.invalidate();
    settle(&mut rt);
    let (x, y) = rt.find("member-2").expect("Mara");
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + 30.0);
    rt.step_headless(1.0 / 60.0);
    assert!(rt.state.ui.drag.is_none());
    assert_eq!(rt.cursor(), rune::Cursor::NotAllowed);
    rt.pointer_up(x, y + 30.0);
    settle(&mut rt);
    assert_ne!(rt.cursor(), rune::Cursor::NotAllowed);
}

/// Held at the edge of a long list, somebody you drag reaches the channels beyond it.
#[test]
fn dragging_someone_to_the_edge_scrolls_the_list() {
    let mut rt = runtime(lyl::lyl, (1100.0, 720.0));
    let server = rt.state.server_mut();
    for member in (server.state.channels.iter_mut()).flat_map(|c| &mut c.members) {
        member.can_move = None;
    }
    let people: Vec<u16> = (server.state.channels.iter())
        .flat_map(|channel| channel.members.iter().map(|member| member.id))
        .collect();
    rt.invalidate();
    settle(&mut rt);
    let at = |rt: &Runtime<App>| rt.scroll_offset_f64("channel-scroll").expect("the list").1;
    let ([left, top, wide, tall], _) = rt.presented("channel-scroll").expect("the list");
    let (x, y) = (people.iter())
        .filter_map(|id| rt.find(&format!("member-{id}")))
        .find(|(_, y)| *y > top + 60.0 && *y < top + tall - 60.0)
        .expect("somebody in view");
    let before = at(&rt);
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    let (x, edge) = (left + wide / 2.0, top + tall - 4.0);
    rt.pointer_move(x, (y + edge) / 2.0);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_move(x, edge);
    rt.step_headless(1.0 / 60.0);
    let first = rt.state.ui.drag.as_ref().expect("dragging").target;
    for _ in 0..60 {
        rt.step_headless(1.0 / 60.0);
    }
    assert!((at(&rt) - before).abs() > 60.0, "{before} {}", at(&rt));
    let now = rt.state.ui.drag.as_ref().expect("dragging").target;
    assert_ne!(first, now, "another channel is under the pointer");
    rt.pointer_move(900.0, 400.0);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_up(900.0, 400.0);
    settle(&mut rt);
    assert!(rt.state.ui.drag.is_none());
}
