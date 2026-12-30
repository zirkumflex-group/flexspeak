use super::*;
use chrono::Local;

fn incoming(scope: Scope, from: &str, text: &str) -> Incoming {
    Incoming {
        peer: from.to_owned(),
        scope,
        own: false,
        sender: 0,
        who: String::new(),
        uid: String::new(),
        channel: 0,
        from: from.to_owned(),
        text: text.to_owned(),
    }
}

#[test]
fn a_search_finds_every_word_in_what_was_said_or_who_said_it() {
    let mut chat = Chat::default();
    chat.receive(
        incoming(Scope::Channel, "Theo", "Boss notes are up"),
        "Lobby",
    );
    chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
    chat.receive(
        incoming(Scope::Private("m".into()), "Mara", "notes for you"),
        "Lobby",
    );
    let found = |chat: &mut Chat, query: &str| {
        chat.query = query.into();
        chat.found()
            .iter()
            .map(|entry| entry.from.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(found(&mut chat, "NOTES"), ["Theo", "Mara"]);
    assert_eq!(found(&mut chat, "mara notes"), ["Mara"]);
    assert!(found(&mut chat, "notes restart").is_empty());

    chat.searching = true;
    chat.query = "  ".into();
    assert!(!chat.finding(), "an empty field leaves the conversation");
    chat.query = "notes".into();
    assert!(chat.finding());
    chat.end_search();
    assert!(!chat.finding() && chat.query.is_empty());
}

#[test]
fn tabs_show_one_conversation_and_the_feed_shows_what_its_filter_allows() {
    let mut chat = Chat::default();
    chat.receive(incoming(Scope::Channel, "Theo", "back"), "Lobby");
    chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
    chat.receive(
        incoming(Scope::Private("m".into()), "Mara", "psst"),
        "Lobby",
    );

    assert_eq!(chat.shown(Layout::Tabs).len(), 1);
    assert_eq!(chat.shown(Layout::Tabs)[0].place, "Lobby");
    assert_eq!(chat.shown(Layout::Feed).len(), 3);
    chat.filter = Filter::Private;
    assert_eq!(chat.shown(Layout::Feed)[0].from, "Mara");
    // A private message opens that person's tab.
    assert_eq!(chat.peers.len(), 1);
    chat.open(Scope::Private("m".into()), "Mara");
    assert_eq!(chat.shown(Layout::Tabs)[0].text, "psst");
}

#[test]
fn unread_counts_clear_for_what_is_on_screen_only() {
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.mark_unread(&Scope::Channel);
    chat.mark_unread(&mara);
    chat.mark_unread(&mara);
    assert_eq!((chat.unread_public(), chat.unread_private()), (1, 2));

    // Tabs is on the channel: Mara stays unread.
    assert!(chat.mark_seen(Layout::Tabs));
    assert_eq!((chat.unread(&Scope::Channel), chat.unread(&mara)), (0, 2));
    assert!(!chat.mark_seen(Layout::Tabs));
    // The feed shows everything.
    assert!(chat.mark_seen(Layout::Feed));
    assert_eq!(chat.unread_private(), 0);
}

#[test]
fn pokes_join_the_private_conversation_both_ways() {
    let mut chat = Chat::default();
    chat.poke("m".into(), "Mara", false, "you there?");
    chat.poke("m".into(), "Mara", true, "");
    let lines: Vec<_> = chat.entries().collect();
    assert_eq!(lines[0].kind, Kind::Poke);
    assert_eq!((lines[0].from.as_str(), lines[0].own), ("Mara", false));
    assert_eq!((lines[1].from.as_str(), lines[1].own), ("You", true));
    assert_eq!(chat.peer("m").unwrap().name, "Mara");
}

#[test]
fn closing_a_tab_returns_to_the_channel_and_keeps_the_lines() {
    let mut chat = Chat::default();
    chat.receive(incoming(Scope::Private("m".into()), "Mara", "hi"), "");
    chat.open(Scope::Private("m".into()), "Mara");
    chat.close_peer("m");
    assert_eq!(chat.target, Scope::Channel);
    assert!(chat.peers.is_empty());
    chat.open(Scope::Private("m".into()), "Mara");
    assert_eq!(chat.shown(Layout::Tabs).len(), 1);
}

/// Hands a message to the connection as the app does: numbered, then noted.
fn send(chat: &mut Chat, scope: Scope, text: &str, at: Instant) -> u64 {
    let number = chat.number();
    chat.sent(number, scope, text, at);
    number
}

#[test]
fn a_sent_message_shows_once_whether_or_not_the_server_returns_it() {
    let base = Instant::now();
    let own = |text: &str| Incoming {
        own: true,
        ..incoming(Scope::Channel, "Jan", text)
    };
    // The usual case: it comes back and is shown then.
    let mut chat = Chat::default();
    send(
        &mut chat,
        Scope::Channel,
        "see [URL]https://example.org[/URL]",
        base,
    );
    assert!(!chat.overdue(base + Duration::from_millis(500), "Jan"));
    assert!(
        chat.receive(own("see [URL]https://example.org[/URL]"), "Lobby")
            .is_some()
    );
    assert!(!chat.overdue(base + Duration::from_secs(5), "Jan"));
    assert_eq!(chat.entries().count(), 1);

    // A server that keeps it to itself: shown after the wait, and a late copy is dropped.
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    send(&mut chat, Scope::Channel, "hello", base);
    assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
    let line = chat.entries().next().unwrap();
    assert_eq!(
        (line.from.as_str(), line.own, line.place.as_str()),
        ("Jan", true, "Lobby")
    );
    assert!(chat.receive(own("hello"), "Lobby").is_none());
    // Saying the same again later is a new line.
    assert!(chat.receive(own("hello"), "Lobby").is_some());
    assert_eq!(chat.entries().count(), 2);

    // Refused: nothing is shown, and the text goes back in the empty box.
    let mut chat = Chat {
        draft: "hi all ".into(),
        target: Scope::Server,
        ..Chat::default()
    };
    let number = send(&mut chat, Scope::Server, "hi all", base);
    chat.draft.clear();
    chat.refused(Some(number), true);
    assert!(!chat.overdue(base + Duration::from_secs(3), "Jan"));
    assert!(chat.is_empty_for_tests());
    assert_eq!(chat.draft, "hi all");
    // Something new in the box stays.
    let number = send(&mut chat, Scope::Server, "hi all", base);
    chat.draft = "next".into();
    chat.refused(Some(number), true);
    assert_eq!(chat.draft, "next");
}

/// The lines that say they weren't sent: where they were going, and their words.
fn unsent(chat: &Chat) -> Vec<(Scope, &str)> {
    chat.entries()
        .filter(|entry| entry.kind == Kind::Unsent)
        .map(|entry| (chat.conversation(entry), entry.text.as_str()))
        .collect()
}

#[test]
fn a_refused_message_stays_in_the_conversation_while_something_else_is_written() {
    let base = Instant::now();
    let mut chat = Chat::default();
    chat.set_me("Jan");
    chat.enter(1, "Lobby");
    // As typed, BBCode and all: that is what is sent again.
    chat.draft = "[b]pull[/b] in 5".into();
    let number = send(&mut chat, Scope::Channel, "[b]pull[/b] in 5", base);
    chat.draft = "and bring food".into();
    chat.refused(Some(number), true);
    assert_eq!(chat.draft, "and bring food");
    assert_eq!(unsent(&chat), [(Scope::Channel, "[b]pull[/b] in 5")]);
    let line = chat.entries().next().unwrap();
    assert!(line.own && line.from == "Jan" && line.place == "Lobby");
    assert_eq!(chat.last_own(), None, "It was never said");

    // Sent again it leaves, and comes back like any other line.
    let (id, number) = (line.id, chat.number());
    assert_eq!(chat.unsaved().len(), 1);
    chat.sent_again(number, id, "[b]pull[/b] in 5", base);
    assert!(chat.is_empty_for_tests());
    assert_eq!(chat.forgotten().len(), 1, "Out of the file on disk too");
    let back = Incoming {
        own: true,
        ..incoming(Scope::Channel, "Jan", "[b]pull[/b] in 5")
    };
    assert_eq!(
        chat.receive(back, "Lobby").unwrap().kind,
        Kind::Message,
        "Said now"
    );

    // Refused once more, it is a line again; gone for good only when it is taken out.
    let number = send(&mut chat, Scope::Channel, "again", base);
    chat.refused(Some(number), true);
    let id = chat.entries().last().unwrap().id;
    assert!(chat.take_out(id).is_some() && unsent(&chat).is_empty());
    assert!(chat.take_out(id).is_none());
}

#[test]
fn a_refused_message_stays_with_the_channel_or_person_it_was_for() {
    let base = Instant::now();
    let mara = Scope::Private("m".into());
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    chat.open(mara.clone(), "Mara");
    let say = |chat: &mut Chat, scope: &Scope, text: &str| {
        chat.draft = text.into();
        let number = send(chat, scope.clone(), text, base);
        chat.draft.clear();
        number
    };
    let (first, second) = (say(&mut chat, &mara, "one"), say(&mut chat, &mara, "two"));
    // Her tab was closed meanwhile: it opens again, with the first in its box and the
    // second, which has no room there, as a line.
    chat.close_peer("m");
    chat.refused(Some(first), true);
    chat.refused(Some(second), true);
    assert_eq!(chat.peer("m").unwrap().name, "Mara");
    assert_eq!(unsent(&chat), [(mara.clone(), "two")]);
    assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);

    // A channel left meanwhile keeps its own, and so does a line shown without waiting.
    let number = say(&mut chat, &Scope::Channel, "bye all");
    chat.enter(2, "Games");
    assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
    let shown = chat.entries().last().unwrap();
    assert_eq!((shown.room, shown.place.as_str()), (1, "Lobby"));
    chat.draft = "hi".into();
    chat.refused(Some(number), true);
    assert_eq!(unsent(&chat)[1], (Scope::Past(1), "bye all"));
    assert_eq!(texts(&chat), ["two", "bye all"], "Not shown twice");
}

#[test]
fn a_refusal_takes_back_the_message_it_names_and_no_other() {
    let base = Instant::now();
    let mut chat = Chat {
        draft: "first".into(),
        ..Chat::default()
    };
    let first = send(&mut chat, Scope::Channel, "first", base);
    chat.draft = "second".into();
    let second = send(&mut chat, Scope::Channel, "second", base);
    chat.draft.clear();
    // Something the chat didn't send, such as a Monster card's line, was refused: the
    // messages waiting stay as they are.
    assert_eq!(chat.refused(None, true), None);
    assert_eq!(chat.draft, "");
    // The second was refused, not the oldest waiting.
    chat.refused(Some(second), true);
    assert_eq!(chat.draft, "second");
    chat.draft.clear();
    assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
    assert_eq!(texts(&chat), ["first"], "The first still went");
    // A number the chat isn't waiting on any more changes nothing.
    chat.refused(Some(second), true);
    assert_eq!((chat.draft.as_str(), texts(&chat)), ("", vec!["first"]));

    // Refused after the wait ran out, its line is taken back, from the disk's history too.
    assert_eq!(chat.unsaved().len(), 1);
    chat.refused(Some(first), true);
    assert!(chat.is_empty_for_tests());
    assert_eq!(chat.draft, "first");
    let forgotten = chat.forgotten();
    assert_eq!(forgotten.len(), 1);
    assert_eq!(forgotten[0].text, "first");
    assert!(chat.forgotten().is_empty(), "Handed out once");

    // A file's line goes to no box: its file comes back for the list.
    let mut chat = Chat::default();
    let number = chat.number();
    chat.sent_file(number, Scope::Channel, "notes.pdf", 7, base);
    assert_eq!(chat.refused(Some(number), true), Some(7));
    assert_eq!(chat.draft, "");
}

#[test]
fn a_line_shown_before_the_history_came_back_is_still_the_one_a_refusal_takes() {
    let base = Instant::now();
    let mut chat = Chat {
        draft: "anyone?".into(),
        ..Chat::default()
    };
    let number = send(&mut chat, Scope::Channel, "anyone?", base);
    chat.draft.clear();
    assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
    // The history numbers the lines again.
    chat.restore(Loaded {
        lines: vec![Stored {
            scope: Scope::Server,
            kind: Kind::Message,
            own: false,
            from: "Lukas".into(),
            who: String::new(),
            place: String::new(),
            room: 0,
            text: "restart at 4".into(),
            at: Local::now().timestamp() - 3600,
        }],
        ..Loaded::default()
    });
    assert_eq!(texts(&chat), ["restart at 4", "anyone?"]);
    chat.refused(Some(number), true);
    assert_eq!(texts(&chat), ["restart at 4"]);
    assert_eq!(chat.draft, "anyone?");
    assert!(chat.forgotten().is_empty(), "It never reached the disk");
}

#[test]
fn a_channel_you_leave_keeps_its_lines_as_history() {
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "in the lobby"), "Lobby");
    chat.enter(2, "Raid night");
    assert!(chat.shown(Layout::Tabs).is_empty(), "A fresh channel tab");
    chat.receive(incoming(Scope::Channel, "Ines", "pulling"), "Raid night");
    assert_eq!(chat.shown(Layout::Tabs)[0].text, "pulling");
    let past: Vec<_> = chat.past().map(|room| room.name.as_str()).collect();
    assert_eq!(past, ["Lobby"]);
    // The feed still has both, each under its own channel's name.
    let places: Vec<_> = chat
        .shown(Layout::Feed)
        .iter()
        .map(|line| line.place.as_str())
        .collect();
    assert_eq!(places, ["Lobby", "Raid night"]);
    assert!(Filter::Channel.shows(&Scope::Past(1)));

    chat.open(Scope::Past(1), "");
    assert_eq!(chat.shown(Layout::Tabs)[0].text, "in the lobby");
    // Going back makes it the channel tab again, with what was said before.
    chat.enter(1, "Lobby");
    assert_eq!(chat.target, Scope::Channel);
    assert_eq!(chat.shown(Layout::Tabs)[0].text, "in the lobby");
    assert_eq!(chat.past().count(), 1, "Raid night is the one left now");
    chat.close_past(2);
    assert_eq!(chat.past().count(), 0);
    // A channel nothing was said in leaves no tab.
    chat.enter(3, "AFK");
    chat.enter(1, "Lobby");
    assert_eq!(chat.past().count(), 0);
}

