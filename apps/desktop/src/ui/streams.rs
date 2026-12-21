//! The connected right pane: streams in your channel, watched on a stage that fills the pane.
//!
//! One watched stream fills the stage. With several, the first stays large and the others line
//! up below or beside it, or they share the stage in a grid once you choose that. Clicking one
//! makes it large, and dragging one onto another trades their places. Each stream has its own volume. Codec and
//! transport details hide behind the info button.
//! Sharing your own screen starts from the empty pane's own buttons or the one beside
//! Disconnect, in [`share_dialog`]. You can run several shares at once, such as a screen and a
//! camera, each with its own card in the voice panel, and see each one's own picture on the
//! stage beside the streams you watch.

use rune::{Color, Cx, Drag, El, Phase, SurfaceFit, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Checkbox, Dialog, Kit, SegmentedControl};

use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{
    Range, Variant, button, choice, choice_with_help, divider, faint, icon_button, lead, lit_dot,
    meter, muted, picker, pulse, scroll_page, slider, slider_with_home, vertical_divider,
};
use super::{TileClick, TileDrag, dispatch, icons, theme};
use crate::streaming::{
    self, Strip, Watching, health, publishing,
    publishing::{
        Access, Preset, PreviewState, Resolution, ShareSource, SourceGroup, SourceKind, Status,
        Struggle,
    },
};
use crate::{App, Message, usage};

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let supported = supported(s);
    share_dialog(s, cx, t, k, layer);
    drag_ghost(s, t, layer);
    let watching = s.server().streaming.active();
    let mut pane = col().key("streams").w_full().h_full();
    if on_stage(s) {
        let header = !floating_tools(s);
        let room = pane_size(s, cx);
        pane = pane.child(
            col()
                .key("stage-area")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .on_hover_change(|s: &mut App, hovering, _| {
                    s.ui.streams_hover = hovering;
                    s.ui.streams_moved = std::time::Instant::now();
                    s.ui.streams_idle = false;
                })
                .on_pointer_move_local(|s: &mut App, _, tx: &mut Tx| {
                    s.ui.streams_moved = std::time::Instant::now();
                    if !std::mem::take(&mut s.ui.streams_idle) {
                        tx.live_only();
                    }
                })
                .children(header.then(|| stage_header(s, t, supported, watching)))
                .child(stage(s, t, k, supported, room, header))
                .children((!header && overlays(s)).then(|| stage_tools(s, t, supported, watching))),
        );
    } else {
        let count = s.server().state.current_members().len();
        pane = pane
            .child(
                header_row(
                    "streams-header",
                    channel_title(
                        s,
                        t,
                        if count == 1 {
                            "1 member".to_owned()
                        } else {
                            format!("{count} members")
                        },
                    ),
                )
                .children(own_live(s, t))
                .child(el().grow(1.0))
                .child(tools(s, t, supported, watching)),
            )
            .child(no_streams(s, t, supported));
    }
    pane
}

/// Whether streams fill the pane: one you watch, or one in the channel you could.
pub fn on_stage(s: &App) -> bool {
    s.server().streaming.active() || !offered(s).is_empty()
}

/// Whether this server can carry streams at all: connected, and on TeamSpeak 6.
fn supported(s: &App) -> bool {
    let connected = s.server().connected && !s.loopback && !s.server().stopping;
    connected && s.server().state.server_version.starts_with("6.")
}

/// Whether the server has said it is something older than TeamSpeak 6. Not the opposite of
/// [`supported`]: while a connection is being made or has dropped, nothing is known to be missing.
fn too_old(s: &App) -> bool {
    let version = &s.server().state.server_version;
    !version.is_empty() && !version.starts_with("6.")
}

/// How long the pointer rests on the streams before their toolbar and bar step aside.
pub const OVERLAY_IDLE: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether the overlays over the streams show: the pointer is over them and has moved lately.
fn overlays(s: &App) -> bool {
    s.ui.streams_hover && (!s.ui.streams_idle || s.ui.streams_bar_hover)
}

/// Keeps the overlays up while the pointer is on one of them, even resting.
fn holds_overlays(bar: El) -> El {
    bar.on_hover_change(|s: &mut App, hovering, _| s.ui.streams_bar_hover = hovering)
}

/// Whether a stream could fill the screen: you watch one, on the server's own page.
pub fn fullscreen_allowed(s: &App) -> bool {
    s.tab == crate::Tab::Home
        && s.onboarding.is_none()
        && s.server().connected
        && !s.server().streaming.watching.is_empty()
}

/// Whether the stream pane is all the window shows.
pub fn fullscreen(s: &App) -> bool {
    s.ui.fullscreen.is_some() && fullscreen_allowed(s)
}

/// A bar that floats over a picture: nearly solid and frosted, so what it holds stays readable
/// over anything.
pub(super) fn frosted(t: &Theme, bar: El) -> El {
    bar.fill(t.surface.alpha(0.94))
        .border(1.0, t.hairline)
        .backdrop_blur(12.0)
}

/// A button on one of the stage's bars: led by its glyph and named in `words` where the bar has
/// room for them, the glyph alone where it doesn't. `help` is its tooltip either way.
fn bar_button(
    t: &Theme,
    key: &str,
    glyph: &'static rune::Icon,
    words: Option<&str>,
    help: &str,
    variant: Variant,
    on: Option<Message>,
) -> El {
    match words {
        Some(words) => button(t, key, words, Some(glyph), variant, on).help(help),
        None => icon_button(t, key, glyph, help, variant, on),
    }
}

/// How wide a [`bar_button`] with words is: its padding, glyph and gap, then the words.
fn worded_width(words: &str) -> f32 {
    24.0 + 14.0 + 6.0 + text_width(words, 13.0)
}

/// What the full screen button in a stream's bar says it does.
fn fullscreen_words(s: &App) -> &'static str {
    if fullscreen(s) {
        "Exit Full Screen"
    } else {
        "Full Screen"
    }
}

fn fullscreen_button(s: &App, t: &Theme, id: &str, words: bool) -> El {
    let on = fullscreen(s);
    bar_button(
        t,
        "fullscreen",
        if on {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        words.then(|| fullscreen_words(s)),
        if on {
            "Leave full screen (Esc)"
        } else if s.server().streaming.watching.len() > 1 {
            // F takes every stream full screen; this button takes only this one.
            "This stream alone, full screen (double-click)"
        } else {
            "Full screen (F)"
        },
        Variant::Floating,
        Some(if on {
            Message::LeaveFullscreen
        } else {
            Message::StreamAlone(id.to_owned())
        }),
    )
}

/// What can go live with one click right now: your main screen, then the game you're playing.
/// Nothing while you share, or where sharing isn't on offer.
pub fn quick_sources(s: &App) -> &[ShareSource] {
    let session = s.server();
    let available = session.connected
        && !s.loopback
        && !session.stopping
        && session.state.server_version.starts_with("6.")
        && streaming::AVAILABLE
        && !session.streaming.sharing.active();
    let sources = if available {
        s.ui.quick_sources.as_slice()
    } else {
        &[]
    };
    &sources[..sources.len().min(3)]
}

/// What one click on a quick source does, with its full name, which the button may cut short.
/// A quick share is always public, and takes system audio along when the dialog has it on.
pub fn quick_share_help(s: &App, source: &ShareSource) -> String {
    let mut help = format!(
        "Go live with {}. Public: anyone in the channel can watch.",
        source.name
    );
    if s.server().streaming.sharing.audio {
        help.push_str(" Shares system audio: ");
        help.push_str(SYSTEM_AUDIO_NOTE);
    }
    help
}

/// What "Share system audio" sends.
const SYSTEM_AUDIO_NOTE: &str = "Everything your PC plays, except Flexspeak.";

/// A quick source's icon: a game is a window, the main screen a screen.
pub fn quick_icon(source: &ShareSource) -> &'static rune::Icon {
    if matches!(source.kind, SourceKind::Window(_)) {
        &icons::GAMEPAD
    } else {
        &icons::MONITOR_UP
    }
}

/// Whether the stage's tools float over the picture: a lone stream fills the pane, and full
/// screen shows streams alone, so neither has a header to hold them.
fn floating_tools(s: &App) -> bool {
    solo(s) || fullscreen(s)
}

/// What is behind a picture: black in full screen, where the monitor's own edge is black, and
/// the stage's tone in the window, so letterbox bars don't stand out from the pane.
fn backdrop(s: &App, t: &Theme) -> Color {
    if fullscreen(s) {
        Color::BLACK
    } else {
        t.screen
    }
}

/// The line over several streams: the channel and how many streams run in it, your own share
/// while you are live, and the stage's tools, which then stay off the pictures.
fn stage_header(s: &App, t: &Theme, supported: bool, watching: bool) -> El {
    let streaming = &s.server().streaming;
    let streams = streaming.watched() + unwatched(s).len() + streaming.sharing.shares.len();
    header_row(
        "stage-header",
        channel_title(
            s,
            t,
            if streams == 1 {
                "1 stream".to_owned()
            } else {
                format!("{streams} streams")
            },
        ),
    )
    .children(own_live(s, t))
    .child(el().grow(1.0))
    .child(tools(s, t, supported, watching))
}

/// The line across the top of the stage, the same with streams or without, so the channel's
/// name stays put when someone goes live.
fn header_row(key: &'static str, title: El) -> El {
    row()
        .key(key)
        .w_full()
        .h(size::PANEL_HEADER)
        .pl(STAGE_PAD + 2.0)
        .pr(STAGE_PAD)
        .gap(16.0)
        .center_y()
        .child(title)
}

/// Your own shares, on the stage where the streams are: that you are live, and who watches.
/// The controls for them stay beside the voice buttons.
fn own_live(s: &App, t: &Theme) -> Option<El> {
    let shares = &s.server().streaming.sharing.shares;
    let live = shares.iter().any(|share| share.live);
    let note = match shares.as_slice() {
        [] => return None,
        [share] => watching_words(share).to_lowercase(),
        // What runs, as "screen and camera".
        several => {
            let kinds: Vec<&str> = several.iter().map(|share| share_kind(share)).collect();
            let (last, rest) = kinds.split_last().expect("several");
            format!("{} and {last}", rest.join(", "))
        }
    };
    let line = row()
        .key("own-live")
        .gap(6.0)
        .center_y()
        .child(if live { lit_dot(t.live) } else { pulse(t.live) })
        .child(
            text(if live { "You're live" } else { "Going live" })
                .font(ty::BODY_STRONG)
                .color(t.text),
        )
        .children(live.then(|| text(format!("· {note}")).font(ty::SMALL).color(t.muted)));
    let help: Vec<String> = shares.iter().map(share_summary_text).collect();
    Some(line.help(help.join("\n")))
}

/// How many watch a share, in a few words.
fn watching_words(share: &Status) -> String {
    match share.viewers.len() {
        0 => "No one watching yet".to_owned(),
        count => format!("{count} of {} watching", publishing::MAX_VIEWERS),
    }
}

/// What a share shows, in two words: its picture's and its dialog's title.
fn share_title(share: &Status) -> &'static str {
    match share.kind.as_ref().map(SourceGroup::of) {
        Some(SourceGroup::Camera) => "Your camera",
        Some(SourceGroup::Window) => "Your window",
        _ => "Your screen",
    }
}

/// What a share shows, in one word.
fn share_kind(share: &Status) -> &'static str {
    match share.kind.as_ref().map(SourceGroup::of) {
        Some(SourceGroup::Camera) => "camera",
        Some(SourceGroup::Window) => "window",
        _ => "screen",
    }
}

/// The toolbar floating over a lone stream or full screen, at the top right.
fn stage_tools(s: &App, t: &Theme, supported: bool, watching: bool) -> El {
    row()
        .key("stage-tools")
        .absolute(0.0, STAGE_PAD + 8.0)
        .w_full()
        .px(STAGE_PAD + 8.0)
        .child(el().grow(1.0))
        .child(
            frosted(t, holds_overlays(tools(s, t, supported, watching)))
                .padding(4.0)
                .radius(radius::CARD)
                .transition(Transition::opacity()),
        )
}

