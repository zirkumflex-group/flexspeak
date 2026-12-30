//! Conversations from before: grouped, brought back after a restart, and the server's welcome.

use super::chat::{INES, MARA, THEO, chat_pokes, chat_tabs, chat_talk, mara, poke_line, say};
use super::connected::{connected, member};
use crate::{App, chat};

scenes! {
    chat_history_tabs, chat_history_open, chat_grouped, chat_grouped_channels, chat_grouped_people,
    chat_grouped_private, chat_grouped_history, chat_tabs_all, chat_grouped_all, chat_feed_grouped,
    chat_feed_grouped_channels, chat_feed_grouped_people, chat_feed_grouped_channel,
    chat_feed_grouped_person, chat_feed_elsewhere, chat_many_channels, chat_many_people,
    chat_many_send_to, chat_history_unread, chat_grouped_history_unread, chat_restored,
    chat_restored_feed, chat_restored_tabs, chat_welcome, chat_welcome_feed, chat_teamspeak_links,
    chat_pokes_bbcode, chat_private_hidden, chat_line_menu_left,
}

/// Earlier in the evening you were in Raid night and AFK; what was said there stays to read.
fn chat_past(s: &mut App) {
    s.chat_options.hidden = false;
    let chat = &mut s.server_mut().chat;
    chat.enter(2, "Raid night");
    let said = |chat: &mut chat::Chat, from: &str, place: &str, text: &str, time: &str| {
        chat.add(
            chat::Scope::Channel,
            chat::Kind::Message,
            false,
            from.into(),
            place.into(),
            text,
            time.into(),
        );
    };
    said(
        chat,
        "Ines",
        "Raid night",
        "tank goes left, everyone else stacks",
        "20:12",
    );
    said(
        chat,
        "Ines",
        "Raid night",
        "wipe at 2%, again in five",
        "20:31",
    );
    chat.enter(4, "AFK");
    said(chat, "Lukas", "AFK", "brb, dinner", "20:40");
    chat.enter(1, "Lobby");
}

/// Side by side: the channels you left keep a tab after the others, fainter.
pub fn chat_history_tabs(s: &mut App) {
    connected(s);
    chat_past(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past, Ines is setting up",
        "21:05",
    );
}

/// A line said in AFK before you left it, and not yet read, waits on its tab.
pub fn chat_history_unread(s: &mut App) {
    chat_history_tabs(s);
    let chat = &mut s.server_mut().chat;
    chat.close_past(2);
    chat.mark_unread(&chat::Scope::Past(4));
}

/// Grouped, the channel group counts what waits in the channels you left, and their rows in
/// its list say where.
pub fn chat_grouped_history_unread(s: &mut App) {
    chat_grouped(s);
    let chat = &mut s.server_mut().chat;
    chat.mark_unread(&chat::Scope::Past(2));
    chat.mark_unread(&chat::Scope::Past(2));
    s.ui.chat_lists[0].pinned = true;
}

/// A left channel's tab open: fainter, closable, and the message box offers to join again.
pub fn chat_history_open(s: &mut App) {
    chat_history_tabs(s);
    s.server_mut().chat.open(chat::Scope::Past(2), "");
}

/// Tabs grouped by kind: channels, the server, people.
pub fn chat_grouped(s: &mut App) {
    connected(s);
    chat_past(s);
    chat_talk(s);
    s.chat_options.tab_bar = chat::TabBar::Grouped;
}

/// Pointing at the channel group lists the channel you're in and the ones you left.
pub fn chat_grouped_channels(s: &mut App) {
    chat_grouped(s);
    s.ui.chat_lists[0].pinned = true;
}

pub fn chat_grouped_people(s: &mut App) {
    chat_grouped(s);
    s.ui.chat_lists[1].pinned = true;
}

