//! LiveYourLife's channel list while people come and go: on none of the frames until it is at
//! rest again does anything move that needn't.

use super::super::super::dispatch::dispatch;
use super::*;
use crate::ui::home;
use client::Event;

type Scene = fn(&mut App);

/// The window as people have it there, and one that shows the whole list.
const WINDOW: (f32, f32) = (1180.0, 798.0);
const TALL: (f32, f32) = (900.0, 5600.0);
/// Someone's row.
const PERSON: f32 = 24.0;
/// How long rows glide, and a little more.
const FRAMES: usize = 28;

/// Another large server, all of it unfolded. A room somebody comes to gets a row of its own there,
/// apart from the numbers it was among.
fn elsewhere(s: &mut App) {
    let [raid, ..] = four_servers(s);
    many_channels(s, raid);
    s.activate(Some(raid));
    s.server_mut().collapsed_channels.clear();
}

/// The server says what has changed, as it does while you are on it.
fn told(rt: &mut Runtime<App>, change: impl FnOnce(&mut Vec<client::Channel>)) {
    let mut state = rt.state.server().state.clone();
    change(&mut state.channels);
    let here = |channel: &&client::Channel| channel.members.iter().any(|one| one.is_self);
    state.current = state.channels.iter().find(here).cloned();
    let id = rt.state.active.expect("a server");
    let message = crate::Message::Backend(id, Event::State(state));
    rt.update(|s, tx| dispatch(s, tx, message));
}

/// So many people nobody has seen yet, with these numbers from one on.
fn arrive(rt: &mut Runtime<App>, channel: u64, people: std::ops::Range<u16>) {
    told(rt, |channels| {
        let channel = channels.iter_mut().find(|one| one.id == channel);
        let members = &mut channel.expect("a channel").members;
        members.extend(people.map(|id| member(id, &format!("Nils {id}"), false, false)));
    });
}

fn leave(rt: &mut Runtime<App>, people: std::ops::Range<u16>) {
    told(rt, |channels| {
        for channel in channels {
            channel.members.retain(|one| !people.contains(&one.id));
        }
    });
}

/// You go to this channel, or somebody moves you there.
fn go(rt: &mut Runtime<App>, channel: u64) {
    told(rt, |channels| {
        let mut people = channels.iter_mut().map(|channel| &mut channel.members);
        let you = people.find_map(|members| {
            let at = members.iter().position(|one| one.is_self)?;
            Some(members.remove(at))
        });
        let to = channels.iter_mut().find(|one| one.id == channel);
        to.expect("a channel").members.push(you.expect("you"));
    });
}

/// Where each row and number stands, by its key: its left, top, width and height.
type Places = std::collections::BTreeMap<String, [f32; 4]>;

fn places(rt: &Runtime<App>) -> Places {
    let kinds = ["channel-", "member-", "run-"];
    let rows = rt.elements().into_iter().filter_map(|one| {
        let key = one.key.as_deref()?;
        let row = kinds.iter().any(|kind| {
            let id = key.strip_prefix(kind);
            id.is_some_and(|id| id.parse::<u64>().is_ok())
        });
        // A number's people have its key once more, under `people-`.
        let apart = one.path.contains("people-") && key.starts_with("channel-");
        let key = if apart {
            format!("{key}'s")
        } else {
            key.to_owned()
        };
        row.then_some((key, one.rect))
    });
    rows.collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.26
}

/// What `at` looks at on every frame until the list is at rest.
fn frames<T>(rt: &mut Runtime<App>, at: impl Fn(&Runtime<App>) -> T) -> Vec<T> {
    let frame = |_| {
        rt.step_headless(1.0 / 60.0);
        at(rt)
    };
    (0..FRAMES).map(frame).collect()
}

/// The channels somebody comes to: a label with people under it, a number, the hall, one with
/// others in it, a line's words, one near the end.
const CHANNELS: [u64; 6] = [854, 868, 899, 943, 1131, 1119];

