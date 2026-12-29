//! A message on its way into the app, and what follows it: the window, the tray and the tasks.

use std::time::Duration;

use rune::Tx;

use super::chat::{self};
use super::streams::{self};
use super::tasks::execute;
use super::{connection, home};
use crate::{App, Message, Tab, client, usage};

/// How long a row you were taken to stays marked: a setting you searched for, or your own.
pub const MARKED: Duration = Duration::from_millis(1800);

/// Runs one message on the UI thread and carries out what it returns.
pub fn dispatch(s: &mut App, tx: &mut Tx, message: Message) {
    let closing = matches!(message, Message::DismissPoke(_) | Message::SendPokeReply);
    let waiting = s.server().pokes.len();
    if !dispatch_visible(s, tx, message) {
        tx.live_only();
    }
    // Rune hands the keyboard of a card that goes to what is beside it, the next one's field or
    // close button, and what you type on would answer or close that.
    if closing && s.server().pokes.len() < waiting {
        tx.blur();
    }
}

/// `dispatch`, saying whether the message changed anything on screen. Backend updates
/// deliver through `update_if` with this, since `live_only` can't stop their commit.
pub(super) fn dispatch_visible(s: &mut App, tx: &mut Tx, message: Message) -> bool {
    let invisible = match &message {
        // Nothing a server says can show while the window is in the tray or minimized. The
        // state still changes, and `poll` redraws once when the window is back.
        Message::Backend(..) if s.ui.unseen => true,
        // The meter moves by itself (`App::microphone_meter`). Statistics shows the counters and
        // buffer sizes that come with it.
        Message::Backend(
            id,
            crate::client::Event::Meter {
                sent,
                received,
                audio_buffer_bytes,
                ..
            },
        ) => s.session(*id).is_none_or(|session| {
            s.tab != Tab::Statistics
                || (session.sent == *sent
                    && session.received == *received
                    && (s.active != Some(*id) || s.audio_buffer_bytes == *audio_buffer_bytes))
        }),
        // Comes once a second, as the tick does that redraws a connected window anyway. Drawing
        // it as well is only worth it where its numbers are on show, or for news (below).
        Message::Backend(_, crate::client::Event::Usage { .. }) => {
            s.tab != Tab::Statistics && !connection::open(s)
        }
        _ => false,
    };
    let connection = connection_shown(s);
    // Which tab is open, and what stands around the bar of tabs: under another page, in full
    // screen or after a search it is a new one, which starts at its first tab.
    let conversation = |s: &App| {
        let chat = &s.server().chat;
        let tab = (!chat.everything).then(|| chat.target.clone());
        let around = (
            (s.chat_folded(), s.chat_fills()),
            chat.searching,
            s.tab,
            s.ui.fullscreen.is_some(),
        );
        (s.active, tab, around)
    };
    let open = conversation(s);
    let fills = s.chat_fills();
    let (active, tab) = (s.active, s.tab);
    // Nobody who comes or goes moves what you are looking at.
    let people = matches!(&message, Message::Backend(_, client::Event::State(_)));
    let watched = (people && !s.ui.unseen).then(|| home::Watched::now(s, tx));
    let watched = watched.flatten();
    let place = (s.active, s.server().own_place());
    let finds = s.ui.finds;
    let task = s.update(message);
    // The large chat gives its place to a stream and takes it back: what it shows is read.
    // While you write there, the small chat stands in for it.
    if s.active != active || s.chat_fills() {
        s.return_small_chat();
    } else if fills && s.tab == tab {
        s.lend_small_chat();
    }
    if s.chat_fills() != fills {
        s.chat_seen();
    }
    // Arriving on a server, or being moved, brings your own row into view in a long tree, and so
    // does looking for yourself.
    let now = (s.active, s.server().own_place());
    if let (_, Some((_, me))) = now {
        let row = format!("member-{me}");
        if s.ui.finds != finds {
            tx.scroll_center_in("channel-scroll", row);
            s.ui.tree.glides(tx);
        } else if now != place {
            s.ui.tree.shows_you(watched.is_some(), row, tx);
        }
    }
    // It glides to where you are now, unless that waits for what you are looking at.
    let goes = now != place && watched.is_none();
    if let Some(watched) = watched {
        watched.hold(s, tx);
    }
    if people && !s.ui.unseen && !goes {
        home::Sight::closes_up(tx);
    }
    // Its tab may be scrolled out of the bar, however the conversation came up: a poke's Reply,
    // a notification, the chat unfolding.
    if conversation(s) != open {
        s.ui.chat_strip.follows = true;
        chat::show_open_tab(s, tx);
    }
    if let Some(id) = s.ui.chat_reveal.take() {
        tx.scroll_center(format!("chat-{id}"));
    }
    // A card put in the Monster page's cabinet, or opened there, is brought into view.
    if std::mem::take(&mut s.ui.monster.show_stage) {
        tx.scroll_into_view("stage-band");
    }
    execute(s, tx, task);
    // A can being opened runs on the window's clock, which its motion runs on too, so its beats
    // and what they move can't drift apart. `poll` moves it on.
    if let Some(due) = s.monster.reveal_due(tx.clock()) {
        tx.wake_at(due);
    }
    s.sync_fields();
    s.microphone_meter();
    s.input_meter();
    s.sync_push_to_talk();
    sync_tray(s);
    sync_fullscreen(s, tx);
    !invisible || (!s.ui.unseen && connection != connection_shown(s))
}

