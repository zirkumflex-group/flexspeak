//! The open chat: its message box beside lists of files, its lists of conversations, what a line
//! offers, and the cards a layout is chosen from.

use super::super::super::file_lists::Files;
use super::*;
use crate::Message;
use crate::chat::{Action, Filter, Layout, Scope};
use crate::chat_files::LISTED;
use rune::{ElementInfo, PointerButton};

const WIDE: (f32, f32) = (1180.0, 790.0);

/// The element with this key of its own.
pub(super) fn element(rt: &Runtime<App>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("no {key}"))
}

fn hint(rt: &Runtime<App>, key: &str) -> String {
    element(rt, key).help.unwrap_or_default()
}

/// What of these labels something inside `key` has.
fn labels(rt: &Runtime<App>, key: &str) -> Vec<String> {
    let inside = format!("{}/", element(rt, key).path);
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.starts_with(&inside))
        .filter_map(|e| e.label)
        .collect()
}

/// The id of the newest line said in `place`.
fn line_in(rt: &Runtime<App>, place: &str) -> u64 {
    let mut lines = rt.state.server().chat.entries();
    let line = lines.rfind(|line| line.place == place);
    line.unwrap_or_else(|| panic!("nothing was said in {place}"))
        .id
}

fn middle_click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    settle(rt);
}

/// Whether the whole of `key` is inside `around`, up and down.
fn within(rt: &Runtime<App>, key: &str, around: [f32; 4]) -> bool {
    let [_, y, _, tall] = rect(rt, key);
    y >= around[1] && y + tall <= around[1] + around[3]
}

#[test]
fn however_many_files_there_are_the_box_and_some_of_the_talk_stay() {
    for (name, scene) in [
        ("sent and waiting", chat_attached_busy as fn(&mut App)),
        ("sent", chat_files_many),
        ("saved", chat_file_states),
        ("a folder zipped", chat_folder_zipping),
        ("waiting", chat_attached),
        ("all three", chat_files_everywhere),
        ("one list opened", chat_files_opened),
    ] {
        for height in [None, Some(220)] {
            for text in ["", "one\ntwo\nthree\nfour\nfive\nsix\nseven"] {
                let mut rt = runtime(scene, crate::MIN_SIZE);
                rt.state.chat_height = height;
                rt.state.server_mut().chat.draft = text.into();
                rt.state.sync_fields();
                rt.invalidate();
                settle(&mut rt);
                let state = format!("{name}, {height:?} tall, {} letters", text.len());
                let chat = rect(&rt, "chat");
                for key in ["chat-field", "chat-send"] {
                    assert!(within(&rt, key, chat), "{state}: {key} left the chat");
                }
                // A list opened by hand may take nearly all of it in the shortest chat.
                let by_hand = rt.state.ui.chat_files != Default::default();
                let [_, _, _, talk] = rect(&rt, &chat_view(&rt));
                assert!(
                    talk >= if by_hand { 15.0 } else { 25.0 },
                    "{state}: {talk} left of the conversation"
                );
                put_away(rt);
            }
        }
    }
}

