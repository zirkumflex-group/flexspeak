//! The large chat (`crate::large_chat`): a server without streams, where the conversation has the
//! stage's place and the channels' edge can be dragged.

use super::chat::{MARA, chat_search, chat_talk, poke_line, say};
use super::chat_files::chat_file_cards;
use super::chat_history::{chat_grouped, chat_history_tabs};
use super::connected::connected;
use super::lyl;
use super::settings_pages::settings_at;
use crate::chat::{Layout, Scope, TabBar};
use crate::{App, SettingsPage, settings};

scenes! {
    settings_large_chat, settings_large_chat_none, large_chat, large_chat_feed, large_chat_tabs,
    large_chat_search, large_chat_files, large_chat_sending, large_chat_empty, large_chat_lyl,
    large_chat_wide_side, large_chat_dragging, large_chat_live, large_chat_live_two,
    large_chat_watching,
}

/// Switches it on for the server on screen, which is saved for that.
fn on(s: &mut App) {
    let address = s.server().address.clone();
    if s.saved_at(&address).is_none() {
        s.servers.push(settings::Server::new(address.clone()));
    }
    let here = |server: &&mut settings::Server| server.address == address;
    for server in s.servers.iter_mut().filter(here) {
        server.large_chat = true;
    }
    if !s.server().streaming.active() {
        s.server_mut().streaming.reset();
    }
    super::tree::server_log_lines(s);
    // Folding the chat of the other servers away does nothing to this one.
    s.chat_options.hidden = true;
}

/// An evening's talk in the channel you are in.
fn evening_talk(s: &mut App, room: &str, [one, two, three]: [&str; 3]) {
    for (from, text, time) in [
        (one, "anyone up for a round later?", "20:31"),
        (two, "after dinner, give me an hour", "20:33"),
        (
            two,
            "and somebody has to explain the new map to me, I only ever find the wrong exit",
            "20:33",
        ),
        (
            three,
            "it's not that bad once you know the two bridges",
            "20:40",
        ),
        (
            three,
            "there is a good write-up with pictures of every room: https://notes.zirkumflex.io/vault",
            "20:41",
        ),
        ("Jan", "thanks, reading it now", "20:46"),
        ("Jan", "ok the bridges make sense", "20:52"),
        (one, "we meet here at half past nine then", "21:02"),
        (
            one,
            "bring the long rope, two medkits and somebody who can open the heavy door at the end. \
             Last time we stood in front of it for ten minutes and then went home with nothing.",
            "21:03",
        ),
        (two, "I have both", "21:05"),
        (three, "door is mine", "21:05"),
        ("Jan", "perfect, back at half past", "21:08"),
    ] {
        say(s, Scope::Channel, from == "Jan", from, room, text, time);
    }
}

pub fn large_chat(s: &mut App) {
    connected(s);
    evening_talk(s, "Lobby", ["Mara", "Theo", "Ines"]);
    on(s);
}

/// Every conversation in one history: each line says where it went, private ones are tinted, and
/// pokes are among them.
pub fn large_chat_feed(s: &mut App) {
    chat_grouped(s);
    s.server_mut().chat.set_me("Jan");
    poke_line(s, false, MARA, "come to Raid night pls", "21:08");
    let ask = "jan, can you take the left side tonight?";
    say(s, Scope::Channel, false, "Ines", "Lobby", ask, "21:09");
    s.chat_options.layout = Layout::Feed;
    s.server_mut().chat.mark_seen(Layout::Feed);
    on(s);
}

/// Several conversations, whose tabs have the room for their names.
pub fn large_chat_tabs(s: &mut App) {
    chat_history_tabs(s);
    s.chat_options.tab_bar = TabBar::Scroll;
    on(s);
}

pub fn large_chat_search(s: &mut App) {
    chat_search(s);
    on(s);
}

/// A picture and some code, whose cards stay as large as they are in the panel.
pub fn large_chat_files(s: &mut App) {
    chat_file_cards(s);
    on(s);
}

/// Files on their way, over the message box.
pub fn large_chat_sending(s: &mut App) {
    super::chat_files::chat_files(s);
    on(s);
}

pub fn large_chat_empty(s: &mut App) {
    connected(s);
    on(s);
}

/// On LiveYourLife, whose servers have no streams at all.
pub fn large_chat_lyl(s: &mut App) {
    lyl::lyl_busy(s);
    evening_talk(s, "Talk", ["Lena", "Theo", "Noor"]);
    on(s);
}

/// The channels' edge dragged as far to the right as somebody with long names wants it.
pub fn large_chat_wide_side(s: &mut App) {
    large_chat_lyl(s);
    s.sidebar_width = Some(330);
}

/// The same, while it is held.
pub fn large_chat_dragging(s: &mut App) {
    large_chat(s);
    s.sidebar_width = Some(280);
    s.ui.side_before = Some(None);
}

/// Somebody shares their screen there all the same.
pub fn large_chat_live(s: &mut App) {
    large_chat(s);
    share(s, &[(2, "Mara")]);
}

/// And two at once.
pub fn large_chat_live_two(s: &mut App) {
    large_chat(s);
    share(s, &[(2, "Mara"), (3, "Theo")]);
}

fn share(s: &mut App, people: &[(u16, &str)]) {
    let streams = people
        .iter()
        .map(|&(publisher, name)| crate::streaming::StreamInfo {
            id: format!("s{publisher}"),
            publisher,
            name: format!("{name}’s screen"),
            viewers: 0,
            has_audio: true,
            server_relayed: false,
        });
    let streams: Vec<_> = streams.collect();
    let streaming = &mut s.server_mut().streaming;
    streaming.streamers.extend(people.iter().map(|&(id, _)| id));
    streaming.catalog = streams;
}

/// One of them watched: the stage as it is on any server, with the chat over its corner.
pub fn large_chat_watching(s: &mut App) {
    super::watching::watching_solo(s);
    chat_talk(s);
    on(s);
    s.chat_options.hidden = false;
}

/// Settings > Extras with the servers' switches, one of them on.
pub fn settings_large_chat(s: &mut App) {
    super::people::settings_extras(s);
    let last = s.servers.len() - 1;
    s.servers[last].large_chat = true;
}

/// Without a saved server there is nothing to switch on yet.
pub fn settings_large_chat_none(s: &mut App) {
    settings_at(s, SettingsPage::Extras);
    s.servers.clear();
}
