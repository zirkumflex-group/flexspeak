//! The chat's conversations: tabs, chips and the one feed.

use super::*;

#[test]
fn double_clicking_someone_opens_their_private_chat() {
    let mut rt = runtime(connected, (1180.0, 790.0));
    settle(&mut rt);
    let (x, y) = rt.find("member-2").expect("Mara's row");
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!(
        rt.state.server().chat.target,
        chat::Scope::Private("uid-2".into())
    );
    assert!(rt.state.ui.chat_input.focused, "ready to write");
    assert!(rt.find("chat-tab-uid-2").is_some());
    // Your own row has no chat to open.
    let (x, y) = rt.find("member-1").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!(
        rt.state.server().chat.target,
        chat::Scope::Private("uid-2".into())
    );
}

#[test]
fn a_left_channel_keeps_a_tab_to_read_and_offers_to_join_again() {
    let mut rt = runtime(chat_history_tabs, crate::MIN_SIZE);
    settle(&mut rt);
    // The narrow panel holds a few tabs; the mark at the bar's end brings the others in.
    click(&mut rt, "chat-bar-more");
    settle(&mut rt);
    click(&mut rt, "chat-tab-past-2");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Past(2));
    let lines = rt.state.server().chat.shown(chat::Layout::Tabs);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.place == "Raid night"));
    // Nothing can be written there, but the channel can be joined from the message box.
    assert!(rt.find("chat-join").is_some());
    rt.state.server_mut().chat.draft = "hello".into();
    let _ = rt.state.update(crate::Message::Chat(chat::Action::Send));
    assert_eq!(rt.state.server().chat.draft, "hello", "nothing was sent");
    click(&mut rt, "chat-tab-past-2-close");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    assert!(rt.find("chat-tab-past-2").is_none());
    assert!(rt.find("chat-tab-past-4").is_some());
}

#[test]
fn grouped_tabs_list_their_conversations_under_the_pointer() {
    let mut rt = runtime(chat_grouped, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("chat-tab-past-2").is_none(), "one tab per kind");
    assert!(rt.find("chat-group-channels-list").is_none());
    // Pressing the channel group lists them at once; pointing does after a moment.
    click(&mut rt, "chat-group-channels");
    assert!(rt.find("chat-group-channels-list").is_some());
    click(&mut rt, "chat-group-channels-row1");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Past(2));
    assert!(rt.find("chat-group-channels-list").is_none());
    // Pressing the group goes back to the channel you're in.
    click(&mut rt, "chat-group-channels");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    // Pressing People opens whoever is waiting.
    click(&mut rt, "chat-group-people");
    assert_eq!(rt.state.server().chat.target, mara());
    assert_eq!(rt.state.server().chat.unread(&mara()), 0);
}

#[test]
fn the_all_tab_shows_every_conversation_and_a_heading_leads_back_to_one() {
    // Tall enough that every heading is in view.
    let mut rt = runtime(chat_tabs, (1400.0, 1100.0));
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.shown(chat::Layout::Tabs).len(), 4);
    click(&mut rt, "chat-tab-all");
    assert!(rt.state.server().chat.everything);
    assert_eq!(rt.state.server().chat.shown(chat::Layout::Tabs).len(), 7);
    assert_eq!(
        rt.state.server().chat.unread_private(),
        0,
        "all of it is read"
    );
    // The message box chooses where it sends, without leaving the tab.
    click(&mut rt, "chat-to");
    click(&mut rt, "chat-to-row1");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Server);
    assert!(rt.state.server().chat.everything);
    // A place's heading opens its conversation.
    click(&mut rt, "chat-place-3");
    assert_eq!(rt.state.server().chat.target, mara());
    assert!(!rt.state.server().chat.everything);
    // Grouped has the same tab.
    let mut rt = runtime(chat_grouped, (1180.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "chat-tab-all");
    assert!(rt.state.server().chat.everything);
    click(&mut rt, "chat-group-channels");
    assert!(!rt.state.server().chat.everything);
}