#[test]
fn a_list_folded_to_its_line_opens_on_a_press_and_folds_again() {
    let mut rt = runtime(chat_attached_busy, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(rt.find("chat-file-1").is_none());
    assert!(says(&rt, &format!("{LISTED} files · 700 KB of ")));
    click(&mut rt, "chat-files-line");
    assert!(rt.find("chat-file-1").is_some());
    let last = format!("chat-file-{LISTED}");
    scroll_into_view(&mut rt, "chat-files-scroll", &last);
    assert!(within(&rt, "chat-field", rect(&rt, "chat")));
    click(&mut rt, "chat-files-line");
    assert!(rt.find("chat-file-1").is_none());
}

#[test]
fn a_list_of_files_that_goes_on_ends_inside_a_row() {
    for (name, scene) in [
        ("sent", chat_files as fn(&mut App)),
        ("many sent", chat_files_many),
        ("a folder zipped", chat_folder_zipping),
        ("saved", chat_file_states),
        ("waiting", chat_attached),
        ("all three", chat_files_everywhere),
        ("one list opened", chat_files_opened),
    ] {
        for size in [crate::MIN_SIZE, WIDE, (1700.0, 1100.0)] {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            let elements = rt.elements();
            for list in Files::ALL.map(|list| format!("{}-scroll", list.key())) {
                let Some(port) = elements.iter().find(|e| e.key.as_ref() == Some(&list)) else {
                    continue;
                };
                let inside = format!("{}/", port.path);
                let end = port.target[1] + port.target[3];
                let rows = elements
                    .iter()
                    .filter(|e| e.role == "listitem" && e.path.starts_with(&inside));
                let ends: Vec<f32> = rows.map(|e| e.target[1] + e.target[3]).collect();
                // All of it shows, or a line of text at least on either side of where it ends.
                let whole = ends.iter().all(|row| *row <= end + 0.5);
                let near = ends.iter().map(|row| (row - end).abs());
                let near = near.fold(f32::INFINITY, f32::min);
                assert!(whole || near > 12.0, "{name}, {list} at {size:?}: {near}");
            }
            put_away(rt);
        }
    }
}

#[test]
fn a_new_message_from_someone_else_counts_while_the_feed_shows_one_person() {
    let mut rt = runtime(chat_feed_grouped_person, WIDE);
    settle(&mut rt);
    let counted = |rt: &Runtime<App>| {
        let mut labels = labels(rt, "chat-group-people").into_iter();
        labels.find(|label| label.ends_with(" unread"))
    };
    let ines = Scope::Private(INES.0.into());
    // Mara's own are in view.
    rt.state.server_mut().chat.mark_unread(&mara());
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(counted(&rt), None);
    rt.state.server_mut().chat.mark_unread(&ines);
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(counted(&rt).as_deref(), Some("1 unread"));
    // The same among the channels.
    let past = Scope::Past(2);
    rt.state.server_mut().chat.narrow(Scope::Channel);
    rt.state.server_mut().chat.mark_unread(&past);
    rt.invalidate();
    settle(&mut rt);
    let channels = labels(&rt, "chat-group-channels");
    assert!(channels.contains(&"1 unread".to_owned()), "{channels:?}");
}

#[test]
fn the_box_names_who_gets_a_message_the_feed_would_not_show() {
    let mut rt = runtime(chat_feed, WIDE);
    settle(&mut rt);
    assert!(!says(&rt, "· everyone here"));
    let mut rt = runtime(chat_feed_elsewhere, WIDE);
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.filter, Filter::Only(mara()));
    assert_eq!(rt.state.server().chat.target, Scope::Channel);
    assert!(says(&rt, "· everyone here"));
    assert!(
        rt.find("chat-to-clear").is_none(),
        "it goes to the channel already"
    );
}

#[test]
fn a_conversation_closes_from_its_row_and_the_list_stays_for_the_next() {
    let peers = |rt: &Runtime<App>| rt.state.server().chat.peers.len();
    for scene in [chat_grouped_people, chat_feed_grouped_people] {
        let mut rt = runtime(scene, WIDE);
        settle(&mut rt);
        let before = peers(&rt);
        // The X stands where what waits is counted, while the row is pointed at.
        let mark = "chat-group-people-row0-close";
        assert!(element(&rt, mark).opacity < 0.1);
        hover(&mut rt, "chat-group-people-row0");
        assert!(element(&rt, mark).opacity > 0.9);
        click(&mut rt, mark);
        assert_eq!(peers(&rt), before - 1);
        assert!(rt.find("chat-group-people-list").is_some());
        middle_click(&mut rt, "chat-group-people-row0");
        assert_eq!(peers(&rt), before - 2);
    }

    let mut rt = runtime(chat_grouped_channels, WIDE);
    settle(&mut rt);
    let past = |rt: &Runtime<App>| rt.state.server().chat.past().count();
    let before = past(&rt);
    assert!(
        rt.find("chat-group-channels-row0-close").is_none(),
        "the channel you are in stays"
    );
    hover(&mut rt, "chat-group-channels-row1");
    click(&mut rt, "chat-group-channels-row1-close");
    assert_eq!(past(&rt), before - 1);
    assert_eq!(rt.state.server().chat.target, Scope::Channel);
}