/// Whoever comes takes one row, right there. All above it stands still, and what is below makes
/// room, all of it together.
#[test]
fn whoever_comes_moves_only_what_is_below_and_by_one_row() {
    let mut rt = runtime(lyl::lyl, TALL);
    settle(&mut rt);
    let list = rt.presented("channel-scroll").expect("the list").0;
    let all = rt.presented("channels").expect("its rows").0;
    assert!(all[3] < list[3], "{} of {}", all[3], list[3]);
    let before = places(&rt);
    assert!(before.len() > 230, "{}", before.len());
    for channel in CHANNELS {
        arrive(&mut rt, channel, 500..501);
        let mut last = before.clone();
        for now in frames(&mut rt, places) {
            let new = now.get("member-500").expect("their row")[1];
            for (key, was) in &before {
                let is = now.get(key).unwrap_or_else(|| panic!("{key} is gone"));
                assert!(near(is[0], was[0]) && near(is[2], was[2]), "{key}");
                let down = is[1] - was[1];
                assert!((-0.26..PERSON + 0.26).contains(&down), "{key}: {down}");
                // Nobody's row turns back on its way.
                assert!(is[1] > last[key][1] - 0.26, "{key} turns back");
                // What stood above where they are now has nothing to make room for.
                if was[1] + was[3] < new - PERSON {
                    assert!(near(down, 0.0), "{key}, above {channel}: {down}");
                }
            }
            last = now;
        }
        let new = last["member-500"][1];
        for (key, was) in &before {
            let down = last[key][1] - was[1];
            let below = was[1] > new - 0.5;
            assert!(
                near(down, if below { PERSON } else { 0.0 }),
                "{key}: {down}"
            );
        }
        leave(&mut rt, 500..501);
        let after = frames(&mut rt, places).pop().expect("frames");
        assert!(after.keys().eq(before.keys()));
        for (key, was) in &before {
            assert!(near(after[key][1], was[1]), "{key} comes back");
        }
    }
}

/// Scrolls so far that this row is a good way down the list.
fn scroll_to(rt: &mut Runtime<App>, key: &str) {
    show(rt, key, 0.6);
}

/// Scrolls so far that this row ends so far down what shows of the list.
fn show(rt: &mut Runtime<App>, key: &str, down: f32) {
    let list = rt.presented("channel-scroll").expect("the list").0;
    let from = rt.presented("channels").expect("its rows").0[1];
    let row = rt.presented(key).expect(key).0;
    let to = (row[1] + row[3] - from - list[3] * down).max(0.0);
    rt.update(move |_, tx| tx.scroll_to_instant("channel-scroll", 0.0, to));
    settle(rt);
    let row = rt.presented(key).expect(key).0;
    assert!(
        row[1] > list[1] && row[1] + row[3] < list[1] + list[3],
        "{key}"
    );
}

/// A channel in view above this row.
fn above(rt: &Runtime<App>, key: &str) -> u64 {
    let list = rt.presented("channel-scroll").expect("the list").0;
    let row = rt.presented(key).expect(key).0;
    let between = |at: &[f32; 4]| at[1] > list[1] + 30.0 && at[1] + at[3] < row[1] - 30.0;
    let id = |(key, at): (&String, &[f32; 4])| {
        let id = key.strip_prefix("channel-")?.parse().ok()?;
        between(at).then_some(id)
    };
    places(rt).iter().find_map(id).expect("one above it")
}

/// People come to these channels, above and below what is looked at, and go again. All the while
/// it stands where it was.
fn stands_still(rt: &mut Runtime<App>, key: &str, crowd: [u64; 3]) {
    let there = |rt: &Runtime<App>| rt.presented(key).expect(key).0[1];
    let was = there(rt);
    let steady = |rt: &mut Runtime<App>, what: &str| {
        for (at, now) in frames(rt, there).into_iter().enumerate() {
            assert!(near(now, was), "{key}, {what}, frame {at}: {was} to {now}");
        }
    };
    let people = |at: usize| 500 + 10 * at as u16..503 + 10 * at as u16;
    for (at, channel) in crowd.into_iter().enumerate() {
        arrive(rt, channel, people(at));
        steady(rt, &format!("three come to {channel}"));
    }
    for (at, channel) in crowd.into_iter().enumerate() {
        leave(rt, people(at));
        steady(rt, &format!("they leave {channel}"));
    }
}