#[test]
fn grouped_chips_narrow_the_feed_to_one_channel_or_person() {
    let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
    settle(&mut rt);
    let shown = |rt: &Runtime<App>| rt.state.server().chat.shown(chat::Layout::Feed).len();
    assert_eq!(shown(&rt), 10);
    // The chip itself is every channel; its list picks one.
    click(&mut rt, "chat-group-channels");
    assert_eq!(rt.state.server().chat.filter, chat::Filter::Channel);
    assert_eq!(shown(&rt), 7);
    assert!(rt.find("chat-group-channels-list").is_some());
    click(&mut rt, "chat-group-channels-row1");
    assert_eq!(
        rt.state.server().chat.filter,
        chat::Filter::Only(chat::Scope::Past(2))
    );
    assert_eq!(shown(&rt), 2);
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    // A person: the feed is theirs alone and the message box follows.
    click(&mut rt, "chat-group-people");
    assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
    click(&mut rt, "chat-group-people-row0");
    assert_eq!(rt.state.server().chat.filter, chat::Filter::Only(mara()));
    assert_eq!(rt.state.server().chat.target, mara());
    assert_eq!(shown(&rt), 2);
    assert!(rt.state.ui.chat_input.focused, "ready to write to them");
    // Its first row is everyone again.
    click(&mut rt, "chat-group-people");
    click(&mut rt, "chat-group-people-whole");
    assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
    assert!(rt.find("chat-group-people-list").is_none());
    click(&mut rt, "chat-filter-All");
    assert_eq!(shown(&rt), 10);
}

#[test]
fn the_chats_chips_keep_their_places_whatever_is_chosen() {
    for size in [(1180.0, 790.0), crate::MIN_SIZE] {
        let mut rt = runtime(chat_feed_grouped, size);
        settle(&mut rt);
        let places = |rt: &Runtime<App>| {
            [
                "chat-filter-All",
                "chat-group-channels",
                "chat-filter-Server",
                "chat-group-people",
            ]
            .map(|key| rect(rt, key))
        };
        let before = places(&rt);
        for (chip, row) in [
            ("chat-group-people", Some("chat-group-people-row0")),
            ("chat-group-channels", Some("chat-group-channels-row1")),
            ("chat-filter-Server", None),
            ("chat-filter-All", None),
        ] {
            click(&mut rt, chip);
            if let Some(row) = row {
                click(&mut rt, row);
            }
            assert_eq!(places(&rt), before, "{chip} at {size:?}");
        }
    }
}

#[test]
fn the_message_box_follows_the_chips_while_nothing_is_written_in_it() {
    let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "chat-group-people");
    click(&mut rt, "chat-group-people-row0");
    assert_eq!(rt.state.server().chat.target, mara());
    click(&mut rt, "chat-filter-All");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    // Words meant for one person never end up in the channel.
    click(&mut rt, "chat-group-people");
    click(&mut rt, "chat-group-people-row0");
    rt.state.server_mut().chat.draft = "between us".into();
    click(&mut rt, "chat-filter-All");
    assert_eq!(rt.state.server().chat.target, mara());
    // Looking at the server's lines points the box at nobody new.
    rt.state.server_mut().chat.draft.clear();
    click(&mut rt, "chat-group-channels");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    click(&mut rt, "chat-filter-Server");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
}

#[test]
fn pointing_at_one_of_the_chats_lists_closes_the_other() {
    let mut rt = runtime(chat_feed_grouped, (1180.0, 790.0));
    settle(&mut rt);
    rt.poll = Some(crate::ui::polling::poll);
    click(&mut rt, "chat-group-channels");
    assert!(rt.find("chat-group-channels-list").is_some());
    hover(&mut rt, "chat-group-people");
    // The lists keep real time, and open once the pointer has rested a moment.
    std::thread::sleep(Duration::from_millis(80));
    settle(&mut rt);
    assert!(rt.find("chat-group-people-list").is_some());
    assert!(rt.find("chat-group-channels-list").is_none());
}

#[test]
fn one_feed_narrows_and_its_headings_point_the_message_box() {
    let mut rt = runtime(chat_feed, (1180.0, 790.0));
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.shown(chat::Layout::Feed).len(), 7);
    click(&mut rt, "chat-filter-Private");
    assert_eq!(rt.state.server().chat.filter, chat::Filter::Private);
    assert_eq!(rt.state.server().chat.shown(chat::Layout::Feed).len(), 2);
    // Pressing a heading answers there; Escape goes back to the channel.
    click(&mut rt, "chat-place-3");
    assert_eq!(rt.state.server().chat.target, mara());
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.server().chat.target, chat::Scope::Channel);
    // The chip lists every place to send to.
    click(&mut rt, "chat-to");
    assert!(rt.state.ui.chat_lists[2].open(Instant::now()));
    assert!(rt.find("chat-to-list").is_some());
    // Server is the second row; choosing it closes the list.
    click(&mut rt, "chat-to-row1");
    assert_eq!(rt.state.server().chat.target, chat::Scope::Server);
    assert!(rt.find("chat-to-list").is_none());
}