fn tools(s: &App, t: &Theme, supported: bool, watching: bool) -> El {
    // Over a picture nothing around the tools says what they are for, so they carry their words
    // there. The stage header has its title and more tools to hold, and keeps to glyphs.
    let floating = floating_tools(s);
    let words = floating && s.window_size.0 >= NARROW_TOOLS;
    let plain = if floating {
        Variant::Floating
    } else {
        Variant::Ghost
    };
    let mut bar = row()
        .key("streams-tools")
        .gap(if floating { 4.0 } else { 10.0 })
        .center_y();
    let watched = s.server().streaming.watched();
    if watching {
        let on = s.server().streaming.show_stats;
        bar = bar.children((watched > 0).then(|| {
            bar_button(
                t,
                "stream-stats",
                &icons::INFO,
                words.then_some("Details"),
                if on {
                    "Hide stream details"
                } else {
                    "Show stream details: codec, resolution, frame rate, transport"
                },
                if on { Variant::Active } else { plain },
                Some(Message::ToggleStreamStats),
            )
        }));
        let pictures = s.server().streaming.watching.len();
        // Also around one stream with others on offer, which line up below or beside it too.
        if pictures + offered(s).len() > 1 {
            let current = s
                .server()
                .streaming
                .stage()
                .is_some()
                .then_some(s.server().streaming.strip);
            for (key, glyph, help, layout) in [
                (
                    "layout-grid",
                    &icons::LAYOUT_GRID,
                    if pictures > 1 {
                        "Show every stream in a grid"
                    } else {
                        "Watch a second stream to see them in a grid"
                    },
                    None,
                ),
                (
                    "layout-below",
                    &icons::PANEL_BOTTOM,
                    "One stream large, the others below it",
                    Some(Strip::Below),
                ),
                (
                    "layout-beside",
                    &icons::PANEL_RIGHT,
                    "One stream large, the others beside it",
                    Some(Strip::Beside),
                ),
            ] {
                bar = bar.child(icon_button(
                    t,
                    key,
                    glyph,
                    help,
                    if current == layout {
                        Variant::Active
                    } else {
                        plain
                    },
                    // One picture has nothing to share a grid with.
                    (pictures > 1 || layout.is_some()).then_some(Message::StreamLayout(layout)),
                ));
            }
            let on = fullscreen(s);
            bar = bar.child(bar_button(
                t,
                "fullscreen-all",
                if on {
                    &icons::MINIMIZE
                } else {
                    &icons::MAXIMIZE
                },
                words.then(|| fullscreen_words(s)),
                if on {
                    "Leave full screen (Esc)"
                } else {
                    "Every stream full screen, as laid out here (F)"
                },
                plain,
                Some(if on {
                    Message::LeaveFullscreen
                } else {
                    Message::StreamsFullscreen
                }),
            ));
            // In a narrow window Stop All gives up its words, so the tools still fit.
            if watched > 1 && s.window_size.0 < NARROW_TOOLS {
                bar = bar.child(icon_button(
                    t,
                    "stop-all",
                    &icons::STOP,
                    "Stop watching every stream",
                    Variant::Secondary,
                    Some(Message::StopWatching(None)),
                ));
            } else if watched > 1 {
                bar = bar.child(button(
                    t,
                    "stop-all",
                    "Stop All",
                    Some(&icons::STOP),
                    Variant::Secondary,
                    Some(Message::StopWatching(None)),
                ));
            }
        }
    }
    // Only while there are streams it would show or hide; Settings > Streaming always has it.
    if !unwatched(s).is_empty() {
        let hide = s.stream_view.hide_unjoined;
        bar = bar.child(bar_button(
            t,
            "hide-unjoined",
            // With words it shows what pressing it does; alone, the lit glyph shows how it is.
            // A screen, not an eye: the eye is about which channels and people you see.
            if hide != words {
                &icons::MONITOR_OFF
            } else {
                &icons::MONITOR
            },
            words.then_some(if hide {
                "Show Unjoined"
            } else {
                "Hide Unjoined"
            }),
            if hide {
                "Show streams you haven't joined"
            } else {
                "Hide streams you haven't joined"
            },
            if hide && !words {
                Variant::Active
            } else {
                plain
            },
            Some(Message::HideUnjoinedStreams(!hide)),
        ));
    }
    bar.child(bar_button(
        t,
        "refresh-streams",
        &icons::REFRESH,
        words.then_some("Refresh"),
        "Look for streams again",
        plain,
        supported.then_some(Message::RefreshStreams),
    ))
}

/// Below this window width the stage's tools drop their words.
const NARROW_TOOLS: f32 = 1280.0;

/// The channel you are in, and beside it on its baseline how many streams or people are there.
fn channel_title(s: &App, t: &Theme, count: String) -> El {
    let mut title = row().key("stage-title").gap(10.0).min_w(0.0);
    if let Some(channel) = s.server().state.current.as_ref() {
        title = title.child(
            text(channel.name.clone())
                .font(ty::TITLE)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        );
    }
    title.child(
        text(count)
            .font(ty::SMALL)
            .color(t.muted)
            // On the name's baseline, not centred against its taller line.
            .self_end()
            .pb(2.0),
    )
}

/// Streams in the channel that you aren't watching yet.
fn unwatched(s: &App) -> Vec<&streaming::StreamInfo> {
    s.server()
        .streaming
        .catalog
        .iter()
        .filter(|stream| s.server().streaming.watching(&stream.id).is_none())
        .collect()
}

/// The streams you haven't joined that get a box of their own: all of them, or none while
/// Hide streams you haven't joined is on.
fn offered(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        Vec::new()
    } else {
        unwatched(s)
    }
}

/// The streams you haven't joined that are hidden, each down to a button in the "Also live" row.
fn tucked(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        unwatched(s)
    } else {
        Vec::new()
    }
}

fn publisher_name(s: &App, id: u16) -> String {
    s.server()
        .state
        .current_members()
        .iter()
        .find(|member| member.id == id)
        .map_or_else(|| "Someone".to_owned(), |member| member.name.clone())
}

/// Why Watch is unavailable for this stream, if it is.
fn watch_blocked(s: &App, supported: bool, stream: &streaming::StreamInfo) -> Option<&'static str> {
    if !supported || !streaming::AVAILABLE {
        Some("Unavailable here")
    } else if stream.server_relayed {
        Some("Server relay unavailable")
    } else if s.server().streaming.watched() >= streaming::MAX_WATCHES {
        Some("Watching the most at once")
    } else {
        None
    }
}