#[test]
fn a_middle_click_closes_a_tab_without_opening_it() {
    let mut rt = runtime(chat_history_tabs, (1400.0, 900.0));
    settle(&mut rt);
    middle_click(&mut rt, "chat-tab-past-2");
    assert!(rt.find("chat-tab-past-2").is_none());
    assert_eq!(rt.state.server().chat.target, Scope::Channel);
    for stays in ["chat-tab-channel", "chat-tab-server", "chat-tab-all"] {
        middle_click(&mut rt, stays);
        assert!(rt.find(stays).is_some());
    }
    assert_eq!(rt.state.server().chat.target, Scope::Channel);

    // Grouped, the open one closes on its group's tab.
    let mut rt = runtime(chat_grouped_private, WIDE);
    settle(&mut rt);
    let peers = rt.state.server().chat.peers.len();
    middle_click(&mut rt, "chat-group-people");
    assert_eq!(rt.state.server().chat.peers.len(), peers - 1);
    assert!(!rt.state.server().chat.target.is_private());
}

#[test]
fn a_long_list_stays_in_the_window_and_scrolls_to_its_last_row() {
    for (scene, list, last) in [
        (
            chat_many_channels as fn(&mut App),
            "chat-group-channels",
            14,
        ),
        (chat_many_people, "chat-group-people", 13),
        (chat_many_send_to, "chat-to", 14),
    ] {
        for size in [crate::MIN_SIZE, WIDE] {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            let card = format!("{list}-list");
            let window = [0.0, 0.0, size.0, size.1];
            assert!(within(&rt, &card, window), "{card} at {size:?}");
            let last = format!("{list}-row{last}");
            scroll_into_view(&mut rt, &format!("{list}-rows"), &last);
            click(&mut rt, &last);
            assert!(rt.find(&card).is_none(), "{last} can be chosen");
            put_away(rt);
        }
    }
}

/// Their conversation can still be read, from the People chip's list.
#[test]
fn a_message_is_never_offered_to_go_to_somebody_who_is_offline() {
    let listed = |rt: &Runtime<App>, list: &str, name: &str| {
        let rows = format!("{}/", element(rt, &format!("{list}-rows")).path);
        (rt.elements().into_iter())
            .any(|e| e.path.starts_with(&rows) && e.text.as_deref() == Some(name))
    };
    let mut rt = runtime(chat_many_send_to, WIDE);
    settle(&mut rt);
    assert!(listed(&rt, "chat-to", "Paul") && !listed(&rt, "chat-to", "Henrik"));
    let mut rt = runtime(chat_many_people, WIDE);
    settle(&mut rt);
    for word in ["Henrik", "offline"] {
        assert!(listed(&rt, "chat-group-people", word), "no {word}");
    }
}

#[test]
fn in_a_small_window_the_open_groups_name_is_not_cut() {
    for (scene, group, name) in [
        (chat_grouped as fn(&mut App), "chat-group-channels", "Lobby"),
        (chat_grouped_private, "chat-group-people", "Mara"),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        let inside = format!("{}/", element(&rt, group).path);
        let shown = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.starts_with(&inside) && e.text.as_deref() == Some(name));
        let shown = shown.unwrap_or_else(|| panic!("{group} doesn't say {name}"));
        assert!(!shown.text_cut, "{name} is cut");
    }
}