#[test]
fn each_tab_keeps_what_was_being_written_to_it() {
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.enter(1, "Lobby");
    chat.draft = "half a thought".into();
    chat.open(mara.clone(), "Mara");
    assert!(chat.draft.is_empty());
    assert_eq!(chat.parked().collect::<Vec<_>>(), [&Scope::Channel]);
    chat.draft = "psst".into();
    chat.open(Scope::Channel, "");
    assert_eq!(chat.draft, "half a thought");
    assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);
    // Closing her tab keeps her text for when it opens again.
    chat.open(mara.clone(), "Mara");
    chat.close_peer("m");
    assert_eq!(
        (&chat.target, chat.draft.as_str()),
        (&Scope::Channel, "half a thought")
    );
    chat.open(mara.clone(), "Mara");
    assert_eq!(chat.draft, "psst");
    // Chosen for whom, what is being written goes along.
    chat.draft = "psst, all".into();
    chat.aim(Scope::Server, "");
    assert_eq!(
        (&chat.target, chat.draft.as_str()),
        (&Scope::Server, "psst, all")
    );
    // Blank text isn't kept.
    chat.draft = "  ".into();
    chat.open(Scope::Channel, "");
    assert_eq!(chat.draft, "half a thought");
    assert!(!chat.parked().any(|scope| *scope == Scope::Server));
}