/// A source's name, cut short so its button stays a button.
fn short(name: &str) -> String {
    const MAX: usize = 28;
    if name.chars().count() <= MAX {
        return name.to_owned();
    }
    let cut: String = name.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The ways to start sharing, in the empty pane: each quick source goes live with one click,
/// always public, and the last button opens the dialog for everything else. `lead` is whether
/// sharing is the main thing to do here; it isn't while someone's stream waits to be watched.
fn go_live(s: &App, t: &Theme, lead: bool) -> El {
    let quick = quick_sources(s);
    let first = if lead {
        Variant::Primary
    } else {
        Variant::Secondary
    };
    let mut actions = row()
        .key("go-live")
        .gap(size::GAP)
        .mt(4.0)
        .center()
        .flex_wrap();
    for (index, source) in quick.iter().enumerate() {
        actions = actions.child(
            button(
                t,
                &format!("go-live-{index}"),
                short(&source.name),
                Some(quick_icon(source)),
                if index == 0 {
                    first
                } else {
                    Variant::Secondary
                },
                Some(Message::QuickShare(source.clone())),
            )
            .help(quick_share_help(s, source)),
        );
    }
    let only = quick.is_empty();
    actions.child(
        button(
            t,
            "go-live-options",
            if only {
                "Share Screen…"
            } else {
                "More Options…"
            },
            only.then_some(&icons::MONITOR_UP),
            if only { first } else { Variant::Ghost },
            Some(Message::OpenShare(None)),
        )
        .help("Choose a screen, window or camera, its quality and who may watch"),
    )
}

/// What the pane shows while no stream is running in the channel, centred in the space left
/// below the header however wide the window is: the ways to start one, or your own share
/// while it is the only one.
fn no_streams(s: &App, t: &Theme, supported: bool) -> El {
    let shares = &s.server().streaming.sharing.shares;
    let sharing = !shares.is_empty();
    let hidden = tucked(s);
    let joinable = hidden
        .iter()
        .filter(|stream| watch_blocked(s, supported, stream).is_none())
        .count();
    let mut state = col()
        .key("no-streams")
        .grow(1.0)
        .w_full()
        // A little above the middle reads as centred; the header already sits on top.
        .pb(56.0)
        .gap(10.0)
        .center()
        // One line and the ways to go live; the rules live in the tooltip.
        .child(
            text(if !hidden.is_empty() {
                hidden_words(s, &hidden)
            } else if sharing {
                "Only you are sharing in this channel.".to_owned()
            } else {
                "No one in this channel is sharing.".to_owned()
            })
            .font(ty::BODY)
            .color(t.muted)
            .help(
                "Watch up to five streams at once. Switching channels stops watching and \
                 sharing; switching servers stops watching only.",
            ),
        )
        .children((!hidden.is_empty()).then(|| {
            row()
                .key("hidden-live")
                .gap(8.0)
                .center()
                .flex_wrap()
                .children(
                    hidden
                        .iter()
                        // One stream to watch is what the pane is for; of several, none leads.
                        .map(|stream| live_chip(s, t, supported, stream, joinable == 1)),
                )
        }));
    if sharing {
        for share in shares {
            state = state.child(share_summary(
                share,
                text(share_summary_text(share))
                    .key(format!("share-summary-{}", share.key))
                    .font(ty::SMALL)
                    .color(t.faint)
                    .align(rune::Align::Center),
            ));
        }
        let full = s.server().streaming.sharing.full();
        state = state.child(
            row()
                .key("own-actions")
                .gap(size::GAP)
                .mt(4.0)
                .center()
                .child(
                    button(
                        t,
                        "show-preview",
                        if shares.len() == 1 {
                            "Show Preview"
                        } else {
                            "Show Previews"
                        },
                        Some(&icons::EYE),
                        Variant::Secondary,
                        Some(Message::PreviewShare(None, true)),
                    )
                    .help("See what you share, here on the stage. Only you see it."),
                )
                .children((supported && !full).then(|| {
                    button(
                        t,
                        "share-another",
                        "Share Another…",
                        Some(&icons::PLUS),
                        Variant::Ghost,
                        Some(Message::OpenShare(None)),
                    )
                    .help(
                        "Share a camera beside your screen, or another screen or window, \
                         at the same time",
                    )
                })),
        );
    } else if supported && streaming::AVAILABLE {
        state = state.child(go_live(s, t, joinable == 0));
    }
    if !sharing {
        state = state.children(live_elsewhere(s, t));
    }
    let mut content = col()
        .key("no-streams-area")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(size::PAGE)
        .pb(size::PAGE)
        .gap(10.0);
    if too_old(s) {
        content = content.child(notice(t).child(muted(
            t,
            "This server does not advertise TeamSpeak 6. Server-channel streaming is unavailable.",
        )));
    } else if !streaming::AVAILABLE {
        content = content.child(notice(t).child(muted(
            t,
            "Native screen sharing is available on Mac and Windows.",
        )));
    }
    content.child(state)
}

/// What the empty pane says while the streams you haven't joined are hidden.
fn hidden_words(s: &App, hidden: &[&streaming::StreamInfo]) -> String {
    match hidden {
        [stream] => format!(
            "{} is live in this channel.",
            publisher_name(s, stream.publisher)
        ),
        _ => format!("{} streams are live in this channel.", hidden.len()),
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
            text("Live elsewhere on this server")
                .font(ty::OVERLINE)
                .color(t.faint)
                .px(8.0)
                .pb(4.0),
        );
    for (channel, member) in live {
        let id = channel.id;
        let can_join = s.can_request_join(id);
        let avatar = el()
            .size(26.0, 26.0)
            .radius(13.0)
            .center()
            .fill(super::home::tile_colour(&member.name))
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
        let place = text(format!("in {}", channel.name))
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
        .help(format!("Join {} to watch {}", channel.name, member.name));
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

/// Your own share in a few words: how many watch it and who may. Until it is live, what it is
/// waiting for. The encoder and capture details move to the tooltip and the share dialog.
fn share_summary(status: &Status, line: El) -> El {
    if status.detail.is_empty() {
        line
    } else {
        line.help(status.detail.clone())
    }
}

fn share_summary_text(status: &Status) -> String {
    if !status.live && !status.detail.is_empty() {
        return status.detail.clone();
    }
    let watching = watching_words(status);
    if status.source.is_empty() {
        format!("{watching} · {}", status.access.label())
    } else {
        format!("{} · {watching} · {}", status.source, status.access.label())
    }
}

/// A note on the main pane, recessed into it.
fn notice(t: &Theme) -> El {
    super::widgets::well(t).padding(size::CARD_PAD)
}

/// One of your shares while it runs, for the voice panel: one line on the sidebar's grid, with
/// the `live` dot in the mark column, what it sends where words start, then how many watch, its
/// sound and preview, and Stop at the trailing edge. The count opens who watches and the stream
/// settings under it; `open` is kept in settings. In a sidebar narrower than usual the preview
/// moves in there too, so the name keeps its room. Requests to watch always show.
pub fn share_card(t: &Theme, status: &Status, narrow: bool, open: bool) -> El {
    let key = status.key;
    // The buttons sit edge to edge, since each has its own padding, so the name keeps its room.
    let line = row()
        .w_full()
        .h(size::CONTROL)
        .center_y()
        // The dot says live and Stop is the one red control, so nothing else here is red.
        .child(
            lead(if status.live {
                lit_dot(t.live)
            } else {
                pulse(t.live)
            })
            .mr(size::LEAD_GAP),
        )
        .child(
            text(share_name(status))
                .font(ty::BODY_STRONG)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate_fade()
                .help(if status.detail.is_empty() {
                    share_summary_text(status)
                } else {
                    format!("{}\n{}", share_summary_text(status), status.detail)
                }),
        )
        .child(viewer_count(t, status, open))
        // A camera without sound keeps the toggle's place, so two shares line up.
        .child(sound_toggle(t, status).unwrap_or_else(|| el().w(size::ICON_BUTTON)))
        .children((!narrow).then(|| preview_toggle(t, status)))
        .child(icon_button(
            t,
            "stop-sharing",
            &icons::STOP,
            "Stop sharing this",
            Variant::Danger,
            Some(Message::StopSharing(Some(key))),
        ));
    let mut tile = col()
        .key(format!("sharing-status-{key}"))
        .w_full()
        .transition(Transition::opacity())
        .child(line);
    if open {
        tile = tile
            .child(viewer_list(t, status))
            .child(share_settings_row(t, status, narrow));
    }
    for (id, name) in &status.requests {
        tile = tile.child(
            request_row(t, status, *id, name)
                .pl(size::LEAD + size::LEAD_GAP)
                .pt(8.0),
        );
    }
    tile
}

/// What a share sends, by name: the source as the system names it, or its kind.
fn share_name(status: &Status) -> String {
    if status.source.is_empty() {
        share_title(status).to_owned()
    } else {
        status.source.clone()
    }
}

/// Who watches, by name while that fits: "Mara watching", "Mara and Ines watching", "3
/// watching". Private shares say so, since then people have to ask.
fn share_viewers_text(status: &Status) -> String {
    let names: Vec<&str> = status
        .viewers
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect();
    let watching = match names.as_slice() {
        [] => "No one watching yet".to_owned(),
        [one] => format!("{one} watching"),
        [one, two] => format!("{one} and {two} watching"),
        more => format!("{} watching", more.len()),
    };
    match status.access {
        Access::Private => format!("{watching} · Private"),
        Access::Public => watching,
    }
}

/// How many watch, as a glyph and a figure; a click lists who, and the stream settings.
fn viewer_count(t: &Theme, status: &Status, open: bool) -> El {
    let count = status.viewers.len();
    let help = format!(
        "{} · {}",
        share_viewers_text(status),
        if open {
            "hide who"
        } else {
            "show who, and the stream settings"
        }
    );
    let ink = if count == 0 { t.faint } else { t.muted };
    row()
        .key("share-viewers")
        .role("button")
        .label(help.clone())
        .help(help)
        .expanded(open)
        .h(size::CONTROL)
        .px(4.0)
        .gap(3.0)
        .center_y()
        .radius(radius::CONTROL)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(|s: &mut App, tx: &mut Tx| dispatch(s, tx, Message::ToggleShareViewers))
        .child(icon(&icons::USER, 13.0).color(ink).a11y_hidden())
        .child(
            text(count.to_string())
                .font(ty::NUMERIC)
                .color(if count == 0 { t.faint } else { t.text })
                .a11y_hidden(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 10.0)
                .color(t.faint)
                .rotate(if open { std::f32::consts::PI } else { 0.0 })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
}

/// Who watches, one name a line on the sidebar's grid: a `good` dot once their picture
/// connects, `fair` until then.
fn viewer_list(t: &Theme, status: &Status) -> El {
    let mut list = col().w_full().pt(2.0);
    if status.viewers.is_empty() {
        return list.child(
            row()
                .h(22.0)
                .pl(size::LEAD + size::LEAD_GAP)
                .center_y()
                .child(faint(t, "No one watching yet")),
        );
    }
    for (id, name, ready) in &status.viewers {
        let help = if *ready {
            format!("{name} is watching")
        } else {
            format!("{name} is connecting")
        };
        list = list.child(
            row()
                .key(format!("viewer-{id}"))
                .w_full()
                .h(22.0)
                .gap(size::LEAD_GAP)
                .center_y()
                .help(help.clone())
                .label(help)
                .child(lead(
                    el().size(6.0, 6.0)
                        .radius(3.0)
                        .fill(if *ready { t.good } else { t.fair })
                        .a11y_hidden(),
                ))
                .child(
                    text(name.clone())
                        .font(ty::SMALL)
                        .color(t.text)
                        .truncate_fade()
                        .grow(1.0)
                        .min_w(0.0)
                        .a11y_hidden(),
                ),
        );
    }
    list
}

/// Under who watches: the stream settings as a row on the sidebar's grid, and in a narrow
/// sidebar the preview that left the share's line.
fn share_settings_row(t: &Theme, status: &Status, narrow: bool) -> El {
    let help = "Stream settings: Performance or Quality, audio, and who watches";
    row()
        .w_full()
        .gap(2.0)
        .center_y()
        .child(
            row()
                .key("manage-share")
                .role("button")
                .label(help)
                .help(help)
                .grow(1.0)
                .min_w(0.0)
                .h(size::CONTROL)
                .gap(size::LEAD_GAP)
                .center_y()
                .radius(radius::ROW)
                .hover(t.wash(0.05))
                .press(t.wash(0.09))
                .focusable(true)
                .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                .cursor(rune::Cursor::Pointer)
                .on_press(super::send(Message::OpenShare(Some(status.key))))
                .child(lead(
                    icon(&icons::SETTINGS, 14.0).color(t.muted).a11y_hidden(),
                ))
                .child(
                    text("Stream Settings")
                        .font(ty::SMALL)
                        .color(t.muted)
                        .truncate_fade()
                        .min_w(0.0)
                        .a11y_hidden(),
                ),
        )
        .children(narrow.then(|| preview_toggle(t, status)))
}

/// Whether you see the share's own picture on the stage. The eye stays an eye and lights while
/// you do, so an off toggle doesn't read as a warning. Only you see it.
fn preview_toggle(t: &Theme, status: &Status) -> El {
    let on = status.preview;
    icon_button(
        t,
        "share-preview-toggle",
        &icons::EYE,
        if on {
            "Your preview is on the stage. Hide it"
        } else {
            "See what you share on the stage. Only you see it"
        },
        if on { Variant::Active } else { Variant::Ghost },
        Some(Message::PreviewShare(Some(status.key), !on)),
    )
}

/// Whether your share sends system audio, lit while it does; a press turns it on or off
/// without stopping the share. A camera rarely sends any, so its toggle shows once it does.
fn sound_toggle(t: &Theme, status: &Status) -> Option<El> {
    let on = status.system_audio;
    if status.kind.as_ref().is_some_and(SourceKind::is_camera) && !on {
        return None;
    }
    let help = if !on {
        "System audio is not shared. Share it"
    } else if status.audio_level > 0.01 {
        "Sharing system audio: sound is going out. Stop sharing it"
    } else {
        "Sharing system audio: nothing is playing right now. Stop sharing it"
    };
    Some(icon_button(
        t,
        "share-audio-toggle",
        &icons::VOLUME_2,
        help,
        if on { Variant::Active } else { Variant::Ghost },
        Some(Message::ShareSystemAudio(status.key, !on)),
    ))
}

/// A request to watch on one line, for the wide share dialog.
fn request_inline(t: &Theme, status: &Status, id: u16, name: &str) -> El {
    row()
        .key(format!("request-{id}"))
        .w_full()
        .gap(8.0)
        .center_y()
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .child(pulse(t.fair))
        .child(
            text(format!("{name} wants to watch"))
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate_fade(),
        )
        .child(button(
            t,
            "allow",
            "Allow",
            None,
            Variant::Primary,
            (status.viewers.len() < streaming::publishing::MAX_VIEWERS)
                .then_some(Message::DecideViewer(status.key, id, true)),
        ))
        .child(button(
            t,
            "deny",
            "Deny",
            None,
            Variant::Secondary,
            Some(Message::DecideViewer(status.key, id, false)),
        ))
}

fn request_row(t: &Theme, status: &Status, id: u16, name: &str) -> El {
    col()
        .key(format!("request-{id}"))
        .w_full()
        .gap(6.0)
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .child(
            text(format!("{name} wants to watch"))
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade(),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(el().grow(1.0))
                .child(button(
                    t,
                    "allow",
                    "Allow",
                    None,
                    Variant::Primary,
                    (status.viewers.len() < streaming::publishing::MAX_VIEWERS)
                        .then_some(Message::DecideViewer(status.key, id, true)),
                ))
                .child(button(
                    t,
                    "deny",
                    "Deny",
                    None,
                    Variant::Secondary,
                    Some(Message::DecideViewer(status.key, id, false)),
                )),
        )
}

/// Streams watched and not yet joined: one on the stage with the rest beneath it, or a grid.
/// Every box sits on one canvas at a place worked out here, so a box is the same element in
/// every layout and glides from its old place to its new one when the layout changes.
fn stage(s: &App, t: &Theme, k: &Kit, supported: bool, space: (f32, f32), header: bool) -> El {
    let watching = &s.server().streaming.watching;
    let available = offered(s);
    let tucked = tucked(s);
    let mut area = col()
        .key("stage")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .padding(STAGE_PAD)
        .gap(10.0);
    if header {
        area = area.pt(0.0);
    }
    let canvas = col().key("tiles").grow(1.0).min_h(0.0).w_full();
    if solo(s) {
        // One stream and nothing else to show: it fills the pane edge to edge, as a player does.
        let main = s
            .server()
            .streaming
            .stage()
            .expect("a lone watched stream is on the stage");
        let picture = tile(s, t, main, Mode::Solo, space.0);
        return area
            .padding(0.0)
            .child(canvas.child(picture.absolute(0.0, 0.0).w_full().h_full()));
    }
    let Some(main) = s.server().streaming.stage() else {
        let shapes: Vec<f32> = watching
            .iter()
            .map(aspect)
            .chain(available.iter().map(|_| WIDE))
            .collect();
        let layout = grid_layout(shapes.len(), space);
        let (places, tall) = grid_places(&shapes, &layout, space);
        let boxes = watching
            .iter()
            .zip(&places)
            .map(|(watch, place)| placed(tile(s, t, watch, Mode::Grid, place[2]), *place))
            .chain(
                available
                    .iter()
                    .zip(&places[watching.len()..])
                    .map(|(stream, place)| {
                        placed(preview(s, t, stream, supported, Mode::Grid), *place)
                    }),
            );
        let canvas = if layout.fitted {
            canvas.children(boxes)
        } else {
            canvas.child(scroll_page(
                k,
                "streams-scroll",
                el().key("grid").w_full().h(tall).children(boxes),
            ))
        };
        return area
            .child(canvas)
            .children(also_live(s, t, supported, &tucked));
    };
    let others: Vec<&Watching> = watching
        .iter()
        .filter(|watch| watch.generation != main.generation)
        .collect();
    let room = MAX_STRIP.saturating_sub(others.len()).min(available.len());
    let (previews, overflow) = available.split_at(room);
    let shapes: Vec<f32> = others
        .iter()
        .map(|watch| aspect(watch))
        .chain(previews.iter().map(|_| WIDE))
        .collect();
    let (large, small) = strip_places(s.server().streaming.strip, aspect(main), &shapes, space);
    let canvas = canvas
        // Over the small ones where they cross on the way to their places.
        .child(placed(tile(s, t, main, Mode::Stage, large[2]), large).paint_order(1))
        .children(
            others
                .iter()
                .zip(&small)
                .map(|(watch, place)| placed(tile(s, t, watch, Mode::Thumbnail, place[2]), *place)),
        )
        .children(
            previews
                .iter()
                .zip(&small[others.len()..])
                .map(|(stream, place)| {
                    // A stream not yet watched gets the full offer where its box has room for it.
                    let mode = if place[3] >= 220.0 {
                        Mode::Grid
                    } else {
                        Mode::Thumbnail
                    };
                    placed(preview(s, t, stream, supported, mode), *place)
                }),
        );
    let rest: Vec<_> = overflow.iter().chain(&tucked).copied().collect();
    area.child(canvas)
        .children(also_live(s, t, supported, &rest))
}

/// A row of buttons, one per stream with no box of its own on the stage: those past what fits
/// under the large one, and every one you haven't joined while those are hidden.
fn also_live(
    s: &App,
    t: &Theme,
    supported: bool,
    streams: &[&streaming::StreamInfo],
) -> Option<El> {
    if streams.is_empty() {
        return None;
    }
    let mut chips = row()
        .key("also-live")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(faint(t, "Also live:"));
    for stream in streams {
        chips = chips.child(live_chip(s, t, supported, stream, false));
    }
    Some(chips)
}

/// One stream as a button that joins it: who, and what they share. `lead` makes it the pane's
/// main button.
fn live_chip(
    s: &App,
    t: &Theme,
    supported: bool,
    stream: &streaming::StreamInfo,
    lead: bool,
) -> El {
    let blocked = watch_blocked(s, supported, stream);
    button(
        t,
        &format!("watch-{}", stream.id),
        format!("{} · {}", publisher_name(s, stream.publisher), stream.name),
        Some(&icons::MONITOR_PLAY),
        if lead && blocked.is_none() {
            Variant::Primary
        } else {
            Variant::Secondary
        },
        blocked
            .is_none()
            .then(|| Message::WatchStream(stream.id.clone())),
    )
    .help(blocked.unwrap_or(if s.server().streaming.watched() == 0 {
        "Watch this stream"
    } else {
        "Watch beside the others"
    }))
}

/// The margin around several streams on the stage.
const STAGE_PAD: f32 = 12.0;

/// How much of a lone stream may be cropped to fill the pane: 2%, a few pixels at each edge.
const SOLO_CROP: f32 = 0.02;

/// Whether the stream on the stage is all the pane shows: it is the only one, or the others
/// are tucked away.
fn solo(s: &App) -> bool {
    s.server().streaming.stage().is_some() && (others(s) == 0 || s.server().streaming.others_hidden)
}

/// The streams around the one on the stage: the others you watch and those you could.
fn others(s: &App) -> usize {
    let streaming = &s.server().streaming;
    if streaming.stage().is_none() {
        return 0;
    }
    streaming.watching.len() - 1 + offered(s).len()
}

/// The tab at the foot of a stream on its own that brings the tucked-away streams back.
fn show_others(t: &Theme, count: usize) -> El {
    button(
        t,
        "show-others",
        if count == 1 {
            "1 more stream".to_owned()
        } else {
            format!("{count} more streams")
        },
        Some(&icons::CHEVRON_UP),
        Variant::Secondary,
        Some(Message::HideOtherStreams(false)),
    )
    .help("Show the other streams again")
}

/// Tiles that fit beneath the stage; further unjoined streams become "Also live" chips.
const MAX_STRIP: usize = 4;
/// The least height the streams under the large one get: a picture this tall.
const STRIP_HEIGHT: f32 = 120.0;
const GRID_GAP: f32 = 10.0;
/// Below this picture width the grid stops squeezing streams in and scrolls instead.
const MIN_PICTURE_WIDTH: f32 = 200.0;
/// Everything around the stage in the window: header, footer and margins.
const CHROME_HEIGHT: f32 = 150.0;

/// The room the streams have. Reading its layout re-runs the view when the window resizes;
/// until it has been laid out, estimate from the window.
fn pane_size(s: &App, cx: &mut Cx<App>) -> (f32, f32) {
    cx.layout_size("tiles").map_or_else(
        || {
            let (width, height) = s.window_size;
            (
                width - size::SIDEBAR - 2.0 * STAGE_PAD,
                height - CHROME_HEIGHT,
            )
        },
        |[width, height]| (width, height),
    )
}

/// The shape a box is laid out for until a picture says otherwise: 16:9, as most screens and
/// games are.
const WIDE: f32 = 16.0 / 9.0;

/// A watched stream's picture shape, width over height: its own once a frame has arrived
/// (turned when the picture is turned a quarter), 16:9 before that.
fn aspect(watch: &Watching) -> f32 {
    watch
        .frame
        .as_ref()
        .filter(|frame| frame.width > 0 && frame.height > 0)
        .map_or(WIDE, |frame| {
            let (width, height) = (frame.width as f32, frame.height as f32);
            let quarters = (frame.rotation / std::f32::consts::FRAC_PI_2).round() as i32;
            if quarters % 2 == 0 {
                width / height
            } else {
                height / width
            }
        })
}

/// How the grid lays its streams out: how many boxes each row holds, the size of each row's
/// boxes, and whether it all fits the pane or scrolls.
#[derive(Debug, Clone, PartialEq)]
struct GridLayout {
    rows: Vec<usize>,
    cells: Vec<(f32, f32)>,
    fitted: bool,
}

/// The arrangement that makes the smallest picture largest, with every box hugging a 16:9
/// picture so the pane has no bands beside the pictures. Each column count from one to all of
/// them is tried; a short row comes last, centred, its boxes the size of the others. In two
/// rows a short row leads instead, wider than the rest, where the pane has the height for it
/// (one over two, two over three). When even the best leaves pictures too small to share the
/// pane, the grid scrolls in pairs. Chosen from the count and the pane only, so the streams
/// don't reshuffle as their pictures arrive.
fn grid_layout(count: usize, (width, height): (f32, f32)) -> GridLayout {
    let count = count.max(1);
    let across = |columns: usize| (width - GRID_GAP * (columns as f32 - 1.0)) / columns as f32;
    let mut best: Option<(f32, f32, GridLayout)> = None;
    for columns in 1..=count {
        let lines = count.div_ceil(columns);
        let tall = (height - GRID_GAP * (lines as f32 - 1.0)) / lines as f32;
        let picture = (across(columns) / WIDE).min(tall);
        if picture <= 0.0 {
            continue;
        }
        let mut rows = vec![columns; count / columns];
        if !count.is_multiple_of(columns) {
            rows.push(count % columns);
        }
        let mut cells = vec![(picture * WIDE, picture); rows.len()];
        if rows.len() == 2 && rows[1] < rows[0] {
            let lead = (across(rows[1]) / WIDE).min(height - GRID_GAP - picture);
            if lead > picture * 1.05 {
                rows.swap(0, 1);
                cells[0] = (lead * WIDE, lead);
            }
        }
        let area: f32 = rows
            .iter()
            .zip(&cells)
            .map(|(boxes, (w, h))| *boxes as f32 * w * h)
            .sum();
        let better = best.as_ref().is_none_or(|(smallest, total, _)| {
            picture > smallest + 0.5 || (picture > smallest - 0.5 && area > *total)
        });
        if better {
            best = Some((
                picture,
                area,
                GridLayout {
                    rows,
                    cells,
                    fitted: true,
                },
            ));
        }
    }
    match best {
        Some((picture, _, layout)) if picture * WIDE >= MIN_PICTURE_WIDTH => layout,
        // Too many to share the pane: pairs, each as large as half the width allows.
        _ => {
            let columns = count.min(2);
            let cell = (across(columns), across(columns) / WIDE);
            let mut rows = vec![columns; count / columns];
            if !count.is_multiple_of(columns) {
                rows.push(count % columns);
            }
            let cells = vec![cell; rows.len()];
            GridLayout {
                rows,
                cells,
                fitted: false,
            }
        }
    }
}

/// A box on the stage: its left and top on the canvas, its width and its height.
type Place = [f32; 4];

/// Puts a box at its place on the canvas.
fn placed(content: El, [x, y, width, height]: Place) -> El {
    content.absolute(x, y).size(width, height)
}

/// The largest box of this shape that fits a room, in its middle.
fn fitted([x, y, width, height]: Place, aspect: f32) -> Place {
    let wide = width.min(height * aspect);
    let tall = wide / aspect;
    let (left, top) = ((width - wide) / 2.0, (height - tall) / 2.0);
    [x + left, y + top, wide, tall]
}

/// Where the grid puts each box, rows centred in the pane, and how tall they are together. A
/// fitted grid sits in the middle of the pane; one that doesn't fit starts at its top.
fn grid_places(
    shapes: &[f32],
    layout: &GridLayout,
    (width, height): (f32, f32),
) -> (Vec<Place>, f32) {
    let gaps = GRID_GAP * (layout.cells.len() as f32 - 1.0);
    let tall = layout.cells.iter().map(|cell| cell.1).sum::<f32>() + gaps;
    let mut y = if layout.fitted {
        (height - tall) / 2.0
    } else {
        0.0
    };
    let mut places = Vec::with_capacity(shapes.len());
    let mut shapes = shapes.iter();
    for (&boxes, &(wide, high)) in layout.rows.iter().zip(&layout.cells) {
        let across = boxes as f32 * (wide + GRID_GAP) - GRID_GAP;
        let left = (width - across) / 2.0;
        for (index, shape) in shapes.by_ref().take(boxes).enumerate() {
            let x = left + index as f32 * (wide + GRID_GAP);
            places.push(fitted([x, y, wide, high], *shape));
        }
        y += high + GRID_GAP;
    }
    (places, tall)
}

/// Where the large stream goes and where the small ones do. The large one takes all it can use
/// and at least two thirds of the pane; the others share what it leaves, at least a strip's
/// worth, and no more than fills the pane's width or height with them. They sit side by side
/// with even gaps whatever their shapes, and the two are centred together, so what neither can
/// use gathers at the pane's edges rather than between them.
fn strip_places(
    strip: Strip,
    shape: f32,
    small: &[f32],
    (width, height): (f32, f32),
) -> (Place, Vec<Place>) {
    let count = small.len().max(1) as f32;
    let gaps = GRID_GAP * (count - 1.0);
    // Each small box as large as the strip lets it be, then all shrunk alike if they are
    // together longer than the pane.
    let sized = |room: (f32, f32), along: fn(&Place) -> f32, length: f32| -> Vec<Place> {
        let boxes = small
            .iter()
            .map(|shape| fitted([0.0, 0.0, room.0, room.1], *shape));
        let boxes: Vec<Place> = boxes.collect();
        let total: f32 = boxes.iter().map(along).sum();
        let scale = ((length - gaps) / total.max(1.0)).clamp(0.0, 1.0);
        let shrunk = boxes
            .iter()
            .map(|[_, _, w, h]| [0.0, 0.0, w * scale, h * scale]);
        shrunk.collect()
    };
    match strip {
        Strip::Below => {
            let across = (width - gaps) / count;
            let strip = (height - GRID_GAP - width / shape)
                .min(across / WIDE)
                .min((height - GRID_GAP) / 3.0)
                .max(STRIP_HEIGHT);
            let stage = (height - GRID_GAP - strip).min(width / shape).max(0.0);
            let top = (height - stage - GRID_GAP - strip) / 2.0;
            let mut places = sized((strip * WIDE, strip), |place| place[2], width);
            let total = places.iter().map(|place| place[2]).sum::<f32>() + gaps;
            let mut x = (width - total) / 2.0;
            for place in &mut places {
                place[0] = x;
                place[1] = top + stage + GRID_GAP + (strip - place[3]) / 2.0;
                x += place[2] + GRID_GAP;
            }
            (fitted([0.0, top, width, stage], shape), places)
        }
        Strip::Beside => {
            let down = (height - gaps) / count;
            let least = (width * 0.2).clamp(160.0, 320.0);
            let strip = (width - GRID_GAP - height * shape)
                .min(down * WIDE)
                .min((width - GRID_GAP) / 3.0)
                .max(least);
            let stage = (width - GRID_GAP - strip).min(height * shape).max(0.0);
            let left = (width - stage - GRID_GAP - strip) / 2.0;
            let mut places = sized((strip, strip / WIDE), |place| place[3], height);
            let total = places.iter().map(|place| place[3]).sum::<f32>() + gaps;
            let mut y = (height - total) / 2.0;
            for place in &mut places {
                place[0] = left + stage + GRID_GAP + (strip - place[2]) / 2.0;
                place[1] = y;
                y += place[3] + GRID_GAP;
            }
            (fitted([left, 0.0, stage, height], shape), places)
        }
    }
}

/// How far the pointer travels before a press on a stream becomes a drag. A click on something
/// this large is often made on the move, so it takes a little more than a button would.
const DRAG_START: f32 = 8.0;

/// How soon a second click makes a double-click, as Windows has it.
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);

/// The watched stream whose tile holds an element, from its key path. The longest match wins,
/// so one stream's ID being the start of another's can't pick the wrong one.
fn watched_in_path(s: &App, path: &str) -> Option<String> {
    s.server()
        .streaming
        .watching
        .iter()
        .map(|watch| &watch.stream.id)
        .filter(|id| path.contains(&format!("tile-{id}")))
        .max_by_key(|id| id.len())
        .cloned()
}

/// A click makes the stream the large one, a double-click takes it full screen on its own (or
/// back), and a drag onto another stream trades their places.
fn movable(video: El, stream: &streaming::StreamInfo, mode: Mode) -> El {
    moves(video, stream, mode)
        .role("button")
        .label(format!("Move or focus {}", stream.name))
}

/// What a press on a stream does, without naming the element: the picture is the stream's
/// button, while its floating bar passes presses between its own buttons on to the same
/// actions, so the bar costs the picture none of its clicks or drags.
fn moves(video: El, stream: &streaming::StreamInfo, mode: Mode) -> El {
    let id = stream.id.clone();
    let on_stage = matches!(mode, Mode::Stage | Mode::Solo);
    video
        // A single click does nothing to the large stream, so it doesn't ask for one.
        .cursor(if on_stage {
            rune::Cursor::Default
        } else {
            rune::Cursor::Pointer
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let [x, y] = d.window_point();
            let at = (x, y);
            match d.phase {
                Phase::Down => s.ui.tile_drag = None,
                Phase::Move => {
                    if s.ui.tile_drag.is_none() && d.dx.hypot(d.dy) >= DRAG_START {
                        s.ui.tile_drag = Some(TileDrag {
                            id: id.clone(),
                            at,
                            target: None,
                        });
                    }
                    if let Some(drag) = &mut s.ui.tile_drag {
                        drag.at = at;
                        tx.element_at(at.0, at.1, |s: &mut App, picked, _tx: &mut Tx| {
                            let under = picked.and_then(|p| watched_in_path(s, p.path()));
                            if let Some(drag) = &mut s.ui.tile_drag {
                                drag.target = under.filter(|under| *under != drag.id);
                            }
                        });
                    }
                }
                Phase::Up => {
                    let drag = s.ui.tile_drag.take();
                    if d.cancelled() {
                        return;
                    }
                    match drag {
                        Some(TileDrag {
                            id: from,
                            target: Some(to),
                            ..
                        }) => dispatch(s, tx, Message::SwapStreams(from, to)),
                        Some(_) => {}
                        None => clicked(s, tx, &id, at, on_stage),
                    }
                }
            }
        })
}

/// A click on a watched stream. The first makes it large at once, rather than wait to see if a
/// second follows. By then another stream may have moved under the pointer, so a second click
/// on the same spot is always about the stream the first one hit, and full screen gives back
/// the layout from before either.
fn clicked(s: &mut App, tx: &mut Tx, id: &str, at: (f32, f32), on_stage: bool) {
    let now = std::time::Instant::now();
    let first = s.ui.tile_click.take().filter(|first| {
        now.duration_since(first.when) < DOUBLE_CLICK
            && (first.at.0 - at.0).hypot(first.at.1 - at.1) < DRAG_START
    });
    if let Some(first) = first {
        if fullscreen(s) && solo(s) {
            dispatch(s, tx, Message::LeaveFullscreen);
            return;
        }
        s.server_mut().streaming.arrange(first.before.clone());
        if let Some(before) = &mut s.ui.fullscreen {
            *before = first.before;
        }
        dispatch(s, tx, Message::StreamAlone(first.id));
        return;
    }
    s.ui.tile_click = Some(TileClick {
        id: id.to_owned(),
        at,
        when: now,
        before: s.server().streaming.arrangement(),
    });
    if !on_stage {
        dispatch(s, tx, Message::FocusStream(id.to_owned()));
    }
}

/// A double-click on a lone stream takes it full screen, or back.
fn double_click_fullscreen(video: El, id: &str) -> El {
    let id = id.to_owned();
    video.on_double_press(move |s: &mut App, tx: &mut Tx| {
        let message = if s.ui.fullscreen.is_none() {
            Message::StreamAlone(id.clone())
        } else {
            Message::LeaveFullscreen
        };
        dispatch(s, tx, message);
    })
}

/// What Escape does on the stage: brings hidden streams back, then goes from one large stream
/// to the grid.
pub fn step_back(s: &App) -> Option<Message> {
    let streaming = &s.server().streaming;
    if s.tab != crate::Tab::Home {
        None
    } else if streaming.others_hidden && others(s) > 0 {
        Some(Message::HideOtherStreams(false))
    } else if streaming.focused.is_some() && streaming.watching.len() > 1 {
        Some(Message::StreamLayout(None))
    } else {
        None
    }
}

/// The label that follows the pointer while a stream is dragged.
fn drag_ghost(s: &App, t: &Theme, layer: &mut Vec<El>) {
    let Some(drag) = &s.ui.tile_drag else {
        return;
    };
    let name = |id: &str| {
        s.server()
            .streaming
            .watching(id)
            .map_or_else(|| "Stream".to_owned(), |watch| watch.stream.name.clone())
    };
    let label = match &drag.target {
        Some(target) => format!("{} ⇄ {}", name(&drag.id), name(target)),
        None => name(&drag.id),
    };
    // Offset from the pointer, so picking the stream underneath never finds the label.
    layer.push(
        row()
            .key("stream-drag")
            .absolute(drag.at.0 + 14.0, drag.at.1 + 12.0)
            .gap(6.0)
            .px(10.0)
            .py(5.0)
            .center_y()
            .radius(radius::PILL)
            .fill(t.raised)
            .border(1.0, t.accent.alpha(0.5))
            .box_shadow(theme::shadow(0.0, 4.0, 12.0, Color::BLACK.alpha(0.3)))
            .a11y_hidden()
            .child(icon(&icons::MOVE, 13.0).color(t.accent))
            .child(text(label).font(ty::SMALL).color(t.text)),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The only thing in the pane: the picture edge to edge, its bar over it on hover.
    Solo,
    /// The focused stream, filling the stage above or beside the others.
    Stage,
    /// One of several equals.
    Grid,
    /// A small tile under the focused stream.
    Thumbnail,
}

/// `width` is the tile's, which decides whether its volume slider fits beside the name.
fn tile(s: &App, t: &Theme, watch: &Watching, mode: Mode, width: f32) -> El {
    let id = watch.stream.id.clone();
    let several = s.server().streaming.watching.len() > 1;
    let receiving = watch.phase == streaming::Phase::Receiving;
    let mut video = el()
        .key("video")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(backdrop(s, t))
        .center();
    video = match &watch.frame {
        Some(frame) => video.child(
            // A lone stream fills the pane, cropping a sliver rather than leaving hairline bars
            // when the pane is a hair off the stream's shape.
            super::video::filling(
                watch.slot,
                frame.rotation,
                if mode == Mode::Solo { SOLO_CROP } else { 0.0 },
            )
            .w_full()
            .h_full(),
        ),
        // Lit from above as an unjoined stream's box is, so a stream still connecting reads as
        // a screen waiting rather than a hole in the pane.
        None if mode != Mode::Solo => video
            .linear_gradient(
                std::f32::consts::PI,
                [
                    (0.0, Color::WHITE.alpha(0.07)),
                    (1.0, Color::WHITE.alpha(0.0)),
                ],
            )
            // A small tile's bar shows it connecting with its pulsing dot.
            .child(col().gap(10.0).center().child(pulse(t.accent)).children(
                (mode != Mode::Thumbnail).then(|| {
                    text(watch.phase.label())
                        .font(ty::SMALL)
                        .color(Color::WHITE.alpha(0.7))
                }),
            )),
        None => video.child(
            col().gap(10.0).center().child(pulse(t.accent)).child(
                text(watch.phase.label())
                    .font(ty::SMALL)
                    .color(Color::WHITE.alpha(0.7)),
            ),
        ),
    };
    if several {
        video = movable(video, &watch.stream, mode);
    } else {
        video = double_click_fullscreen(video, &id);
    }
    if s.server().streaming.show_stats && mode != Mode::Thumbnail && watch.own.is_none() {
        video = video.child(stats(s, watch).absolute(10.0, 10.0));
    }
    if let Some(problem) = s.stream_problem(watch) {
        video = video.child(
            row()
                .key("trouble-corner")
                .absolute(0.0, 0.0)
                .w_full()
                .padding(if mode == Mode::Thumbnail { 6.0 } else { 10.0 })
                // Below the toolbar that floats over the top right while the pointer is here.
                .pt(
                    if overlays(s) && floating_tools(s) && mode != Mode::Thumbnail {
                        TOOLS_CLEARANCE
                    } else if mode == Mode::Thumbnail {
                        6.0
                    } else {
                        10.0
                    },
                )
                .child(el().grow(1.0))
                .child(trouble(t, problem, mode == Mode::Thumbnail)),
        );
    }
    // Whether this stream's bar and buttons float over its picture: while the pointer is on it.
    let bar_up = overlays(s) && s.ui.stream_hover.as_deref() == Some(id.as_str());
    if mode == Mode::Grid && bar_up {
        video = video.child(
            row()
                .key("maximize")
                .absolute(0.0, 0.0)
                .w_full()
                .padding(6.0)
                .child(holds_overlays(icon_button(
                    t,
                    "focus",
                    &icons::ZOOM_IN,
                    "Make this the large stream (drag it onto another to swap)",
                    Variant::Secondary,
                    Some(Message::FocusStream(id.clone())),
                )))
                .child(el().grow(1.0)),
        );
    }
    let drag = s.ui.tile_drag.as_ref();
    if drag.is_some_and(|drag| drag.target.as_deref() == Some(id.as_str())) {
        // Over the picture, because the picture covers the box's own border.
        video = video.child(
            el().key("drop")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .fill(t.accent.alpha(0.28))
                .border(2.0, t.accent)
                .center()
                .a11y_hidden()
                .child(text("Swap").font(ty::BODY_STRONG).color(Color::WHITE)),
        );
    }
    if mode == Mode::Solo {
        // No box: the picture is the pane. Its bar floats over the bottom while the pointer is
        // over the stream, and stays while it connects so Stop is always at hand.
        // Tucked-away streams leave a small tab above the bar, shown with it while the pointer is
        // over the stream, so nothing covers the picture otherwise.
        let hidden = others(s);
        let bar = overlays(s) || !receiving;
        let overlay = bar.then(|| {
            col()
                .key("solo-overlay")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .justify_end()
                .gap(8.0)
                .padding(STAGE_PAD)
                .children((hidden > 0).then(|| show_others(t, hidden).self_center()))
                .children(
                    also_live(s, t, supported(s), &tucked(s))
                        .map(|chips| holds_overlays(chips.justify_center())),
                )
                .child(
                    frosted(
                        t,
                        holds_overlays(controls(s, t, watch, mode, width - 2.0 * STAGE_PAD)),
                    )
                    .key("solo-bar")
                    .self_center()
                    .radius(radius::CARD),
                )
                .transition(Transition::opacity())
        });
        return col()
            .key(format!("tile-{id}"))
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .fill(backdrop(s, t))
            .transition(Transition::opacity())
            .motion(motion::SETTLE)
            .child(video)
            .children(overlay);
    }
    let edge = if receiving {
        t.hairline
    } else {
        t.fair.alpha(0.4)
    };
    let mut frame = tile_frame(t, &id, edge, video);
    if drag.is_some_and(|drag| drag.id == id) {
        frame = frame.opacity(0.45);
    }
    let hover_id = id.clone();
    frame = frame.on_hover_change(move |s: &mut App, hovering, _| {
        if hovering {
            s.ui.stream_hover = Some(hover_id.clone());
        } else if s.ui.stream_hover.as_deref() == Some(hover_id.as_str()) {
            s.ui.stream_hover = None;
        }
    });
    // A small tile's bar is just who it is and their sound; a larger one's has the controls.
    let thumbnail = mode == Mode::Thumbnail;
    let bar = if thumbnail {
        let dot = if receiving {
            lit_dot(t.live)
        } else {
            pulse(t.fair)
        };
        match watch.own {
            Some(key) => label_row(
                t,
                own_share(s, key).map_or("You", share_title).to_owned(),
                dot,
            )
            .child(hide_preview_button(t, key, false)),
            None => thumbnail_label(s, t, watch.stream.publisher, dot).child(mute_button(
                s,
                t,
                watch,
                Variant::Floating,
            )),
        }
    } else {
        controls(s, t, watch, mode, width - 16.0)
    };
    let bar = if several {
        moves(bar, &watch.stream, mode)
    } else {
        bar
    };
    // The bar floats over the bottom of the picture while the pointer is over this stream, and
    // stays while it connects, so the picture has the whole box.
    let overlay = (bar_up || !receiving).then(|| {
        col()
            // A bar of its own in each size, so when the stream changes size one bar fades into
            // the next rather than its buttons sliding over each other.
            .key(match mode {
                Mode::Thumbnail => "tile-overlay-small",
                Mode::Grid => "tile-overlay-grid",
                Mode::Stage | Mode::Solo => "tile-overlay-large",
            })
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .padding(if thumbnail { 4.0 } else { 8.0 })
            .child(
                frosted(t, holds_overlays(bar))
                    .key("tile-bar")
                    .self_center()
                    .radius(if thumbnail {
                        radius::CONTROL
                    } else {
                        radius::CARD
                    }),
            )
            .transition(Transition::opacity())
    });
    frame.children(overlay)
}

/// The box around a stream's picture. A preview and its watched tile share the key, so pressing
/// Watch keeps the box and swaps what is in it.
fn tile_frame(t: &Theme, id: &str, edge: Color, video: El) -> El {
    col()
        .key(format!("tile-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, edge)
        .clip_rounded(radius::CARD)
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .motion(motion::SETTLE)
        .child(video)
}

fn thumbnail_label(s: &App, t: &Theme, publisher: u16, dot: El) -> El {
    label_row(t, publisher_name(s, publisher), dot)
}

/// A small tile's line under its picture: the dot, then who it is.
fn label_row(t: &Theme, name: String, dot: El) -> El {
    row()
        .w_full()
        .pl(8.0)
        .pr(2.0)
        .py(2.0)
        .min_h(32.0)
        .gap(6.0)
        .center_y()
        .child(dot)
        .child(
            text(name)
                .font(ty::SMALL)
                .color(t.text)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// A running stream you haven't joined: the box it will play in, with Watch in the centre.
fn preview(s: &App, t: &Theme, stream: &streaming::StreamInfo, supported: bool, mode: Mode) -> El {
    let blocked = watch_blocked(s, supported, stream);
    let thumbnail = mode == Mode::Thumbnail;
    let watch = button(
        t,
        &format!("watch-{}", stream.id),
        // A thumbnail is too narrow for the reason, which stays in the tooltip.
        if thumbnail {
            "Watch"
        } else {
            blocked.unwrap_or("Watch")
        },
        blocked.is_none().then_some(&icons::MONITOR_PLAY),
        if blocked.is_none() {
            Variant::Primary
        } else {
            Variant::Secondary
        },
        blocked
            .is_none()
            .then(|| Message::WatchStream(stream.id.clone())),
    )
    .help(blocked.unwrap_or("Join this stream"));
    // Lit from above, so the box reads as a screen waiting rather than a hole in the pane.
    let video = el()
        .key("video")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(t.screen)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, Color::WHITE.alpha(0.07)),
                (1.0, Color::WHITE.alpha(0.0)),
            ],
        )
        .center();
    if thumbnail {
        // Who it is over the way in, inside the box, so the box is all picture once watched.
        let name = row()
            .gap(6.0)
            .center_y()
            .min_w(0.0)
            .px(8.0)
            .child(lit_dot(t.live))
            .child(
                text(publisher_name(s, stream.publisher))
                    .font(ty::SMALL)
                    .color(Color::WHITE.alpha(0.86))
                    .truncate_fade()
                    .min_w(0.0),
            );
        return tile_frame(
            t,
            &stream.id,
            t.hairline,
            video.child(col().gap(8.0).center().min_w(0.0).child(name).child(watch)),
        );
    }
    let viewers = match stream.viewers {
        1 => "1 viewer".to_owned(),
        count => format!("{count} viewers"),
    };
    let audio = if stream.has_audio {
        "Includes audio"
    } else {
        "No audio"
    };
    let (title, subtitle) = stream_lines(s, stream);
    let publisher = publisher_name(s, stream.publisher);
    // Who is sharing, what, and the way in, together where the picture will be. The screen is
    // dark on every palette, so its ink is white rather than the theme's.
    let offer = col()
        .key("controls")
        .max_w(420.0)
        .px(16.0)
        .gap(12.0)
        .center()
        .child(
            el().size(44.0, 44.0)
                .radius(22.0)
                .center()
                .fill(super::home::tile_colour(&publisher))
                .a11y_hidden()
                .child(
                    text(super::home::initials(&publisher))
                        .font(ty::BODY_STRONG)
                        .color(Color::WHITE),
                ),
        )
        .child(
            col()
                .key("stream-name")
                .gap(3.0)
                .center()
                .min_w(0.0)
                .help(format!("{} · {publisher}", stream.name))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .min_w(0.0)
                        .child(lit_dot(t.live))
                        .child(
                            text(title)
                                .font(ty::TITLE)
                                .color(Color::WHITE.alpha(0.94))
                                .truncate_fade()
                                .min_w(0.0),
                        ),
                )
                .child(
                    text(format!("{subtitle} · {viewers} · {audio}"))
                        .font(ty::SMALL)
                        .color(Color::WHITE.alpha(0.6))
                        .truncate_fade()
                        .min_w(0.0),
                ),
        )
        .child(watch);
    tile_frame(t, &stream.id, t.hairline, video.child(offer))
}

/// A stream's volume slider: up to 300%. Each stream has its own, and each streamer's streams
/// start where theirs were left.
const STREAM_VOLUME: Range = Range {
    min: 0,
    max: streaming::MAX_VOLUME as i32,
    step: 1,
    key_step: 5,
};

/// A stream's two lines: what it shows over who shares it, or the publisher first when the
/// stream's own name only says it is a screen share.
fn stream_lines(s: &App, stream: &streaming::StreamInfo) -> (String, String) {
    if let Some(share) = s
        .server()
        .streaming
        .watching(&stream.id)
        .and_then(|watch| watch.own)
        .and_then(|key| own_share(s, key))
    {
        let words = format!("{} · {}", share.source, watching_words(share));
        return (share_title(share).to_owned(), words);
    }
    let publisher = publisher_name(s, stream.publisher);
    if publishing::generic_name(&stream.name) {
        (publisher, stream.name.clone())
    } else {
        (stream.name.clone(), publisher)
    }
}

/// One of your shares, by key.
fn own_share(s: &App, key: u64) -> Option<&Status> {
    s.server().streaming.sharing.share(key)
}

/// Takes your own picture off the stage; the share itself runs on.
fn hide_preview_button(t: &Theme, key: u64, words: bool) -> El {
    bar_button(
        t,
        "hide-preview",
        &icons::EYE_OFF,
        words.then_some(HIDE_PREVIEW),
        "Hide your preview. Your share carries on",
        Variant::Floating,
        Some(Message::PreviewShare(Some(key), false)),
    )
}

/// Mutes a stream's sound, or brings it back; a stream without sound gets nothing. The
/// streamer's other streams keep their own.
fn mute_button(s: &App, t: &Theme, watch: &Watching, variant: Variant) -> El {
    if !(watch.stream.has_audio || watch.stats.audio) {
        return el();
    }
    let muted = s.server().streaming.volume(&watch.stream.id) == 0;
    icon_button(
        t,
        "stream-mute",
        if muted {
            &icons::VOLUME_OFF
        } else {
            &icons::VOLUME_2
        },
        if muted {
            "Unmute stream"
        } else {
            "Mute stream"
        },
        variant,
        Some(Message::ToggleStreamMute(watch.stream.id.clone())),
    )
}

/// Evens out a stream's sound, lit while it does, or plays it as it comes. It sits beside the
/// stream's volume and switches that stream alone; Settings > Streaming > Even out streams
/// says how every stream starts.
fn even_out_button(s: &App, t: &Theme, watch: &Watching, words: bool) -> El {
    let on = s.server().streaming.evened(&watch.stream.id);
    bar_button(
        t,
        "stream-even-out",
        &icons::FOLD_VERTICAL,
        words.then_some(EVEN_OUT),
        if on {
            "Evening out this stream's sound. Play it as it comes"
        } else {
            "Even out this stream's sound: quiet parts up, loud ones down"
        },
        if on {
            Variant::Active
        } else {
            Variant::Floating
        },
        Some(Message::ToggleStreamEvenOut(watch.stream.id.clone())),
    )
}

/// Roughly how wide a line of text is set, in points, for deciding what fits beside it.
fn text_width(line: &str, points: f32) -> f32 {
    line.chars().count() as f32 * points * 0.56
}

/// The words on a large stream's bar, beside Full Screen.
const EVEN_OUT: &str = "Even Out";
const STOP_WATCHING: &str = "Stop Watching";
const HIDE_PREVIEW: &str = "Hide Preview";
/// The gap between the things on a stream's bar.
const BAR_GAP: f32 = 8.0;
/// Room for the volume in figures, up to 300%.
const VOLUME_FIGURES: f32 = 34.0;
/// The widest a large stream's name gets before it is cut short.
const LARGE_NAME: f32 = 260.0;
/// The widest bar over a box in the grid. Past it the name and the buttons drift apart.
const GRID_BAR: f32 = 560.0;

/// A stream's bar: who and what it is, then its sound, its size and the way out. Over a large
/// stream it is as wide as what it holds and its buttons carry words; `width` is the most it
/// may take. What doesn't fit gives way, the words first and the name last.
fn controls(s: &App, t: &Theme, watch: &Watching, mode: Mode, width: f32) -> El {
    let id = watch.stream.id.clone();
    let publisher = watch.stream.publisher;
    let volume = s.server().streaming.volume(&id);
    let receiving = watch.phase == streaming::Phase::Receiving;
    let (title, subtitle) = stream_lines(s, &watch.stream);
    let audio = watch.stream.has_audio || watch.stats.audio;
    let large = matches!(mode, Mode::Stage | Mode::Solo);
    let width = if large { width } else { width.min(GRID_BAR) };
    let hide_others = mode == Mode::Stage && others(s) > 0;
    let unfocus = mode == Mode::Stage && s.server().streaming.watching.len() > 1;
    let buttons = [audio, hide_others, unfocus, large, true]
        .into_iter()
        .filter(|on| *on)
        .count() as f32;
    let (title_font, subtitle_font) = if large {
        (ty::SUBTITLE, ty::SMALL)
    } else {
        (ty::BODY_STRONG, ty::CAPTION)
    };
    let (title_size, subtitle_size) = if large { (14.0, 11.5) } else { (13.0, 11.0) };
    let lines_width = |title: &str, subtitle: &str| {
        text_width(title, title_size).max(text_width(subtitle, subtitle_size))
    };
    let name_width = if large {
        lines_width(&title, &subtitle)
    } else {
        // Tiles in a grid answer together, from the longest name, so neighbours look alike.
        s.server()
            .streaming
            .watching
            .iter()
            .map(|other| {
                let (title, subtitle) = stream_lines(s, &other.stream);
                lines_width(&title, &subtitle)
            })
            .fold(0.0, f32::max)
    };
    let name_wants = name_width.min(if large { 220.0 } else { 160.0 });
    // The name matters more than anything beside it. Each of these shows only where the name
    // still fits beside it and everything before it, so the last here is the first to go.
    let mut room = width - 36.0 - buttons * (size::ICON_BUTTON + BAR_GAP);
    let mut fits = |wanted: bool, cost: f32| {
        let fits = wanted && room - cost >= name_wants;
        if fits {
            room -= cost;
        }
        fits
    };
    let more = |words: &str| worded_width(words) - size::ICON_BUTTON;
    let slider_width = if large { 120.0 } else { 64.0 };
    let volume_slider = fits(audio, slider_width + BAR_GAP);
    let even_out = fits(volume_slider, size::ICON_BUTTON + BAR_GAP);
    // The hairlines between a large stream's name, sound, size and way out.
    let rules = if audio { 3.0 } else { 2.0 };
    let ruled = fits(large && even_out == audio, rules * (1.0 + BAR_GAP));
    // The way out keeps its words longest: no glyph says it as plainly.
    let leave = if watch.own.is_some() {
        HIDE_PREVIEW
    } else {
        STOP_WATCHING
    };
    let leave_words = fits(ruled, more(leave));
    let figures = fits(leave_words && audio, VOLUME_FIGURES + BAR_GAP);
    let words = fits(
        leave_words && figures == audio,
        more(fullscreen_words(s)) + if audio { more(EVEN_OUT) } else { 0.0 },
    );
    let rule = || ruled.then(|| vertical_divider(t, 20.0));
    let name = col()
        .key("stream-name")
        .min_w(0.0)
        .gap(1.0)
        .help(if watch.own.is_some() {
            "Your own picture, as viewers get it. Only you see it here.".to_owned()
        } else {
            format!("{} · {}", watch.stream.name, publisher_name(s, publisher))
        })
        .child(text(title).font(title_font).color(t.text).truncate_fade())
        .child(
            text(if receiving {
                subtitle
            } else {
                format!("{subtitle} · {}", watch.phase.label())
            })
            .font(subtitle_font)
            .color(t.muted)
            .truncate_fade(),
        );
    // A large stream's bar is as wide as what it holds, so its controls sit beside the name; a
    // box in the grid has them at its trailing edge, under each other.
    let name = if large {
        name.max_w(LARGE_NAME)
    } else {
        name.grow(1.0)
    };
    let mut bar = row()
        .key("controls")
        .max_w(width)
        .px(10.0)
        .py(8.0)
        .gap(BAR_GAP)
        .center_y()
        .child(if receiving {
            lit_dot(t.live)
        } else {
            pulse(t.fair)
        })
        .child(name);
    if !large {
        bar = bar.w_full();
    }
    // A share can turn its audio on after it was announced without; audio arriving counts.
    if audio {
        bar = bar
            .children(rule())
            .child(mute_button(s, t, watch, Variant::Floating));
        // In a narrow box the name matters more; the large stream brings the slider back.
        if volume_slider {
            bar = bar.child(
                el().w(slider_width).child(
                    slider_with_home(
                        t,
                        "stream-volume",
                        "Stream volume",
                        i32::from(volume),
                        format!("{volume}%"),
                        STREAM_VOLUME,
                        Some(100),
                        {
                            let id = id.clone();
                            move |s: &App| i32::from(s.server().streaming.volume(&id))
                        },
                        {
                            let id = id.clone();
                            move |value| {
                                Message::StreamVolume(
                                    id.clone(),
                                    value.clamp(0, STREAM_VOLUME.max) as u16,
                                )
                            }
                        },
                    )
                    .help(format!(
                        "Stream volume: {volume}%. Above 100% it is amplified; double-click for 100%."
                    )),
                ),
            );
            if figures {
                bar = bar.child(
                    el().w(VOLUME_FIGURES)
                        .a11y_hidden()
                        .child(text(format!("{volume}%")).font(ty::NUMERIC).color(t.text)),
                );
            }
            if even_out {
                bar = bar.child(even_out_button(s, t, watch, words));
            }
        }
    }
    bar = bar.children(rule());
    if hide_others {
        let beside = s.server().streaming.strip == Strip::Beside;
        bar = bar.child(icon_button(
            t,
            "hide-others",
            if beside {
                &icons::PANEL_RIGHT_CLOSE
            } else {
                &icons::PANEL_BOTTOM_CLOSE
            },
            "Hide the other streams so this one fills the pane",
            Variant::Floating,
            Some(Message::HideOtherStreams(true)),
        ));
    }
    if unfocus {
        bar = bar.child(icon_button(
            t,
            "unfocus",
            &icons::LAYOUT_GRID,
            "Show every stream side by side (Esc)",
            Variant::Floating,
            Some(Message::StreamLayout(None)),
        ));
    }
    if large {
        bar = bar.child(fullscreen_button(s, t, &id, words));
    }
    bar = bar.children(rule());
    if let Some(key) = watch.own {
        return bar.child(hide_preview_button(t, key, leave_words));
    }
    bar.child(bar_button(
        t,
        "stop-watching",
        // With its words it is the button Stop All is; a bare square says nothing, an × does.
        if leave_words { &icons::STOP } else { &icons::X },
        leave_words.then_some(STOP_WATCHING),
        "Stop watching",
        if leave_words {
            Variant::Secondary
        } else {
            Variant::Floating
        },
        Some(Message::StopWatching(Some(id))),
    ))
}

/// How far a stream's trouble sign steps down while the toolbar floats over the top right.
const TOOLS_CLEARANCE: f32 = 72.0;

/// A stream's trouble over the top right of its picture: what is wrong and whose side it is
/// most likely on, in a few words, with the reasoning in the tooltip. A small tile shows the
/// sign alone.
fn trouble(t: &Theme, problem: health::Problem, compact: bool) -> El {
    use health::Trouble;
    let glyph = match (problem.trouble, problem.reconnecting) {
        (Trouble::YourComputer, _) => &icons::CPU,
        (Trouble::StreamerPaused, _) => &icons::MONITOR_PAUSE,
        (Trouble::Yours, false) => &icons::WIFI,
        (Trouble::Yours, true) => &icons::WIFI_OFF,
        (Trouble::Streamers, _) => &icons::SCREEN_SHARE,
        (Trouble::Between, false) => &icons::TRIANGLE_ALERT,
        (Trouble::Between, true) => &icons::ROTATE_CW,
    };
    let colour = if problem.serious() { t.poor } else { t.fair };
    let help = format!(
        "{}
{}",
        problem.label(),
        problem.explanation()
    );
    let mut badge = row()
        .key("trouble")
        .gap(6.0)
        .center_y()
        .px(if compact { 4.0 } else { 9.0 })
        .py(if compact { 4.0 } else { 5.0 })
        .min_w(0.0)
        .radius(radius::ROW)
        .fill(t.surface.alpha(0.94))
        .border(1.0, colour.alpha(0.55))
        .help(help.clone())
        .label(help)
        .transition(Transition::opacity())
        .child(icon(glyph, 14.0).color(colour));
    if !compact {
        badge = badge.child(
            text(problem.label())
                .font(ty::SMALL)
                .color(t.text)
                .min_w(0.0)
                .truncate_fade(),
        );
    }
    badge
}

/// Codec, size, frame rate and transport, over the corner of the picture.
fn stats(s: &App, watch: &Watching) -> El {
    let stats = &watch.stats;
    let line = |value: String| {
        text(value)
            .font(ty::CAPTION)
            .color(Color::WHITE.alpha(0.85))
    };
    let mut panel = col()
        .key("stats")
        .gap(2.0)
        .px(10.0)
        .py(8.0)
        .radius(radius::ROW)
        .fill(Color::BLACK.alpha(0.62))
        .a11y_hidden()
        .child(
            text(format!(
                "{} · {}×{} · {:.1} fps",
                if stats.codec.is_empty() {
                    "Negotiating codec"
                } else {
                    &stats.codec
                },
                stats.width,
                stats.height,
                stats.fps
            ))
            .font(ty::NUMERIC)
            .color(Color::WHITE),
        )
        .child(line(format!(
            "{} packets · {} frames · {} shown · {}",
            stats.packets,
            stats.decoded_frames,
            s.server().streaming.surfaces.get(watch.slot).presented(),
            usage::format_bytes(stats.bytes as f64)
        )))
        .child(line(format!(
            "Decoder: {} · ICE: {}",
            if stats.decoder.is_empty() {
                "—"
            } else {
                &stats.decoder
            },
            if stats.ice_path.is_empty() {
                "—"
            } else {
                &stats.ice_path
            }
        )));
    if !stats.codec_parameters.is_empty() {
        panel = panel.child(line(stats.codec_parameters.clone()));
    }
    if !stats.publisher_version.is_empty() {
        panel = panel.child(line(format!("Publisher: {}", stats.publisher_version)));
    }
    if !watch.detail.is_empty() {
        panel = panel.child(line(watch.detail.clone()));
    }
    let _ = s;
    panel
}

/// What to share, laid out rather than behind a menu: Screen, Window or Camera, then the
/// screens as small pictures to click, or the windows or cameras as rows beside a picture of the
/// chosen one. The main screen starts chosen, so Go Live works at once.
fn source_picker(s: &App, t: &Theme, k: &Kit) -> El {
    let sharing = &s.server().streaming.sharing;
    let groups: Vec<SourceGroup> = SourceGroup::ALL
        .into_iter()
        .filter(|group| {
            sharing
                .sources
                .iter()
                .any(|source| SourceGroup::of(&source.kind) == *group)
        })
        .collect();
    let current = sharing
        .selected
        .as_ref()
        .map(|source| SourceGroup::of(&source.kind))
        .or(s.ui.share_group)
        .filter(|group| groups.contains(group))
        .or(groups.first().copied());
    let mut header = row().w_full().gap(10.0).center_y();
    header = if groups.is_empty() {
        header.child(muted(
            t,
            if sharing.loading {
                "Looking for screens, windows and cameras…"
            } else {
                "No screen, window or camera found."
            },
        ))
    } else {
        header.child(choice(
            t,
            "share-group",
            "What to share",
            groups
                .iter()
                .map(|group| {
                    (
                        group_icon(*group),
                        group.label(),
                        Message::ShareGroup(*group),
                    )
                })
                .collect(),
            current.and_then(|current| groups.iter().position(|group| *group == current)),
        ))
    };
    header = header.child(el().grow(1.0)).child(icon_button(
        t,
        "find-sources",
        &icons::REFRESH,
        "Refresh screens, windows and cameras",
        Variant::Ghost,
        (!sharing.loading).then_some(Message::RefreshShareSources),
    ));
    let picker = col().key("share-source").w_full().gap(12.0).child(header);
    match current {
        Some(SourceGroup::Screen) => picker.child(screen_tiles(s, t)),
        Some(group) => picker.child(source_rows(s, t, k, group)),
        None => picker,
    }
}

fn group_icon(group: SourceGroup) -> &'static rune::Icon {
    match group {
        SourceGroup::Screen => &icons::MONITOR,
        SourceGroup::Window => &icons::APP_WINDOW,
        SourceGroup::Camera => &icons::VIDEO,
    }
}

/// Every screen as a small picture with its name below; a click picks it.
fn screen_tiles(s: &App, t: &Theme) -> El {
    let sharing = &s.server().streaming.sharing;
    let mut tiles = row()
        .key("share-screens")
        .w_full()
        .gap(SHARE_TILE_GAP)
        .flex_wrap();
    let mut screens: Vec<&ShareSource> = sharing
        .sources
        .iter()
        .filter(|source| SourceGroup::of(&source.kind) == SourceGroup::Screen)
        .collect();
    screens.sort_by_key(|source| !s.ui.quick_sources.iter().any(|q| q.kind == source.kind));
    for (index, source) in screens.into_iter().enumerate() {
        let on = sharing.selected.as_ref() == Some(source);
        let busy = sharing.in_use(source);
        let mut tile = col()
            .key(format!("share-screen-{index}"))
            .role("radio")
            .label(source.name.clone())
            .w(SHARE_TILE_WIDTH)
            .gap(6.0)
            .child(source_frame(s, t, Some(source), on))
            .child(
                text(if busy {
                    format!("{} · {IN_USE}", source.name)
                } else {
                    source.name.clone()
                })
                .font(ty::CAPTION)
                .color(if on { t.text } else { t.muted })
                .truncate_fade()
                .a11y_hidden(),
            );
        if busy {
            tile = tile.opacity(0.5).help(IN_USE_HELP);
        } else if !on {
            tile = tile
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press(super::send(Message::ShareSource(source.clone())));
        }
        tiles = tiles.child(tile);
    }
    tiles
}

/// A source's picture at tile size: the still once taken, outlined in the accent while chosen.
fn source_frame(s: &App, t: &Theme, source: Option<&ShareSource>, on: bool) -> El {
    let sharing = &s.server().streaming.sharing;
    let caption = |words: &'static str| {
        text(words)
            .font(ty::CAPTION)
            .color(Color::WHITE.alpha(0.6))
            .align(rune::Align::Center)
            .w_full()
            .wrap()
    };
    let content = match source {
        None => caption("Pick one on the right"),
        // A Mac asks which screen or window once sharing starts, with its own previews.
        Some(source) if source.kind == SourceKind::Screen(None) => col()
            .w_full()
            .gap(6.0)
            .center()
            .px(10.0)
            .child(icon(&icons::MONITOR_UP, 18.0).color(Color::WHITE.alpha(0.6)))
            .child(caption("Your Mac asks which one when you go live")),
        Some(source) => match sharing.preview(source) {
            Some(PreviewState::Ready(pixels)) => {
                el().w_full().h_full().pixels_fit(pixels, SurfaceFit::Fit)
            }
            Some(PreviewState::Unavailable) => caption("No preview"),
            _ => pulse(t.accent),
        },
    };
    let picture = el()
        .w_full()
        .h_full()
        .radius(radius::ROW)
        .clip_rounded(radius::ROW)
        .fill(Color::BLACK)
        .border(1.0, t.hairline)
        .center()
        .child(content);
    let ring = el()
        .w(SHARE_TILE_WIDTH)
        .h(SHARE_TILE_HEIGHT)
        .padding(3.0)
        .radius(radius::ROW + 3.0);
    if on {
        ring.border(2.0, t.accent).child(picture)
    } else {
        ring.child(picture)
    }
}

/// Windows or cameras as rows, the game being played first, beside a picture of the chosen one.
fn source_rows(s: &App, t: &Theme, k: &Kit, group: SourceGroup) -> El {
    let sharing = &s.server().streaming.sharing;
    let game = |source: &ShareSource| {
        group == SourceGroup::Window && s.ui.quick_sources.iter().any(|q| q.kind == source.kind)
    };
    let mut sources: Vec<&ShareSource> = sharing
        .sources
        .iter()
        .filter(|source| SourceGroup::of(&source.kind) == group)
        .collect();
    sources.sort_by_key(|source| !game(source));
    let mut rows = col().key("share-rows").w_full().gap(2.0);
    for (index, source) in sources.iter().enumerate() {
        let on = sharing.selected.as_ref() == Some(*source);
        let busy = sharing.in_use(source);
        let glyph = if game(source) {
            &icons::GAMEPAD
        } else {
            group_icon(group)
        };
        let mut line = row()
            .key(format!("share-row-{index}"))
            .role("radio")
            .label(source.name.clone())
            .w_full()
            .h(SHARE_ROW)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(radius::ROW)
            .child(
                icon(glyph, 14.0)
                    .color(if on { t.accent } else { t.muted })
                    .a11y_hidden(),
            )
            .child(
                text(source.name.clone())
                    .font(ty::BODY)
                    .color(if on { t.text } else { t.muted })
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            )
            .children(busy.then(|| faint(t, IN_USE)));
        line = if busy {
            line.opacity(0.6).help(IN_USE_HELP)
        } else if on {
            line.fill(t.wash(0.08))
        } else {
            line.focusable(true)
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.05))
                .press(t.wash(0.09))
                .on_press(super::send(Message::ShareSource((*source).clone())))
        };
        rows = rows.child(line);
    }
    let chosen = sharing
        .selected
        .as_ref()
        .filter(|source| SourceGroup::of(&source.kind) == group);
    row()
        .key("share-pick")
        .w_full()
        .gap(SHARE_TILE_GAP)
        .items_start()
        .child(source_frame(s, t, chosen, chosen.is_some()))
        .child(
            el().grow(1.0).min_w(0.0).child(
                k.scroll_bar(
                    col()
                        .key("share-rows-scroll")
                        .w_full()
                        .max_h(SHARE_ROW * 4.5 + 8.0)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(8.0)
                        .child(rows),
                ),
            ),
        )
}

