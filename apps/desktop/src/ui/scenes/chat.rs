//! The chat: what is said, how it is laid out, and what waits in it while it is folded away.

use std::time::{Duration, Instant};

use super::cans::stocked;
use super::chat_files::{attach, file_line};
use super::chat_history::chat_grouped;
use super::connected::connected;
use super::evening::evening_quiet;
use super::multiview::multiview_four;
use super::servers::four_servers;
use super::watching::watching_solo;
use crate::{App, SettingsPage, chat, client};

scenes! {
    chat_tabs, chat_tabs_private, chat_new_messages, chat_search, chat_search_empty,
    chat_search_none, chat_earlier, chat_line_menu, chat_composer_lines, chat_composer_limit,
    chat_composer_cut, chat_unsent, chat_unsent_feed, chat_feed, chat_feed_private,
    chat_feed_target, chat_empty, chat_offline, chat_tabs_stream, chat_feed_stream, chat_hidden,
    chat_hidden_message, chat_hidden_private, chat_hidden_settings, chat_hidden_settings_file,
    chat_hidden_fullscreen, chat_hidden_collection, chat_fullscreen, chat_fullscreen_files,
    chat_streams, chat_fullscreen_streams, chat_stage_empty, chat_collection,
    chat_collection_waiting, chat_pokes_tabs, chat_pokes_feed, chat_poke_menu, chat_servers,
    chat_new_line, chat_found, chat_moved, chat_mention, chat_mention_feed, chat_drafts,
    chat_grouped_drafts,
}

/// A line of chat at a fixed time, so previews don't change with the clock. Someone the tree
/// shows keeps their line, as a received one does.
pub fn say(
    s: &mut App,
    scope: chat::Scope,
    own: bool,
    from: &str,
    place: &str,
    text: &str,
    time: &str,
) -> chat::Entry {
    let who = s
        .server()
        .state
        .channels
        .iter()
        .flat_map(|channel| &channel.members)
        .find(|member| !own && member.name == from)
        .map_or_else(String::new, |member| {
            client::chat_key(&member.uid, member.id)
        });
    let line = s.server_mut().chat.add(
        scope,
        chat::Kind::Message,
        own,
        from.into(),
        place.into(),
        text,
        time.into(),
    );
    line.who = who;
    line.clone()
}

pub fn poke_line(s: &mut App, own: bool, peer: (&str, &str), text: &str, time: &str) {
    s.server_mut().chat.add(
        chat::Scope::Private(peer.0.into()),
        chat::Kind::Poke,
        own,
        if own { "You" } else { peer.1 }.into(),
        peer.1.into(),
        text,
        time.into(),
    );
}

pub const MARA: (&str, &str) = ("uid-2", "Mara");

pub const THEO: (&str, &str) = ("uid-3", "Theo");

pub const INES: (&str, &str) = ("uid-4", "Ines");

pub fn mara() -> chat::Scope {
    chat::Scope::Private(MARA.0.into())
}

/// An evening in the Lobby: channel talk, a server note, and Mara writing privately, unread.
pub fn chat_talk(s: &mut App) {
    s.chat_options.hidden = false;
    use chat::Scope;
    say(
        s,
        Scope::Server,
        false,
        "Lukas",
        "",
        "Server restarts at 4 for the update",
        "20:58",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "back, had to restart my router",
        "21:04",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Mara",
        "Lobby",
        "we start the raid at half past, Ines is setting up",
        "21:05",
    );
    say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "psst, can you bring the spare key for the vault run?",
        "21:06",
    );
    say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "and don't tell Theo yet",
        "21:06",
    );
    say(
        s,
        Scope::Channel,
        true,
        "Jan",
        "Lobby",
        "I'll join after this match",
        "21:06",
    );
    say(
        s,
        Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "can someone share the boss notes again? https://notes.zirkumflex.io/vault",
        "21:07",
    );
    let chat = &mut s.server_mut().chat;
    chat.open(Scope::Private(INES.0.into()), INES.1);
    chat.open(Scope::Channel, "");
    chat.mark_unread(&mara());
    chat.mark_unread(&mara());
}

pub fn chat_tabs(s: &mut App) {
    connected(s);
    chat_talk(s);
}

/// The private tab open: its underline, audience line and close button are violet's.
pub fn chat_tabs_private(s: &mut App) {
    chat_tabs(s);
    say(
        s,
        mara(),
        true,
        "Jan",
        "Mara",
        "haha ok, I'll grab it before we start",
        "21:08",
    );
    s.server_mut().chat.open(mara(), MARA.1);
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
    s.server_mut().chat.draft = "on my way".into();
    s.sync_fields();
}

/// The search just opened: its field stands in for the tabs, over the conversation.
pub fn chat_search_empty(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.searching = true;
    s.ui.chat_search.focused = true;
}