#[test]
fn one_feed_brings_back_what_was_started_for_someone_and_leaves_it_with_them() {
    let mut chat = Chat::default();
    let (mara, theo) = (Scope::Private("m".into()), Scope::Private("t".into()));
    chat.enter(1, "Lobby");
    // Started in Tabs, before the layout changed.
    chat.open(mara.clone(), "Mara");
    chat.draft = "half a thought".into();
    chat.attached = vec![7];
    chat.open(Scope::Channel, "");
    let held = |chat: &Chat| (chat.draft.clone(), chat.attached.clone());
    let nothing = (String::new(), vec![]);
    let hers = ("half a thought".to_owned(), vec![7]);

    chat.aim(mara.clone(), "Mara");
    assert_eq!(held(&chat), hers);
    // Only looked at, it stays hers whatever the feed shows next.
    chat.narrow(theo.clone());
    assert_eq!((&chat.target, held(&chat)), (&theo, nothing.clone()));
    assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);
    chat.aim(mara.clone(), "Mara");
    assert_eq!(held(&chat), hers);
    // Picking who gets it takes it along, though it had been put aside.
    chat.aim(theo.clone(), "Theo");
    assert_eq!((&chat.target, held(&chat)), (&theo, hers.clone()));
    assert_eq!(chat.parked().count(), 0);
    chat.aim(mara.clone(), "Mara");
    assert_eq!(held(&chat), hers);
    chat.open(theo.clone(), "Theo");
    assert_eq!(held(&chat), nothing);

    // Words written now go along where whom they are for is chosen. What waits for Mara is
    // kept beside them.
    chat.draft = "who's coming?".into();
    chat.aim(mara.clone(), "Mara");
    assert_eq!(chat.draft, "who's coming?");
    assert_eq!(chat.parked().count(), 1);
    // Back in Tabs neither is lost.
    chat.open(theo.clone(), "Theo");
    assert_eq!(chat.parked().count(), 2);
    chat.open(mara.clone(), "Mara");
    assert_eq!(held(&chat), hers, "The earlier one first");

    // The history of a channel you left takes no words: they wait for whom they were for.
    chat.open(theo.clone(), "Theo");
    chat.draft = "on my way".into();
    chat.open(Scope::Past(9), "");
    assert_eq!(held(&chat), nothing);
    chat.open(theo.clone(), "Theo");
    assert_eq!(chat.draft, "on my way");

    // So they do when somebody else's conversation is opened, or the box goes back to the
    // channel: what was meant for one person is never sent to all.
    chat.open(Scope::Channel, "");
    assert_eq!(chat.draft, "");
    chat.open(theo.clone(), "Theo");
    chat.back_to_channel();
    assert_eq!((&chat.target, held(&chat)), (&Scope::Channel, nothing));
    chat.open(theo, "Theo");
    assert_eq!(chat.draft, "on my way");
}

#[test]
fn a_message_begun_in_another_channel_says_so_until_it_is_sent() {
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    assert!(!chat.moved());
    // Nothing waits: whoever joins you hears nothing by mistake.
    chat.enter(2, "Raid night");
    chat.begin();
    chat.draft = "somebody bring the".into();
    assert!(!chat.moved());
    chat.enter(3, "AFK");
    assert!(chat.moved());
    // Two channels on it is still from the first, and back there it is where it belongs.
    chat.enter(1, "Lobby");
    assert!(chat.moved());
    chat.enter(2, "Raid night");
    assert!(!chat.moved());
    chat.enter(1, "Lobby");
    // Put aside for the channel, it is as before when it comes back.
    chat.open(Scope::Server, "");
    assert!(!chat.moved());
    chat.open(Scope::Channel, "");
    assert!(chat.moved());
    // Emptied, the next one is for the channel you are in.
    chat.draft.clear();
    assert!(!chat.moved());
    chat.begin();
    chat.draft = "hi all".into();
    assert!(!chat.moved());
    // Files alone count too.
    chat.draft.clear();
    chat.attached = vec![3];
    chat.enter(2, "Raid night");
    assert!(chat.moved());
}

#[test]
fn a_message_refused_after_you_moved_on_says_that_it_was_for_the_other_channel() {
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    chat.draft = "on my way".into();
    let number = send(&mut chat, Scope::Channel, "on my way", Instant::now());
    chat.draft.clear();
    chat.enter(2, "Raid night");
    chat.refused(Some(number), true);
    assert_eq!(chat.draft, "on my way");
    assert!(chat.moved());
}

#[test]
fn what_is_new_starts_at_the_first_line_you_had_not_read() {
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.enter(1, "Lobby");
    let come = |chat: &mut Chat, scope: &Scope, text: &str, read: bool| {
        let line = incoming(scope.clone(), "Mara", text);
        let id = chat.receive(line, "Lobby").unwrap().id;
        if !read {
            chat.mark_unread(scope);
        }
        id
    };
    come(&mut chat, &Scope::Channel, "gg", true);
    assert_eq!(chat.new_line(Layout::Tabs), None);
    let first = come(&mut chat, &Scope::Channel, "next pull?", false);
    come(&mut chat, &Scope::Channel, "anyone?", false);
    let private = come(&mut chat, &mara, "psst", false);
    assert_eq!(chat.new_line(Layout::Tabs), Some(first));
    assert_eq!(chat.first_private(Layout::Tabs), None, "not in this tab");
    assert_eq!(chat.first_private(Layout::Feed), Some(private));
    // Read, it still shows where it started, until something of yours or another conversation.
    assert!(chat.mark_seen(Layout::Tabs));
    assert_eq!(chat.new_line(Layout::Tabs), Some(first));
    assert!(!chat.mark_seen(Layout::Tabs));
    assert_eq!(chat.new_line(Layout::Tabs), Some(first));
    // The history that comes back ahead of it gives the lines other numbers.
    chat.restore(Loaded::default());
    let now = chat.new_line(Layout::Tabs).expect("still there");
    let line = chat.entries().find(|entry| entry.id == now).unwrap();
    assert_eq!(line.text, "next pull?");
    let private = chat.first_private(Layout::Feed);
    let line = chat.entries().find(|entry| Some(entry.id) == private);
    assert_eq!(line.unwrap().text, "psst");
    chat.all_known();
    assert_eq!(chat.new_line(Layout::Tabs), None);
}