/// What is under the pointer stays there, wherever you have scrolled to: the click that joins a
/// channel never lands on the one next to it.
#[test]
fn what_you_point_at_stays_under_the_pointer() {
    // A number, the people it has further down and one of them, a room, a heading.
    for key in [
        "channel-868/name",
        "people-868/channel-868/name",
        "member-3",
        "channel-949/name",
        "channel-965/name",
    ] {
        let mut rt = runtime(lyl::lyl, WINDOW);
        settle(&mut rt);
        scroll_to(&mut rt, key);
        hover(&mut rt, key);
        stands_still(&mut rt, key, [867, 943, 3006]);
    }
}

/// Whoever comes right above it is there at once, while the rows still make room. That doesn't take
/// its place under the pointer, whatever the server says next.
#[test]
fn who_comes_right_above_doesnt_push_what_you_point_at() {
    for (key, room) in [
        ("channel-858/name", 857),
        ("channel-868/name", 863),
        ("channel-960/name", 959),
    ] {
        let mut rt = runtime(lyl::lyl, WINDOW);
        settle(&mut rt);
        scroll_to(&mut rt, key);
        hover(&mut rt, key);
        let there = |rt: &Runtime<App>| rt.presented(key).expect(key).0[1];
        let was = there(&rt);
        for (at, more) in (0..6).zip([room, 1119].into_iter().cycle()) {
            arrive(&mut rt, more, 500 + 10 * at..503 + 10 * at);
            for _ in 0..2 {
                rt.step_headless(1.0 / 60.0);
                assert!(near(there(&rt), was), "{key}: {was} to {}", there(&rt));
            }
        }
        for now in frames(&mut rt, there) {
            assert!(near(now, was), "{key}: {was} to {now}");
        }
    }
}

/// A heading stuck to the top has rows behind it, and they get none of its presses: a click there
/// goes nowhere and picks nobody, and a right-click has no menu.
#[test]
fn a_heading_takes_what_is_pressed_on_it() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    let list = rt.presented("channel-scroll").expect("the list").0;
    let (x, y) = (list[0] + 40.0, list[1] + 11.0);
    let mut behind = std::collections::BTreeSet::new();
    for to in (0..40).map(|at| 30.0 + 50.0 * at as f32) {
        rt.update(move |_, tx| tx.scroll_to_instant("channel-scroll", 0.0, to));
        settle(&mut rt);
        // The next one may be pushing it out just there.
        let stuck = |one: rune::runtime::ElementInfo| {
            let row = one.key.is_some_and(|key| key.starts_with("channel-"));
            row && one.stuck > 0.0 && one.rect[1] + one.rect[3] > y
        };
        if !rt.elements().into_iter().any(stuck) {
            continue;
        }
        let over = places(&rt)
            .into_iter()
            .filter(|(_, at)| at[1] < y && y < at[1] + at[3] && at[0] < x && x < at[0] + at[2]);
        behind.extend(over.map(|(key, _)| key));
        click_at(&mut rt, x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        settle(&mut rt);
        let server = rt.state.server();
        assert_eq!(server.expected_channel, None, "joins at {to}");
        assert!(server.selected_members.is_empty(), "picks at {to}");
        let ui = &rt.state.ui;
        let menu = ui.channel_menu.is_some() || ui.member_menu.is_some();
        assert!(!menu, "has a menu at {to}");
    }
    for some in ["channel-858", "channel-868", "member-2"] {
        assert!(behind.contains(some), "{some} is never behind one");
    }
    // The wheel turns the list there as well.
    let there = |rt: &Runtime<App>| rt.presented("channels").expect("its rows").0[1];
    let was = there(&rt);
    rt.wheel(x, y, -60.0);
    settle(&mut rt);
    assert!(there(&rt) < was - 1.0, "{was} to {}", there(&rt));
}

/// Nor is it what the list holds: it is at the top wherever the rows go. They stay where they are,
/// whoever comes further up, before that section or in it.
#[test]
fn the_rows_under_a_heading_stay_with_the_pointer_on_it() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("channel-scroll", 0.0, 372.0));
    settle(&mut rt);
    let list = rt.presented("channel-scroll").expect("the list").0;
    let heading = rt.presented("channel-866").expect("the heading").0;
    assert!(near(heading[1], list[1]), "it isn't stuck: {}", heading[1]);
    hover(&mut rt, "channel-866/name");
    stands_still(&mut rt, "channel-1155/name", [863, 868, 3006]);
}