/// A private conversation open in the grouped bar: the people group carries its name.
pub fn chat_grouped_private(s: &mut App) {
    chat_grouped(s);
    s.server_mut().chat.open(mara(), MARA.1);
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

pub fn chat_grouped_history(s: &mut App) {
    chat_grouped(s);
    s.server_mut().chat.open(chat::Scope::Past(2), "");
}

/// Tabs on its All tab: every conversation together, tagged, and the message box chooses
/// where it sends.
pub fn chat_tabs_all(s: &mut App) {
    connected(s);
    chat_past(s);
    chat_talk(s);
    s.server_mut().chat.everything = true;
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

pub fn chat_grouped_all(s: &mut App) {
    chat_tabs_all(s);
    s.chat_options.tab_bar = chat::TabBar::Grouped;
}

/// One Feed with its chips grouped: Channels and People list what they hold.
pub fn chat_feed_grouped(s: &mut App) {
    chat_grouped(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

pub fn chat_feed_grouped_channels(s: &mut App) {
    chat_feed_grouped(s);
    s.ui.chat_lists[0].pinned = true;
}

pub fn chat_feed_grouped_people(s: &mut App) {
    chat_feed_grouped(s);
    s.ui.chat_lists[1].pinned = true;
}

/// The feed narrowed to a channel you left: its chip carries the name.
pub fn chat_feed_grouped_channel(s: &mut App) {
    chat_feed_grouped(s);
    s.server_mut().chat.narrow(chat::Scope::Past(2));
}

/// Narrowed to one person: the message box follows.
pub fn chat_feed_grouped_person(s: &mut App) {
    chat_feed_grouped(s);
    s.server_mut().chat.narrow(mara());
}

/// Narrowed to Mara with a message to the channel begun: it stays the channel's, which the box
/// then names, and what Ines wrote meanwhile still counts on the chip.
pub fn chat_feed_elsewhere(s: &mut App) {
    chat_feed_grouped(s);
    let chat = &mut s.server_mut().chat;
    chat.draft = "one more round after this?".into();
    chat.narrow(mara());
    chat.mark_unread(&chat::Scope::Private(INES.0.into()));
    s.sync_fields();
}

/// Whom you wrote with over the weeks.
const WROTE_WITH: [&str; 12] = [
    "Lukas", "Nora", "Felix", "Sofia", "Emil", "Lea", "Anton", "Clara", "Oskar", "Frieda", "Paul",
    "Henrik",
];

/// After weeks in the grouped bar: a dozen more channels you have been in, and as many people
/// you wrote with, most of them offline.
fn chat_many(s: &mut App) {
    chat_grouped(s);
    let rooms = [
        "Valorant 1",
        "Valorant 2",
        "Rocket League",
        "Movie night",
        "Music",
        "Support",
        "Factorio",
        "Minecraft",
        "Late shift",
        "Board games",
        "Trackmania",
        "Waiting room for the tournament",
    ];
    for (room, name) in (20..).zip(rooms) {
        s.server_mut().chat.enter(room, name);
        say(
            s,
            chat::Scope::Channel,
            false,
            "Ines",
            name,
            "hi all",
            "20:50",
        );
    }
    s.server_mut().chat.enter(1, "Lobby");
    for (n, name) in (20..).zip(WROTE_WITH) {
        let scope = chat::Scope::Private(format!("uid-{n}"));
        say(s, scope, false, name, name, "see you later", "20:55");
    }
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

/// More rows than the window has room for: the list ends above its edge, and scrolls.
pub fn chat_many_channels(s: &mut App) {
    chat_many(s);
    s.ui.chat_lists[0].pinned = true;
}

pub fn chat_many_people(s: &mut App) {
    chat_many(s);
    s.ui.chat_lists[1].pinned = true;
}

/// The message box's own list grows upwards, and ends under the window's top edge. It has only
/// who can get a message: all of them but the last are here.
pub fn chat_many_send_to(s: &mut App) {
    chat_many(s);
    let here = (20..).zip(&WROTE_WITH[..WROTE_WITH.len() - 1]);
    let here = here.map(|(id, name)| member(id, name, false, true));
    if let Some(channel) = s.server_mut().state.channels.last_mut() {
        channel.members.extend(here);
    }
    s.chat_options.layout = chat::Layout::Feed;
    s.ui.chat_lists[2].pinned = true;
}

/// After a restart: yesterday's conversations are back from the history, a line between the
/// days, and today's follow.
pub fn chat_restored(s: &mut App) {
    use crate::chat_store::{Loaded, Stored};
    connected(s);
    s.chat_options.hidden = false;
    // Yesterday evening by this computer's clock, whatever today is.
    let midnight = crate::clock::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp());
    let line = |scope: chat::Scope, from: &str, place: &str, text: &str, before: i64| Stored {
        room: if scope == chat::Scope::Channel { 1 } else { 0 },
        scope,
        kind: chat::Kind::Message,
        own: from == "Jan",
        from: from.into(),
        who: writer(from),
        place: place.into(),
        text: text.into(),
        at: midnight - before * 60,
    };
    s.server_mut().chat.restore(Loaded {
        lines: vec![
            line(
                chat::Scope::Channel,
                "Theo",
                "Lobby",
                "same time tomorrow?",
                228,
            ),
            line(
                chat::Scope::Channel,
                "Mara",
                "Lobby",
                "yes, eight sharp",
                226,
            ),
            line(mara(), "Mara", "Mara", "bring the spare key tomorrow", 220),
            line(chat::Scope::Channel, "Jan", "Lobby", "see you then", 219),
        ],
        closed: Vec::new(),
        tabs: vec![1],
    });
    s.server_mut().chat.enter(1, "Lobby");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past",
        "21:05",
    );
}

pub fn chat_restored_feed(s: &mut App) {
    chat_restored(s);
    s.chat_options.layout = chat::Layout::Feed;
}

/// The key someone in the scenes' tree writes under, as their lines keep it.
pub fn writer(name: &str) -> String {
    [MARA, THEO, INES]
        .iter()
        .find(|(_, person)| *person == name)
        .map_or_else(String::new, |(key, _)| (*key).to_owned())
}

/// Midnight today by this computer's clock, in Unix seconds, for history from last night.
fn last_midnight() -> i64 {
    crate::clock::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|time| time.and_local_timezone(chrono::Local).single())
        .map_or(0, |time| time.timestamp())
}

/// After a restart, back in the Lobby: Raid night's tab was open when Flexspeak closed, so it
/// comes back; AFK's had been closed long before, so its lines wait in the history without one.
pub fn chat_restored_tabs(s: &mut App) {
    use crate::chat_store::{Loaded, Stored};
    connected(s);
    s.chat_options.hidden = false;
    let midnight = last_midnight();
    let line = |room: u64, place: &str, from: &str, text: &str, before: i64| Stored {
        scope: chat::Scope::Channel,
        kind: chat::Kind::Message,
        own: false,
        from: from.into(),
        who: writer(from),
        place: place.into(),
        room,
        text: text.into(),
        at: midnight - before * 60,
    };
    let chat = &mut s.server_mut().chat;
    chat.enter(1, "Lobby");
    chat.restore(Loaded {
        lines: vec![
            line(4, "AFK", "Lukas", "brb, dinner", 300),
            line(2, "Raid night", "Ines", "wipe at 2%, again tomorrow", 240),
            line(1, "Lobby", "Theo", "same time tomorrow?", 228),
            line(1, "Lobby", "Mara", "yes, eight sharp", 226),
        ],
        closed: Vec::new(),
        tabs: vec![1, 2],
    });
}

/// What the server says to everyone who connects, at the top of its tab: a globe for its face,
/// its name, then its welcome message and its host message, each with its link.
pub fn chat_welcome(s: &mut App) {
    connected(s);
    // As the connection hands them over and `Chat::welcome` adds them, at a fixed time.
    for text in [
        "Welcome to [b]Zirkumflex[/b]! House rules and the raid calendar: [URL]https://zirkumflex.io/rules[/URL]",
        "Maintenance on Sunday from 03:00 to 05:00.",
    ] {
        s.server_mut().chat.add(
            chat::Scope::Server,
            chat::Kind::Notice,
            false,
            "Zirkumflex".into(),
            String::new(),
            text,
            "20:57".into(),
        );
    }
    chat_talk(s);
    s.server_mut().chat.open(chat::Scope::Server, "");
}

/// In the feed it is the first line, tagged Server.
pub fn chat_welcome_feed(s: &mut App) {
    chat_welcome(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.open(chat::Scope::Channel, "");
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// TeamSpeak's own links to a person and to a channel read as their names; a web address next
/// to them is still a link.
pub fn chat_teamspeak_links(s: &mut App) {
    chat_tabs(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "[URL=client://2/bWFyYQ==~Mara]Mara[/URL] is in [URL=channelid://2]Raid night[/URL] already",
        "21:08",
    );
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "ask [URL]client://4/aW5lcw==~Ines%20B[/URL] for the notes: [URL]https://notes.zirkumflex.io/vault[/URL]",
        "21:09",
    );
}

/// A poke whose note has BBCode in it: its words, in italics, with the address a link.
pub fn chat_pokes_bbcode(s: &mut App) {
    chat_pokes(s);
    poke_line(
        s,
        false,
        MARA,
        "[b]raid[/b] starts now: [URL]https://raid.zirkumflex.io/tonight[/URL]",
        "21:11",
    );
    s.server_mut().chat.open(mara(), MARA.1);
}

/// A server query bot the tree doesn't show wrote to you: its tab can be written back to.
pub fn chat_private_hidden(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let bot = chat::Scope::Private("uid-41".into());
    say(
        s,
        bot.clone(),
        false,
        "Rank Bot",
        "Rank Bot",
        "You reached [b]Veteran[/b]. Reply !rank to see your progress.",
        "21:02",
    );
    let chat = &mut s.server_mut().chat;
    chat.wrote("uid-41", 41);
    chat.open(bot, "Rank Bot");
}

/// Right-clicking a line by someone who has left, whose name someone else has taken since:
/// there is nobody to write to, so the menu only copies.
pub fn chat_line_menu_left(s: &mut App) {
    chat_tabs(s);
    let line = s.server_mut().chat.add(
        chat::Scope::Channel,
        chat::Kind::Message,
        false,
        MARA.1.into(),
        "Lobby".into(),
        "route is on www.example.org/raid",
        "21:10".into(),
    );
    // An earlier Mara, not the one in the tree now.
    line.who = "uid-9".into();
    let id = line.id;
    s.ui.chat_line_menu = Some((id, rune::PointerPress { x: 900.0, y: 420.0 }));
}