#[test]
fn a_name_is_pressed_only_where_it_opens_a_chat() {
    // Said by an earlier Mara, who has left and never wrote to you.
    let mut rt = runtime(chat_line_menu_left, WIDE);
    rt.state.ui.chat_line_menu = None;
    rt.invalidate();
    settle(&mut rt);
    let line = line_in(&rt, "Lobby");
    let name = format!("chat-{line}-from");
    assert!(rt.find(&name).is_none());
    // Once there is something you said to each other, it opens that to be read.
    let gone = Scope::Private("uid-9".into());
    say(
        &mut rt.state,
        gone.clone(),
        false,
        "Mara",
        "Mara",
        "bye",
        "21:11",
    );
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(hint(&rt, &name), "Open the chat with Mara");
    click(&mut rt, &name);
    assert_eq!(rt.state.server().chat.target, gone);

    // Someone who is here is written to.
    let mut rt = runtime(chat_tabs, WIDE);
    settle(&mut rt);
    let theo = format!("chat-{}-from", line_in(&rt, "Lobby"));
    assert_eq!(hint(&rt, &theo), "Message Theo");
}

#[test]
fn a_heading_says_where_a_press_on_it_leads() {
    let hints = |rt: &Runtime<App>| {
        ["Raid night", "", "Mara"].map(|place| {
            // The first there: its heading stands over the others.
            let mut lines = rt.state.server().chat.entries();
            let line = lines.find(|line| line.place == place).expect("said there");
            hint(rt, &format!("chat-place-{}", line.id))
        })
    };
    let mut rt = runtime(chat_tabs_all, (1400.0, 1100.0));
    settle(&mut rt);
    assert_eq!(
        hints(&rt),
        [
            "Open #Raid night",
            "Open the server's messages",
            "Open the chat with Mara"
        ]
    );
    let mut rt = runtime(chat_feed_grouped, (1400.0, 1100.0));
    settle(&mut rt);
    assert_eq!(
        hints(&rt),
        [
            "Open #Raid night",
            "Message the whole server",
            "Message Mara"
        ]
    );
}

#[test]
fn a_poke_is_answered_and_returned_from_its_menu() {
    let mut rt = runtime(chat_pokes_tabs, WIDE);
    settle(&mut rt);
    let poke = format!("chat-{}", line_in(&rt, "Mara"));
    right_click(&mut rt, &poke);
    for entry in ["Message Mara", "Poke Back…", "Copy Text"] {
        assert!(says(&rt, entry), "no {entry}");
    }
    click(&mut rt, "chat-line-poke");
    assert!(rt.state.ui.chat_line_menu.is_none());
    let poke = rt.state.server().poke.as_ref();
    assert_eq!(poke.map(|poke| poke.names()).as_deref(), Some("Mara"));
}

#[test]
fn a_line_that_was_not_sent_is_sent_again_or_taken_out() {
    let mut rt = runtime(chat_unsent_feed, WIDE);
    settle(&mut rt);
    let [to_mara, to_nora] = ["Mara", "Nora"].map(|place| line_in(&rt, place));
    assert!(rt.find(&format!("chat-{to_mara}-retry")).is_some());
    assert!(
        rt.find(&format!("chat-{to_nora}-retry")).is_none(),
        "nobody to send it to"
    );
    right_click(&mut rt, &format!("chat-{to_nora}"));
    assert!(!says(&rt, "Message Nora"));
    click(&mut rt, "chat-line-discard");
    let chat = &rt.state.server().chat;
    assert!(chat.entries().all(|line| line.id != to_nora));
    assert!(chat.entries().any(|line| line.id == to_mara));
}

#[test]
fn a_notice_card_names_a_file_or_an_opened_card() {
    let mut rt = runtime(chat_hidden_settings_file, WIDE);
    settle(&mut rt);
    let said = |rt: &Runtime<App>| element(rt, "chat-toast").label;
    assert_eq!(
        said(&rt).as_deref(),
        Some("Mara: raid-notes-week-49.pdf · 2.4 MB")
    );
    assert!(!says(&rt, "share#"), "not its link");
    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 487,
    };
    let entry = say(
        &mut rt.state,
        Scope::Channel,
        false,
        "Theo",
        "Lobby",
        &card.announcement(),
        "21:13",
    );
    chat_toast(&mut rt.state, entry);
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(
        said(&rt).as_deref(),
        Some("Theo: opened a Legendary card: Ultra Gold · #487")
    );
}