/// With the pointer elsewhere, it is your own channel that stays, for as long as you see yourself
/// there.
#[test]
fn your_own_channel_stays_where_you_see_it() {
    let scenes: [(Scene, u64); 4] = [
        (lyl::lyl, 1119),
        (lyl::lyl_police, 1119),
        (lyl::lyl_busy, 1119),
        (elsewhere, 110),
    ];
    for (scene, below) in scenes {
        let mut rt = runtime(scene, WINDOW);
        settle(&mut rt);
        let (channel, me) = rt.state.server().own_place().expect("you");
        let you = format!("member-{me}");
        scroll_to(&mut rt, &you);
        let above = above(&rt, &you);
        stands_still(&mut rt, &you, [above, channel, below]);
    }
}

/// Going to a channel, whatever you leave: the one you clicked stays where you clicked it. Only
/// where that leaves you out of sight does the list move, a moment later.
#[test]
fn the_channel_you_join_stays_under_the_pointer() {
    let ways = [(899, 1144), (899, 890), (899, 876), (949, 960), (960, 943)];
    for ((from, to), down) in ways.into_iter().flat_map(|way| [(way, 0.6), (way, 0.97)]) {
        let mut rt = runtime(lyl::lyl, WINDOW);
        rt.poll = Some(crate::ui::polling::poll);
        settle(&mut rt);
        go(&mut rt, from);
        settle(&mut rt);
        let key = format!("channel-{to}/name");
        show(&mut rt, &key, down);
        hover(&mut rt, &key);
        let there = |rt: &Runtime<App>| rt.presented(&key).expect("it").0[1];
        let was = there(&rt);
        go(&mut rt, to);
        let still = if down < 0.9 { FRAMES } else { 12 };
        for (at, now) in frames(&mut rt, there).into_iter().take(still).enumerate() {
            assert!(near(now, was), "{from} to {to}, frame {at}: {was} to {now}");
        }
        settle(&mut rt);
        assert_eq!(rt.state.ui.tree.you(), Some(to));
        assert_eq!(near(there(&rt), was), down < 0.9, "{from} to {to}");
    }
}

/// Otherwise it is what you have scrolled to: whatever happens above it, out of sight, it stays.
#[test]
fn what_you_have_scrolled_to_stays() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    scroll_to(&mut rt, "channel-961/name");
    assert!(rt.state.ui.tree.you().is_none(), "you are further up");
    stands_still(&mut rt, "channel-961/name", [868, 899, 943]);
}

/// A turn of the wheel goes as far while people come, above and below, as it does when nobody
/// does, with the pointer on a row as it always is then.
#[test]
fn people_who_come_dont_stop_the_wheel() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    let key = "channel-949/name";
    scroll_to(&mut rt, key);
    hover(&mut rt, key);
    for comes in [None, Some(868), Some(1119)] {
        let there = |rt: &Runtime<App>| rt.presented("channels").expect("its rows").0[1];
        let was = there(&rt);
        let (x, y) = rt.find("channel-scroll").expect("the list");
        let mut wheel = rune::WheelEvent::new(0.0, -120.0);
        (wheel.x, wheel.y, wheel.notch) = (x, y, true);
        rt.wheel_event(wheel);
        for at in 0..FRAMES {
            if let Some(channel) = comes.filter(|_| at == 4) {
                arrive(&mut rt, channel, 500..501);
            }
            rt.step_headless(1.0 / 60.0);
        }
        settle(&mut rt);
        let moved = there(&rt) - was;
        assert!(near(moved, -120.0), "{comes:?}: {moved}");
        leave(&mut rt, 500..501);
        settle(&mut rt);
    }
}

/// At the top of the list, that is where you are: what is there stays.
#[test]
fn the_top_of_the_list_stays_the_top() {
    let mut rt = runtime(lyl::lyl_clans, WINDOW);
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("channel-scroll", 0.0, 0.0));
    settle(&mut rt);
    assert!(rt.state.ui.tree.you().is_none(), "you are near the end");
    stands_still(&mut rt, "channel-855/name", [868, 899, 3006]);
}