#[test]
fn the_search_brings_in_the_older_lines_once_and_none_twice() {
    let line = |room: u64, text: &str, at: i64| Stored {
        scope: Scope::Channel,
        kind: Kind::Message,
        own: false,
        from: "Mara".into(),
        who: "m".into(),
        place: "Lobby".into(),
        room,
        text: text.into(),
        at,
    };
    let mut chat = Chat::default();
    chat.enter(1, "Lobby");
    assert!(!chat.wants_older(), "What is kept isn't back yet");
    chat.restore(Loaded {
        lines: vec![line(1, "gg", 500), line(1, "again?", 600)],
        ..Loaded::default()
    });
    chat.unsaved();
    let said = chat.receive(incoming(Scope::Channel, "Mara", "now"), "Lobby");
    let now = said.unwrap().id;
    assert!(chat.wants_older() && !chat.wants_older(), "asked once");
    assert_eq!(chat.older(), Older::Reading);
    // Said twice in a second, one of them was too old to come back.
    let whole = vec![
        line(2, "elsewhere", 50),
        line(1, "the vault code is 4711", 100),
        line(1, "gg", 500),
        line(1, "gg", 500),
        line(1, "again?", 600),
    ];
    chat.bring_older(Some(whole.clone()));
    assert_eq!(chat.older(), Older::Here);
    let all = [
        "elsewhere",
        "the vault code is 4711",
        "gg",
        "gg",
        "again?",
        "now",
    ];
    assert_eq!(texts(&chat), all);
    chat.query = "code vault".into();
    assert_eq!(chat.found().len(), 1);
    // They are in the file already, and the newest lines keep their numbers.
    let unsaved: Vec<_> = chat.unsaved().into_iter().map(|entry| entry.id).collect();
    assert_eq!(unsaved, [now]);
    let mut ids: Vec<_> = chat.entries().map(|entry| entry.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all.len());
    chat.bring_older(Some(whole));
    assert_eq!(texts(&chat).len(), all.len());

    // Cleared while they were read, none of them comes back.
    let mut chat = Chat::default();
    chat.restore(Loaded::default());
    assert!(chat.wants_older());
    chat.clear();
    chat.bring_older(Some(vec![line(1, "gone", 100)]));
    assert_eq!(chat.entries().count(), 0);
    // One that couldn't be read is asked for again with the next search.
    let mut chat = Chat::default();
    chat.restore(Loaded::default());
    assert!(chat.wants_older());
    chat.bring_older(None);
    assert_eq!(chat.older(), Older::Failed);
    assert!(chat.wants_older());
}

#[test]
fn a_message_begun_on_an_earlier_connection_comes_back_to_an_empty_box() {
    let mara = Scope::Private("m".into());
    let mut chat = Chat::default();
    chat.bring_back(mara.clone(), "Mara", "half a".into(), 1);
    chat.enter(1, "Lobby");
    assert_eq!((&chat.target, chat.draft.as_str()), (&mara, "half a"));
    assert_eq!(chat.peer("m").unwrap().name, "Mara");
    chat.bring_back(Scope::Channel, "", "too late".into(), 1);
    assert_eq!(chat.draft, "half a");
    // You are put in another channel this time, which the box says.
    for (room, moved) in [(1, false), (2, true)] {
        let mut chat = Chat::default();
        chat.bring_back(Scope::Channel, "", "half a".into(), 1);
        chat.enter(room, "Somewhere");
        assert_eq!(chat.moved(), moved);
    }
}

#[test]
fn looking_somewhere_else_leaves_a_started_message_with_whom_it_is_for() {
    let mut chat = Chat::default();
    let (mara, theo) = (Scope::Private("m".into()), Scope::Private("t".into()));
    chat.enter(1, "Lobby");
    chat.receive(incoming(mara.clone(), "Mara", "psst"), "Lobby");
    chat.receive(incoming(theo.clone(), "Theo", "you there?"), "Lobby");
    chat.receive(incoming(mara.clone(), "Mara", "hello?"), "Lobby");
    chat.receive(incoming(Scope::Channel, "Ines", "gg"), "Lobby");
    // Among several private conversations the box writes to the one the newest line is
    // with, never on to the channel.
    chat.show_kind(Filter::Private);
    assert_eq!(chat.target, mara);
    chat.narrow(theo.clone());
    assert_eq!(chat.target, theo);

    chat.draft = "yes, one mi".into();
    for look in [Scope::Channel, mara.clone()] {
        chat.narrow(look.clone());
        assert_eq!(chat.filter, Filter::Only(look));
        assert_eq!(chat.target, theo, "Still for Theo");
    }
    chat.show_kind(Filter::Private);
    assert_eq!(chat.target, theo);
    // Files alone count as started too.
    chat.draft.clear();
    chat.attached = vec![1];
    chat.narrow(Scope::Channel);
    assert_eq!(chat.target, theo);
    chat.attached.clear();
    chat.narrow(Scope::Channel);
    assert_eq!(chat.target, Scope::Channel);
}

#[test]
fn clearing_the_history_keeps_what_is_still_being_written() {
    let base = Instant::now();
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.enter(1, "Lobby");
    chat.receive(incoming(mara.clone(), "Mara", "psst"), "Lobby");
    chat.receive(incoming(Scope::Private("t".into()), "Theo", "hi"), "Lobby");
    chat.draft = "for all".into();
    chat.open(mara.clone(), "Mara");
    chat.draft = "for you".into();
    chat.attached = vec![4];
    chat.clear();
    assert!(chat.is_empty_for_tests());
    assert_eq!((&chat.target, chat.draft.as_str()), (&mara, "for you"));
    assert_eq!(chat.staged().collect::<Vec<_>>(), [4]);
    let names: Vec<_> = chat.peers.iter().map(|peer| peer.name.as_str()).collect();
    assert_eq!(names, ["Mara"], "Nothing waits for Theo");
    chat.open(Scope::Channel, "");
    assert_eq!(chat.draft, "for all");

    // A message on its way still shows once, and in the channel it was sent in.
    let number = send(&mut chat, Scope::Channel, "for all", base);
    chat.draft.clear();
    chat.clear();
    assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
    assert_eq!(chat.entries().next().unwrap().place, "Lobby");
    chat.refused(Some(number), true);
    assert_eq!((texts(&chat).len(), chat.draft.as_str()), (0, "for all"));

    // With nothing in the box it goes back to the channel, and what waits there.
    let mut chat = Chat {
        draft: "later".into(),
        ..Chat::default()
    };
    chat.open(mara, "Mara");
    chat.clear();
    assert_eq!(
        (&chat.target, chat.draft.as_str(), chat.peers.len()),
        (&Scope::Channel, "later", 0)
    );
}

#[test]
fn a_refused_message_goes_back_to_the_tab_it_was_written_in() {
    let base = Instant::now();
    let mara = Scope::Private("m".into());
    let mut chat = Chat::default();
    chat.open(mara.clone(), "Mara");
    chat.draft = "psst".into();
    let number = send(&mut chat, mara.clone(), "psst", base);
    chat.draft.clear();
    // By the time the server says no, the box is on the channel and has new text.
    chat.open(Scope::Channel, "");
    chat.draft = "hello all".into();
    chat.refused(Some(number), true);
    assert_eq!(chat.draft, "hello all");
    chat.open(mara, "Mara");
    assert_eq!(chat.draft, "psst");
}