#[test]
fn the_buttons_of_files_being_sent_have_names() {
    let mut rt = runtime(chat_files, (1400.0, 1100.0));
    settle(&mut rt);
    let named = labels(&rt, "chat-files");
    for button in ["Copy link", "Try again", "Stop sending", "Remove"] {
        assert!(named.iter().any(|name| name == button), "{named:?}");
    }
    let mut rt = runtime(chat_folder_zipping, (1400.0, 1100.0));
    settle(&mut rt);
    let named = labels(&rt, "chat-files");
    assert!(named.iter().any(|name| name == "Stop zipping"), "{named:?}");
}

#[test]
fn a_pasted_table_keeps_its_cells_apart() {
    let mut rt = runtime(chat_tabs, WIDE);
    rt.state.ui.chat_input.focused = true;
    rt.invalidate();
    settle(&mut rt);
    rt.paste("name\tpulls\nMara\t12");
    settle(&mut rt);
    let spaced = "name    pulls\nMara    12";
    assert_eq!(rt.state.server().chat.draft, spaced);
    assert_eq!(rt.state.ui.chat_input.text, spaced, "as it will be sent");
    // The caret is behind what was pasted.
    typed(&mut rt, "!");
    assert_eq!(rt.state.server().chat.draft, format!("{spaced}!"));
}

#[test]
fn one_feed_marks_and_brings_back_a_message_begun_in_tabs() {
    let mut rt = runtime(chat_tabs, WIDE);
    leave_draft(&mut rt.state, mara(), MARA.1, "on my way");
    rt.state.chat_options.layout = Layout::Feed;
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "chat-to");
    let row = element(&rt, "chat-to-row2");
    assert_eq!(row.label.as_deref(), Some("Mara, unsent text"));
    click(&mut rt, "chat-to-row2");
    assert_eq!(rt.state.server().chat.target, mara());
    assert_eq!(rt.state.ui.chat_input.text, "on my way");
}

#[test]
fn both_layouts_are_named_beside_each_other_in_the_smallest_window() {
    let mut rt = runtime(settings_chat, crate::MIN_SIZE);
    settle(&mut rt);
    let around = rect(&rt, "settings-body-Chat");
    let [tabs, feed] = ["chat-layout-Tabs", "chat-layout-Feed"].map(|key| rect(&rt, key));
    assert_eq!(tabs[1], feed[1], "side by side");
    assert!(tabs[0] + tabs[2] <= feed[0]);
    for layout in Layout::ALL {
        let named = |e: &ElementInfo| e.text.as_deref() == Some(layout.title());
        let name = rt.elements().into_iter().find(named);
        let [_, y, _, tall] = name.expect("the layout is named").target;
        assert!(y >= around[1] && y + tall <= around[1] + around[3]);
    }
    assert!(
        within(&rt, "chat-layout-Tabs", around),
        "{tabs:?} in {around:?}"
    );
}

#[test]
fn clearing_the_history_says_what_goes_and_what_stays_on_the_server() {
    let shared = "Shared channels stay on the Flexspeak server.";
    let mut rt = runtime(settings_chat_history, WIDE);
    rt.state.monster.session = None;
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, "Everything on this computer goes for good."));
    assert!(!says(&rt, shared), "there is no account to share them");
    rt.state.monster.session = Some("scene".into());
    rt.state.chat_options.shared_history = true;
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, shared));
}

/// Presses the top of the card of somebody who poked you, clear of what is on it.
fn press_poke(rt: &mut Runtime<App>, key: &str) {
    let [x, y, wide, _] = rect(rt, &format!("poked-{key}"));
    click_at(rt, x + wide / 2.0, y + 5.0);
}

