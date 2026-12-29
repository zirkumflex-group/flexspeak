//! A connection being made, tried again or shaky: what the page and its strips say of it.

use std::time::Instant;

use rune::{El, col, row, text};

use super::super::theme::{Theme, size, ty};
use super::super::widgets::{Variant, button, heading, lead, muted, pulse};
use super::super::{icons, rail};
use super::server_window;
use crate::{App, Message, Tab, client, usage};

/// How long a connected server has answered nothing and how bad that is, once it is long enough
/// to say so.
pub fn unstable(s: &App) -> Option<(u64, usage::Health)> {
    let session = s.server();
    let quality = session.connection_usage;
    if !session.connected {
        return None;
    }
    Some((quality.server_silent_seconds?, quality.silence_health()?))
}

/// A part of the server's window that is about the connection. While that is on its way back the
/// part stays where it is, dimmed and out of reach: what it shows is how things last were. Your
/// microphone, your sound and the way out are left bright beside it.
pub(super) fn needs_connection(s: &App, part: El) -> El {
    if s.server().coming_back() {
        part.opacity(0.45).inert()
    } else {
        part
    }
}

/// How tall the strip over a server's window is.
const STRIP: f32 = 40.0;

/// How much of the window under the title bar that strip takes now. What lies over the window
/// starts below it, so its buttons stay in reach.
pub fn strip_height(s: &App) -> f32 {
    let shown = s.tab != Tab::Statistics
        && server_window(s)
        && (s.server().coming_back() || unstable(s).is_some());
    if shown { STRIP } else { 0.0 }
}

/// The strip over a server's window while something is wrong with its connection: a dot in the
/// colour of how bad it is, what it is, and more about it.
pub(super) fn strip(
    t: &Theme,
    key: &'static str,
    dot: El,
    title: &'static str,
    detail: String,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(STRIP)
        .px(size::EDGE)
        .gap(size::LEAD_GAP)
        .center_y()
        .fill(t.chrome)
        .child(lead(dot))
        .child(text(title).font(ty::BODY_STRONG).color(t.text))
        .child(muted(t, detail).grow(1.0).min_w(0.0))
}

/// Says that the server has stopped answering. Its window stays usable under it: the connection
/// may come back by itself before it times out.
pub(super) fn unstable_strip(s: &App, t: &Theme, (seconds, health): (u64, usage::Health)) -> El {
    strip(
        t,
        "unstable-band",
        pulse(t.health(health)),
        "Connection unstable",
        format!(
            "No answer from the server for {seconds} s · reconnects by itself if it doesn't come back"
        ),
    )
    .child(button(
        t,
        "reconnect-now",
        "Reconnect Now",
        None,
        Variant::Secondary,
        Some(Message::Reconnect(s.server().id)),
    ))
}

/// Says that the connection is coming back, why it isn't yet, and when it is next tried. The dot
/// pulses only while an attempt is under way, so a server that stays away for hours doesn't keep
/// the window drawing.
pub(super) fn reconnecting_strip(s: &App, t: &Theme) -> El {
    let session = s.server();
    let wait = session.retry_in(Instant::now());
    let cause = session.outage.map(|outage| outage.cause);
    let asked = matches!(cause, None | Some(client::Cause::Requested));
    // Nothing was lost where you wanted a new connection yourself.
    let (title, detail) = if asked && wait.is_none() {
        let detail = if session.recognition.changing() {
            let whose = if session.identity.is_some() {
                "your TeamSpeak"
            } else {
                "Flexspeak's own"
            };
            format!("With {whose} identity…")
        } else {
            "Starting a new connection…".into()
        };
        ("Reconnecting", detail)
    } else {
        let detail = reconnect_detail(cause, wait, "reconnecting…");
        ("Connection lost", detail)
    };
    strip(
        t,
        "reconnecting-strip",
        rail::down_dot(t, session),
        title,
        detail,
    )
    .child(button(
        t,
        "reconnect-now",
        "Try Now",
        None,
        Variant::Secondary,
        (!session.stopping).then_some(Message::Reconnect(session.id)),
    ))
    .child(button(
        t,
        "cancel-reconnecting",
        if session.stopping {
            "Disconnecting…"
        } else {
            "Disconnect"
        },
        None,
        Variant::Ghost,
        (!session.stopping).then_some(Message::Stop),
    ))
}

/// What the reconnecting strip says after "Connection lost": why it isn't back yet, then when it
/// is tried next, in whole seconds rounded up so it never reads 0 while it still waits. `trying`
/// stands there while an attempt is under way.
pub fn reconnect_detail(
    cause: Option<client::Cause>,
    wait: Option<std::time::Duration>,
    trying: &str,
) -> String {
    let next = match wait {
        Some(wait) => {
            let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            format!("trying again in {seconds} s")
        }
        None => trying.to_owned(),
    };
    match cause {
        // Asked for, there is nothing to explain.
        None | Some(client::Cause::Requested) => {
            let mut next = next;
            next[..1].make_ascii_uppercase();
            next
        }
        Some(cause) => format!("{} · {next}", cause.sentence()),
    }
}

/// What a server that isn't connected yet is doing. One that connects by itself, at sign-in or
/// after an update, says why it isn't there yet and when it is tried next.
pub fn connect_status(session: &crate::ServerSession) -> String {
    match session.outage.filter(|_| !session.stopping) {
        Some(outage) => reconnect_detail(
            Some(outage.cause),
            session.retry_in(Instant::now()),
            "trying again…",
        ),
        None => session.status.clone(),
    }
}

/// The dot before what a server that isn't connected yet is doing: in the colour of trouble once
/// an attempt has failed.
pub(super) fn attempt_dot(session: &crate::ServerSession, t: &Theme) -> El {
    if session.outage.is_some() {
        rail::down_dot(t, session)
    } else {
        pulse(t.accent)
    }
}

/// Makes the next attempt of a server that keeps trying now.
pub(super) fn try_now(session: &crate::ServerSession, t: &Theme, key: &str) -> Option<El> {
    session.keeps_trying().then(|| {
        button(
            t,
            key,
            "Try Now",
            None,
            Variant::Secondary,
            Some(Message::Reconnect(session.id)),
        )
        .help(format!("Try to connect to {} now", session.title()))
    })
}

/// The main pane while the server on screen is still connecting.
pub(super) fn connecting_pane(s: &App, t: &Theme) -> El {
    let session = s.server();
    col()
        .key("server-connecting")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(size::PAGE)
        .center()
        .gap(12.0)
        .child(heading(t, session.title().to_owned()).truncate_fade())
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(attempt_dot(session, t))
                .child(muted(t, connect_status(session))),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .children(try_now(session, t, "reconnect-now"))
                .child(button(
                    t,
                    "cancel-connecting",
                    if session.stopping {
                        "Cancelling…"
                    } else {
                        "Cancel"
                    },
                    Some(&icons::DISCONNECT),
                    Variant::Secondary,
                    (!session.stopping).then_some(Message::Stop),
                )),
        )
}