#[test]
fn one_feed_puts_a_refused_message_back_in_its_box_pointed_where_it_went() {
    let base = Instant::now();
    let mut chat = Chat::default();
    chat.open(Scope::Server, "");
    chat.draft = "restart at 5?".into();
    let number = send(&mut chat, Scope::Server, "restart at 5?", base);
    chat.draft.clear();
    chat.aim(Scope::Channel, "");
    chat.refused(Some(number), false);
    assert_eq!(
        (&chat.target, chat.draft.as_str()),
        (&Scope::Server, "restart at 5?")
    );
    assert_eq!(chat.parked().count(), 0);

    // Files waiting in the box keep it pointed where they were added, and the text stays in
    // its conversation.
    chat.draft = "restart at 6?".into();
    let number = send(&mut chat, Scope::Server, "restart at 6?", base);
    chat.draft.clear();
    chat.aim(Scope::Channel, "");
    chat.attached = vec![1];
    chat.refused(Some(number), false);
    assert_eq!(
        (&chat.target, chat.draft.as_str(), &chat.attached[..]),
        (&Scope::Channel, "", &[1][..])
    );
    assert_eq!(unsent(&chat), [(Scope::Server, "restart at 6?")]);
}

#[test]
fn files_in_the_box_wait_with_their_tab_and_go_nowhere_else() {
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.enter(1, "Lobby");
    // Files alone, with no text, are kept too.
    chat.attached = vec![1, 2];
    chat.open(mara.clone(), "Mara");
    assert!(chat.attached.is_empty(), "not sent to Mara");
    assert_eq!(chat.parked().collect::<Vec<_>>(), [&Scope::Channel]);
    chat.draft = "for you".into();
    chat.attached = vec![3];
    assert_eq!(chat.staged().collect::<Vec<_>>(), [3, 1, 2]);
    chat.open(Scope::Channel, "");
    assert_eq!(chat.attached, [1, 2]);
    assert!(chat.draft.is_empty());
    chat.open(mara.clone(), "Mara");
    assert_eq!(
        (chat.draft.as_str(), &chat.attached[..]),
        ("for you", &[3][..])
    );
    // Closing her tab keeps them for when it opens again.
    chat.close_peer("m");
    assert_eq!(chat.attached, [1, 2]);
    chat.open(mara, "Mara");
    assert_eq!(chat.attached, [3]);
    // They go along where whom they are for is chosen, as the text does.
    chat.attached.push(4);
    chat.aim(Scope::Server, "");
    assert_eq!(
        (&chat.target, &chat.attached[..]),
        (&Scope::Server, &[3, 4][..])
    );
}

#[test]
fn unread_lines_stay_with_the_channel_they_were_said_in() {
    let mut chat = Chat::default();
    let counts = |chat: &Chat| (chat.unread(&Scope::Channel), chat.unread(&Scope::Past(1)));
    chat.enter(1, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "one"), "Lobby");
    chat.mark_unread(&Scope::Channel);
    chat.enter(2, "Games");
    assert_eq!(counts(&chat), (0, 1), "On the Lobby's own tab");
    chat.enter(1, "Lobby");
    assert_eq!(counts(&chat), (1, 0), "Back on the channel tab");
    // Closing a left channel's tab drops what it had unread.
    chat.enter(2, "Games");
    chat.close_past(1);
    assert_eq!(counts(&chat), (0, 0));
}

#[test]
fn lines_that_name_you_are_marked() {
    let found = |text: &str, name: &str| -> Vec<String> {
        mentions(text, name)
            .into_iter()
            .map(|range| text[range].to_owned())
            .collect()
    };
    assert_eq!(found("theo, pull now", "Theo"), ["theo"]);
    assert_eq!(
        found("Theo Brandt is late. Theo?", "Theo Brandt"),
        ["Theo Brandt", "Theo"]
    );
    assert_eq!(
        found("ask [ZX] Mara or mara", "[ZX] Mara"),
        ["[ZX] Mara", "mara"]
    );
    assert_eq!(found("JÜRGEN!", "Jürgen"), ["JÜRGEN"]);
    assert!(found("theory", "Theo").is_empty(), "Inside a longer word");
    assert!(found("j is here", "J").is_empty(), "Too short to look for");
    // An article is no name: the word after it is, and the whole name always.
    assert_eq!(
        found("the boss pulls the boss", "The Boss"),
        ["the boss"; 2]
    );
    assert_eq!(found("the raid, Boss!", "The Boss"), ["Boss"]);
    assert_eq!(found("der Raid, Kaiser?", "Der Kaiser"), ["Kaiser"]);
    assert!(found("it's just the raid", "It's Just The One").is_empty());
    assert_eq!(found("ask Das", "Das"), ["Das"]);

    let mut chat = Chat::default();
    chat.set_me("Theo Brandt");
    chat.enter(1, "Lobby");
    let mut marked = |scope: Scope, own: bool, text: &str| {
        let line = Incoming {
            own,
            ..incoming(scope, "Ines", text)
        };
        chat.receive(line, "Lobby")
            .is_some_and(|entry| entry.mention)
    };
    assert!(marked(Scope::Channel, false, "theo, pull now"));
    assert!(marked(Scope::Server, false, "Theo: restart at 4"));
    assert!(!marked(Scope::Channel, false, "theory"));
    assert!(!marked(Scope::Channel, true, "theo here"), "Your own line");
    assert!(
        !marked(Scope::Private("i".into()), false, "theo?"),
        "A private line is for you anyway"
    );
}

#[test]
fn your_last_message_comes_back_for_the_conversation_it_was_said_in() {
    let mut chat = Chat::default();
    let own = |scope: Scope, text: &str| Incoming {
        own: true,
        ..incoming(scope, "Me", text)
    };
    chat.enter(1, "Lobby");
    assert_eq!(chat.last_own(), None);
    chat.receive(own(Scope::Channel, "brb 5"), "Lobby");
    chat.receive(own(Scope::Server, "restart at 4"), "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "k"), "Lobby");
    assert_eq!(chat.last_own(), Some("brb 5"));
    chat.open(Scope::Server, "");
    assert_eq!(chat.last_own(), Some("restart at 4"));
    // Another channel starts without one.
    chat.open(Scope::Channel, "");
    chat.enter(2, "Games");
    assert_eq!(chat.last_own(), None);
}

#[test]
fn the_feed_narrows_to_one_conversation_and_tabs_can_show_everything() {
    let mut chat = Chat::default();
    let mara = Scope::Private("m".into());
    chat.enter(1, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "lobby talk"), "Lobby");
    chat.enter(2, "Raid night");
    chat.receive(incoming(Scope::Channel, "Ines", "raid talk"), "Raid night");
    chat.receive(incoming(mara.clone(), "Mara", "psst"), "Raid night");
    chat.receive(
        incoming(Scope::Private("i".into()), "Ines", "hey"),
        "Raid night",
    );
    let texts = |chat: &Chat, layout| -> Vec<String> {
        chat.shown(layout)
            .iter()
            .map(|line| line.text.clone())
            .collect()
    };

    chat.narrow(Scope::Past(1));
    assert_eq!(texts(&chat, Layout::Feed), ["lobby talk"]);
    assert_eq!(chat.target, Scope::Channel, "Nothing to write to there");
    chat.narrow(Scope::Channel);
    assert_eq!(texts(&chat, Layout::Feed), ["raid talk"]);
    chat.narrow(mara.clone());
    assert_eq!(texts(&chat, Layout::Feed), ["psst"]);
    assert_eq!(chat.target, mara, "The box follows the person");
    // A line from someone else waits unread while narrowed.
    assert!(!chat.shows(Layout::Feed, &Scope::Private("i".into())));
    chat.close_peer("m");
    assert_eq!(chat.filter, Filter::Private);

    // Tabs' All tab shows the lot and reads the lot; opening a tab leaves it.
    chat.mark_unread(&Scope::Server);
    chat.everything = true;
    assert_eq!(chat.shown(Layout::Tabs).len(), 4);
    assert!(chat.tagged(Layout::Tabs));
    assert!(chat.mark_seen(Layout::Tabs));
    // The message box can be pointed elsewhere without leaving it.
    chat.aim(Scope::Server, "");
    assert!(chat.everything);
    chat.open(Scope::Server, "");
    assert!(!chat.everything && !chat.tagged(Layout::Tabs));
}