/// More conversations than the bar has room for, and a poke from somebody without one, which
/// comes last in it.
fn poked_beside_many(s: &mut App) {
    chat_tabs(s);
    for (key, name) in [("uid-21", "Nightjar"), ("uid-22", "Wanderer")] {
        let chat = &mut s.server_mut().chat;
        chat.open(Scope::Private(key.into()), name);
        chat.open(Scope::Channel, "");
    }
    s.server_mut().pokes.push(crate::pokes::Poke {
        from: THEO.1.into(),
        key: THEO.0.into(),
        message: String::new(),
    });
}

fn enter(rt: &mut Runtime<App>) {
    key(rt, rune::Key::Enter, false);
    settle(rt);
}

#[test]
fn a_poke_covers_nothing_and_is_answered_on_its_card() {
    let mut rt = runtime(poked_twice, WIDE);
    settle(&mut rt);
    // Nobody pressed the field, so what is typed goes nowhere near it, and Return sends nothing.
    typed(&mut rt, "oops");
    enter(&mut rt);
    assert_eq!(rt.state.server().pokes.len(), 2);
    assert_eq!(rt.state.server().pokes.draft(), "");

    // The other one is answered first: the field moves there and has the keyboard.
    click(&mut rt, "poke-reply-to-uid-2");
    typed(&mut rt, "coming");
    assert_eq!(rt.state.server().pokes.to(), Some("uid-2"));
    assert_eq!(rt.state.server().pokes.draft(), "coming");
    assert_eq!(rt.state.ui.poke_reply.text, "coming");

    // With their card gone the field is Theo's, and nothing typed on goes to him.
    click(&mut rt, "poke-close-uid-2");
    assert_eq!(rt.state.server().pokes.to(), Some("uid-3"));
    typed(&mut rt, "still typing");
    enter(&mut rt);
    // The other card stays, so this one fades out beside it.
    settle(&mut rt);
    assert!(rt.find("poked-uid-3").is_some());
    assert!(rt.find("poked-uid-2").is_none());
    assert_eq!(rt.state.server().pokes.draft(), "");
    click(&mut rt, "poke-close-uid-3");
    assert!(rt.find("notices").is_none());
}

