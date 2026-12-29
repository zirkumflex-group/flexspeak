//! The open chat by keyboard, where the new lines start, what a search leaves behind, and files
//! that can be tried again.

use super::chat_panel::element;
use super::*;
use crate::chat::{Action, Scope};
use rune::Key;

const WIDE: (f32, f32) = (1400.0, 1100.0);

fn line_from(rt: &Runtime<App>, text: &str) -> u64 {
    let mut lines = rt.state.server().chat.entries();
    lines.rfind(|line| line.text == text).expect("said").id
}

#[test]
fn delete_on_a_conversations_tab_closes_it() {
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    let tab = super::super::super::chat::tab_key(&mara());
    // By the keyboard alone, from the message box backwards.
    let before = rt.state.server().chat.peers.len();
    let on_the_tab = (0..80).any(|_| {
        key(&mut rt, Key::Tab, false);
        rt.elements()
            .iter()
            .any(|e| e.focused && e.path.contains(&tab))
    });
    assert!(on_the_tab, "Tab reaches it");
    key(&mut rt, Key::Delete, false);
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.peers.len(), before - 1);
    assert!(rt.find(&tab).is_none());
}

#[test]
fn headings_unsent_lines_and_pictures_have_the_keyboard_too() {
    let mut rt = runtime(chat_tabs_all, WIDE);
    settle(&mut rt);
    let headings: Vec<_> = rt.elements();
    let headings: Vec<_> = headings
        .iter()
        .filter(|e| (e.key.as_deref()).is_some_and(|key| key.starts_with("chat-place-")))
        .collect();
    assert!(!headings.is_empty() && headings.iter().all(|e| e.focusable));

    let mut rt = runtime(chat_unsent_feed, WIDE);
    settle(&mut rt);
    let lost = rt.state.server().chat.entries();
    let lost: Vec<_> = lost
        .filter(|line| line.kind == chat::Kind::Unsent)
        .map(|line| line.id)
        .collect();
    assert!(!lost.is_empty());
    for id in lost {
        assert!(element(&rt, &format!("chat-{id}")).focusable);
    }
    assert!(says(&rt, "· Nora isn't on the server"));
}

#[test]
fn the_heading_of_your_channel_says_that_it_points_the_box_there() {
    let mut rt = runtime(chat_feed, WIDE);
    settle(&mut rt);
    let place = rt
        .elements()
        .into_iter()
        .filter(|e| (e.key.as_deref()).is_some_and(|key| key.starts_with("chat-place-")))
        .filter_map(|e| e.help)
        .find(|help| help.ends_with("#Lobby"));
    assert_eq!(place.as_deref(), Some("Message #Lobby"));
}

#[test]
fn what_came_while_you_were_away_starts_under_a_line_until_you_answer() {
    let mut rt = runtime(chat_new_line, WIDE);
    settle(&mut rt);
    let first = line_from(&rt, "pulling in five");
    let line = rect(&rt, "chat-new");
    assert!(line[1] + line[3] <= rect(&rt, &format!("chat-{first}"))[1]);
    let _commands = commands(&mut rt);
    deliver(
        &mut rt,
        crate::Message::Chat(Action::Draft("coming".into())),
    );
    deliver(&mut rt, crate::Message::Chat(Action::Send));
    settle(&mut rt);
    assert!(rt.find("chat-new").is_none());
}

#[test]
fn a_found_line_is_marked_and_the_search_offers_its_words_again() {
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    let mut lines = rt.state.server().chat.entries();
    let line = lines.rfind(|line| line.scope == Scope::Channel).unwrap();
    let (id, words) = (line.id, line.text.clone());
    drop(lines);
    deliver(&mut rt, crate::Message::Chat(Action::Search(true)));
    deliver(&mut rt, crate::Message::Chat(Action::Query(words.clone())));
    settle(&mut rt);
    click(&mut rt, &format!("chat-{id}-show"));
    settle(&mut rt);
    assert_eq!(rt.state.ui.chat_found, Some(id));
    assert_eq!(rt.state.server().chat.query, "");
    deliver(&mut rt, crate::Message::ChatFoundSeen(id));
    assert_eq!(rt.state.ui.chat_found, None);
    deliver(&mut rt, crate::Message::Chat(Action::Search(true)));
    assert_eq!(rt.state.server().chat.query, words);
    // Selected, so the next words take its place.
    settle(&mut rt);
    typed(&mut rt, "x");
    assert_eq!(rt.state.server().chat.query, "x");
}

