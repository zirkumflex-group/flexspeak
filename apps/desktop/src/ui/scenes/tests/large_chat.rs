//! The large chat: off until a server's switch is on, what its edge can be dragged to, and that a
//! stream still gets the stage.

use super::super::large_chat::*;
use super::chat_panel::element;
use super::*;
use crate::Message;
use crate::large_chat::{LEAST_CHAT, LEAST_SIDE};
use crate::ui::SIDEBAR as SIDE;

const WINDOW: (f32, f32) = (1180.0, 790.0);

fn side(rt: &Runtime<App>) -> f32 {
    rect(rt, "sidebar")[2]
}

/// Drags the line beside the channels by `by`, and lets it go unless told not to.
fn pull(rt: &mut Runtime<App>, by: f32) {
    let (x, y) = rt.find("sidebar-handle").expect("the line");
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + by * step as f32 / 10.0, y);
        rt.step_headless(1.0 / 60.0);
    }
    rt.pointer_up(x + by, y);
    settle(rt);
    double_click_over(rt);
}

/// Lets the time pass in which the next press may be the second half of a double-click.
fn double_click_over(rt: &mut Runtime<App>) {
    run(rt, 40, 1.0 / 60.0);
}

fn kept(root: &std::path::Path) -> crate::settings::Settings {
    let kept = crate::settings::load(&root.join("settings.json"));
    kept.unwrap().unwrap()
}

#[test]
fn without_its_switch_a_server_looks_as_it_always_did() {
    fn dragged_elsewhere(s: &mut App) {
        chat_tabs(s);
        s.sidebar_width = Some(330);
    }
    for scene in [connected as fn(&mut App), chat_tabs, dragged_elsewhere] {
        let rt = runtime(scene, WINDOW);
        assert!(rt.state.servers.iter().all(|server| !server.large_chat));
        assert_eq!(side(&rt), SIDE);
        assert!(rt.find("sidebar-handle").is_none());
        assert!(!rt.state.chat_fills());
    }
    let rt = runtime(chat_tabs, WINDOW);
    assert!(rt.find("chat-fold").is_some(), "the panel over the corner");
}