#[test]
fn a_reply_sent_from_a_card_leaves_the_next_card_alone() {
    let mut rt = runtime(poked_twice, WIDE);
    let (sender, mut commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    settle(&mut rt);
    click(&mut rt, "poke-reply-to-uid-2");
    typed(&mut rt, "coming");
    enter(&mut rt);
    assert!(matches!(
        commands.try_recv(),
        Ok(crate::client::Command::Chat(crate::client::ChatTarget::Client(2), text, _))
            if text == "coming"
    ));
    typed(&mut rt, "and then");
    enter(&mut rt);
    assert!(commands.try_recv().is_err());
    assert_eq!(rt.state.server().pokes.len(), 1);
    assert_eq!(rt.state.server().pokes.draft(), "");
}

#[test]
fn a_poke_from_someone_who_left_has_no_field() {
    let mut rt = runtime(poked_left, WIDE);
    settle(&mut rt);
    assert!(rt.find("poked-uid-77").is_some());
    assert!(!says(&rt, "Reply to Kai…"));
    press_poke(&mut rt, "uid-77");
    assert!(rt.find("poked-uid-77").is_some(), "no conversation to open");
    click(&mut rt, "poke-close-uid-77");
    assert!(rt.find("poked-uid-77").is_none());
}

#[test]
fn a_poke_can_be_closed_over_settings() {
    let mut rt = runtime(poked_settings, WIDE);
    settle(&mut rt);
    press_poke(&mut rt, "uid-3");
    settle(&mut rt);
    assert!(
        rt.state.settings_page.is_none(),
        "the chat is what was asked for"
    );
    assert_eq!(
        rt.state.server().chat.target,
        Scope::Private("uid-3".into())
    );
}

#[test]
fn a_conversation_opened_by_replying_to_a_poke_has_its_tab_in_view() {
    let folded: fn(&mut App) = |s| {
        poked_beside_many(s);
        s.chat_options.hidden = true;
    };
    for scene in [poked_beside_many as fn(&mut App), folded] {
        let mut rt = runtime(scene, WIDE);
        settle(&mut rt);
        press_poke(&mut rt, THEO.0);
        settle(&mut rt);
        let theo = Scope::Private(THEO.0.into());
        assert_eq!(rt.state.server().chat.target, theo);
        let (key, strip) = (
            super::super::super::chat::tab_key(&theo),
            &rt.state.ui.chat_strip,
        );
        assert!(strip.offset().1 > 0.0, "the bar has more than it can show");
        assert!(strip.tabs.contains_key(&key) && !strip.hides(&key));

        // Another tab gets a badge, and takes room from it.
        let nightjar = Scope::Private("uid-21".into());
        rt.state.server_mut().chat.mark_unread(&nightjar);
        rt.invalidate();
        settle(&mut rt);
        assert!(!rt.state.ui.chat_strip.hides(&key));
    }
}

#[test]
fn the_open_tab_is_in_view_again_after_a_search_or_another_page() {
    let mut rt = runtime(poked_beside_many, WIDE);
    settle(&mut rt);
    press_poke(&mut rt, THEO.0);
    settle(&mut rt);
    let key = super::super::super::chat::tab_key(&Scope::Private(THEO.0.into()));
    let send = |rt: &mut Runtime<App>, message: Message| {
        rt.update(|s, tx| super::super::super::dispatch(s, tx, message));
        settle(rt);
    };
    let searched = [Action::Search(true), Action::Search(false)].map(Message::Chat);
    let paged = [crate::Tab::Statistics, crate::Tab::Home].map(Message::ShowTab);
    for [there, back] in [searched, paged] {
        send(&mut rt, there);
        assert!(rt.find(&key).is_none(), "the tabs are gone for now");
        send(&mut rt, back);
        assert!(!rt.state.ui.chat_strip.hides(&key));
    }
    // All tabs in one is a tab too.
    send(&mut rt, Message::Chat(Action::Everything));
    assert!(!rt.state.ui.chat_strip.hides("chat-tab-all"));
}

#[test]
fn a_web_address_stays_pointed_at_while_the_pointer_rests_on_it() {
    let mut rt = runtime(chat_feed, WIDE);
    settle(&mut rt);
    let said = rt.state.server().chat.entries();
    let address = said
        .filter_map(|line| {
            let found = chat::links(&line.text).into_iter().next()?;
            Some(chat::address(&line.text[found]).to_string())
        })
        .next()
        .expect("an address was said");
    let (x, y) = rt.find(&address).expect("it is drawn");
    rt.pointer_move(x, y);
    // Underlining it draws the line anew, which must not count as the pointer having left.
    for _ in 0..4 {
        settle(&mut rt);
        let pointed = rt.state.ui.chat_link.as_ref();
        assert_eq!(pointed.map(|(_, to)| to), Some(&address));
    }
    rt.pointer_leave();
    settle(&mut rt);
    assert!(rt.state.ui.chat_link.is_none());
}

#[test]
fn places_head_the_lines_only_once_something_was_said_elsewhere() {
    let headings = |rt: &Runtime<App>| {
        let lines = rt.state.server().chat.entries();
        lines
            .filter(|line| rt.find(&format!("chat-place-{}", line.id)).is_some())
            .map(|line| line.place.clone())
            .collect::<Vec<_>>()
    };
    let mut rt = runtime(chat_feed, (1400.0, 1100.0));
    settle(&mut rt);
    let all = headings(&rt);
    assert!(all.len() > 1);
    assert!(all.windows(2).all(|two| two[0] != two[1]), "{all:?}");
    // Your channel alone needs no heading.
    let server = rt.state.server_mut();
    server.chat.filter = chat::Filter::Channel;
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(headings(&rt), Vec::<String>::new());
}
