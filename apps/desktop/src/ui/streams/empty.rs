//! The pane with no stream in it: nobody is live, or somebody is in another channel.

use rune::{Color, El, col, el, row, text};

use super::super::theme::{Theme, size, ty};
use super::super::widgets::{Variant, button, lit_dot, pulse};
use super::super::{chat, icons};
use super::live_bar::share_summary_text;
use super::names::{names, publisher_name, tucked, watch_blocked};
use super::quick_share::{go_live, offers_share};
use super::stage::live_chip;
use super::too_old;
use crate::{App, Message, streaming};

/// What the empty stage says: one line in a larger hand, and one under it where there is more
/// to say.
fn empty_words(s: &App, hidden: &[&streaming::StreamInfo]) -> (String, Option<String>) {
    let shares = &s.server().streaming.sharing.shares;
    if too_old(s) {
        return (
            "No streams on this server".to_owned(),
            Some("Sharing screens needs a TeamSpeak 6 server.".to_owned()),
        );
    }
    if !hidden.is_empty() {
        return (
            hidden_words(s, hidden),
            match hidden {
                [stream] => names(s, stream).1,
                _ => None,
            },
        );
    }
    if !shares.is_empty() {
        let live = shares.iter().any(|share| share.live);
        let lines: Vec<String> = shares.iter().map(share_summary_text).collect();
        return (
            if live { "You're live" } else { "Going live" }.to_owned(),
            Some(lines.join("\n")),
        );
    }
    // Whoever you always watch is worth waiting for by name.
    let waiting: Vec<&str> = s
        .server()
        .state
        .current_members()
        .iter()
        .filter(|member| !member.is_self && s.auto_watch.contains(&member.uid))
        .map(|member| member.name.as_str())
        .collect();
    let next = match waiting.as_slice() {
        [] => None,
        [one] => Some(format!("{one}'s stream opens here as soon as it starts.")),
        [one, two] => Some(format!(
            "Streams from {one} and {two} open here as soon as they start."
        )),
        more => Some(format!(
            "Streams from {} people open here as soon as they start.",
            more.len()
        )),
    };
    ("Nobody is sharing".to_owned(), next)
}

/// The stage while no stream is on it: what is going on in a line or two, and the ways to go
/// live, or your own share while it is the only one.
pub(super) fn no_streams(s: &App, t: &Theme, supported: bool, width: f32) -> El {
    let shares = &s.server().streaming.sharing.shares;
    let sharing = !shares.is_empty();
    let hidden = tucked(s);
    let joinable = hidden
        .iter()
        .filter(|stream| watch_blocked(s, supported, stream).is_none())
        .count();
    let (title, line) = empty_words(s, &hidden);
    // Shares that start together say the same.
    let mut details: Vec<&str> = Vec::new();
    for share in shares {
        if !share.detail.is_empty() && !details.contains(&share.detail.as_str()) {
            details.push(&share.detail);
        }
    }
    let mut words = col()
        .key("no-streams-words")
        .max_w_full()
        .gap(6.0)
        .center()
        .child(
            row()
                .max_w_full()
                .gap(9.0)
                .center_y()
                .children((sharing && hidden.is_empty()).then(|| {
                    if shares.iter().any(|share| share.live) {
                        lit_dot(t.live)
                    } else {
                        pulse(t.live)
                    }
                }))
                .child(
                    text(title)
                        .font(ty::TITLE)
                        .color(t.text)
                        .align(rune::Align::Center)
                        .wrap()
                        .wrap_anywhere()
                        .shrink()
                        .min_w(0.0),
                ),
        )
        .children(line.map(|line| {
            text(line)
                .font(ty::BODY)
                .color(t.muted)
                .align(rune::Align::Center)
                .wrap()
                .wrap_anywhere()
                .max_w_full()
        }));
    if !details.is_empty() {
        words = words.help(details.join("\n"));
    }
    let mut state = col()
        .key("no-streams")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .pl(size::PAGE)
        .pr(size::PAGE + chat::clearance(s, width, EMPTY_WIDTH))
        // A little above the middle reads as centred.
        .pb(48.0)
        .gap(10.0)
        .center()
        .child(words)
        .children((!hidden.is_empty()).then(|| {
            row()
                .key("hidden-live")
                .max_w_full()
                .mt(6.0)
                .gap(8.0)
                .center()
                .flex_wrap()
                .children(
                    hidden
                        .iter()
                        // One stream to watch is what the pane is for; of several, none leads.
                        .map(|stream| {
                            let only = hidden.len() == 1;
                            live_chip(s, t, supported, stream, joinable == 1, only)
                                .h(34.0)
                                .px(if only { 24.0 } else { 14.0 })
                        }),
                )
        }));
    if sharing {
        state = state.child(
            button(
                t,
                "show-preview",
                if shares.len() == 1 {
                    "Show What You Share"
                } else {
                    "Show Your Shares"
                },
                Some(&icons::EYE),
                Variant::Secondary,
                Some(Message::PreviewShare(None, true)),
            )
            .mt(14.0)
            .help("Only you see it, here on the stage"),
        );
    } else {
        state = state
            .children(offers_share(s).then(|| go_live(s, t, joinable == 0)))
            .children(live_elsewhere(s, t));
    }
    state
}