/// What a source already shared says in the picker.
const IN_USE: &str = "Sharing";
const IN_USE_HELP: &str =
    "You share this already. Its card beside the voice buttons changes or stops it.";

/// Choosing what to share, its quality and audio; or, for a running share, who watches.
pub fn share_dialog(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    if !s.server().streaming.share_open {
        return;
    }
    let sharing = &s.server().streaming.sharing;
    let editing = sharing.editing_share();
    let mut menus = Vec::new();
    let height = cx
        .layout_size("window")
        .map_or(s.window_size.1, |size| size[1]);
    let actions;
    let mut body = col().key("share-body").w_full().px(16.0).pb(16.0).gap(14.0);
    if let Some(status) = editing {
        // One line on what runs, then who watches, then the settings that change live.
        let mut summary = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(lit_dot(t.live))
            .child(
                text(if status.source.is_empty() {
                    format!(
                        "{} / {} watching",
                        status.viewers.len(),
                        streaming::publishing::MAX_VIEWERS
                    )
                } else {
                    format!(
                        "{} · {} / {} watching",
                        status.source,
                        status.viewers.len(),
                        streaming::publishing::MAX_VIEWERS
                    )
                })
                .font(ty::BODY_STRONG)
                .color(t.text)
                .min_w(0.0)
                .truncate_fade(),
            );
        if !status.detail.is_empty() {
            summary = summary.child(
                faint(t, format!("· {}", status.detail))
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate_fade(),
            );
        }
        body = body.child(summary);
        if sharing.audio {
            body = body.child(meter(
                t,
                "share-audio-level",
                status.audio_level.min(1.0),
                t.live,
            ));
        }
        for (id, name, ready) in &status.viewers {
            body = body.child(
                row()
                    .key(format!("viewer-{id}"))
                    .gap(8.0)
                    .center_y()
                    .child(el().size(6.0, 6.0).radius(3.0).fill(if *ready {
                        t.good
                    } else {
                        t.fair
                    }))
                    .child(
                        text(format!(
                            "{name} · {}",
                            if *ready { "Connected" } else { "Connecting…" }
                        ))
                        .font(ty::BODY)
                        .color(t.text),
                    ),
            );
        }
        for (id, name) in &status.requests {
            body = body.child(request_inline(t, status, *id, name));
        }
        body = body.child(divider(t));
        // Quality and sound change while live; what is shared and who may watch stay.
        body = audio_field(s, k, quality_fields(s, t, k, body, false, &mut menus));
        actions = row()
            .w_full()
            .gap(size::GAP)
            .child(el().grow(1.0))
            .child(button(
                t,
                "close-share",
                "Close",
                None,
                Variant::Secondary,
                Some(Message::CloseShare),
            ))
            .child(button(
                t,
                "stop-sharing-dialog",
                "Stop Sharing",
                Some(&icons::STOP),
                Variant::Danger,
                Some(Message::StopSharing(Some(status.key))),
            ));
    } else {
        body = body.child(source_picker(s, t, k));
        body = audio_field(s, k, quality_fields(s, t, k, body, true, &mut menus));
        if sharing.audio && sharing.shares.iter().any(|share| share.system_audio) {
            body = body.child(faint(
                t,
                "Your other share sends system audio already; viewers of both would hear it twice.",
            ));
        }
        if !sharing.ended.is_empty() {
            body = body.child(muted(t, sharing.ended.clone()));
        }
        let ready = sharing
            .selected
            .as_ref()
            .is_some_and(|source| !sharing.in_use(source));
        actions = row()
            .w_full()
            .gap(size::GAP)
            .center_y()
            .child(el().grow(1.0))
            .child(button(
                t,
                "cancel-share",
                "Cancel",
                None,
                Variant::Secondary,
                Some(Message::CloseShare),
            ))
            .child(
                button(
                    t,
                    "start-sharing",
                    "Go Live",
                    Some(&icons::MONITOR_UP),
                    Variant::Primary,
                    (!sharing.loading && ready && !sharing.full()).then_some(Message::StartSharing),
                )
                .default_button(),
            );
    }
    Dialog::new(
        "share",
        match editing {
            Some(status) => share_title(status),
            None if sharing.active() => "Share another screen or camera",
            None => "Share screen or camera",
        },
    )
    .open(true)
    .fit()
    .width(560.0)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CloseShare);
        s.sync_fields();
    })
    .child(
        k.scroll_bar(
            col()
                .key("share-scroll")
                .w_full()
                .min_h(0.0)
                // The centred dialog stays below Windows' in-app window buttons.
                .max_h((height - 180.0 - if cfg!(windows) { 72.0 } else { 0.0 }).max(220.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_edge_fade(12.0)
                .child(body),
        ),
    )
    .child(el().w_full().padding(16.0).child(actions))
    .build(k, layer);
    layer.extend(menus);
}

/// Performance or Quality, and while choosing a share also who may watch at the far end,
/// with one line saying what it sends and a toggle for every value one by one. Editing a value
/// there makes the line read "Custom" until a preset is picked again.
fn quality_fields(s: &App, t: &Theme, k: &Kit, body: El, privacy: bool, menus: &mut Vec<El>) -> El {
    let sharing = &s.server().streaming.sharing;
    let quality = sharing.quality;
    let preset = quality.preset();
    let advanced = s.ui.share_advanced;
    let choices = row().w_full().gap(16.0).items_end().child(
        col()
            .gap(10.0)
            .child(field_label(t, "Preset"))
            .child(choice_with_help(
                t,
                "share-preset",
                "Preset",
                Preset::ALL
                    .iter()
                    .map(|p| {
                        let glyph = match p {
                            Preset::Performance => &icons::GAUGE,
                            Preset::Smooth => &icons::GAMEPAD,
                            Preset::Quality => &icons::SPARKLES,
                        };
                        (
                            glyph,
                            p.label(),
                            p.help(),
                            Message::ShareQuality(p.quality()),
                        )
                    })
                    .collect(),
                Preset::ALL.iter().position(|p| Some(*p) == preset),
            )),
    );
    // Set once and left alone, so it comes after the preset, with what it means beside it.
    let privacy = privacy.then(|| {
        col()
            .key("share-privacy-field")
            .w_full()
            .gap(10.0)
            .child(field_label(t, "Privacy"))
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(choice(
                        t,
                        "share-privacy",
                        "Privacy",
                        Access::ALL
                            .iter()
                            .map(|access| {
                                let glyph = match access {
                                    Access::Public => &icons::GLOBE,
                                    Access::Private => &icons::LOCK,
                                };
                                (glyph, access.label(), Message::ShareAccess(*access))
                            })
                            .collect(),
                        Access::ALL.iter().position(|a| *a == sharing.access),
                    ))
                    .child(
                        faint(t, sharing.access.help())
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate_fade(),
                    ),
            )
    });
    let mut line = format!(
        "{} · {} fps · up to {:.1} Mbit/s per viewer, {:.0} Mbit/s with {} watching",
        quality.resolution.label(),
        quality.frame_rate,
        quality.upload_mbps(),
        quality.upload_mbps() * streaming::publishing::MAX_VIEWERS as f64,
        streaming::publishing::MAX_VIEWERS
    );
    if preset.is_none() {
        line = format!("Custom · {line}");
    }
    let body = body.child(choices).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .mt(-6.0)
            .child(faint(t, line).grow(1.0).min_w(0.0).truncate_fade())
            .child(button(
                t,
                "share-advanced",
                "Advanced",
                Some(if advanced {
                    &icons::CHEVRON_UP
                } else {
                    &icons::CHEVRON_DOWN
                }),
                Variant::Ghost,
                Some(Message::ShareAdvanced(!advanced)),
            )),
    );
    let body = body.children(privacy);
    if advanced {
        advanced_fields(s, t, k, body, menus)
    } else {
        body
    }
}