#[test]
fn history_is_capped() {
    let mut chat = Chat::default();
    for index in 0..LIMIT + 5 {
        chat.receive(
            incoming(Scope::Channel, "Theo", &index.to_string()),
            "Lobby",
        );
    }
    assert_eq!(chat.entries().count(), LIMIT);
    assert_eq!(chat.entries().next().unwrap().text, "5");
}

#[test]
fn bbcode_is_removed_and_link_addresses_kept() {
    assert_eq!(plain("[b]bold[/b] and [I]italic[/I]"), "bold and italic");
    assert_eq!(
        plain("[URL]https://example.org/a[/URL]"),
        "https://example.org/a"
    );
    assert_eq!(
        plain("see [url=https://example.org]the notes[/url]!"),
        "see the notes (https://example.org)!"
    );
    assert_eq!(
        plain("[URL=https://example.org]https://example.org[/URL]"),
        "https://example.org"
    );
    assert_eq!(plain("[color=#ff0000]red[/color]"), "red");
    // Brackets that aren't tags stay.
    assert_eq!(
        plain("array[0] and [not a tag]"),
        "array[0] and [not a tag]"
    );
    assert_eq!(plain("open [ only"), "open [ only");
    assert_eq!(plain("line\none\u{7}"), "line\none");
    assert_eq!(plain("tank\tMara\n\theal"), "tank    Mara\n    heal");
    // Tags other clients send lose their brackets and keep their text.
    assert_eq!(
        plain("[quote]wipe at 10%[/quote][hr][code]/dps[/code]"),
        "wipe at 10%/dps"
    );
    assert_eq!(
        plain("[table][tr][td]tank[/td][td]Ines[/td][/tr][/table]"),
        "tankInes"
    );
    assert_eq!(plain("[list][*]one[*]two[/list]"), "onetwo");
}

#[test]
fn bare_www_addresses_are_links() {
    let text = "try www.example.org/raid, or awww.no and www.nodot";
    let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
    assert_eq!(found, ["www.example.org/raid"]);
    assert_eq!(address(found[0]), "https://www.example.org/raid");
    assert_eq!(address("http://a.io"), "http://a.io");
    // Inside a full address it is found once, with the scheme.
    let text = "see https://www.example.org";
    let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
    assert_eq!(found, ["https://www.example.org"]);
    assert_eq!(
        outgoing("www.example.org").unwrap(),
        "[URL]www.example.org[/URL]"
    );
}