/// Scrolled to its end, or so far from there.
fn to_the_end(rt: &mut Runtime<App>, away: f32) {
    let list = rt.presented("channel-scroll").expect("the list").0;
    let all = rt.presented("channels").expect("its rows").0;
    let to = all[3] - list[3] - away;
    assert!(to > 0.0);
    rt.update(move |_, tx| tx.scroll_to_instant("channel-scroll", 0.0, to));
    settle(rt);
}

/// The rows in view.
fn shown(rt: &Runtime<App>) -> Places {
    let list = rt.presented("channel-scroll").expect("the list").0;
    let mut rows = places(rt);
    rows.retain(|_, at| at[1] + at[3] > list[1] && at[1] < list[1] + list[3]);
    rows
}

/// The list can't be scrolled past its end, which is further up once somebody has left. Whoever
/// leaves above what shows there, none of that drops and comes back: not when several go at once,
/// nor somebody who has just come, nor while the window is minimized or behind a game.
#[test]
fn nothing_drops_at_the_end_of_the_list() {
    let scenes: [(Scene, [u64; 2]); 2] = [(lyl::lyl, [867, 943]), (elsewhere, [42, 72])];
    for ((scene, rooms), away) in scenes
        .into_iter()
        .flat_map(|scene| [0.0, 10.0, 60.0].map(|away| (scene, away)))
    {
        let mut rt = runtime(scene, WINDOW);
        rt.poll = Some(crate::ui::polling::poll);
        settle(&mut rt);
        for (at, room) in (0..).zip(rooms) {
            arrive(&mut rt, room, 500 + 10 * at..508 + 10 * at);
        }
        settle(&mut rt);
        to_the_end(&mut rt, away);
        let was = shown(&rt);
        assert!(was.len() > 10, "{}", was.len());
        let still = |rt: &mut Runtime<App>, what: &str| {
            for (frame, now) in frames(rt, places).into_iter().enumerate() {
                for (key, at) in &was {
                    let off = now[key][1] - at[1];
                    assert!(
                        near(off, 0.0),
                        "{away}, {what}, frame {frame}, {key}: {off}"
                    );
                }
            }
        };
        leave(&mut rt, 500..501);
        still(&mut rt, "one leaves");
        leave(&mut rt, 501..505);
        still(&mut rt, "four leave");
        arrive(&mut rt, rooms[0], 530..532);
        rt.step_headless(1.0 / 60.0);
        rt.step_headless(1.0 / 60.0);
        leave(&mut rt, 530..532);
        still(&mut rt, "two come and go");
        for (minimized, gone) in [(false, 510), (true, 513)] {
            rt.state.ui.unseen = minimized;
            for one in gone..gone + 3 {
                leave(&mut rt, one..one + 1);
            }
            still(&mut rt, "three have left when it is back");
        }
    }
}

/// How far up the end is then follows from a count of the rows: it is of those that are drawn,
/// whatever people are in, be it a number, a heading or a line across the list.
#[test]
fn the_rows_counted_are_the_rows_drawn() {
    let mut rt = runtime(lyl::lyl_police, WINDOW);
    settle(&mut rt);
    let rows = |rt: &Runtime<App>| {
        let server = rt.state.server();
        let tree = server.tree(server.sees_everyone());
        let drawn = rt.presented("channels").expect("its rows").0[3];
        (home::tree_rows(server, &tree) as f32 * PERSON, drawn)
    };
    let was = rows(&rt);
    let channels = &rt.state.server().state.channels;
    let channels: Vec<u64> = channels.iter().map(|channel| channel.id).collect();
    for some in channels.chunks(20) {
        told(&mut rt, |channels| {
            for (id, channel) in (500..).zip(channels) {
                if some.contains(&channel.id) {
                    channel.members.push(member(id, "Nils", false, false));
                }
            }
        });
        settle(&mut rt);
        let is = rows(&rt);
        let (more, taller) = (is.0 - was.0, is.1 - was.1);
        assert!((more - taller).abs() < 0.5, "{some:?}: {more} for {taller}");
    }
}