/// What a search found, from every conversation, each tagged with where it was said.
pub fn chat_search(s: &mut App) {
    chat_search_empty(s);
    s.server_mut().chat.query = "raid".into();
    for (scope, own, from, text) in [
        (mara(), true, "Jan", "is the raid still on for Friday?"),
        (mara(), false, "Mara", "yes, same raid group as last week"),
        (chat::Scope::Server, false, "Lukas", "Raid night moves up"),
    ] {
        say(s, scope, own, from, "Mara", text, "21:09");
    }
    s.sync_fields();
}

pub fn chat_search_none(s: &mut App) {
    chat_search_empty(s);
    s.server_mut().chat.query = "dentist".into();
    s.sync_fields();
}

/// A conversation longer than the column draws at once, read back to the oldest line it shows,
/// where the ones before that can be asked for.
pub fn chat_earlier(s: &mut App) {
    chat_tabs(s);
    for n in 1..=700 {
        say(
            s,
            chat::Scope::Channel,
            n % 5 == 0,
            if n % 5 == 0 { "Jan" } else { "Theo" },
            "Lobby",
            &format!("pull {n}"),
            "21:10",
        );
    }
    let shown = s.server().chat.shown(chat::Layout::Tabs);
    s.ui.chat_reveal = Some(shown[shown.len() - super::super::CHAT_LINES + 1].id);
}

/// Read back while three lines came in: they wait under a control that jumps to them.
pub fn chat_new_messages(s: &mut App) {
    chat_tabs(s);
    s.ui.chat_back = true;
    for _ in 0..3 {
        s.server_mut().chat.mark_unread(&chat::Scope::Channel);
    }
}

/// Right-clicking someone's line that holds a link.
pub fn chat_line_menu(s: &mut App) {
    chat_tabs(s);
    let entry = say(
        s,
        chat::Scope::Channel,
        false,
        MARA.1,
        "Lobby",
        "route is on www.example.org/raid",
        "21:10",
    );
    s.ui.chat_line_menu = Some((entry.id, rune::PointerPress { x: 900.0, y: 420.0 }));
}

/// A draft of three lines: the box grows with it.
pub fn chat_composer_lines(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.draft = "pull order:\n1. tank pulls left\n2. we burn the adds".into();
    s.ui.chat_input.focused = true;
    s.sync_fields();
}

/// Near the limit, the box counts the bytes left.
pub fn chat_composer_limit(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.draft = "notes ".repeat(160);
    s.sync_fields();
}

/// A paste that didn't fit was cut, and the box says so.
pub fn chat_composer_cut(s: &mut App) {
    chat_tabs(s);
    let chat = &mut s.server_mut().chat;
    chat.draft = "log ".repeat(256);
    chat.draft_cut = true;
    s.sync_fields();
}

/// A line of yours the server turned away.
fn unsent(s: &mut App, scope: chat::Scope, place: &str, text: &str, time: &str) {
    s.server_mut().chat.add(
        scope,
        chat::Kind::Unsent,
        true,
        "Jan".into(),
        place.into(),
        text,
        time.into(),
    );
}

/// Turned away while the next one was being written, a line stays where it was said, marked, and
/// can be sent again.
pub fn chat_unsent(s: &mut App) {
    chat_tabs(s);
    unsent(
        s,
        chat::Scope::Channel,
        "Lobby",
        "tank goes left, everyone else stacks behind Ines",
        "21:08",
    );
    s.server_mut().chat.draft = "and bring potions".into();
    s.ui.chat_input.focused = true;
    s.sync_fields();
}

/// In the feed: one to Mara, and one to someone who has left since, which can't go again.
pub fn chat_unsent_feed(s: &mut App) {
    chat_tabs(s);
    s.chat_options.layout = chat::Layout::Feed;
    unsent(s, mara(), MARA.1, "I have the spare key", "21:08");
    let nora = chat::Scope::Private("uid-9".into());
    unsent(s, nora, "Nora", "see you tomorrow then", "21:09");
    s.server_mut().chat.draft = "one more pull?".into();
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
    s.sync_fields();
}