#[test]
fn links_are_found_without_trailing_punctuation() {
    let text = "notes: https://example.org/boss?id=3. and http://a.io/x)";
    let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
    assert_eq!(found, ["https://example.org/boss?id=3", "http://a.io/x"]);
    assert!(links("no links here, https:// alone").is_empty());
    // A bracket the address opened is closed in it, even before a full stop.
    let text = "(see https://en.wikipedia.org/wiki/Rust_(programming_language).)";
    let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
    assert_eq!(
        found,
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
}

#[test]
fn outgoing_text_is_trimmed_wrapped_and_cut() {
    assert_eq!(outgoing("  \n "), None);
    assert_eq!(
        outgoing(" see https://example.org now ").unwrap(),
        "see [URL]https://example.org[/URL] now"
    );
    // Addresses already written as BBCode go as they are.
    for typed in [
        "[url=https://example.org]notes[/url]",
        "[URL]https://example.org[/URL] and [img]https://example.org/a.png[/img]",
    ] {
        assert_eq!(outgoing(typed).unwrap(), typed);
    }
    assert_eq!(
        outgoing("[b]https://example.org[/b] [note https://a.io]").unwrap(),
        "[b][URL]https://example.org[/URL][/b] [note [URL]https://a.io[/URL]]"
    );
    let long = "ä".repeat(MAX_BYTES);
    let sent = outgoing(&long).unwrap();
    assert!(sent.len() <= MAX_BYTES);
    assert!(sent.chars().all(|c| c == 'ä'));
    // Table cells and indented code keep their gaps.
    assert_eq!(
        outgoing("if up:\n\tpull()\ta\u{7}").unwrap(),
        "if up:\n    pull()    a"
    );
}

#[test]
fn initials_skip_decoration() {
    assert_eq!(initial(" mara"), "M");
    assert_eq!(initial("[TAG] theo"), "T");
    assert_eq!(initial("…"), "?");
}

/// A line the backend kept, said `ago` seconds before now by its clock.
fn kept_line(number: i64, ago: i64, from: &str, text: &str) -> KeptLine {
    KeptLine {
        number,
        at_ms: (Local::now().timestamp() - ago) * 1000,
        own: false,
        from: from.to_owned(),
        who: String::new(),
        text: text.to_owned(),
    }
}

fn texts(chat: &Chat) -> Vec<&str> {
    chat.entries().map(|entry| entry.text.as_str()).collect()
}

#[test]
fn lines_said_before_you_came_go_ahead_of_what_you_saw() {
    let mut chat = Chat::default();
    chat.enter(5, "Lobby");
    chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
    let version = chat.version;
    let added = chat.merge_kept(
        5,
        "Lobby",
        vec![
            kept_line(1, 3600, "Ada", "[b]an hour ago[/b]"),
            // The backend's clock runs ahead: still before what you saw.
            KeptLine {
                own: true,
                ..kept_line(2, -600, "Me", "just before")
            },
        ],
    );
    assert_eq!(added, 2);
    assert!(chat.version > version);
    assert_eq!(
        texts(&chat),
        ["an hour ago", "restart at 4", "just before", "hi"]
    );
    let read: Vec<_> = chat
        .entries()
        .filter(|entry| matches!(entry.kept, Kept::Read(_)))
        .collect();
    assert_eq!((read[0].place.as_str(), read[0].room), ("Lobby", 5));
    assert!(read[1].own, "your own line is yours");
    assert_eq!(
        chat.shown(Layout::Tabs).len(),
        3,
        "the channel tab shows them"
    );
    // Neither unread nor saved on this computer.
    assert_eq!(chat.unread(&Scope::Channel), 0);
    let saved: Vec<_> = chat.unsaved().into_iter().map(|entry| entry.text).collect();
    assert_eq!(saved, ["restart at 4", "hi"]);
}

#[test]
fn a_line_you_saw_said_isnt_added_again_and_twice_stays_twice() {
    let mut chat = Chat::default();
    chat.enter(5, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "gg"), "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "gg"), "Lobby");
    let lines = vec![
        kept_line(1, 30, "Theo", "gg"),
        kept_line(2, 0, "Theo", "gg"),
        kept_line(3, 0, "Theo", "gg"),
    ];
    // Two of them were seen here; the third was said once more before you came.
    assert_eq!(chat.merge_kept(5, "Lobby", lines.clone()), 1);
    assert_eq!(texts(&chat), ["gg", "gg", "gg"]);
    // Read again, nothing is added: every line has its number now.
    assert_eq!(chat.merge_kept(5, "Lobby", lines), 0);
    assert_eq!(chat.entries().count(), 3);
    // Another channel's lines with the same words are its own.
    chat.enter(6, "Games");
    assert_eq!(
        chat.merge_kept(6, "Games", vec![kept_line(4, 0, "Theo", "gg")]),
        1
    );
}

#[test]
fn a_line_sent_to_be_kept_takes_the_number_it_was_kept_under() {
    let mut chat = Chat::default();
    chat.enter(5, "Lobby");
    let id = chat
        .receive(incoming(Scope::Channel, "Theo", "hello"), "Lobby")
        .unwrap()
        .id;
    chat.sending(id, 77);
    assert_eq!(chat.entries().last().unwrap().kept, Kept::Sending(77));
    chat.kept(77, Some(9));
    assert_eq!(chat.entries().last().unwrap().kept, Kept::Yes(9));
    // Renamed since, they're still the same line by its number.
    assert_eq!(
        chat.merge_kept(5, "Lobby", vec![kept_line(9, 0, "Theodor", "hello")]),
        0
    );
    let id = chat
        .receive(incoming(Scope::Channel, "Theo", "again"), "Lobby")
        .unwrap()
        .id;
    chat.sending(id, 78);
    chat.kept(78, None);
    assert_eq!(chat.entries().last().unwrap().kept, Kept::No);
}

#[test]
fn the_order_is_the_same_after_a_restart() {
    let lines = vec![
        kept_line(1, 7200, "Ada", "before"),
        kept_line(2, 0, "Theo", "hi"),
    ];
    let mut first = Chat::default();
    first.enter(5, "Lobby");
    first.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
    first.merge_kept(5, "Lobby", lines.clone());
    assert_eq!(texts(&first), ["before", "hi"]);

    // What the disk kept comes back, and the backend's lines are read again.
    let stored = first
        .unsaved()
        .into_iter()
        .map(|entry| crate::chat_store::Stored {
            scope: entry.scope,
            kind: entry.kind,
            own: entry.own,
            from: entry.from,
            who: entry.who,
            place: entry.place,
            room: entry.room,
            text: entry.text,
            at: entry.at,
        })
        .collect();
    let mut second = Chat::default();
    second.enter(5, "Lobby");
    second.restore(crate::chat_store::Loaded {
        lines: stored,
        closed: vec![],
        tabs: vec![5],
    });
    assert_eq!(second.merge_kept(5, "Lobby", lines), 1);
    assert_eq!(texts(&second), ["before", "hi"]);
}

#[test]
fn one_read_brings_in_a_conversations_worth() {
    let mut chat = Chat::default();
    chat.enter(5, "Lobby");
    let lines = (0..MERGED as i64 + 50)
        .map(|n| kept_line(n, 1000 - n, "Ada", &format!("line {n}")))
        .collect();
    assert_eq!(chat.merge_kept(5, "Lobby", lines), MERGED);
    assert_eq!(chat.entries().next().unwrap().text, "line 50", "the newest");
}

#[test]
fn lines_missed_while_the_connection_was_down_go_between_by_their_time() {
    let mut chat = Chat::default();
    chat.enter(5, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "before the drop"), "Lobby");
    chat.entries.back_mut().unwrap().at -= 600;
    chat.rejoin();
    // A reconnect puts you back in the channel you were in.
    chat.enter(5, "Lobby");
    chat.receive(incoming(Scope::Channel, "Theo", "after"), "Lobby");
    let lines = vec![
        kept_line(1, 600, "Theo", "before the drop"),
        kept_line(2, 60, "Ada", "while you were gone"),
        kept_line(3, 0, "Theo", "after"),
    ];
    assert_eq!(chat.merge_kept(5, "Lobby", lines), 1);
    assert_eq!(
        texts(&chat),
        ["before the drop", "while you were gone", "after"]
    );
}

#[test]
fn someone_the_tree_never_showed_is_written_back_to_by_the_client_they_wrote_from() {
    let mut chat = Chat::default();
    let bot = Incoming {
        sender: 9,
        who: "bot-uid".into(),
        ..incoming(
            Scope::Private("bot-uid".into()),
            "Rank Bot",
            "!help for commands",
        )
    };
    let line = chat.receive(bot, "Lobby").unwrap();
    assert_eq!(line.who, "bot-uid");
    let free = |_: u16| false;
    assert_eq!(chat.hidden_client("bot-uid", free), Some(9));
    // Nobody else's number: someone in the tree has it now.
    assert_eq!(chat.hidden_client("bot-uid", |client| client == 9), None);
    // A channel line says who wrote it too.
    let theo = Incoming {
        sender: 4,
        who: "theo-uid".into(),
        ..incoming(Scope::Channel, "Theo", "hi")
    };
    assert_eq!(chat.receive(theo, "Lobby").unwrap().who, "theo-uid");
    // Someone the tree showed who isn't in it any more has left.
    chat.present([("theo-uid".to_owned(), "Theo")]);
    chat.present([]);
    assert_eq!(chat.hidden_client("theo-uid", free), None);
    // A new connection numbers everyone again.
    chat.rejoin();
    assert_eq!(chat.hidden_client("bot-uid", free), None);
    chat.wrote("bot-uid", 12);
    assert_eq!(chat.hidden_client("bot-uid", free), Some(12));
    // Your own lines don't make you someone to write to.
    let own = Incoming {
        own: true,
        sender: 3,
        who: "me".into(),
        ..incoming(Scope::Channel, "Jan", "hello")
    };
    chat.receive(own, "Lobby");
    assert_eq!(chat.hidden_client("me", free), None);
}

#[test]
fn your_answer_to_someone_the_server_doesnt_list_joins_their_conversation() {
    let base = Instant::now();
    let bot = Scope::Private("bot-uid".into());
    let mut chat = Chat::default();
    let line = Incoming {
        sender: 9,
        who: "bot-uid".into(),
        ..incoming(bot.clone(), "Rank Bot", "!help for commands")
    };
    chat.receive(line, "Lobby");
    // The connection knows them by their number alone, and by no name.
    let echo = |number: u16, text: &str| Incoming {
        own: true,
        peer: String::new(),
        ..incoming(Scope::Private(format!("#{number}")), "Jan", text)
    };
    send(&mut chat, bot.clone(), "!help", base);
    let line = chat.receive(echo(9, "!help"), "Lobby").unwrap();
    assert_eq!((&line.scope, line.place.as_str()), (&bot, "Rank Bot"));
    assert!(!chat.overdue(base + Duration::from_secs(3), "Jan"));
    assert_eq!((chat.entries().count(), chat.peers.len()), (2, 1));

    // Someone who left before it came back never wrote here: their words say who it was.
    let theo = Scope::Private("theo-uid".into());
    chat.open(theo.clone(), "Theo");
    send(&mut chat, theo.clone(), "you there?", base);
    let line = chat.receive(echo(4, "you there?"), "Lobby").unwrap();
    assert_eq!((&line.scope, line.place.as_str()), (&theo, "Theo"));

    // Their number passes to the next to write from it.
    chat.wrote("ines-uid", 9);
    assert_eq!(chat.hidden_client("bot-uid", |_| false), None);
    assert_eq!(chat.addressee("#9", "hi"), "ines-uid");
    // One who gave no uid is filed under the number itself.
    chat.wrote("#12", 12);
    assert_eq!(chat.addressee("#12", "hi"), "#12");
}

