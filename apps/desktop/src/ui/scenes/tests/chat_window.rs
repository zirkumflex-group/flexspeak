//! The chat's place: over the stage, dragged, folded, in full screen and away from the stage.

use super::*;

#[test]
fn the_chat_switches_tabs_takes_typing_folds_and_comes_back() {
    let mut rt = runtime(chat_tabs, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-column");
    settle(&mut rt);
    assert!(rt.find("chat").is_some());
    assert_eq!(rt.state.server().chat.unread(&mara()), 2);

    click(&mut rt, "chat-tab-uid-2");
    assert_eq!(rt.state.server().chat.target, mara());
    assert_eq!(
        rt.state.server().chat.unread(&mara()),
        0,
        "opening it reads it"
    );
    assert!(rt.state.ui.chat_input.focused, "ready to answer");
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("ok".into()),
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.draft, "ok");
    click(&mut rt, "chat-tab-uid-2-close");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    assert!(rt.find("chat-tab-uid-2").is_none());

    click(&mut rt, "chat-fold");
    settle(&mut rt);
    assert!(rt.state.chat_options.hidden);
    assert!(rt.find("chat").is_none(), "the stage has its corner back");
    assert!(rt.find("chat-button").is_some(), "its button stays");
    assert!(
        crate::settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap()
            .chat
            .hidden,
        "saved right away"
    );
    click(&mut rt, "chat-button");
    assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());

    // ⇧⌘C does the same from the keyboard.
    rt.key(rune::KeyEvent {
        key: rune::Key::Command('c'),
        mods: rune::Mods {
            shift: true,
            cmd: true,
            ..Default::default()
        },
    });
    settle(&mut rt);
    assert!(rt.state.chat_options.hidden);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_chats_top_edge_drags_its_height_which_is_kept() {
    let mut rt = runtime(chat_tabs, (1180.0, 900.0));
    let root = temp_settings(&mut rt, "chat-height");
    settle(&mut rt);
    let pull = |rt: &mut Runtime<App>, by: f32| {
        let (x, y) = rt.find("chat-edge").unwrap();
        rt.pointer_move(x, y);
        rt.step_headless(1.0 / 60.0);
        rt.pointer_down(x, y);
        for step in 1..=10 {
            rt.pointer_move(x, y + by * step as f32 / 10.0);
            rt.step_headless(1.0 / 60.0);
        }
        rt.pointer_up(x, y + by);
        settle(rt);
    };
    let saved = || {
        crate::settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap()
            .chat_height
    };
    let stage = rect(&rt, "main-pane");
    let usual = rect(&rt, "chat")[3];
    pull(&mut rt, -60.0);
    let taller = rect(&rt, "chat")[3];
    assert!((taller - usual - 60.0).abs() < 4.0, "{usual} to {taller}");
    assert_eq!(saved(), Some(taller as u16));
    // It never leaves the stage, nor gets too short to read in.
    pull(&mut rt, -2000.0);
    assert_eq!(rect(&rt, "chat")[1], stage[1], "up to the top");
    // Over several streams it stays under their own line.
    let catalog = &mut rt.state.server_mut().streaming.catalog;
    let mut second = catalog[0].clone();
    second.id = "s2".into();
    catalog.push(second);
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(rect(&rt, "chat")[1], rect(&rt, "tiles")[1]);
    assert_eq!(
        rect(&rt, "chat")[1],
        stage[1] + theme::size::PANEL_HEADER,
        "clear of the stage's own line"
    );
    pull(&mut rt, 2000.0);
    assert!(rect(&rt, "chat")[3] >= 200.0 && !rt.state.chat_options.hidden);
    // A double-click gives it its usual height back.
    let (x, y) = rt.find("chat-edge").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!(rect(&rt, "chat")[3], usual);
    assert_eq!(saved(), None);
    assert_eq!(rect(&rt, "main-pane"), stage);
    let _ = std::fs::remove_dir_all(root);
}