/// Who leaves in view at the very end takes their row out from under those above: these come down
/// by it, once and at once, and what is below stands still.
#[test]
fn who_leaves_at_the_end_moves_what_is_above_once() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    arrive(&mut rt, 1118, 500..501);
    settle(&mut rt);
    to_the_end(&mut rt, 0.0);
    let was = shown(&rt);
    let row = was["member-500"][1];
    leave(&mut rt, 500..501);
    for now in frames(&mut rt, places) {
        for (key, at) in was.iter().filter(|(key, _)| *key != "member-500") {
            let down = if at[1] < row { PERSON } else { 0.0 };
            assert!(near(now[key][1] - at[1], down), "{key}");
        }
    }
}

/// Nothing is drawn while the window is minimized or behind a game. Back on screen the list is as
/// you left it, however many have come and gone, and you are in view wherever you have been put.
#[test]
fn coming_back_finds_the_list_as_you_left_it() {
    for (minimized, moved) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut rt = runtime(lyl::lyl_police, WINDOW);
        rt.poll = Some(crate::ui::polling::poll);
        settle(&mut rt);
        let (channel, me) = rt.state.server().own_place().expect("you");
        let you = format!("member-{me}");
        scroll_to(&mut rt, &you);
        let there = |rt: &Runtime<App>| rt.presented(&you).expect("you").0[1];
        let was = there(&rt);
        let above = above(&rt, &you);
        rt.state.ui.unseen = minimized;
        for (at, to) in [867, above, channel, 1119, 3006].into_iter().enumerate() {
            arrive(&mut rt, to, 500 + 10 * at as u16..504 + 10 * at as u16);
        }
        leave(&mut rt, 510..512);
        if moved {
            go(&mut rt, 1144);
            settle(&mut rt);
            sees_you(&rt, 1144);
            continue;
        }
        for (at, now) in frames(&mut rt, there).into_iter().enumerate() {
            assert!(near(now, was), "{minimized}, frame {at}: {was} to {now}");
        }
    }
}

/// Whether you see yourself is known again once the list is back from another page, and when you
/// are somewhere else.
#[test]
fn it_is_known_whether_you_see_yourself() {
    let mut rt = runtime(lyl::lyl, WINDOW);
    settle(&mut rt);
    let send = |rt: &mut Runtime<App>, message| {
        rt.update(|s, tx| dispatch(s, tx, message));
        settle(rt);
    };
    scroll_to(&mut rt, "channel-899/name");
    assert_eq!(rt.state.ui.tree.you(), Some(899));
    send(&mut rt, crate::Message::ShowTab(Tab::Statistics));
    assert!(rt.find("channel-899").is_none());
    assert_eq!(rt.state.ui.tree.you(), None, "the list isn't there");
    send(&mut rt, crate::Message::ShowTab(Tab::Home));
    let shown = rt.presented("channel-899").map(|(at, _)| at);
    let list = rt.presented("channel-scroll").expect("the list").0;
    let inside = shown.is_some_and(|at| at[1] > list[1] && at[1] + at[3] < list[1] + list[3]);
    assert_eq!(rt.state.ui.tree.you().is_some(), inside);

    // Somebody moves you.
    go(&mut rt, 3006);
    settle(&mut rt);
    sees_you(&rt, 3006);
}

/// This channel is yours, and in view with you in it, clear of the heading over it.
fn sees_you(rt: &Runtime<App>, channel: u64) {
    assert_eq!(rt.state.ui.tree.you(), Some(channel));
    let row = rt.presented(&format!("channel-{channel}"));
    let row = row.expect("your channel").0;
    let list = rt.presented("channel-scroll").expect("the list").0;
    assert!(
        row[1] >= list[1] + 22.0 && row[1] + row[3] <= list[1] + list[3],
        "{channel}"
    );
}

/// You connect, and the list comes up: you are in view, however far down it you arrive.
#[test]
fn you_are_in_view_where_you_arrive() {
    for scene in [lyl::lyl as Scene, lyl::lyl_police, lyl::lyl_clans] {
        let mut rt = runtime(scene, WINDOW);
        let known = std::mem::take(&mut rt.state.server_mut().state);
        let channel = known.current.as_ref().expect("yours").id;
        rt.invalidate();
        settle(&mut rt);
        assert!(places(&rt).is_empty(), "nothing is known of it yet");
        let id = rt.state.active.expect("a server");
        let message = crate::Message::Backend(id, Event::State(known));
        rt.update(|s, tx| dispatch(s, tx, message));
        settle(&mut rt);
        sees_you(&rt, channel);
    }
}
