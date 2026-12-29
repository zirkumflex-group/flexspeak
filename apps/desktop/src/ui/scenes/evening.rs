//! An evening among friends, with streams to watch and shares of your own: the whole window busy.

use std::sync::LazyLock;

use super::chat::{chat_toast, mara, say};
use super::connected::{add_session, member};
use super::servers::another_server;
use super::sharing::{add_share, first_share, live_share, share_sources, sharing, sharing_two};
use super::tree::server_log_lines;
use super::watching::watching_solo_wide;
use crate::{App, chat, client, settings};

/// A usual evening, for the frame around the picture: one server whose channels are mostly empty,
/// your share running while you watch a friend's, caffeine beside names, and the log and the chat
/// folded away. Render at `--size 2560x1440 --scale 1` as well as at the usual size.
pub fn evening(s: &mut App) {
    watching_solo_wide(s);
    s.chat_options.layout = chat::Layout::Feed;
    s.chat_options.tab_bar = chat::TabBar::Grouped;
    server_log_lines(s);
    s.log_pane.collapsed = true;
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.push(crate::monster::Can {
        id: 1,
        flavour: "ultra-white".into(),
        at: now - 7 * 3600,
        rarity: crate::monster::Rarity::Common,
        seed: 0,
    });
    s.levels.set("uid-2", vec![now - 9 * 3600]);
    let place = |id, name: &str, members| client::Channel {
        id,
        name: name.into(),
        members,
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let own = place(
        2,
        "Night shift",
        vec![
            member(1, "Jan", true, false),
            member(2, "Mara", false, false),
            member(3, "Jukebox | Late night radio", false, false),
        ],
    );
    s.server_mut().state.channels = vec![
        place(1, "Lobby", vec![member(4, "Ines", false, true)]),
        own.clone(),
        place(3, "Gym", Vec::new()),
        place(4, "Reading room", Vec::new()),
        place(5, "Music", Vec::new()),
        place(6, "AFK", Vec::new()),
    ];
    s.server_mut().state.current = Some(own);
    s.server_mut().streaming.streamers.insert(2);
    share_sources(s);
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            source: "Main screen".into(),
            access: crate::streaming::publishing::Access::Public,
            viewers: vec![(2, "Mara".into(), true)],
            ..live_share()
        },
    );
}

pub fn evening_light(s: &mut App) {
    evening(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The evening as it looks most of the time: watching a friend's screen with your microphone
/// muted and nothing of your own shared, so going live is one click above the voice buttons,
/// and a music bot you turned down, which its row doesn't show, sits in the channel under a name
/// too long for the row.
/// Render at `--size 2560x1440 --scale 1`.
pub fn evening_watching(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening(s);
    s.server_mut().streaming.sharing.shares.clear();
    s.server_mut().muted = true;
    s.level = 0.0;
    s.server_mut().transmitting = false;
    for channel in &mut s.server_mut().state.channels {
        if channel.id == 1 {
            channel.members.clear();
        }
        for member in &mut channel.members {
            if member.id == 2 {
                member.mic_muted = true;
            }
        }
    }
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 40,
            ..settings::UserAudio::default()
        },
    );
    s.ui.quick_sources = vec![ShareSource {
        kind: SourceKind::Screen(Some(0)),
        name: "Main screen".into(),
    }];
}

/// The evening with the stream on the stage playing: a made-up 1080p picture that moves 30 times
/// a second, the way a decoder hands its own over. For measuring what a running stream costs the
/// window (see docs/streaming.md); a still shows its first picture.
pub fn stream_playing(s: &mut App) {
    evening_watching(s);
    let streaming = &s.server().streaming;
    let Some(watched) = streaming.watches().next() else {
        return;
    };
    let surface = streaming.surfaces.get(watched.slot).clone();
    let generation = watched.generation;
    static PICTURES: LazyLock<[std::sync::Arc<dyn crate::streaming::Planes>; 4]> =
        LazyLock::new(|| std::array::from_fn(crate::streaming::moving_picture));
    let mut show = {
        let mut next = PICTURES.iter().cloned().cycle();
        move || surface.publish_planes(generation, (1920, 1080), next.next().unwrap(), 0.0)
    };
    show();
    if !super::super::headless() {
        std::thread::spawn(move || {
            let mut due = std::time::Instant::now();
            loop {
                due += std::time::Duration::from_nanos(1_000_000_000 / 30);
                std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
                show();
            }
        });
    }
    s.server_mut().streaming.sync_frame();
}

/// The same while you talk, with your microphone's level showing.
pub fn evening_talking(s: &mut App) {
    evening_watching(s);
    s.server_mut().muted = false;
    s.level = 0.3;
    s.server_mut().transmitting = true;
    s.server_mut().talking = [1].into();
}

/// The evening with a few lines said in the channel and the chat folded away.
pub fn evening_chat_hidden(s: &mut App) {
    use chat::Scope;
    evening_watching(s);
    for (own, from, text, time) in [
        (
            false,
            "Mara",
            "stream is up, tell me if it stutters",
            "21:04",
        ),
        (true, "Jan", "looks clean, 60 fps here", "21:05"),
        (
            false,
            "Mara",
            "boss notes are at https://notes.zirkumflex.io/vault",
            "21:06",
        ),
        (false, "Mara", "pulling in two minutes", "21:07"),
    ] {
        say(s, Scope::Channel, own, from, "Night shift", text, time);
    }
    s.chat_options.hidden = true;
    s.server_mut().chat.mark_seen(chat::Layout::Feed);
}