/// The chat lies over the stage: opening and folding it moves neither the picture nor the
/// sidebar, and it stands in the stage's bottom right corner.
#[test]
fn the_chat_opens_over_the_stages_corner_without_moving_the_picture() {
    for full in [false, true] {
        let mut rt = runtime(
            if full {
                evening_fullscreen
            } else {
                evening_chat_hidden
            },
            (2560.0, 1392.0),
        );
        let root = temp_settings(&mut rt, if full { "corner-full" } else { "corner" });
        settle(&mut rt);
        let before = (rect(&rt, "main-pane"), rect(&rt, "video"));
        click(&mut rt, "chat-button");
        settle(&mut rt);
        let [x, y, wide, tall] = rect(&rt, "chat");
        assert_eq!((rect(&rt, "main-pane"), rect(&rt, "video")), before);
        assert_eq!((x + wide, y + tall), (2560.0, 1392.0));
        assert!(rt.state.ui.chat_input.focused, "ready to write");
        assert!(rt.find("chat-corner").is_none());
        // A press on the chat's own empty room stays there.
        let (x, y) = rt.find("chat").unwrap();
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        settle(&mut rt);
        assert_eq!(rt.state.ui.fullscreen.is_some(), full);
        click(&mut rt, "input");
        key(&mut rt, rune::Key::Escape, false);
        settle(&mut rt);
        assert!(rt.find("chat").is_none(), "Escape folds it");
        assert_eq!(rt.state.ui.fullscreen.is_some(), full);
        assert_eq!((rect(&rt, "main-pane"), rect(&rt, "video")), before);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The send arrow opens under the button that opened the chat.
#[test]
fn a_double_click_on_the_chats_button_sends_nothing() {
    fn folded_with_a_file(s: &mut App) {
        evening_chat_hidden(s);
        s.server_mut().files_ready = true;
        attach(s, "Image 2026-12-08 21.14.07.png", 1_340_000);
    }
    let mut rt = runtime(folded_with_a_file, (2560.0, 1392.0));
    let root = temp_settings(&mut rt, "chat-double");
    settle(&mut rt);
    let (x, y) = rt.find("chat-button").unwrap();
    rt.pointer_move(x, y);
    for click in 0..2 {
        if click == 1 {
            // The app reads the real clock, and a busy computer may take longer than a
            // double-click to draw the frames in between.
            let opened = &mut rt.state.ui.chat_opened;
            assert!(opened.is_some(), "the first click opened the chat");
            *opened = Some(std::time::Instant::now());
        }
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.step_headless(1.0 / 60.0);
        rt.step_headless(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(!rt.state.chat_options.hidden);
    let [left, top, wide, tall] = rect(&rt, "chat-send");
    assert!(
        (left..left + wide).contains(&x) && (top..top + tall).contains(&y),
        "the arrow lies where the button was"
    );
    assert_eq!(rt.state.server().chat.attached.len(), 1);
    // Once that moment is over the arrow sends as ever.
    rt.state.ui.chat_opened = None;
    click(&mut rt, "chat-send");
    assert!(rt.state.server().chat.attached.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

/// Over a picture the chat's button comes and goes with the stream's bar, unless something
/// waits; full screen, only what was written to you keeps it there.
#[test]
fn the_chats_button_leaves_the_picture_alone_until_something_waits() {
    let button = |scene: fn(&mut App), rest: bool| {
        let mut rt = runtime(scene, (1280.0, 800.0));
        rt.state.ui.streams_hover = !rest;
        rt.invalidate();
        settle(&mut rt);
        rt.find("chat-corner").is_some()
    };
    fn channel_waits(s: &mut App) {
        evening_chat_hidden(s);
        s.server_mut().chat.mark_unread(&chat::Scope::Channel);
    }
    fn channel_waits_full(s: &mut App) {
        channel_waits(s);
        s.ui.fullscreen = Some(s.server().streaming.arrangement());
    }
    fn private_waits_full(s: &mut App) {
        channel_waits_full(s);
        s.server_mut().chat.mark_unread(&mara());
    }
    assert!(button(evening_chat_hidden, false));
    assert!(!button(evening_chat_hidden, true));
    assert!(button(channel_waits, true));
    assert!(!button(channel_waits_full, true));
    assert!(button(private_waits_full, true));
    assert!(button(evening_quiet, true), "the empty stage always has it");
    // Several streams keep it in the line over them.
    let mut rt = runtime(multiview_four, (1280.0, 800.0));
    settle(&mut rt);
    assert!(rt.find("chat-corner").is_none() && rt.find("chat-button").is_some());
}

#[test]
fn the_chat_keeps_its_place_in_the_smallest_window() {
    let mut rt = runtime(chat_tabs, crate::MIN_SIZE);
    let root = temp_settings(&mut rt, "chat-small");
    settle(&mut rt);
    let ([_, y, wide, tall], _) = rt.presented("chat").unwrap();
    assert!(tall >= 200.0 && wide >= 200.0, "{wide} x {tall}");
    assert!(y >= theme::size::HEADER && y + tall <= crate::MIN_SIZE.1);
    // ⇧⌘C folds it and opens it again.
    let toggle = |rt: &mut Runtime<App>| {
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('c'),
            mods: rune::Mods {
                shift: true,
                cmd: true,
                ..Default::default()
            },
        });
        settle(rt);
    };
    toggle(&mut rt);
    assert!(rt.find("chat").is_none() && rt.find("chat-button").is_some());
    toggle(&mut rt);
    assert!(rt.find("chat").is_some());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_message_while_the_chat_is_folded_is_answered_on_the_stages_corner() {
    let mut rt = runtime(chat_hidden_private, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-peek");
    settle(&mut rt);
    assert!(rt.find("chat-peek").is_some() && rt.find("chat-toast").is_none());
    assert!(rt.find("chat-corner").is_none(), "in the button's place");
    let [x, y, wide, tall] = rect(&rt, "chat-peek");
    assert!(x + wide > 1160.0 && y + tall > 700.0, "at the bottom right");
    click(&mut rt, "chat-peek-answer");
    settle(&mut rt);
    assert!(rt.find("chat-peek").is_none() && rt.find("chat").is_some());
    assert_eq!(rt.state.server().chat.target, mara());
    assert_eq!(rt.state.server().chat.unread_private(), 0);
    assert!(rt.state.ui.chat_input.focused, "ready to answer");
    // Typing goes to the message, not to the stream's shortcuts.
    key(&mut rt, rune::Key::Text("f".into()), false);
    assert_eq!(rt.state.server().chat.draft, "f");
    assert!(rt.state.ui.fullscreen.is_none());

    // Put away unread, it leaves the chat's button with what waits.
    let mut rt = runtime(chat_hidden_message, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("chat-peek").is_some());
    click(&mut rt, "chat-peek-dismiss");
    settle(&mut rt);
    assert!(rt.find("chat-peek").is_none() && rt.state.ui.chat_toast.is_none());
    assert!(rt.find("chat-waiting").is_some(), "still unread");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn full_screen_keeps_the_chat_over_the_picture() {
    let mut rt = runtime(chat_hidden_fullscreen, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("header").is_none() && rt.find("chat-peek").is_some());
    click(&mut rt, "chat-peek-answer");
    settle(&mut rt);
    assert!(rt.find("chat").is_some());
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.find("chat").is_none(), "Escape folds the chat first");
    assert!(
        rt.state.ui.fullscreen.is_some(),
        "and leaves the picture full"
    );
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.fullscreen.is_none());
}

#[test]
fn off_the_stage_a_message_is_a_notice_that_brings_the_chat_back() {
    // Settings covers the stage: a notice card, not a line nobody would see.
    let mut rt = runtime(chat_hidden_settings, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());

    // Statistics has no channels and no chat either. Pressed, the notice goes back to them.
    let mut rt = runtime(chat_hidden_message, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-toast-open");
    settle(&mut rt);
    let _ = rt
        .state
        .update(crate::Message::ShowTab(crate::Tab::Statistics));
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());
    click(&mut rt, "chat-toast");
    assert_eq!(rt.state.tab, crate::Tab::Home);
    assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());
    assert!(rt.find("chat-toast").is_none());

    // Reply answers in the chat.
    let mut rt = runtime(chat_hidden_private, (1180.0, 790.0));
    let other = temp_settings(&mut rt, "chat-toast-reply");
    settle(&mut rt);
    let _ = rt
        .state
        .update(crate::Message::ShowTab(crate::Tab::Statistics));
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("chat-toast").is_some() && rt.find("chat-peek").is_none());
    click(&mut rt, "chat-toast-reply");
    assert_eq!(rt.state.tab, crate::Tab::Home);
    assert!(!rt.state.chat_options.hidden && rt.find("chat").is_some());
    assert_eq!(rt.state.server().chat.target, mara());
    for root in [root, other] {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn the_chats_layout_and_its_pop_ups_are_chosen_in_settings() {
    let mut rt = runtime(settings_chat, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-settings");
    settle(&mut rt);
    click(&mut rt, "chat-layout-Feed");
    click(&mut rt, "nav-Notifications");
    settle(&mut rt);
    scroll_into_view(&mut rt, "settings-body-Notifications", "chat-popups");
    click(&mut rt, "chat-popups");
    let saved = crate::settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(saved.chat.layout, chat::Layout::Feed);
    assert!(!saved.chat.popups);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn opening_the_chat_goes_to_a_private_message_that_waits() {
    let mut rt = runtime(chat_tabs, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-waits");
    settle(&mut rt);
    click(&mut rt, "chat-fold");
    settle(&mut rt);
    assert!(rt.find("chat").is_none());
    let chat = &mut rt.state.server_mut().chat;
    chat.open(chat::Scope::Channel, "");
    chat.mark_seen(chat::Layout::Tabs);
    chat.mark_unread(&mara());
    settle(&mut rt);
    click(&mut rt, "chat-button");
    assert_eq!(rt.state.server().chat.target, mara());
    let _ = std::fs::remove_dir_all(root);
}