/// About how wide the empty stage's words and buttons run.
const EMPTY_WIDTH: f32 = 460.0;

/// What the empty stage says while the streams you don't watch are hidden.
fn hidden_words(s: &App, hidden: &[&streaming::StreamInfo]) -> String {
    match hidden {
        [stream] => format!("{} is live", publisher_name(s, stream.publisher)),
        _ => format!("{} streams are live", hidden.len()),
    }
}

/// Who is live in other channels of this server, under the ways to go live: a stream there can
/// only be watched from its channel, so each row offers to join it. Nothing when nobody is.
fn live_elsewhere(s: &App, t: &Theme) -> Option<El> {
    let state = &s.server().state;
    let current = state.current.as_ref().map(|channel| channel.id);
    let live: Vec<_> = state
        .channels
        .iter()
        .filter(|channel| Some(channel.id) != current)
        .flat_map(|channel| {
            channel
                .members
                .iter()
                .filter(|member| s.is_streaming(member))
                .map(move |member| (channel, member))
        })
        .take(5)
        .collect();
    if live.is_empty() {
        return None;
    }
    let mut list = col()
        .key("live-elsewhere")
        .w_full()
        .max_w(LIVE_ELSEWHERE_WIDTH)
        .mt(28.0)
        .gap(2.0)
        .child(
            text("Live elsewhere")
                .font(ty::OVERLINE)
                .color(t.faint)
                .px(8.0)
                .pb(4.0),
        );
    for (channel, member) in live {
        let id = channel.id;
        let can_join = s.server().can_request_join_channel(s.loopback, channel);
        let avatar = el()
            .size(26.0, 26.0)
            .radius(13.0)
            .center()
            .fill(super::super::rail::person_colour(&member.name))
            .a11y_hidden()
            .child(
                text(crate::chat::initial(&member.name))
                    .font(rune::TextStyle::new(12.0, 650.0))
                    .color(Color::WHITE),
            );
        let name = row()
            .gap(6.0)
            .center_y()
            .min_w(0.0)
            .child(lit_dot(t.live))
            .child(
                text(member.name.clone())
                    .font(ty::BODY_STRONG)
                    .color(t.text)
                    .truncate_fade()
                    .min_w(0.0),
            );
        let place = text(format!("in {}", channel.title()))
            .font(ty::SMALL)
            .color(t.muted)
            .truncate_fade();
        let join = button(
            t,
            &format!("live-elsewhere-join-{}", member.id),
            "Join",
            None,
            Variant::Secondary,
            can_join.then_some(Message::Join(id)),
        )
        .help(if channel.join_access == crate::client::JoinAccess::Full {
            "It's full".to_owned()
        } else {
            format!("Join {} to watch {}", channel.title(), member.name)
        });
        list = list.child(
            row()
                .key(format!("live-elsewhere-{}", member.id))
                .w_full()
                .h(44.0)
                .px(8.0)
                .gap(10.0)
                .center_y()
                .child(avatar)
                .child(col().grow(1.0).min_w(0.0).gap(1.0).child(name).child(place))
                .child(join),
        );
    }
    Some(list)
}

/// The list of streams in other channels: as wide as a short form.
const LIVE_ELSEWHERE_WIDTH: f32 = 360.0;