/// Resolution, frame rate, bitrates, what gives way, and the audio output, one by one.
fn advanced_fields(s: &App, t: &Theme, k: &Kit, body: El, menus: &mut Vec<El>) -> El {
    let sharing = &s.server().streaming.sharing;
    let quality = sharing.quality;
    let mut body = body
        .child(
            row()
                .w_full()
                .gap(16.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(10.0)
                        .child(field_label(t, "Resolution"))
                        .child(resolution_picker(s, k, menus)),
                )
                .child(col().grow(1.0).min_w(0.0).child(quality_slider(
                    t,
                    "share-fps",
                    "Frame rate",
                    quality.frame_rate as i32,
                    format!("{} fps", quality.frame_rate),
                    Range {
                        min: 5,
                        max: 60,
                        step: 1,
                        key_step: 1,
                    },
                    |s: &App| s.server().streaming.sharing.quality.frame_rate as i32,
                    |value| Message::ShareFrameRate(value as u32),
                ))),
        )
        .child(quality_slider(
            t,
            "share-video-bitrate",
            "Video bitrate per viewer",
            quality.video_kbps as i32,
            format!("{} kbps", quality.video_kbps),
            Range {
                min: 250,
                max: 20_000,
                step: 50,
                key_step: 50,
            },
            |s: &App| s.server().streaming.sharing.quality.video_kbps as i32,
            |value| Message::ShareVideoBitrate(value as u32),
        ))
        .child(field_label(t, "When the connection struggles"))
        .child(
            SegmentedControl::new(
                &Struggle::ALL.map(Struggle::label),
                Struggle::ALL.iter().position(|s| *s == quality.struggle),
            )
            .label("When the connection struggles")
            .on_pick(|s: &mut App, index, tx| {
                dispatch(s, tx, Message::ShareStruggle(Struggle::ALL[index]));
            })
            .build(k),
        );
    if sharing.audio {
        let outputs: Vec<String> = s.devices.outputs.iter().map(|d| d.name.clone()).collect();
        let current = sharing
            .audio_device
            .as_ref()
            .or(s.devices.output.as_ref())
            .map(|device| device.name.clone());
        body = body
            .child(field_label(t, "System audio from"))
            .child(picker(
                k,
                s,
                "share-output",
                outputs,
                current.as_deref(),
                "System audio output",
                true,
                SHARE_PICKER,
                {
                    let outputs = s.devices.outputs.clone();
                    move |index| Message::ShareAudioOutput(outputs[index].clone())
                },
                menus,
            ))
            .child(quality_slider(
                t,
                "share-audio-bitrate",
                "Audio bitrate per viewer",
                quality.audio_kbps as i32,
                format!("{} kbps", quality.audio_kbps),
                Range {
                    min: 32,
                    max: 320,
                    step: 16,
                    key_step: 16,
                },
                |s: &App| s.server().streaming.sharing.quality.audio_kbps as i32,
                |value| Message::ShareAudioBitrate(value as u32),
            ));
    }
    body
}