/// The system has no room for another job beside the window's own.
pub(super) fn not_started(error: &std::io::Error) -> String {
    format!(
        "Flexspeak can't work in the background: {}.",
        crate::file_words::why(error)
    )
}

/// The system's own dialog for choosing a file.
pub(super) fn no_dialog(error: &rune::FileDialogError) -> String {
    tracing::warn!(%error, "no file dialog");
    "The dialog for choosing a file didn't open. Try again.".into()
}

/// How the connection looks outside its own card: the header's dot, and the band over a server
/// that stopped answering. A change of either shows at once.
fn connection_shown(s: &App) -> (usage::Health, &'static str, Option<usage::Health>) {
    let (health, label, _) = s.connection_status();
    (health, label, home::unstable(s).map(|(_, health)| health))
}

/// Takes the window full screen while a stream should fill it, and back when it ends: you
/// left, the streams stopped or another page opened.
pub(super) fn sync_fullscreen(s: &mut App, tx: &mut Tx) {
    if !streams::fullscreen_allowed(s)
        && let Some(before) = s.ui.fullscreen.take()
    {
        s.server_mut().streaming.arrange(before);
    }
    let want = s.ui.fullscreen.is_some();
    if want != s.ui.window_fullscreen {
        // Full screen, the window has no place of its own to measure; what it had is kept.
        if want && let Some(place) = crate::window_place::current() {
            s.window_place = Some(place);
        }
        s.ui.window_fullscreen = want;
        tx.set_full_screen(want);
    }
}

/// Keeps the notification-area icon in step with the servers. Cheap when nothing
/// changed: the icon is redrawn only when its state does.
fn sync_tray(s: &App) {
    let handle = s.handle.clone();
    crate::tray::sync(s.tray_status(), move || {
        let handle = handle?;
        Some(move |action| tray_action(&handle, action))
    });
}

/// Runs on the tray's event handler, so everything but Show goes through the UI thread.
fn tray_action(handle: &rune::AppHandle<App>, action: crate::tray::Action) {
    use crate::tray::Action;
    let message = match action {
        Action::Show => return handle.open(),
        Action::Mute => Message::Mute,
        Action::Deafen => Message::Deafen,
        Action::Disconnect => Message::TrayDisconnect,
        Action::Quit => Message::TrayQuit,
    };
    handle.update(move |s, tx| dispatch(s, tx, message));
}

/// A press handler that sends `message`.
pub fn send(message: Message) -> impl Fn(&mut App, &mut Tx) + Clone + 'static {
    move |s: &mut App, tx: &mut Tx| dispatch(s, tx, message.clone())
}
