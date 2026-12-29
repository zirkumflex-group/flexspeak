//! Lines in the chat: history, searching, reading back, and files that go with a message.

use super::*;

#[test]
fn clearing_the_chat_history_asks_in_a_dialog() {
    let mut rt = runtime(settings_chat, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-clear");
    settle(&mut rt);
    scroll_into_view(&mut rt, "settings-body-Chat", "chat-history-clear");
    click(&mut rt, "chat-history-clear");
    assert!(rt.state.ui.chat_clear_asked && rt.state.settings_message.is_none());
    // Return leaves things as they are.
    key(&mut rt, rune::Key::Enter, false);
    assert!(!rt.state.ui.chat_clear_asked && rt.state.settings_message.is_none());
    click(&mut rt, "chat-history-clear");
    click(&mut rt, "chat-clear-prompt-confirm");
    assert!(!rt.state.ui.chat_clear_asked);
    assert_eq!(
        rt.state.settings_message.as_deref(),
        Some("Chat history cleared")
    );
    // Leaving Settings puts the question away.
    click(&mut rt, "chat-history-clear");
    rt.state.close_settings();
    assert!(!rt.state.ui.chat_clear_asked);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_restored_conversation_names_the_day_it_was_said() {
    let mut rt = runtime(chat_restored, (1180.0, 790.0));
    settle(&mut rt);
    let today = chrono::Local::now().date_naive();
    let yesterday = today.pred_opt().unwrap();
    assert!(rt.find(&format!("chat-day-{yesterday}")).is_some());
    assert!(rt.find(&format!("chat-day-{today}")).is_some());
    // Only today's lines: no line names the day.
    let mut rt = runtime(chat_tabs, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find(&format!("chat-day-{today}")).is_none());
}

#[test]
fn searching_the_chat_finds_lines_in_every_conversation_and_shows_them_there() {
    for layout in [chat::Layout::Tabs, chat::Layout::Feed] {
        let mut rt = runtime(chat_tabs, (1400.0, 900.0));
        rt.state.chat_options.layout = layout;
        // Said long before what the column draws, in a conversation that isn't open.
        let old = say(
            &mut rt.state,
            mara(),
            false,
            "Mara",
            "Mara",
            "the vault code is 4711",
            "20:00",
        );
        for n in 0..700 {
            let text = format!("pull {n}");
            say(&mut rt.state, mara(), false, "Mara", "Mara", &text, "21:00");
        }
        rt.state.ui.chat_input.focused = true;
        rt.invalidate();
        settle(&mut rt);
        let line = format!("chat-{}", old.id);
        assert!(rt.find(&line).is_none(), "{layout:?}: too old to be drawn");

        key(&mut rt, rune::Key::Command('f'), true);
        assert!(rt.state.server().chat.searching);
        typed(&mut rt, "CODE vault");
        assert_eq!(rt.state.server().chat.query, "CODE vault");
        assert_eq!(rt.state.server().chat.draft, "", "typed into the search");
        assert!(rt.find(&line).is_some(), "{layout:?}: words in any order");
        assert_eq!(rt.state.server().chat.found().len(), 1);

        click(&mut rt, &format!("{line}-show"));
        settle(&mut rt);
        assert!(!rt.state.server().chat.searching);
        if layout == chat::Layout::Tabs {
            assert_eq!(rt.state.server().chat.target, mara());
        }
        let [_, top, _, height] = rect(&rt, &chat_view(&rt));
        let ([_, y, _, h], _) = rt.presented(&line).expect("the line is drawn");
        assert!(
            y >= top && y + h <= top + height,
            "{layout:?}: {y} outside {top}..{}",
            top + height
        );
        assert!(rt.state.ui.chat_back, "newer lines wait below");
    }
}

#[test]
fn lines_that_come_in_while_you_read_back_wait_under_a_control_that_jumps_to_them() {
    let mut rt = runtime(chat_earlier, (1400.0, 900.0));
    rt.state.ui.chat_reveal = None;
    settle(&mut rt);
    let view = chat_view(&rt);
    assert_eq!(rt.scroll_at_bottom(&view), Some(true));
    let back = view.clone();
    rt.update(move |_, tx| tx.scroll_to_instant(back, 0.0, 400.0));
    settle(&mut rt);
    assert!(rt.state.ui.chat_back);
    assert!(rt.find("chat-fresh").is_none(), "nothing new yet");

    let id = rt.state.active.unwrap();
    for text in ["pull now", "that was close"] {
        let event = crate::app::tests::chat_event(chat::Scope::Channel, "Theo", text, false);
        deliver(&mut rt, crate::Message::Backend(id, event));
        settle(&mut rt);
    }
    assert_eq!(rt.scroll_at_bottom(&view), Some(false), "left alone");
    assert!(rt.find("chat-fresh").is_some());

    click(&mut rt, "chat-fresh");
    settle(&mut rt);
    settle(&mut rt);
    assert_eq!(rt.scroll_at_bottom(&view), Some(true));
    assert!(rt.find("chat-fresh").is_none());
    assert!(!rt.state.ui.chat_back);
}

#[test]
fn the_chats_line_offers_its_search() {
    let mut rt = runtime(chat_tabs, (1400.0, 900.0));
    settle(&mut rt);
    click(&mut rt, "chat-search-open");
    assert!(rt.state.server().chat.searching);
    assert!(rt.state.ui.chat_search.focused);
    settle(&mut rt);
    click(&mut rt, "chat-search-close");
    assert!(!rt.state.server().chat.searching);
}

#[test]
fn escape_leaves_the_chat_search_at_the_newest_line() {
    let mut rt = runtime(chat_search, (1400.0, 900.0));
    settle(&mut rt);
    assert!(rt.find("chat-bar").is_none(), "the field takes its place");
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(!rt.state.server().chat.searching);
    assert_eq!(rt.state.server().chat.query, "");
    assert!(rt.find("chat-bar").is_some());
    assert_eq!(rt.scroll_at_bottom(&chat_view(&rt)), Some(true));
    assert!(!rt.state.ui.chat_back);
}

#[test]
fn another_conversation_opens_at_its_newest_line() {
    let mut rt = runtime(chat_tabs, (1400.0, 900.0));
    for n in 0..80 {
        let line = format!("pull {n}");
        for (scope, place) in [(chat::Scope::Channel, "Lobby"), (mara(), "Mara")] {
            say(&mut rt.state, scope, false, "Mara", place, &line, "21:00");
        }
    }
    rt.invalidate();
    settle(&mut rt);
    let lobby = chat_view(&rt);
    let back = lobby.clone();
    rt.update(move |_, tx| tx.scroll_to_instant(back, 0.0, 400.0));
    settle(&mut rt);
    assert!(rt.state.ui.chat_back);
    // What Mara wrote meanwhile is read as soon as her tab is opened.
    rt.state.server_mut().chat.mark_unread(&mara());
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, &crate::ui::chat::tab_key(&mara()));
    settle(&mut rt);
    let hers = chat_view(&rt);
    assert_ne!(hers, lobby);
    assert_eq!(rt.scroll_at_bottom(&hers), Some(true));
    assert!(!rt.state.ui.chat_back);
    assert_eq!(rt.state.server().chat.unread(&mara()), 0);
    // And the channel starts at its newest line again too.
    click(&mut rt, &crate::ui::chat::tab_key(&chat::Scope::Channel));
    settle(&mut rt);
    assert_eq!(rt.scroll_at_bottom(&lobby), Some(true));
}

#[test]
fn earlier_messages_are_drawn_above_without_moving_what_you_read() {
    let mut rt = runtime(chat_earlier, (1400.0, 900.0));
    // As a handler asks for it; a scene has none.
    let id = rt.state.ui.chat_reveal.unwrap();
    deliver(&mut rt, crate::Message::Chat(chat::Action::Show(id)));
    rt.state.ui.chat_reveal = None;
    settle(&mut rt);
    let view = chat_view(&rt);
    rt.update(move |_, tx| tx.scroll_to_instant(view, 0.0, 0.0));
    settle(&mut rt);
    let shown = rt.state.server().chat.shown(chat::Layout::Tabs);
    let earlier = rt.state.server().chat.earlier;
    let oldest = shown[shown.len() - crate::ui::CHAT_LINES - earlier].id;
    let line = format!("chat-{oldest}");
    let before = rt.presented(&line).unwrap().0[1];
    click(&mut rt, "chat-earlier");
    settle(&mut rt);
    assert!(rt.state.server().chat.earlier >= crate::ui::CHAT_LINES);
    let after = rt.presented(&line).unwrap().0[1];
    assert!((after - before).abs() < 2.0, "{before} moved to {after}");
}

/// A file in the message box goes only when Send is pressed, on its own if nothing is
/// written; one taken out first never goes.
#[test]
fn files_in_the_box_go_with_send_and_not_before() {
    let mut rt = runtime(chat_attached_one, (1400.0, 900.0));
    assert!(rt.find("chat-attached").is_some(), "the box shows it");
    assert!(
        rt.state.server().files.files().is_empty(),
        "nothing sent yet"
    );
    press(&mut rt, "chat-send");
    assert!(rt.state.server().chat.attached.is_empty());
    let [file] = rt.state.server().files.files() else {
        panic!("the file is on its way");
    };
    assert!(file.name.starts_with("Image "), "{}", file.name);
    assert!(rt.find("chat-attached").is_none());

    let mut rt = runtime(chat_attached_one, (1400.0, 900.0));
    press(&mut rt, "chat-staged-1/remove");
    assert!(rt.state.server().chat.attached.is_empty());
    assert!(rt.find("chat-attached").is_none());
    press(&mut rt, "chat-send");
    assert!(
        rt.state.server().files.files().is_empty(),
        "nothing to send"
    );
}