/// Whether system audio is shared; Flexspeak's own voices and sounds are left out of it.
fn audio_field(s: &App, k: &Kit, body: El) -> El {
    let sharing = &s.server().streaming.sharing;
    body.child(
        Checkbox::new(sharing.audio)
            .label("Share system audio")
            .description(SYSTEM_AUDIO_NOTE)
            .on_toggle_tx(move |s: &mut App, tx| {
                let next = !s.server().streaming.sharing.audio;
                dispatch(s, tx, Message::ShareAudio(next));
            })
            .build(k),
    )
}

fn resolution_picker(s: &App, k: &Kit, menus: &mut Vec<El>) -> El {
    picker(
        k,
        s,
        "share-resolution",
        Resolution::ALL
            .iter()
            .map(|resolution| resolution.label().to_owned())
            .collect(),
        Some(s.server().streaming.sharing.quality.resolution.label()),
        "Resolution",
        true,
        224.0,
        |index| Message::ShareResolution(Resolution::ALL[index]),
        menus,
    )
}

/// The share dialog's pickers span its width.
const SHARE_PICKER: f32 = 480.0;
/// Three source pictures fill the dialog's width, 16:9 like most screens.
const SHARE_TILE_GAP: f32 = 12.0;
const SHARE_TILE_WIDTH: f32 = (528.0 - 2.0 * SHARE_TILE_GAP) / 3.0;
const SHARE_TILE_HEIGHT: f32 = SHARE_TILE_WIDTH * 9.0 / 16.0;
const SHARE_ROW: f32 = 28.0;

fn field_label(t: &Theme, label: &str) -> El {
    text(label.to_owned())
        .font(ty::LABEL)
        .color(t.muted)
        .mb(-6.0)
}

#[allow(clippy::too_many_arguments)]
fn quality_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    current: fn(&App) -> i32,
    on_change: fn(i32) -> Message,
) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(label.to_owned()).font(ty::LABEL).color(t.muted))
                .child(el().grow(1.0))
                .child(text(spoken.clone()).font(ty::NUMERIC).color(t.text)),
        )
        .child(slider(
            t, key, label, value, spoken, range, current, on_change,
        ))
}