/// A private message arrives: it shows on the stage's corner.
pub fn evening_chat_private(s: &mut App) {
    evening_chat_hidden(s);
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

/// The message has gone again unanswered: the chat's button stays on the corner and counts it.
pub fn evening_chat_waiting(s: &mut App) {
    evening_chat_private(s);
    s.ui.chat_toast = None;
    s.ui.streams_hover = false;
}

/// The chat opened over the stage's corner. The picture stands where it stood.
pub fn evening_chat_open(s: &mut App) {
    evening_chat_hidden(s);
    s.chat_options.hidden = false;
    s.ui.chat_input.focused = true;
}

pub fn evening_chat_open_light(s: &mut App) {
    evening_chat_open(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The log and the chat open at once, each in its own place.
pub fn evening_chat_log(s: &mut App) {
    evening_chat_open(s);
    s.log_pane.collapsed = false;
}

/// The same evening in full screen, with the pointer over the picture: the voice buttons head
/// the stream's bar.
pub fn evening_fullscreen(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// Muted on the server whose stream fills the screen, while another one hears you.
pub fn evening_fullscreen_heard_elsewhere(s: &mut App) {
    evening_fullscreen(s);
    s.server_mut().muted = true;
    let raid = another_server(s, "Raid Night", "raid.example");
    s.session_mut(raid).expect("just added").muted = false;
}

/// The menu behind the stream bar's three dots.
pub fn evening_more(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.stream_menu = Some(super::super::StreamMenu::Stream("s1".into()));
}

/// Your friend streams and nobody watches yet: the stage offers it, and your own screen.
pub fn evening_live(s: &mut App) {
    evening_chat_hidden(s);
    s.server_mut().streaming.reset();
    s.server_mut().streaming.catalog = vec![crate::streaming::StreamInfo {
        id: "s1".into(),
        publisher: 2,
        name: "Screen share".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    }];
    s.server_mut().streaming.streamers.insert(2);
}

/// Nobody streams at all.
pub fn evening_quiet(s: &mut App) {
    evening_chat_hidden(s);
    s.server_mut().streaming.reset();
}

/// The same with your PC's sound switched on for the next share.
pub fn evening_quiet_sound(s: &mut App) {
    evening_quiet(s);
    s.share_defaults.audio = true;
}

/// The server's name pressed: the saved servers, each a press from connected.
pub fn evening_server_switch(s: &mut App) {
    evening_chat_hidden(s);
    s.ui.servers_menu = Some(super::super::state::ServersMenu::Name);
}

pub fn evening_watching_light(s: &mut App) {
    evening_watching(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Your share's name pressed: who watches it, and the way to its options.
pub fn evening_share_open(s: &mut App) {
    evening(s);
    let key = first_share(s).key;
    s.ui.share_menu = Some(super::super::ShareMenu::Share(key));
}

/// The + beside Live pressed: another screen and the camera, each a press from going live.
pub fn evening_share_another(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening(s);
    first_share(s).kind = Some(SourceKind::Screen(Some(1)));
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    s.ui.quick_sources = vec![source(SourceKind::Screen(Some(1)), "Main screen")];
    s.server_mut().streaming.sharing.sources = vec![
        source(SourceKind::Screen(Some(1)), "Main screen"),
        source(SourceKind::Screen(Some(2)), "Screen 2"),
        source(SourceKind::Window(7), "Code — flexspeak"),
        source(SourceKind::Camera("desk".into()), "Camera · Logitech BRIO"),
    ];
    s.ui.share_menu = Some(super::super::ShareMenu::Another);
}

/// Two shares, and the second one's name pressed.
pub fn sharing_two_open(s: &mut App) {
    sharing_two(s);
    s.ui.share_menu = Some(super::super::ShareMenu::Share(2));
}

/// A private share's name pressed, with someone asking to watch.
pub fn sharing_open(s: &mut App) {
    sharing(s);
    s.ui.share_menu = Some(super::super::ShareMenu::Share(1));
}

pub fn evening_share_open_light(s: &mut App) {
    evening_share_open(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The same with a game running, so there are two ways to go live with one click.
pub fn evening_game(s: &mut App) {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    evening_watching(s);
    s.ui.quick_sources.push(ShareSource {
        kind: SourceKind::Window(2),
        name: "Counter-Strike 2".into(),
    });
}

/// The same with the server log open under the channels.
pub fn evening_log(s: &mut App) {
    evening_watching(s);
    s.log_pane.collapsed = false;
}

/// Nothing in the log yet, so the sidebar has no log under the channels.
pub fn evening_no_log(s: &mut App) {
    evening_watching(s);
    s.server_mut().log = Default::default();
}

/// Channels folded away, yours among them: each says how many people it holds.
pub fn channel_tree_folded(s: &mut App) {
    evening(s);
    s.server_mut().collapsed_channels = [1, 2].into();
}

/// The same with a second server, whose rail then stays open at the window's edge.
pub fn evening_servers(s: &mut App) {
    evening(s);
    let id = add_session(s, "Friday Squad", "friday.example.net");
    if let Some(session) = s.sessions.iter_mut().find(|session| session.id == id) {
        session.connected = true;
    }
}