pub fn chat_feed(s: &mut App) {
    chat_tabs(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// A line that names you: an accent wash behind it, and your name in the accent.
pub fn chat_mention(s: &mut App) {
    connected(s);
    s.server_mut().chat.set_me("Jan");
    chat_talk(s);
    say(
        s,
        chat::Scope::Channel,
        false,
        "Ines",
        "Lobby",
        "jan, can you take the left side tonight?",
        "21:08",
    );
}

pub fn chat_mention_feed(s: &mut App) {
    chat_mention(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// Text written to the server and left there waits on its tab, which shows a pencil.
pub fn chat_drafts(s: &mut App) {
    chat_tabs(s);
    leave_draft(s, chat::Scope::Server, "", "can we do 5 instead?");
}

/// Grouped, the pencil is on the server's tab and on the person's row in the list of people.
pub fn chat_grouped_drafts(s: &mut App) {
    chat_grouped(s);
    leave_draft(s, chat::Scope::Server, "", "can we do 5 instead?");
    let ines = chat::Scope::Private(INES.0.into());
    leave_draft(s, ines, INES.1, "sure, after this round");
    s.ui.chat_lists[1].pinned = true;
}

/// Writes `text` to a conversation and goes back to the channel without sending it.
pub fn leave_draft(s: &mut App, scope: chat::Scope, name: &str, text: &str) {
    let chat = &mut s.server_mut().chat;
    chat.open(scope, name);
    chat.draft = text.into();
    chat.open(chat::Scope::Channel, "");
    s.sync_fields();
}

/// The feed narrowed to private messages: the message box turns to who wrote last.
pub fn chat_feed_private(s: &mut App) {
    chat_feed(s);
    s.server_mut().chat.show_kind(chat::Filter::Private);
}

/// The feed's message box pointed at Mara, with the list of places open.
pub fn chat_feed_target(s: &mut App) {
    chat_feed(s);
    s.server_mut().chat.open(mara(), MARA.1);
    s.ui.chat_lists[2].pinned = true;
}

pub fn chat_empty(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
}

/// A private conversation with someone who has left: the message box says so and is locked.
pub fn chat_offline(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    let nora = chat::Scope::Private("uid-9".into());
    say(
        s,
        nora.clone(),
        false,
        "Nora",
        "Nora",
        "gotta go, see you tomorrow",
        "20:31",
    );
    s.server_mut().chat.open(nora, "Nora");
}

pub fn chat_tabs_stream(s: &mut App) {
    watching_solo(s);
    chat_talk(s);
}

pub fn chat_feed_stream(s: &mut App) {
    chat_tabs_stream(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// The chat folded away, nothing waiting.
pub fn chat_hidden(s: &mut App) {
    chat_tabs_stream(s);
    s.chat_options.hidden = true;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

pub fn chat_toast(s: &mut App, entry: chat::Entry) {
    s.server_mut().chat.mark_unread(&entry.scope);
    s.ui.chat_toast = Some(super::super::ChatToast {
        entry,
        until: Instant::now() + Duration::from_secs(3600),
    });
}

/// A channel message while folded: it shows on the stage's corner, where the chat opens.
pub fn chat_hidden_message(s: &mut App) {
    chat_hidden(s);
    let entry = say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "anyone up for one more round after the raid?",
        "21:12",
    );
    chat_toast(s, entry);
}

/// A private one, in its violet edge, with Mara marked in the tree.
pub fn chat_hidden_private(s: &mut App) {
    chat_hidden(s);
    let entry = say(
        s,
        mara(),
        false,
        "Mara",
        "Mara",
        "you coming? we're about to pull",
        "21:12",
    );
    chat_toast(s, entry);
}

/// Settings covers the stage, so a message that arrives then is a notice card.
pub fn chat_hidden_settings(s: &mut App) {
    chat_hidden_private(s);
    s.settings_page = Some(SettingsPage::Notifications);
}

/// A file sent then is named on the card, not spelled out with its link.
pub fn chat_hidden_settings_file(s: &mut App) {
    chat_hidden(s);
    file_line(s, "Mara", "raid-notes-week-49.pdf", 2_400_000, "21:12", 1);
    if let Some(entry) = s.server().chat.entries().last().cloned() {
        chat_toast(s, entry);
    }
    s.settings_page = Some(SettingsPage::Notifications);
}

/// The same over a full-screen picture.
pub fn chat_hidden_fullscreen(s: &mut App) {
    chat_hidden_private(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// The collection takes the stream's place, and a message shows over its corner.
pub fn chat_hidden_collection(s: &mut App) {
    chat_hidden_private(s);
    stocked(s);
    // Stocking starts from the saved defaults.
    s.chat_options.hidden = true;
}

/// Full screen with the chat open over the picture's corner.
pub fn chat_fullscreen(s: &mut App) {
    chat_tabs_stream(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.chat_input.focused = true;
}

/// A file, an opened card and the server's own words in the talk, and a file waiting in the
/// message box.
pub fn chat_fullscreen_files(s: &mut App) {
    chat_fullscreen(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.server_mut().chat.add(
        chat::Scope::Server,
        chat::Kind::Notice,
        false,
        "Zirkumflex".into(),
        String::new(),
        "Maintenance on Sunday from 03:00 to 05:00.",
        "21:10".into(),
    );
    file_line(s, "Mara", "raid-notes-week-49.pdf", 2_400_000, "21:12", 1);
    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 487,
    };
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        &card.announcement(),
        "21:13",
    );
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
    s.server_mut().files_ready = true;
    attach(s, "boss-timers.zip", 18_200_000);
}

/// Several streams, which keep the chat's button among the stage's tools.
pub fn chat_streams(s: &mut App) {
    multiview_four(s);
    chat_talk(s);
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

pub fn chat_fullscreen_streams(s: &mut App) {
    chat_streams(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.chat_input.focused = true;
}

/// The chat open with nobody streaming: the words stay clear of it.
pub fn chat_stage_empty(s: &mut App) {
    evening_quiet(s);
    s.chat_options.hidden = false;
}

/// The chat open over the collection.
pub fn chat_collection(s: &mut App) {
    chat_tabs_stream(s);
    stocked(s);
    s.chat_options.hidden = false;
}

/// Folded there, its button shows once something waits.
pub fn chat_collection_waiting(s: &mut App) {
    chat_hidden_collection(s);
    s.ui.chat_toast = None;
}

pub fn chat_pokes(s: &mut App) {
    connected(s);
    s.chat_options.hidden = false;
    poke_line(s, false, MARA, "you there? raid soon", "20:41");
    say(
        s,
        mara(),
        true,
        "Jan",
        "Mara",
        "sorry, was making food, joining in 5",
        "20:43",
    );
    poke_line(s, true, MARA, "", "20:58");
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
        mara(),
        false,
        "Mara",
        "Mara",
        "psst, can you bring the spare key for the vault run?",
        "21:06",
    );
    poke_line(s, true, THEO, "", "21:07");
    say(
        s,
        chat::Scope::Channel,
        false,
        "Theo",
        "Lobby",
        "what",
        "21:07",
    );
    poke_line(s, false, MARA, "come to Raid night pls", "21:09");
}

/// Pokes sit in the private tab with that person, both ways, faded.
pub fn chat_pokes_tabs(s: &mut App) {
    chat_pokes(s);
    s.server_mut().chat.open(mara(), MARA.1);
}

/// In the feed they sit where they happened.
pub fn chat_pokes_feed(s: &mut App) {
    chat_pokes(s);
    s.chat_options.layout = chat::Layout::Feed;
}

/// Right-clicking a poke: write to Mara, poke her back, or copy the note.
pub fn chat_poke_menu(s: &mut App) {
    chat_pokes_tabs(s);
    let poke = s
        .server()
        .chat
        .entries()
        .find(|entry| entry.kind == chat::Kind::Poke && !entry.own)
        .map(|entry| entry.id);
    // As far down as the smallest window goes.
    let at = rune::PointerPress { x: 900.0, y: 548.0 };
    s.ui.chat_line_menu = poke.map(|id| (id, at));
}

/// Back at the window: a line says where what came meanwhile starts.
pub fn chat_new_line(s: &mut App) {
    chat_tabs(s);
    for (from, text, time) in [
        ("Theo", "pulling in five", "21:31"),
        ("Theo", "anyone got spare flasks?", "21:32"),
        ("Mara", "two, on my way", "21:34"),
    ] {
        say(s, chat::Scope::Channel, false, from, "Lobby", text, time);
        s.server_mut().chat.mark_unread(&chat::Scope::Channel);
    }
    s.server_mut().chat.mark_seen(chat::Layout::Tabs);
}

/// Show in the search led to a line, which is marked for a moment.
pub fn chat_found(s: &mut App) {
    chat_tabs(s);
    let shown = s.server().chat.shown(chat::Layout::Tabs);
    s.ui.chat_found = shown.iter().rev().nth(1).map(|entry| entry.id);
}

/// Half written in the Lobby, and moved to another channel since: the box says who gets it now.
pub fn chat_moved(s: &mut App) {
    chat_tabs(s);
    s.server_mut().chat.enter(1, "Lobby");
    s.server_mut().chat.begin();
    s.server_mut().chat.draft = "somebody bring the".into();
    let mut state = s.server().state.clone();
    state.current = state
        .channels
        .iter()
        .find(|channel| channel.id == 2)
        .cloned();
    s.server_mut().state = state;
    s.server_mut().chat.enter(2, "Raid night");
    s.sync_fields();
}

/// Private messages waiting on a server that isn't on screen mark its tile on the rail.
pub fn chat_servers(s: &mut App) {
    s.chat_options.hidden = false;
    four_servers(s);
    if let Some(other) = s
        .sessions
        .iter_mut()
        .find(|session| Some(session.id) != s.active)
    {
        let scope = chat::Scope::Private("uid-7".into());
        other.chat.mark_unread(&scope);
        other.chat.mark_unread(&scope);
        other.chat.mark_unread(&scope);
    }
}