#[test]
fn a_switch_in_settings_gives_one_server_the_large_chat() {
    fn on_the_first(s: &mut App) {
        connected(s);
        s.open_settings(SettingsPage::Extras);
    }
    let mut rt = runtime(on_the_first, (1100.0, 1300.0));
    let root = temp_settings(&mut rt, "large-chat-switch");
    settle(&mut rt);
    let switches = rt.state.servers.len();
    assert!(switches > 1);
    for index in 0..switches {
        assert!(rt.find(&format!("large-chat-{index}")).is_some());
    }
    let on = |rt: &Runtime<App>| -> Vec<bool> {
        let servers = rt.state.servers.iter();
        servers.map(|server| server.large_chat).collect()
    };
    click(&mut rt, "large-chat-1");
    let mut wanted = vec![false; switches];
    wanted[1] = true;
    assert_eq!(on(&rt), wanted);
    let saved: Vec<_> = kept(&root).servers.iter().map(|s| s.large_chat).collect();
    assert_eq!(saved, wanted, "saved right away");
    // The one you are on is another: it stays as it is until its own switch.
    assert!(!rt.state.large_chat());
    click(&mut rt, "large-chat-0");
    assert!(rt.state.large_chat());
    click(&mut rt, "large-chat-0");
    click(&mut rt, "large-chat-1");
    assert_eq!(on(&rt), vec![false; switches]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn without_a_saved_server_the_section_offers_to_add_one() {
    let mut rt = runtime(settings_large_chat_none, (1100.0, 1300.0));
    settle(&mut rt);
    assert!(rt.find("large-chat-0").is_none());
    assert!(rt.find("add-server-extras").is_some());
}

#[test]
fn the_chat_has_the_whole_stage_even_where_it_was_folded_away() {
    let mut rt = runtime(large_chat, WINDOW);
    settle(&mut rt);
    assert!(rt.state.chat_options.hidden);
    assert_eq!(rect(&rt, "chat"), rect(&rt, "streams"));
    for gone in ["chat-fold", "chat-edge", "chat-button", "stream-empty"] {
        assert!(rt.find(gone).is_none(), "{gone}");
    }
    assert!(rt.find("chat-field").is_some() && rt.find("sidebar-handle").is_some());
    // One left edge for the lines and the box, and the talk starts at the top.
    let lines: Vec<_> = rt
        .state
        .server()
        .chat
        .entries()
        .map(|line| line.id)
        .collect();
    let field = rect(&rt, "chat-composer")[0] + theme::size::EDGE - 2.0;
    for id in &lines {
        assert_eq!(rect(&rt, &format!("chat-{id}"))[0] + 8.0, field);
    }
    let first = rect(&rt, &format!("chat-{}", lines[0]))[1];
    let [_, top, _, high] = rect(&rt, "chat-top");
    assert!(first - top - high < 16.0, "{first}");
}

#[test]
fn what_is_said_there_counts_as_read_while_it_is_on_screen() {
    fn folded(s: &mut App) {
        chat_tabs(s);
        s.chat_options.hidden = true;
    }
    let said = |rt: &mut Runtime<App>| {
        let line = crate::chat::Incoming {
            scope: chat::Scope::Channel,
            own: false,
            sender: 2,
            who: "uid-2".into(),
            uid: String::new(),
            channel: 1,
            from: "Mara".into(),
            peer: String::new(),
            text: "anyone there?".into(),
        };
        let id = rt.state.active.unwrap();
        let line = client::Event::Chat(line);
        let _ = rt.state.update(Message::Backend(id, line));
        rt.state.server().chat.unread(&chat::Scope::Channel)
    };
    // Both have the chat's fold button pressed: only the panel goes by that.
    let mut rt = runtime(large_chat, WINDOW);
    assert_eq!(said(&mut rt), 0);
    assert!(rt.state.ui.chat_toast.is_none(), "it is in view");
    // Under Settings it isn't seen.
    rt.state.open_settings(SettingsPage::Extras);
    assert_eq!(said(&mut rt), 1);
    let mut rt = runtime(folded, WINDOW);
    rt.state.server_mut().chat.mark_seen(chat::Layout::Feed);
    assert_eq!(said(&mut rt), 1);
}

#[test]
fn the_channels_edge_drags_within_what_leaves_both_their_room() {
    let mut rt = runtime(large_chat, WINDOW);
    let root = temp_settings(&mut rt, "side-width");
    settle(&mut rt);
    assert_eq!(side(&rt), SIDE, "as wide as ever until it is dragged");
    pull(&mut rt, 90.0);
    assert_eq!(side(&rt), SIDE + 90.0);
    assert_eq!(kept(&root).sidebar_width, Some(SIDE as u16 + 90));
    let [x, _, wide, _] = rect(&rt, "chat");
    assert_eq!(x + wide, WINDOW.0, "the chat has what is left");

    pull(&mut rt, 2000.0);
    // The hairline between the two is the sidebar's neighbour, not part of it.
    assert_eq!(rect(&rt, "chat")[2], LEAST_CHAT - 1.0);
    pull(&mut rt, -2000.0);
    assert_eq!(side(&rt), LEAST_SIDE);

    // A double-click gives it its usual width back.
    let (x, y) = rt.find("sidebar-handle").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!(side(&rt), SIDE);
    assert_eq!(kept(&root).sidebar_width, None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_smaller_window_narrows_the_channels_only_while_it_is_small() {
    let mut rt = runtime(large_chat, WINDOW);
    settle(&mut rt);
    rt.state.sidebar_width = Some(500);
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(side(&rt), 500.0);
    let mut small = runtime(large_chat, crate::MIN_SIZE);
    small.state.sidebar_width = Some(500);
    small.invalidate();
    settle(&mut small);
    assert_eq!(side(&small), crate::MIN_SIZE.0 - LEAST_CHAT);
    assert_eq!(small.state.sidebar_width, Some(500), "kept for later");
    assert!(small.find("chat-field").is_some() && small.find("chat-send").is_some());
}

#[test]
fn a_stream_you_watch_gets_the_stage_and_the_chat_comes_back_after_it() {
    let mut rt = runtime(large_chat_watching, WINDOW);
    settle(&mut rt);
    let wide = side(&rt);
    assert!(rt.find("video").is_some());
    assert!(rt.find("chat-fold").is_some(), "over the corner again");
    rt.state.server_mut().streaming.reset();
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("video").is_none() && rt.find("chat-fold").is_none());
    assert_eq!(rect(&rt, "chat"), rect(&rt, "streams"));
    assert_eq!(side(&rt), wide, "nothing beside it moved");
}

#[test]
fn a_screen_shared_there_is_one_press_away() {
    for (scene, streams) in [
        (large_chat_live as fn(&mut App), &["watch-s2"][..]),
        (large_chat_live_two, &["watch-s2", "watch-s3"]),
    ] {
        let mut rt = runtime(scene, WINDOW);
        settle(&mut rt);
        for watch in streams {
            assert!(rt.find(watch).is_some(), "{watch}");
        }
        let [_, y, _, tall] = rect(&rt, "live-now");
        let [_, bar, _, high] = rect(&rt, "chat-top");
        assert!(y >= bar && y + tall <= bar + high, "in the chat's own bar");
        assert_eq!(rect(&rt, "chat"), rect(&rt, "streams"));
    }
    let rt = runtime(large_chat, WINDOW);
    assert!(rt.find("live-now").is_none());
}

#[test]
fn the_chats_keys_go_to_its_message_box_and_leave_it() {
    let mut rt = runtime(large_chat, WINDOW);
    settle(&mut rt);
    let toggle = || rune::KeyEvent {
        key: rune::Key::Command('c'),
        mods: rune::Mods {
            shift: true,
            cmd: true,
            ..Default::default()
        },
    };
    for ready in [true, false, true] {
        rt.key(toggle());
        settle(&mut rt);
        assert_eq!(rt.state.ui.chat_input.focused, ready);
        assert!(rt.find("chat-field").is_some());
    }
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: Default::default(),
    });
    settle(&mut rt);
    assert!(!rt.state.ui.chat_input.focused);
    assert!(
        rt.state.chat_options.hidden,
        "other servers' chat stays folded"
    );
    let _ = rt.state.update(Message::ChatOpen(true));
    assert!(rt.state.ui.chat_input.focused && rt.state.chat_options.hidden);
}

#[test]
fn a_search_there_leaves_with_escape() {
    let mut rt = runtime(large_chat_search, WINDOW);
    settle(&mut rt);
    assert!(rt.state.chat_finding());
    let field = element(&rt, "chat-search-bar").target;
    assert!(field[2] <= 480.0, "{field:?}");
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: Default::default(),
    });
    settle(&mut rt);
    assert!(!rt.state.server().chat.searching);
}