#[test]
fn lines_are_drawn_again_when_someone_who_wrote_one_comes_or_goes() {
    let mut chat = Chat::default();
    let theo = Incoming {
        who: "theo-uid".into(),
        ..incoming(Scope::Channel, "Theo", "hi")
    };
    chat.receive(theo, "Lobby");
    chat.poke("mara-uid".into(), "Mara", true, "wake up");
    let mut drawn = |keys: &[&str]| {
        let before = chat.version;
        chat.present(keys.iter().map(|key| ((*key).to_owned(), "")));
        chat.version != before
    };
    assert!(!drawn(&["ines-uid"]), "Ines said nothing");
    assert!(drawn(&["ines-uid", "theo-uid"]));
    assert!(!drawn(&["theo-uid", "ines-uid"]), "Nobody moved");
    assert!(drawn(&["theo-uid", "mara-uid"]), "Whom you poked");
    assert!(drawn(&["mara-uid"]));
}

#[test]
fn a_conversation_goes_by_the_name_someone_has_now() {
    let mut chat = Chat::default();
    let mara = Incoming {
        who: "mara-uid".into(),
        ..incoming(Scope::Private("mara-uid".into()), "Mara", "hi")
    };
    chat.receive(mara, "Lobby");
    let there = |name| {
        [
            ("mara-uid".to_owned(), name),
            ("theo-uid".to_owned(), "Theo"),
        ]
    };
    chat.present(there("Mara"));
    let before = chat.version;
    chat.present(there("Mara | away"));
    assert_eq!(chat.peer("mara-uid").unwrap().name, "Mara | away");
    assert_ne!(chat.version, before, "its tab is drawn again");
    assert!(
        chat.peer("theo-uid").is_none(),
        "nobody gets a tab for being there"
    );
    // Their lines keep the name they were said under.
    assert_eq!(chat.entries.iter().next().unwrap().from, "Mara");
}

#[test]
fn teamspeak_links_to_people_and_channels_read_as_their_names() {
    assert_eq!(
        plain("ask [URL=client://7/l5r3Tk7NmeMVKu5Udzs+8wUVlCo=~Mara]Mara[/URL] first"),
        "ask Mara first"
    );
    assert_eq!(
        plain("meet in [URL=channelid://12]\"Raid night\"[/URL]"),
        "meet in \"Raid night\""
    );
    // Without a label, the name in the link, and never the address.
    assert_eq!(
        plain("[URL]client://7/l5r3Tk7NmeMVKu5Udzs+8wUVlCo=~Theo%20B[/URL] is here"),
        "Theo B is here"
    );
    assert_eq!(
        plain("[url=client://0/abc=~Ines][/url] joined"),
        "Ines joined"
    );
    assert_eq!(plain("[URL]channelid://3[/URL]"), "a channel");
    assert_eq!(plain("[URL=client://5/abc=][/URL]"), "someone");
    // Web links are as they were.
    assert_eq!(
        plain("[url=https://example.org]notes[/url]"),
        "notes (https://example.org)"
    );
    assert_eq!(plain("[URL]www.example.org[/URL]"), "www.example.org");
    assert_eq!(unescape("50%25 off %zz"), "50% off %zz");
}

#[test]
fn a_restart_reopens_the_tabs_that_were_open_and_the_channel_you_are_in() {
    let line = |room: u64, place: &str, text: &str| Stored {
        scope: Scope::Channel,
        kind: Kind::Message,
        own: false,
        from: "Theo".into(),
        who: String::new(),
        place: place.into(),
        room,
        text: text.into(),
        at: Local::now().timestamp() - 3600,
    };
    let history = || Loaded {
        lines: vec![
            line(1, "Lobby", "a week ago"),
            line(2, "Raid night", "last night"),
            line(3, "AFK", "brb"),
            line(4, "Games", "gg"),
        ],
        closed: vec![],
        tabs: vec![2, 3],
    };
    let mut chat = Chat::default();
    chat.enter(4, "Games");
    chat.restore(history());
    let past: Vec<_> = chat.past().map(|room| room.id).collect();
    assert_eq!(past, [2, 3], "Not the Lobby: it had no tab any more");
    assert_eq!(texts(&chat).len(), 4, "Every line is still there");
    assert_eq!(
        chat.shown(Layout::Tabs)[0].text,
        "gg",
        "The channel you're in"
    );
    // What the disk gets back: the tabs now, once, and the one you're in among them.
    assert_eq!(chat.tabs(), Some(vec![2, 3, 4]));
    assert_eq!(chat.tabs(), None);
    // Going there from one of its lines in the feed brings the Lobby's tab back.
    chat.open(Scope::Past(1), "");
    assert_eq!(chat.past().count(), 3);
    assert_eq!(chat.tabs(), Some(vec![2, 3, 4, 1]));

    // A history from before tabs were kept opens none but the channel you're in.
    let mut chat = Chat::default();
    chat.enter(4, "Games");
    chat.restore(Loaded {
        tabs: vec![],
        ..history()
    });
    assert_eq!(chat.past().count(), 0);
    chat.enter(1, "Lobby");
    assert_eq!(chat.shown(Layout::Tabs)[0].text, "a week ago");
    // Nothing is handed to the disk before the history was brought back.
    let mut fresh = Chat::default();
    fresh.enter(1, "Lobby");
    fresh.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
    assert_eq!(fresh.tabs(), None);
}

#[test]
fn the_server_welcome_shows_once_and_isnt_saved() {
    let mut chat = Chat::default();
    let words = vec![
        "Welcome to [B]Zirkumflex[/B], see [URL]https://zirkumflex.io/rules[/URL]".to_owned(),
        String::new(),
    ];
    assert!(chat.welcome("Zirkumflex", &words));
    let line = chat.entries().next().unwrap();
    assert_eq!(
        (line.scope.clone(), line.kind, line.own, line.from.as_str()),
        (Scope::Server, Kind::Notice, false, "Zirkumflex")
    );
    assert_eq!(
        line.text,
        "Welcome to Zirkumflex, see https://zirkumflex.io/rules"
    );
    assert!(!line.mention && line.who.is_empty());
    assert_eq!(
        chat.entries().count(),
        1,
        "An empty host message isn't a line"
    );
    // A connection that comes back says it again; it isn't shown twice.
    chat.rejoin();
    assert!(!chat.welcome("Zirkumflex", &words));
    assert_eq!(chat.entries().count(), 1);
    // It isn't kept on disk: the server says it again next time.
    chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
    let saved: Vec<_> = chat.unsaved().into_iter().map(|line| line.text).collect();
    assert_eq!(saved, ["restart at 4"]);
    // The host message follows the welcome.
    let mut chat = Chat::default();
    chat.welcome(
        "Zirkumflex",
        &["hi".to_owned(), "Maintenance at 6".to_owned()],
    );
    assert_eq!(texts(&chat), ["hi", "Maintenance at 6"]);
}