#[test]
fn a_message_begun_in_another_channel_names_the_one_it_goes_to() {
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    assert!(rt.find("chat-to").is_none());
    let mut rt = runtime(chat_moved, WIDE);
    settle(&mut rt);
    assert!(rt.find("chat-to").is_some());
    rt.state.server_mut().chat.draft.clear();
    rt.state.sync_fields();
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("chat-to").is_none());
}

#[test]
fn the_chats_all_tab_is_its_word() {
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    let tab = element(&rt, "chat-tab-all");
    let words = rt.elements();
    let mut words = words.iter().filter(|e| e.path.starts_with(&tab.path));
    assert!(words.any(|e| e.text.as_deref() == Some("All")));
}

#[test]
fn a_file_without_a_preview_or_whose_download_failed_is_tried_again() {
    let mut rt = runtime(chat_file_broken, WIDE);
    settle(&mut rt);
    assert_eq!(element(&rt, "again").help.as_deref(), Some("Try again"));
    assert!(element(&rt, "again").focusable);
    click(&mut rt, "again");
    settle(&mut rt);
    assert!(rt.find("again").is_none(), "it loads");

    let mut rt = runtime(chat_file_states, WIDE);
    settle(&mut rt);
    assert!(rt.find("retry").is_some(), "the download that broke off");
}

#[test]
fn the_viewer_saves_its_picture_and_still_closes_beside_it() {
    let mut rt = runtime(chat_file_viewer, WIDE);
    settle(&mut rt);
    assert!(rt.state.previews.viewer.is_some());
    let token = rt
        .state
        .previews
        .viewer
        .as_ref()
        .unwrap()
        .shared
        .token
        .clone();
    click(&mut rt, "chat-viewer-download");
    settle(&mut rt);
    assert!(rt.state.previews.download_of(&token).is_some());
    assert!(rt.state.previews.viewer.is_some(), "it stays open");
    click_at(&mut rt, 20.0, 500.0);
    settle(&mut rt);
    assert!(rt.state.previews.viewer.is_none());
}

#[test]
fn a_picture_pasted_where_no_files_go_says_why() {
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    assert!(!rt.state.server().files_ready);
    deliver(
        &mut rt,
        crate::Message::ChatImage(std::sync::Arc::from(vec![7u8; 16])),
    );
    assert!(rt.state.alerts.current().is_some());
    assert!(rt.state.server().chat.attached.is_empty());
}

#[test]
fn settings_say_what_sharing_and_the_chat_keys_do_here() {
    fn out(s: &mut App) {
        settings_chat(s);
        s.monster.session = None;
    }
    let mut rt = runtime(out, (1100.0, 1300.0));
    settle(&mut rt);
    assert!(says(&rt, "opens and folds the chat"));
    assert!(says(&rt, "Only on your account's own server"));
    assert!(element(&rt, "chat-history-share").disabled);
    fn large(s: &mut App) {
        super::super::large_chat::large_chat(s);
        s.open_settings(SettingsPage::Chat);
    }
    let mut rt = runtime(large, (1100.0, 1300.0));
    settle(&mut rt);
    assert!(says(&rt, "goes to the message box and back"));
}

#[test]
fn a_stream_that_takes_the_large_chats_place_leaves_you_a_box_to_finish_in() {
    let mut rt = runtime(super::super::large_chat::large_chat_watching, WIDE);
    rt.state.chat_options.hidden = true;
    rt.state.server_mut().chat.draft = "half a".into();
    rt.state.lend_small_chat();
    assert!(!rt.state.chat_options.hidden && rt.state.ui.chat_lent);
    settle(&mut rt);
    assert!(rt.find("chat-field").is_some());
    rt.state.return_small_chat();
    assert!(rt.state.chat_options.hidden && !rt.state.ui.chat_lent);
    // With nothing written it stays folded, as you left it.
    rt.state.server_mut().chat.draft.clear();
    rt.state.ui.chat_input.focused = false;
    rt.state.lend_small_chat();
    assert!(rt.state.chat_options.hidden);
}
