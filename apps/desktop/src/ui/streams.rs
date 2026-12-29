//! The connected right pane: streams in your channel, watched on a stage that fills the pane.
//!
//! One watched stream fills the stage. With several, the first stays large and the others line
//! up below or beside it, or they share the stage in a grid once you choose that. Clicking one
//! makes it large, and dragging one onto another trades their places. Each stream has one bar,
//! over the foot of its picture while the pointer moves there: who it is, its volume (the wheel
//! over the stream turns it too), a ⋯ menu for the rest, full screen and the way out. A
//! right-click on a stream has all of that where the pointer is.
//! Going live is one click in the sidebar or on the empty stage; [`share_dialog`] has everything
//! else. You can run several shares at once, such as a screen and a camera, each with its own
//! line in the sidebar's live bar, and see each one's own picture on the stage beside the streams
//! you watch.

use rune::{
    Align, Color, Cx, Drag, El, Phase, Side, SurfaceFit, Transition, Tx, col, el, icon, row, text,
};
use rune_kit::{Dialog, Kit, Menu, MenuItem, Placement, Switch};

use super::home::VOICE_BUTTON;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{
    Range, Variant, button, choice, choice_of_words, choice_with_help, divider, faint, flush_end,
    icon_button, icon_button_with, lit_dot, meter, muted, picker, pulse, scroll_page, slider,
    slider_with_home, switch_line, vertical_divider,
};
use super::{BarHold, ShareMenu, StreamMenu, TileClick, TileDrag, chat, dispatch, icons, theme};
use crate::monster::facts::thousands;
use crate::streaming::{
    self, Strip, Watching, health, publishing,
    publishing::{
        Access, CAMERA_QUALITY, Preset, PreviewState, Resolution, ShareSource, SourceGroup,
        SourceKind, Status, Struggle, Subject,
    },
};
use crate::{App, Message, usage};

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let supported = supported(s);
    share_dialog(s, cx, t, k, layer);
    drag_ghost(s, t, layer);
    open_menu(s, k, layer);
    let mut pane = col().key("streams").w_full().h_full();
    if s.chat_fills() {
        let live = live_now(s, t, supported);
        return pane.child(chat::page(s, cx, t, k, layer, live));
    }
    if on_stage(s) {
        let floating = fullscreen(s);
        let header = !floating && !solo(s);
        let room = pane_size(s, cx);
        let chat = chat::place(s, cx);
        // With the bar of a stream on its own. One you don't watch yet has no picture for the
        // button to be in the way of.
        let corner = solo(s).then(|| {
            let main = s.server().streaming.stage();
            chat::corner_button(s, t, main.is_none_or(|watch| lone_bar_up(s, watch)))
        });
        pane = pane.child(
            col()
                .key("stage-area")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .on_hover_change(|s: &mut App, hovering, _| {
                    s.ui.streams_hover = hovering;
                    show_overlays(s);
                })
                .on_pointer_move_local(|s: &mut App, at, tx: &mut Tx| {
                    if !pointer_moved(s, (at.x, at.y)) {
                        tx.live_only();
                    }
                })
                .children(header.then(|| stage_header(s, t, k)))
                .child(stage(s, t, k, supported, room, chat))
                .children((floating && !solo(s) && overlays(s)).then(|| stage_tools(s, t, k)))
                // Several streams have it among the stage's tools.
                .children(corner.flatten())
                .children(second_press(s)),
        );
    } else {
        let width = cx
            .layout_size("streams")
            .map_or(s.window_size.0 - s.side_width(), |[width, _]| width);
        pane = pane
            .child(no_streams(s, t, supported, width))
            .children(chat::corner_button(s, t, true));
    }
    pane
}

/// Whether streams fill the pane: one you watch, or one in the channel you could. The large chat
/// leaves it to those you watch.
pub fn on_stage(s: &App) -> bool {
    !s.chat_fills() && (s.server().streaming.active() || !offered(s).is_empty())
}

/// In the large chat's bar while somebody in your channel shares their screen all the same: the
/// way to watch each, which gives the stage back its place.
fn live_now(s: &App, t: &Theme, supported: bool) -> Option<El> {
    let live = unwatched(s);
    if live.is_empty() {
        return None;
    }
    let chips = live.into_iter().map(|stream| {
        let blocked = watch_blocked(s, supported, stream);
        let who = publisher_name(s, stream.publisher);
        let words = match &blocked {
            Some(blocked) => blocked.words.clone(),
            None => format!("Watch {who}"),
        };
        let open = blocked.is_none();
        let what = in_one_line(names(s, stream));
        let help = match watch_help(s, blocked) {
            Some(help) => format!("{what}\n{help}"),
            None => what,
        };
        button(
            t,
            &format!("watch-{}", stream.id),
            words,
            None,
            Variant::Secondary,
            open.then(|| Message::WatchStream(stream.id.clone())),
        )
        .h(24.0)
        .max_w(200.0)
        .help(help)
    });
    Some(
        row()
            .key("live-now")
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .scroll_x()
            .scroll_edge_fade(12.0)
            .child(lit_dot(t.live))
            .children(chips),
    )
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

/// How far a resting pointer has to move before they come back, so a nudged desk doesn't bring
/// them up over what is being watched.
const WAKE_DISTANCE: f32 = 4.0;

/// How long a stream's bar stays once its menu closes. The pointer was over the menu, and is
/// only known to be over the picture again a frame later.
const MENU_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

/// How long it stays after the wheel or a key turned its sound.
const VOLUME_HOLD: std::time::Duration = std::time::Duration::from_millis(1500);

/// Whether the overlays over the streams show: the pointer is over them and has moved lately.
fn overlays(s: &App) -> bool {
    s.ui.stream_menu.is_some()
        || s.ui.bar_hold.is_some()
        || (s.ui.streams_hover && (!s.ui.streams_idle || s.ui.streams_bar_hover.is_some()))
}

/// Keeps the overlays up while the pointer is on one of them, even resting. `name` tells them
/// apart: which of two hears of the pointer first, as it goes from one to the other, varies.
pub(super) fn holds_overlays(name: &'static str, bar: El) -> El {
    bar.on_hover_change(move |s: &mut App, hovering, _| {
        if hovering {
            s.ui.streams_bar_hover = Some(name);
        } else if s.ui.streams_bar_hover == Some(name) {
            s.ui.streams_bar_hover = None;
            // Back on the picture, not resting there.
            show_overlays(s);
        }
    })
}

/// Starts the overlays' time over.
fn show_overlays(s: &mut App) {
    s.ui.streams_moved = std::time::Instant::now();
    s.ui.streams_idle = false;
}

/// The pointer moved over the streams. Whether that brought their overlays back.
fn pointer_moved(s: &mut App, at: (f32, f32)) -> bool {
    let from = s.ui.streams_at;
    if s.ui.streams_idle && (at.0 - from.0).hypot(at.1 - from.1) < WAKE_DISTANCE {
        return false;
    }
    let woke = s.ui.streams_idle;
    s.ui.streams_at = at;
    show_overlays(s);
    woke
}

/// Keeps a stream's bar up for a moment, wherever the pointer is.
fn hold_bar(s: &mut App, of: StreamMenu, time: std::time::Duration, volume: bool) {
    s.ui.bar_hold = Some(BarHold {
        of,
        until: std::time::Instant::now() + time,
        volume,
    });
}

/// Closes the stage's open menu. The bar it belongs to stays where it was.
fn close_menu(s: &mut App) {
    s.ui.stream_menu_at = None;
    if let Some(of) = s.ui.stream_menu.take() {
        hold_bar(s, of, MENU_HOLD, false);
        show_overlays(s);
    }
}

/// What time does to the overlays, with every poll: they step aside once the pointer rests on
/// the picture, and the menu of a stream or a share that ended goes with it. Whether anything
/// changed, and when to come back.
pub fn tick(s: &mut App, now: std::time::Instant) -> (bool, Option<std::time::Instant>) {
    let mut changed = false;
    if s.ui
        .stream_menu
        .as_ref()
        .is_some_and(|menu| !has_menu(s, menu))
    {
        s.ui.stream_menu = None;
        s.ui.stream_menu_at = None;
        changed = true;
    }
    if s.ui.share_menu.is_some_and(|menu| !has_share_menu(s, menu)) {
        s.ui.share_menu = None;
        changed = true;
    }
    if s.ui.bar_hold.as_ref().is_some_and(|hold| now >= hold.until) {
        s.ui.bar_hold = None;
        changed = true;
    }
    let unfolded = s.ui.streams_unfolded.map(|(at, _)| at + DOUBLE_CLICK);
    if unfolded.is_some_and(|until| now >= until) {
        s.ui.streams_unfolded = None;
        changed = true;
    }
    let rests = (s.ui.streams_hover && !s.ui.streams_idle && s.ui.stream_menu.is_none())
        .then(|| s.ui.streams_moved + OVERLAY_IDLE);
    if rests.is_some_and(|until| now >= until) {
        s.ui.streams_idle = true;
        changed = true;
    }
    let next = [
        s.ui.bar_hold.as_ref().map(|hold| hold.until),
        rests.filter(|until| now < *until),
        unfolded.filter(|until| now < *until),
    ]
    .into_iter()
    .flatten()
    .min();
    (changed, next)
}

/// Whether the pointer itself is out of the way: in full screen it goes with the overlays.
fn hides_pointer(s: &App) -> bool {
    fullscreen(s) && s.ui.streams_hover && s.ui.streams_idle && !overlays(s)
}

/// Whether a stream's own bar is up: the pointer is over it, or something holds the bar.
fn bar_up(s: &App, id: &str) -> bool {
    let is = |menu: &StreamMenu| matches!(menu, StreamMenu::Stream(of) if of == id);
    s.ui.stream_menu.as_ref().is_some_and(is)
        || s.ui.bar_hold.as_ref().is_some_and(|hold| is(&hold.of))
        || (overlays(s) && s.ui.stream_hover.as_deref() == Some(id))
}

/// Whether the bar over a stream on its own is up: also while it connects, so that Stop is
/// always at hand.
fn lone_bar_up(s: &App, watch: &Watching) -> bool {
    overlays(s) || watch.phase != streaming::Phase::Receiving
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

/// A bar that floats over a picture, in the frame's own tone as the chat beside it is: nearly
/// solid and frosted, so what it holds stays readable over anything.
pub(super) fn frosted(t: &Theme, bar: El) -> El {
    bar.fill(t.canvas.alpha(0.94))
        .border(1.0, t.hairline)
        .backdrop_blur(12.0)
        .box_shadow(shadow(0.0, 4.0, 16.0, Color::BLACK.alpha(0.28)))
}

/// How a bar comes over a picture and goes again: quickly, rising a little into its place.
fn bar_transition() -> Transition {
    Transition::opacity()
        .combined(Transition::offset(0.0, 4.0))
        .springs(motion::BAR)
}

/// The full screen button on a stream's bar.
fn fullscreen_button(s: &App, t: &Theme, id: &str) -> El {
    let on = fullscreen(s);
    icon_button(
        t,
        "fullscreen",
        if on {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        if on {
            "Leave full screen · Esc"
        } else if s.server().streaming.watching.len() > 1 {
            // F takes every stream full screen; this button takes only this one.
            "This stream alone, full screen · double-click"
        } else {
            "Full screen · F or double-click"
        },
        Variant::Floating,
        Some(if on {
            Message::LeaveFullscreen
        } else {
            Message::StreamAlone(id.to_owned())
        }),
    )
}

/// Your microphone and your sound, for full screen: the sidebar that has them is away.
fn voice_buttons(s: &App, t: &Theme) -> El {
    let on = s.voice_server().is_some();
    // The rail is away as well, so a struck microphone here must not read as heard by nobody.
    // The tooltip names those who do hear you.
    let microphone = el()
        .size(16.0, 16.0)
        .child(super::home::microphone_glyph(s, t))
        .children(
            s.heard_elsewhere()
                .then(|| lit_dot(t.good).key("heard-elsewhere").absolute(13.0, -4.0)),
        );
    row()
        .key("voice-buttons")
        .gap(4.0)
        .center_y()
        .child(icon_button_with(
            t,
            "mute",
            microphone,
            super::home::microphone_help(s),
            Variant::Floating,
            on.then_some(Message::Mute),
        ))
        .child(icon_button_with(
            t,
            "deafen",
            super::home::sound_glyph(s, t),
            super::home::deafen_help(s),
            Variant::Floating,
            on.then_some(Message::Deafen),
        ))
}

/// Whether you could go live here at all: this computer can, and the server carries streams.
pub fn can_share(s: &App) -> bool {
    supported(s) && streaming::AVAILABLE
}

/// Whether the ways to go live stand in the window: where you can, and where you could until the
/// connection dropped. They are out of reach then, but nothing moves as it goes and comes back.
pub fn offers_share(s: &App) -> bool {
    let session = s.server();
    let dropped = session.coming_back() && !session.stopping;
    can_share(s)
        || (streaming::AVAILABLE && dropped && session.state.server_version.starts_with("6."))
}

/// What can go live with one click right now: your main screen, then the game you're playing.
/// Nothing while you share, or where sharing isn't on offer.
pub fn quick_sources(s: &App) -> &[ShareSource] {
    let sources = if offers_share(s) && !s.server().streaming.sharing.active() {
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
    if s.share_defaults.audio {
        help.push_str(" With sound: everything your PC plays, except Flexspeak.");
    }
    help
}

/// The switch for your PC's sound, on the stage and in the share dialog.
const INCLUDE_SOUND: &str = "Include your PC's sound";
/// What it sends.
const SYSTEM_AUDIO_NOTE: &str = "Everything your PC plays, except Flexspeak.";

/// A quick source's icon: a game is a window, the main screen a screen.
pub fn quick_icon(source: &ShareSource) -> &'static rune::Icon {
    if matches!(source.kind, SourceKind::Window(_)) {
        &icons::GAMEPAD
    } else {
        // The mark a live person wears in the tree.
        &icons::SCREEN_SHARE
    }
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
/// while you are live, and the stage's tools, which then stay off the pictures. A lone stream,
/// watched or not, needs none of it and gets the whole pane.
fn stage_header(s: &App, t: &Theme, k: &Kit) -> El {
    let streaming = &s.server().streaming;
    let streams = streaming.watched() + unwatched(s).len() + streaming.sharing.shares.len();
    let count = if streams == 1 {
        "1 stream".to_owned()
    } else {
        format!("{streams} streams")
    };
    let live = own_live(s, t);
    // Who watches yours is said nowhere else at a glance; the streams are right below.
    let count = (live.is_none() || s.window_size.0 >= ROOM_FOR_COUNT).then_some(count);
    row()
        .key("stage-header")
        .w_full()
        .h(size::PANEL_HEADER)
        .pl(STAGE_PAD + 2.0)
        .pr(STAGE_PAD)
        .gap(16.0)
        .center_y()
        .child(channel_title(s, t, count))
        .children(live)
        .child(el().grow(1.0))
        .child(tools(s, t, k))
}

/// The narrowest window with room for how many streams there are beside your own.
const ROOM_FOR_COUNT: f32 = 870.0;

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
    let words = if live { "You're live" } else { "Going live" };
    let line = row()
        .key("own-live")
        .gap(6.0)
        .center_y()
        // Where the line gets too long, who watches gives way first, then the channel's name.
        .shrink_by(1000.0)
        .min_w(text_width(words, 13.0) + 14.0)
        .child(if live { lit_dot(t.live) } else { pulse(t.live) })
        .child(text(words).font(ty::BODY_STRONG).color(t.text))
        .children(live.then(|| {
            text(format!("· {note}"))
                .font(ty::SMALL)
                .color(t.muted)
                .truncate_fade()
        }));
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

/// A share in a sentence about it: a window by its name, shortened, and anything else by what
/// it is.
pub fn share_in_words(share: &Status) -> String {
    const LONGEST: usize = 40;
    let name = share.source.trim();
    if share.kind.as_ref().map(SourceGroup::of) != Some(SourceGroup::Window) || name.is_empty() {
        return format!("your {}", share_kind(share));
    }
    if name.chars().count() <= LONGEST {
        return name.to_owned();
    }
    let short: String = name.chars().take(LONGEST).collect();
    format!("{}…", short.trim_end())
}

/// What a share shows, in one word.
fn share_kind(share: &Status) -> &'static str {
    match share.kind.as_ref().map(SourceGroup::of) {
        Some(SourceGroup::Camera) => "camera",
        Some(SourceGroup::Window) => "window",
        _ => "screen",
    }
}

/// The toolbar floating over several streams in full screen, at the top right: the stage's tools
/// and your voice.
fn stage_tools(s: &App, t: &Theme, k: &Kit) -> El {
    row()
        .key("stage-tools")
        .absolute(0.0, STAGE_PAD + 8.0)
        .w_full()
        .px(STAGE_PAD + 8.0)
        .child(el().grow(1.0))
        .child(
            frosted(
                t,
                holds_overlays(
                    "tools",
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(voice_buttons(s, t))
                        .child(vertical_divider(t, 18.0))
                        .child(tools(s, t, k)),
                ),
            )
            .padding(4.0)
            .radius(radius::CARD)
            .transition(Transition::opacity().springs(motion::BAR)),
        )
}

/// What arranges several streams: how they are laid out, full screen, the ⋯ menu for the rest,
/// and the chat, whose own corner a stream has here.
fn tools(s: &App, t: &Theme, k: &Kit) -> El {
    let on = fullscreen(s);
    let plain = if on {
        Variant::Floating
    } else {
        Variant::Ghost
    };
    let mut bar = row()
        .key("streams-tools")
        .gap(4.0)
        .center_y()
        .children(show_hidden(s, t, k));
    let streaming = &s.server().streaming;
    let pictures = streaming.shown().count();
    // Also around one stream with others on offer, which line up below or beside it too.
    if streaming.active() && pictures + offered(s).len() > 1 {
        let current = streaming.stage().is_some().then_some(streaming.strip);
        for (key, glyph, help, layout) in [
            (
                "layout-grid",
                &icons::LAYOUT_GRID,
                if pictures > 1 {
                    "Every stream in a grid"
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
        bar = bar
            .child(vertical_divider(t, 18.0).mx(4.0))
            .child(icon_button(
                t,
                "fullscreen-all",
                if on {
                    &icons::MINIMIZE
                } else {
                    &icons::MAXIMIZE
                },
                if on {
                    "Leave full screen · Esc"
                } else {
                    "Every stream full screen, as laid out here · F"
                },
                plain,
                Some(if on {
                    Message::LeaveFullscreen
                } else {
                    Message::StreamsFullscreen
                }),
            ));
    }
    bar.child(more_button(
        s,
        t,
        k,
        StreamMenu::Stage,
        plain,
        Placement::BottomEnd,
    ))
    .child(chat::opener(s, t, plain))
}

/// Whether the button a ⋯ menu hangs from is still there.
pub fn has_menu(s: &App, menu: &StreamMenu) -> bool {
    match menu {
        StreamMenu::Stage => on_stage(s) && !solo(s),
        StreamMenu::Stream(id) => s
            .server()
            .streaming
            .watching(id)
            // A right-click has something to offer on every stream; the button may not.
            .is_some_and(|watch| s.ui.stream_menu_at.is_some() || has_more(s, watch)),
        StreamMenu::Offer(id) => offered(s).iter().any(|stream| stream.id == *id),
        StreamMenu::Hidden => !solo(s) && hidden(s).len() > 1,
    }
}

/// Whether a stream's bar has a ⋯ menu. Your own share alone on the stage has nothing to put in
/// one: what there is to set about it is in its options.
fn has_more(s: &App, watch: &Watching) -> bool {
    watch.own.is_none() || s.server().streaming.watching.len() > 1 || !unwatched(s).is_empty()
}

/// The key of a ⋯ menu, which its button and its open list share.
fn menu_key(menu: &StreamMenu) -> String {
    match menu {
        StreamMenu::Stage => "stage-more".to_owned(),
        StreamMenu::Hidden => "hidden-streams".to_owned(),
        StreamMenu::Stream(id) | StreamMenu::Offer(id) => format!("stream-more-{id}"),
    }
}

/// The ⋯ button: everything about a stream or the stage that isn't needed at a glance.
fn more_button(
    s: &App,
    t: &Theme,
    k: &Kit,
    menu: StreamMenu,
    variant: Variant,
    placement: Placement,
) -> El {
    let open = s.ui.stream_menu.as_ref() == Some(&menu) && s.ui.stream_menu_at.is_none();
    let key = menu_key(&menu);
    let (name, help) = match &menu {
        StreamMenu::Stage | StreamMenu::Hidden => ("more-streams", "More for all streams"),
        StreamMenu::Stream(_) | StreamMenu::Offer(_) => ("more", "More for this stream"),
    };
    let button = icon_button(
        t,
        name,
        &icons::ELLIPSIS,
        help,
        if open { Variant::Active } else { variant },
        Some(Message::StreamMore((!open).then_some(menu))),
    )
    .expanded(open);
    Menu::new(key)
        .open(open)
        .placement(placement)
        .gutter(8.0)
        .trigger(button)
        .build_trigger(k)
}

/// Right-clicking a stream opens its menu where the pointer is.
fn right_click(tile: El, menu: StreamMenu) -> El {
    tile.on_secondary_press(
        move |s: &mut App, point: rune::PointerPress, _tx: &mut Tx| {
            s.ui.stream_menu = Some(menu.clone());
            s.ui.stream_menu_at = Some(point);
        },
    )
}

/// The menu that is open, over everything on the stage: at its ⋯ button, or where a right-click
/// opened it. That one starts with what the bar has as buttons, because a small stream's bar
/// has no room for them and one you don't watch has none.
fn open_menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some(open) = &s.ui.stream_menu else {
        return;
    };
    let pick = |item: MenuItem, message: Message| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            close_menu(s);
            dispatch(s, tx, message.clone());
        })
    };
    let streaming = &s.server().streaming;
    let several = streaming.shown().count() > 1;
    let pointed = s.ui.stream_menu_at;
    let mut menu = match pointed {
        Some(point) => super::menus::at_pointer(s, "stream-menu", point, layer),
        None => Menu::new(menu_key(open))
            .open(true)
            .gutter(8.0)
            .placement(match open {
                StreamMenu::Stage | StreamMenu::Hidden => Placement::BottomEnd,
                StreamMenu::Stream(_) | StreamMenu::Offer(_) => Placement::TopEnd,
            }),
    }
    .label("More")
    .min_width(230.0)
    .on_close(close_menu);
    if matches!(open, StreamMenu::Hidden) {
        for stream in hidden(s) {
            menu = menu.item(pick(
                MenuItem::new(short(&in_one_line(names(s, stream))))
                    .key(format!("show-{}", stream.id))
                    .icon(&icons::EYE),
                Message::ShowStream(Some(stream.id.clone())),
            ));
        }
        menu.separator()
            .item(pick(
                MenuItem::new("Show All").key("show-all"),
                Message::ShowStream(None),
            ))
            .build_overlay(k, layer);
        return;
    }
    let watch = match open {
        StreamMenu::Stream(id) => streaming.watching(id),
        StreamMenu::Stage | StreamMenu::Offer(_) | StreamMenu::Hidden => None,
    };
    let offer = match open {
        StreamMenu::Offer(id) => offered(s).into_iter().find(|stream| stream.id == *id),
        StreamMenu::Stage | StreamMenu::Stream(_) | StreamMenu::Hidden => None,
    };
    if let Some(offer) = offer {
        menu = menu.item(pick(
            MenuItem::new("Watch")
                .key("stream-watch")
                .disabled(watch_blocked(s, supported(s), offer).is_some()),
            Message::WatchStream(offer.id.clone()),
        ));
        if streaming.active() {
            menu = menu.item(pick(
                MenuItem::new("Hide This Stream").key("hide-stream"),
                Message::HideStream(offer.id.clone()),
            ));
        }
    }
    if let Some(watch) = watch.filter(|_| pointed.is_some()) {
        let id = &watch.stream.id;
        if has_sound(watch) && watch.own.is_none() {
            menu = menu.item(pick(
                MenuItem::new(if streaming.volume(id) == 0 {
                    "Unmute Stream"
                } else {
                    "Mute Stream"
                })
                .key("stream-silence")
                .shortcut("M"),
                Message::ToggleStreamMute(id.clone()),
            ));
        }
        menu = menu.item(if fullscreen(s) {
            pick(
                MenuItem::new("Leave Full Screen")
                    .key("stream-fullscreen")
                    .shortcut("Esc"),
                Message::LeaveFullscreen,
            )
        } else {
            pick(
                MenuItem::new("Full Screen").key("stream-fullscreen"),
                Message::StreamAlone(id.clone()),
            )
        });
        if let Some(key) = watch.own {
            menu = menu.item(pick(
                MenuItem::new("Share Options…").key("stream-options"),
                Message::OpenShare(Some(key)),
            ));
        }
        menu = menu.separator();
    }
    if let Some(watch) = watch {
        let id = &watch.stream.id;
        if has_sound(watch) {
            menu = menu.item(pick(
                MenuItem::new("Even Out Sound")
                    .key("stream-even-out")
                    .checked(streaming.evened(id))
                    .help("Quiet parts up, loud ones down"),
                Message::ToggleStreamEvenOut(id.clone()),
            ));
        }
    }
    let publisher = watch
        .filter(|watch| watch.own.is_none())
        .map(|watch| watch.stream.publisher)
        .or(offer.map(|offer| offer.publisher));
    let member =
        s.server().state.current_members().iter().find(|member| {
            Some(member.id) == publisher && !member.is_self && !member.uid.is_empty()
        });
    if let Some(member) = member {
        menu = menu.item(pick(
            MenuItem::new(format!("Always Watch {}", short(&member.name)))
                .key("stream-always")
                .checked(s.auto_watch.contains(&member.uid))
                .help("Their streams open here as soon as they go live in your channel"),
            Message::ToggleAutoWatch(member.id),
        ));
    }
    if let Some(watch) = watch {
        let id = &watch.stream.id;
        let large = streaming
            .stage()
            .is_some_and(|main| main.generation == watch.generation);
        if several || (large && others(s) > 0) {
            menu = menu.separator();
        }
        if several && large {
            menu = menu.item(pick(
                MenuItem::new("Show Streams Side by Side")
                    .key("unfocus")
                    .shortcut("Esc"),
                Message::StreamLayout(None),
            ));
        } else if several {
            menu = menu.item(pick(
                MenuItem::new("Make This One Large").key("focus"),
                Message::FocusStream(id.clone()),
            ));
        }
        if large && others(s) > 0 && !streaming.others_hidden {
            menu = menu.item(pick(
                MenuItem::new("Hide the Other Streams").key("hide-others"),
                Message::HideOtherStreams(true),
            ));
        }
        // Your own picture has Hide Your Preview for it.
        if !large && watch.own.is_none() {
            menu = menu.item(pick(
                MenuItem::new("Hide This Stream")
                    .key("hide-stream")
                    .help("Its sound plays on. A button on the stage brings it back"),
                Message::HideStream(id.clone()),
            ));
        }
    }
    if watch.is_some() || offer.is_some() {
        menu = menu.separator();
    }
    if streaming.watched() > 0 && offer.is_none() {
        menu = menu.item(pick(
            MenuItem::new("Stream Details")
                .key("stream-stats")
                .checked(streaming.show_stats)
                .help("Codec, resolution, frame rate and transport, over the picture"),
            Message::ToggleStreamStats,
        ));
    }
    // Only while there are streams it would show or hide; Settings > Streaming always has it.
    if !unwatched(s).is_empty() {
        let hide = s.stream_view.hide_unjoined;
        menu = menu.item(pick(
            MenuItem::new("Hide Streams You Don't Watch")
                .key("hide-unjoined")
                .checked(hide),
            Message::HideUnjoinedStreams(!hide),
        ));
    }
    // About the channel rather than the stream that was right-clicked, unless that one is all
    // there is and has no button for it yet.
    if pointed.is_none() || lone_offer(s).is_some() {
        menu = menu.item(pick(
            MenuItem::new("Look for Streams Again")
                .key("refresh-streams")
                .disabled(!supported(s)),
            Message::RefreshStreams,
        ));
    }
    if matches!(open, StreamMenu::Stage) && streaming.watched() > 1 {
        menu = menu.separator().item(pick(
            MenuItem::new("Stop Watching All").key("stop-all"),
            Message::StopWatching(None),
        ));
    }
    if let Some(watch) = watch.filter(|_| pointed.is_some()) {
        menu = menu.separator().item(match watch.own {
            Some(key) => pick(
                MenuItem::new("Hide Your Preview").key("stream-leave"),
                Message::PreviewShare(Some(key), false),
            ),
            None => pick(
                MenuItem::new("Stop Watching").key("stream-leave"),
                Message::StopWatching(Some(watch.stream.id.clone())),
            ),
        });
    }
    menu.build_overlay(k, layer);
}

/// The channel you are in, and beside it on its baseline how many streams or people are there.
fn channel_title(s: &App, t: &Theme, count: Option<String>) -> El {
    let mut title = row().key("stage-title").gap(10.0).min_w(0.0).shrink();
    if let Some(channel) = s.server().state.current.as_ref() {
        title = title.child(
            text(channel.title().to_owned())
                .font(ty::TITLE)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        );
    }
    title.children(count.map(|count| {
        text(count)
            .font(ty::SMALL)
            .color(t.muted)
            // On the name's baseline, not centred against its taller line.
            .self_end()
            .pb(2.0)
    }))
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

/// The streams you don't watch that get a box of their own: all you haven't put away, or none
/// while Hide streams you don't watch is on.
fn offered(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        return Vec::new();
    }
    let mut offered = unwatched(s);
    offered.retain(|stream| !s.server().streaming.is_hidden(&stream.id));
    offered
}

/// The streams you put away one by one, those you watch first.
fn hidden(s: &App) -> Vec<&streaming::StreamInfo> {
    let streaming = &s.server().streaming;
    let watched = streaming.watching.iter().map(|watch| &watch.stream);
    let mut hidden: Vec<_> = watched.collect();
    if !s.stream_view.hide_unjoined {
        hidden.extend(unwatched(s));
    }
    hidden.retain(|stream| streaming.is_hidden(&stream.id));
    hidden
}

/// The streams you don't watch that are hidden, each down to a button in the "Also live" row.
fn tucked(s: &App) -> Vec<&streaming::StreamInfo> {
    if s.stream_view.hide_unjoined {
        unwatched(s)
    } else {
        Vec::new()
    }
}

/// What a stream calls itself where that says more than whose screen it is: not "Screen share",
/// and not "Mara's screen" beside Mara's name. Of "Mara's game" it is the "Game"; any other name
/// stays as it is written ("osu!"). A camera is worth a word, as somebody may run one beside their
/// screen.
fn own_name(stream: &streaming::StreamInfo, who: &str) -> Option<String> {
    let name = stream.name.trim();
    let theirs = name
        .strip_prefix(who)
        .and_then(|rest| rest.strip_prefix("'s ").or(rest.strip_prefix("\u{2019}s ")));
    let rest = theirs.unwrap_or(name).trim();
    let camera = rest.eq_ignore_ascii_case("camera");
    if (publishing::generic_name(rest) && !camera) || rest == who {
        return None;
    }
    if theirs.is_none() && !camera {
        return Some(rest.to_owned());
    }
    let mut letters = rest.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// Whose stream it is, which is what it goes by everywhere, and what it calls itself where that
/// adds something.
fn names(s: &App, stream: &streaming::StreamInfo) -> (String, Option<String>) {
    let who = publisher_name(s, stream.publisher);
    let own = own_name(stream, &who);
    (who, own)
}

/// A name and what adds to it, where both share a line.
fn in_one_line((name, more): (String, Option<String>)) -> String {
    match more {
        Some(more) => format!("{name} · {more}"),
        None => name,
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

/// Why a stream can't be watched now.
struct Blocked {
    /// In a few words, for where Watch would be.
    words: String,
    why: String,
}

/// Why Watch is unavailable for this stream, if it is.
fn watch_blocked(s: &App, supported: bool, stream: &streaming::StreamInfo) -> Option<Blocked> {
    let (words, why) = if !supported || !streaming::AVAILABLE {
        let words = "Unavailable here".to_owned();
        (words.clone(), words)
    } else if stream.server_relayed {
        (
            "Can't be played yet".to_owned(),
            streaming::THROUGH_THE_SERVER.to_owned(),
        )
    } else if s.server().streaming.watched() >= streaming::MAX_WATCHES {
        (
            format!("{} streams at most", streaming::MAX_WATCHES),
            streaming::watching_the_most(),
        )
    } else {
        return None;
    };
    Some(Blocked { words, why })
}

/// A stream's or source's name, cut short so that what it stands on stays small.
fn short(name: &str) -> String {
    const MAX: usize = 28;
    if name.chars().count() <= MAX {
        return name.to_owned();
    }
    let cut: String = name.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The ways to start sharing, on the empty stage: your main screen with one click, always
/// public, a game you are playing, the dialog with every option, and under them the switch for
/// whether your PC's sound goes along. `lead` is whether sharing is the main thing to do here; it isn't while someone's stream
/// waits to be watched.
fn go_live(s: &App, t: &Theme, lead: bool) -> El {
    let quick = quick_sources(s);
    let first = if lead {
        Variant::Primary
    } else {
        Variant::Quiet
    };
    let mut actions = row().gap(size::GAP).center().flex_wrap();
    for (index, source) in quick.iter().enumerate() {
        actions = actions.child(
            button(
                t,
                &format!("go-live-{index}"),
                if matches!(source.kind, SourceKind::Screen(_)) {
                    "Share Your Screen".to_owned()
                } else {
                    format!("Share {}", short(&source.name))
                },
                Some(quick_icon(source)),
                if index == 0 || !lead {
                    first
                } else {
                    Variant::Secondary
                },
                Some(Message::QuickShare(source.clone())),
            )
            .h(34.0)
            .px(16.0)
            .help(quick_share_help(s, source)),
        );
    }
    let options = |label: &str, variant: Variant, glyph: &'static rune::Icon| {
        button(
            t,
            "go-live-options",
            label,
            Some(glyph),
            variant,
            Some(Message::OpenShare(None)),
        )
        .h(34.0)
    };
    actions = actions.child(if quick.is_empty() {
        options("Share Your Screen…", first, &icons::SCREEN_SHARE).px(16.0)
    } else {
        options("Share Options…", Variant::Quiet, &icons::SLIDERS)
            .px(14.0)
            .help("Choose a window or camera, its quality and who may watch")
    });
    let sound = s.share_defaults.audio;
    col()
        .key("go-live")
        // Beside a stream to watch, sharing is the other thing to do, not part of it.
        .mt(if lead { 14.0 } else { 34.0 })
        .gap(10.0)
        .center()
        .child(actions)
        // Under the buttons, since it goes for each of them.
        .child(switch_line(
            t,
            "go-live-sound",
            [&icons::VOLUME_2, &icons::VOLUME_OFF],
            INCLUDE_SOUND,
            if sound {
                format!("Your PC's sound goes along when you share. {SYSTEM_AUDIO_NOTE}")
            } else {
                "Only the picture goes out when you share.".to_owned()
            },
            sound,
            Message::ShareSound(!sound),
        ))
}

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
fn no_streams(s: &App, t: &Theme, supported: bool, width: f32) -> El {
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
            .fill(super::rail::person_colour(&member.name))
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

/// Your own share in a few words: how many watch it and who may. Until it is live, what it is
/// waiting for. The encoder and capture details are in the live bar's tooltip.
fn share_summary_text(status: &Status) -> String {
    let now = if !status.live && !status.detail.is_empty() {
        status.detail.clone()
    } else {
        format!("{} · {}", watching_words(status), status.access.label())
    };
    if status.source.is_empty() {
        now
    } else {
        format!("{} · {now}", status.source)
    }
}

/// Your shares while they run, for the voice panel. The bar stands where Share stood, as large and
/// in the same box, only lit in `live`: going live moves nothing, and what is live stands apart
/// from the log over it and the voice buttons under it. Its first line says Live, with the + that
/// shares another beside it. The only share has its controls at the end of that line; several have
/// a line each under it, by name, with the controls in the same columns.
pub fn live_bar(s: &App, t: &Theme, k: &Kit) -> El {
    let shares = &s.server().streaming.sharing.shares;
    let live = shares.iter().any(|share| share.live);
    let mark = |live: bool| if live { lit_dot(t.live) } else { pulse(t.live) };
    let word = text(if live { "Live" } else { "Starting" })
        .font(ty::BODY_STRONG)
        .color(t.text);
    let first = row().w_full().h(VOICE_BUTTON).px(LIVE_INSET).center_y();
    let bar = col()
        .key("live-bar")
        .w_full()
        .radius(radius::CONTROL)
        .fill(t.live.alpha(0.10));
    if let [share] = shares.as_slice() {
        let name = live_words(Some(mark(live)), word.a11y_hidden());
        let line = first
            .child(share_name_button(s, t, k, share, name))
            .children(share_another(s, t, k))
            .child(el().grow(1.0))
            .child(share_controls(t, share, false));
        return bar.child(share_lines(s, t, share, line));
    }
    let mut bar = bar.pb(LIVE_INSET).child(
        first
            .child(live_words(Some(mark(live)), word))
            .children(share_another(s, t, k)),
    );
    for share in shares {
        let name = text(line_name(share, shares))
            .font(ty::BODY)
            .color(if share.live { t.text } else { t.muted })
            .grow(1.0)
            .min_w(0.0)
            .truncate_fade()
            .a11y_hidden();
        // The first line's dot goes for all of them, except one that is still on its way.
        let mark = (live && !share.live).then(|| mark(false));
        let name = live_words(mark, name).w_full().min_w(0.0);
        let line = row()
            .w_full()
            .px(LIVE_INSET)
            .center_y()
            .child(share_name_button(s, t, k, share, name).grow(1.0).min_w(0.0))
            .child(share_controls(t, share, true));
        bar = bar.child(share_lines(s, t, share, line));
    }
    bar
}

/// What the live bar keeps clear around whatever is pressed in it.
const LIVE_INSET: f32 = (VOICE_BUTTON - size::CONTROL) / 2.0;

/// How a line of the live bar starts: a mark, if it has one, as far from the bar's edge as from the
/// words, which stand under the channels' names.
fn live_words(mark: Option<El>, words: El) -> El {
    row()
        .h(size::CONTROL)
        .pr(6.0)
        .gap(size::LEAD_GAP)
        .center_y()
        .child(
            row()
                .w(size::LEAD - LIVE_INSET)
                .justify_end()
                .children(mark),
        )
        .child(words)
}

/// A share's own line, and under it who asks to watch.
fn share_lines(s: &App, t: &Theme, status: &Status, line: El) -> El {
    let mut lines = col()
        .key(format!("sharing-status-{}", status.key))
        .w_full()
        .transition(Transition::opacity())
        .child(line);
    for (id, name) in &status.requests {
        lines = lines.child(
            request_row(s, t, status, *id, name)
                .pl(size::LEAD + size::LEAD_GAP)
                .pr(size::LEAD_GAP)
                .pt(2.0)
                .pb(size::LEAD_GAP),
        );
    }
    lines
}

/// What you use on a share while it runs, each one press: whether you see it yourself, whether its
/// sound goes along, and Stop at the edge. The dot is the only strong red at rest: Stop turns red
/// under the pointer, as Disconnect does. Among several shares, a camera without sound keeps the
/// speaker's place empty, so they line up.
fn share_controls(t: &Theme, status: &Status, several: bool) -> El {
    let stop = icon(&icons::STOP, 16.0).color(t.muted).a11y_hidden();
    let sound = sound_toggle(t, status, Variant::Lit)
        .or_else(|| several.then(|| el().w(size::ICON_BUTTON)));
    row()
        .center_y()
        .child(preview_toggle(t, status))
        .children(sound)
        .child(icon_button_with(
            t,
            "stop-sharing",
            stop,
            "Stop sharing this",
            Variant::Leave,
            Some(Message::StopSharing(Some(status.key))),
        ))
}

/// What a share's line calls it when several run: what it sends, in one word unless two would read
/// the same.
fn line_name(status: &Status, shares: &[Status]) -> String {
    let word = |share: &Status| {
        share
            .kind
            .as_ref()
            .map_or(SourceGroup::Screen, SourceGroup::of)
            .label()
    };
    let same = shares
        .iter()
        .filter(|share| word(share) == word(status))
        .count();
    if same > 1 {
        let name = share_name(status);
        // Beside "Screen 2", where the whole of it doesn't fit.
        match name.as_str() {
            "Main screen" => "Main".to_owned(),
            _ => name,
        }
    } else {
        word(status).to_owned()
    }
}

/// The start of a share's line, which opens who watches and the way to the share options. The
/// tooltip has the source's full name and who watches.
fn share_name_button(s: &App, t: &Theme, k: &Kit, status: &Status, name: El) -> El {
    let of = ShareMenu::Share(status.key);
    let mut help = vec![share_name(status)];
    if status.live {
        help.push(viewers_text(status));
    }
    if !status.detail.is_empty() {
        help.push(status.detail.clone());
    }
    let open = s.ui.share_menu == Some(of);
    let button = name
        .key("share-name")
        .role("button")
        .label(format!(
            "{}, {}: who watches, and the share options",
            share_title(status),
            share_viewers_text(status)
        ))
        .help(help.join("\n"))
        .expanded(open)
        .radius(radius::ROW)
        .fill(if open {
            t.wash(0.07)
        } else {
            Color::TRANSPARENT
        })
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(super::send(Message::ShareMenu((!open).then_some(of))));
    share_menu_trigger(s, k, of, button)
}

/// The + beside Live, as long as another share can join: what else could go live, a press away. It
/// is needed far less than what runs, so its words are in the tooltip and over its menu.
fn share_another(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let of = ShareMenu::Another;
    if !has_share_menu(s, of) {
        return None;
    }
    let open = s.ui.share_menu == Some(of);
    let mut button = icon_button_with(
        t,
        "share-another",
        icon(&icons::PLUS, 14.0).color(t.muted).a11y_hidden(),
        "Also share another screen, a window or your camera",
        Variant::Ghost,
        Some(Message::ShareMenu((!open).then_some(of))),
    )
    .expanded(open);
    if open {
        button = button.fill(t.wash(0.07));
    }
    Some(share_menu_trigger(s, k, of, button))
}

/// Whether the live bar of the shares on `server` is in view, and with it who asks to watch
/// them.
pub(super) fn live_bar_showing(s: &App, server: crate::hub::SessionId) -> bool {
    s.active == Some(server) && super::home::stage_showing(s) && !fullscreen(s)
}

/// The key a share's menu and what it hangs from have in common.
fn share_menu_key(of: ShareMenu) -> String {
    match of {
        ShareMenu::Share(key) => format!("share-menu-{key}"),
        ShareMenu::Another => "share-menu-another".to_owned(),
    }
}

fn share_menu_trigger(s: &App, k: &Kit, of: ShareMenu, button: El) -> El {
    Menu::new(share_menu_key(of))
        .open(s.ui.share_menu == Some(of))
        .trigger(button)
        .build_trigger(k)
}

/// Whether what a menu hangs from is still there. The + comes once something is live, where the
/// longer Starting stood.
fn has_share_menu(s: &App, of: ShareMenu) -> bool {
    let sharing = &s.server().streaming.sharing;
    match of {
        ShareMenu::Share(key) => sharing.share(key).is_some(),
        ShareMenu::Another => sharing.shares.iter().any(|share| share.live) && !sharing.full(),
    }
}

/// What can join the shares that run with one press, and what its row says: the screens, a game
/// you are playing, and the cameras. Other windows are too many for a menu, so those are chosen
/// in the share dialog.
pub(super) fn other_sources(s: &App) -> Vec<(String, &ShareSource)> {
    let sharing = &s.server().streaming.sharing;
    let mut found: Vec<&ShareSource> = Vec::new();
    let known = sharing
        .sources
        .iter()
        .filter(|source| !matches!(source.kind, SourceKind::Window(_)));
    for source in s.ui.quick_sources.iter().chain(known) {
        if !sharing.in_use(source) && !found.iter().any(|other| other.kind == source.kind) {
            found.push(source);
        }
    }
    found.sort_by_key(|source| {
        SourceGroup::ALL
            .iter()
            .position(|group| *group == SourceGroup::of(&source.kind))
    });
    let cameras = found
        .iter()
        .filter(|source| source.kind.is_camera())
        .count();
    found
        .into_iter()
        .map(|source| {
            let name = match &source.kind {
                // The system's own picker comes up and asks which.
                SourceKind::Screen(None) => format!("{}…", source.name),
                SourceKind::Camera(_) if cameras == 1 => "Camera".to_owned(),
                SourceKind::Camera(_) => source
                    .name
                    .strip_prefix("Camera · ")
                    .unwrap_or(&source.name)
                    .to_owned(),
                _ => source.name.clone(),
            };
            (name, source)
        })
        .collect()
}

/// The menu that is open at your shares. Whichever line it belongs to, it stands on the live bar
/// and is as wide: opening one moves neither the log nor the channels, and covers none of what you
/// share.
pub fn share_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(of) = s.ui.share_menu.filter(|of| has_share_menu(s, *of)) else {
        return;
    };
    let pick = |item: MenuItem, messages: Vec<Message>| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.share_menu = None;
            for message in &messages {
                dispatch(s, tx, message.clone());
            }
        })
    };
    let sharing = &s.server().streaming.sharing;
    // As wide as the bar it stands on, whatever width that has.
    let bar = s.side_width() - 2.0 * size::EDGE;
    let mut menu = Menu::new(share_menu_key(of))
        .open(true)
        .placement(Placement::TopStart)
        .min_width(bar)
        .max_width(bar.max(300.0))
        .on_close(|s: &mut App| s.ui.share_menu = None);
    match of {
        ShareMenu::Share(key) => {
            let Some(status) = sharing.share(key) else {
                return;
            };
            menu = menu.label("Your stream").group_label("Watching");
            if status.viewers.is_empty() {
                menu = menu.custom(viewer_row(t, None));
            }
            for viewer in &status.viewers {
                menu = menu.custom(viewer_row(t, Some(viewer)));
            }
            menu = menu.separator().item(pick(
                MenuItem::new("Share Options…").key("manage-share"),
                vec![Message::OpenShare(Some(key))],
            ));
        }
        ShareMenu::Another => {
            menu = menu.label("Share another").group_label("Also share");
            let found = other_sources(s);
            let who = match s.quick_access() {
                Access::Public => "Public: anyone in the channel can watch.",
                Access::Private => "Private, as what you share now: people ask to watch.",
            };
            if found.is_empty() {
                menu = menu.custom(
                    row().h(size::CONTROL).px(MENU_INSET).center_y().child(
                        text(if sharing.loading {
                            "Looking for screens and cameras…"
                        } else {
                            "No other screen or camera"
                        })
                        .font(ty::BODY)
                        .color(t.faint),
                    ),
                );
            }
            for (index, (name, source)) in found.into_iter().enumerate() {
                menu = menu.item(pick(
                    MenuItem::new(name)
                        .key(format!("share-other-{index}"))
                        .help(format!("Go live with {}. {who}", source.name)),
                    vec![Message::QuickShare(source.clone())],
                ));
            }
            // Where the system's picker chooses windows, the dialog lists none.
            let windows = cfg!(windows)
                || sharing
                    .sources
                    .iter()
                    .any(|source| matches!(source.kind, SourceKind::Window(_)));
            let (name, messages) = if windows {
                (
                    "A Window…",
                    vec![
                        Message::OpenShare(None),
                        Message::ShareGroup(SourceGroup::Window),
                    ],
                )
            } else {
                ("Share Options…", vec![Message::OpenShare(None)])
            };
            menu = menu.separator().item(pick(
                MenuItem::new(name)
                    .key("share-other-options")
                    .help("Choose the window, the quality and who may watch"),
                messages,
            ));
        }
    }
    menu.build_overlay(k, layer);
    if let Some(menu) = layer.pop() {
        layer.push(menu.anchored_fit("live-bar", Side::Top, Align::Start, size::GAP));
    }
}

/// How far a menu's words stand from its edge.
const MENU_INSET: f32 = 12.0;

/// One person watching your share, in its menu: a `good` dot once their picture connects, `fair`
/// until then. `None` says that nobody does.
fn viewer_row(t: &Theme, viewer: Option<&(u16, String, bool)>) -> El {
    let line = row().h(size::CONTROL).px(MENU_INSET).gap(8.0).center_y();
    let Some((id, name, ready)) = viewer else {
        return line.child(text("No one yet").font(ty::BODY).color(t.faint));
    };
    line.key(format!("viewer-{id}"))
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if *ready { t.good } else { t.fair })
                .a11y_hidden(),
        )
        .child(
            text(name.clone())
                .font(ty::BODY)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        )
        .children((!ready).then(|| text("connecting").font(ty::SMALL).color(t.faint)))
}

/// What someone in your channel watches of yours, for the mark on their row in the tree: "Watching
/// your screen and camera".
pub fn watches_you(s: &App, id: u16) -> Option<String> {
    let mut ready = false;
    let mut kinds: Vec<&str> = Vec::new();
    for share in &s.server().streaming.sharing.shares {
        if let Some((_, _, connected)) = share.viewers.iter().find(|viewer| viewer.0 == id) {
            ready |= connected;
            if !kinds.contains(&share_kind(share)) {
                kinds.push(share_kind(share));
            }
        }
    }
    let (last, rest) = kinds.split_last()?;
    let what = if rest.is_empty() {
        (*last).to_owned()
    } else {
        format!("{} and {last}", rest.join(", "))
    };
    Some(if ready {
        format!("Watching your {what}")
    } else {
        format!("Connecting to your {what}")
    })
}

/// What a share sends, by name: the source as the system names it, or its kind.
pub(super) fn share_name(status: &Status) -> String {
    if status.source.is_empty() {
        share_title(status).to_owned()
    } else {
        status.source.clone()
    }
}

/// Who watches, by name while that fits: "Mara watching", "Mara and Ines watching", "3
/// watching".
fn viewers_text(status: &Status) -> String {
    let names: Vec<&str> = status
        .viewers
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect();
    match names.as_slice() {
        [] => "No one watching yet".to_owned(),
        [one] => format!("{one} watching"),
        [one, two] => format!("{one} and {two} watching"),
        more => format!("{} watching", more.len()),
    }
}

/// Who watches. Private shares say so, since then people have to ask.
fn share_viewers_text(status: &Status) -> String {
    let watching = viewers_text(status);
    match status.access {
        Access::Private => format!("{watching} · Private"),
        Access::Public => watching,
    }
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
        if on { Variant::Lit } else { Variant::Ghost },
        Some(Message::PreviewShare(Some(status.key), !on)),
    )
}

/// Whether your share sends your PC's sound, lit while it does and crossed out while it doesn't,
/// as on the Share button before; a press turns it on or off without stopping the share. Until it
/// is known whether the sound can be recorded, it is neither. A camera rarely sends any, so its
/// toggle shows once it does. `lit` is how it looks while on: on the live bar its ink says so, on
/// a stream's bar its box.
fn sound_toggle(t: &Theme, status: &Status, lit: Variant) -> Option<El> {
    let asked = status.asks_sound();
    if status.kind.as_ref().is_some_and(SourceKind::is_camera) && !asked {
        return None;
    }
    let help = if status.sound_lost {
        "Your PC's sound can't be recorded right now. Try again"
    } else if status.sound_starting {
        "Your PC's sound is about to go out. Stop sharing it"
    } else if !asked {
        "Your PC's sound isn't shared. Share it"
    } else if status.audio_level > 0.01 {
        "Your PC's sound is shared. Stop sharing it"
    } else {
        "Your PC's sound is shared, and nothing is playing right now. Stop sharing it"
    };
    let quiet = status.sound_lost || !asked;
    Some(icon_button(
        t,
        "share-audio-toggle",
        if quiet {
            &icons::VOLUME_OFF
        } else {
            &icons::VOLUME_2
        },
        help,
        if status.system_audio {
            lit
        } else {
            Variant::Ghost
        },
        Some(Message::ShareSystemAudio(status.key, quiet)),
    ))
}

/// What stands for Allow once nobody else fits: "4 of 4 are watching".
pub(super) fn full_words(status: &Status) -> Option<String> {
    const MOST: usize = publishing::MAX_VIEWERS;
    (status.viewers.len() >= MOST).then(|| format!("{MOST} of {MOST} are watching"))
}

/// The buttons that answer someone who asks to watch a share of yours on `server`. Once nobody
/// else fits, only Deny.
pub(super) fn request_answers(
    t: &Theme,
    server: crate::hub::SessionId,
    status: &Status,
    viewer: u16,
) -> El {
    let answer = |key, label, variant, allow| {
        let message = Message::DecideViewer(server, status.key, viewer, allow);
        button(t, key, label, None, variant, Some(message))
    };
    row()
        .gap(size::GAP)
        .children(
            full_words(status)
                .is_none()
                .then(|| answer("allow", "Allow", Variant::Primary, true)),
        )
        .child(answer("deny", "Deny", Variant::Secondary, false))
}

/// A request to watch on one line, for the wide share dialog.
fn request_inline(s: &App, t: &Theme, status: &Status, id: u16, name: &str) -> El {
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
        .children(full_words(status).map(|words| muted(t, words)))
        .child(request_answers(t, s.server().id, status, id))
}

/// The same in the live bar, which is too narrow for one line.
fn request_row(s: &App, t: &Theme, status: &Status, id: u16, name: &str) -> El {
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
        .children(full_words(status).map(|words| muted(t, words).mt(-4.0)))
        .child(request_answers(t, s.server().id, status, id).self_end())
}

/// Streams you watch and streams you could: one on the stage with the rest beneath it, or a grid.
/// Every box sits on one canvas at a place worked out here, so a box is the same element in
/// every layout and glides from its old place to its new one when the layout changes.
/// `chat` is the open chat's top left corner on the pane.
fn stage(
    s: &App,
    t: &Theme,
    k: &Kit,
    supported: bool,
    space: (f32, f32),
    chat: Option<(f32, f32)>,
) -> El {
    let header = !fullscreen(s) && !solo(s);
    let watching: Vec<&Watching> = s.server().streaming.shown().collect();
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
    let pane = [0.0, 0.0, space.0, space.1];
    if let Some(stream) = lone_offer(s) {
        let offer = preview(s, t, stream, supported, Mode::Solo, pane, chat);
        return area
            .padding(0.0)
            .child(canvas.child(offer.absolute(0.0, 0.0).w_full().h_full()));
    }
    if solo(s) {
        // One stream and nothing else to show: it fills the pane edge to edge, as a player does.
        let main = s
            .server()
            .streaming
            .stage()
            .expect("a lone watched stream is on the stage");
        let picture = wheel_volume(tile(s, t, k, main, Mode::Solo, pane, chat), main);
        let folded = tucked_away(s);
        let beside = s.server().streaming.strip == Strip::Beside;
        let handle = (beside && folded > 0 && lone_bar_up(s, main)).then(|| {
            let (across, along) = (FOLD_ACROSS + 2.0, FOLD_ALONG + 14.0);
            let at = (space.0 - across / 2.0, space.1 / 2.0);
            // Where the chat is in the way, its edge is as good as the pane's.
            let [x, y] = clear_of_chat(at, (across, along), chat, 0.0, 0.0);
            let handle = wheel_volume(fold_handle(s, t, folded), main);
            placed(handle, [x, y, across, along])
        });
        return area.padding(0.0).child(
            canvas
                .child(picture.absolute(0.0, 0.0).w_full().h_full())
                .children(handle),
        );
    }
    // From the pane to the canvas.
    let top = if header {
        size::PANEL_HEADER
    } else {
        STAGE_PAD
    };
    let chat = chat.map(|(x, y)| (x - STAGE_PAD, y - top));
    let Some(main) = s.server().streaming.stage() else {
        let shapes: Vec<f32> = watching
            .iter()
            .map(|watch| aspect(watch))
            .chain(available.iter().map(|_| WIDE))
            .collect();
        let layout = grid_layout(shapes.len(), space);
        let (places, tall) = grid_places(&shapes, &layout, space);
        // A grid that scrolls passes under the chat: nothing in it has a place beside it to keep.
        let chat = chat.filter(|_| layout.fitted);
        let boxes = watching
            .iter()
            .zip(&places)
            .map(|(watch, place)| {
                let tile = tile(s, t, k, watch, Mode::Grid, *place, chat);
                // A grid that scrolls needs the wheel for that.
                let tile = if layout.fitted {
                    wheel_volume(tile, watch)
                } else {
                    tile
                };
                placed(tile, *place)
            })
            .chain(
                available
                    .iter()
                    .zip(&places[watching.len()..])
                    .map(|(stream, place)| {
                        let offer = preview(s, t, stream, supported, Mode::Grid, *place, chat);
                        placed(offer, *place)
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
        .into_iter()
        .filter(|watch| watch.generation != main.generation)
        .collect();
    let room = MAX_STRIP.saturating_sub(others.len()).min(available.len());
    let (previews, overflow) = available.split_at(room);
    let shapes: Vec<f32> = others
        .iter()
        .map(|watch| aspect(watch))
        .chain(previews.iter().map(|_| WIDE))
        .collect();
    let strip = s.server().streaming.strip;
    let (large, small) = strip_places(strip, aspect(main), &shapes, space);
    // On the line between the large stream and the small ones, while the pointer is over the
    // streams. A stream dragged across it goes where it is dropped, so it steps aside for that.
    let handle = (overlays(s) && s.ui.tile_drag.is_none()).then(|| {
        let [x, y, width, height] = large;
        let (at, (across, along)) = match strip {
            Strip::Beside => (
                (x + width + GRID_GAP / 2.0, space.1 / 2.0),
                (FOLD_ACROSS, FOLD_ALONG),
            ),
            Strip::Below => (
                (space.0 / 2.0, y + height + GRID_GAP / 2.0),
                // Thinner than beside, to stay clear of the large stream's bar.
                (FOLD_ALONG, FOLD_ACROSS - 4.0),
            ),
        };
        // Below the toolbar that floats in full screen.
        let free = if header {
            0.0
        } else {
            TOOLS_CLEARANCE - STAGE_PAD
        };
        let [x, y] = clear_of_chat(at, (across, along), chat, free, BAR_GAP);
        let handle = wheel_volume(fold_handle(s, t, 0), main);
        placed(handle, [x, y, across, along])
    });
    let canvas = canvas
        // Over the small ones where they cross on the way to their places.
        .child(
            placed(
                wheel_volume(tile(s, t, k, main, Mode::Stage, large, chat), main),
                large,
            )
            .paint_order(1),
        )
        .children(others.iter().zip(&small).map(|(watch, place)| {
            let tile = tile(s, t, k, watch, Mode::Thumbnail, *place, chat);
            placed(wheel_volume(tile, watch), *place)
        }))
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
                    placed(preview(s, t, stream, supported, mode, *place, chat), *place)
                }),
        )
        .children(handle);
    let rest: Vec<_> = overflow.iter().chain(&tucked).copied().collect();
    area.child(canvas)
        .children(also_live(s, t, supported, &rest))
}

/// A row of buttons, one per stream with no box of its own on the stage: those past what fits
/// under the large one, and every one you don't watch while those are hidden.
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
        chips = chips.child(live_chip(s, t, supported, stream, false, false));
    }
    Some(chips)
}

/// The widest a button named after a stream gets.
const LIVE_CHIP: f32 = 360.0;

/// One stream as a button that opens it: who, and what they share. `lead` makes it the pane's
/// main button.
fn live_chip(
    s: &App,
    t: &Theme,
    supported: bool,
    stream: &streaming::StreamInfo,
    lead: bool,
    only: bool,
) -> El {
    let blocked = watch_blocked(s, supported, stream);
    let chip = button(
        t,
        &format!("watch-{}", stream.id),
        // The words above already say whose the only one is.
        match &blocked {
            Some(blocked) if only => blocked.words.clone(),
            None if only => "Watch".to_owned(),
            _ => in_one_line(names(s, stream)),
        },
        Some(&icons::MONITOR_PLAY),
        if lead && blocked.is_none() {
            Variant::Primary
        } else {
            Variant::Secondary
        },
        blocked
            .is_none()
            .then(|| Message::WatchStream(stream.id.clone())),
    );
    let help = watch_help(s, blocked);
    if only {
        return match help {
            Some(help) => chip.help(help),
            None => chip,
        };
    }
    // It has only a name on it, and of a long one no more than fits.
    let does = help.unwrap_or_else(|| "Watch this stream".to_owned());
    chip.max_w(LIVE_CHIP)
        .help(format!("{}\n{does}", in_one_line(names(s, stream))))
}

/// What there is to say about the button that opens a stream besides "Watch", or why it can't.
fn watch_help(s: &App, blocked: Option<Blocked>) -> Option<String> {
    match blocked {
        Some(blocked) => Some(blocked.why),
        None if s.server().streaming.watched() > 0 => Some("Watch beside the others".to_owned()),
        None => None,
    }
}

/// The margin around several streams on the stage.
const STAGE_PAD: f32 = 12.0;

/// The only stream there is, while you don't watch it yet. It has the pane to itself then as it
/// will once you do, so nothing moves for that.
fn lone_offer(s: &App) -> Option<&streaming::StreamInfo> {
    if s.server().streaming.active() {
        return None;
    }
    let mut offered = offered(s).into_iter();
    offered.next().filter(|_| offered.next().is_none())
}

/// Whether one stream is all the pane shows: it is the only one, whether you watch it yet or
/// not, or the others are tucked away.
fn solo(s: &App) -> bool {
    let streaming = &s.server().streaming;
    lone_offer(s).is_some()
        || (streaming.stage().is_some() && (others(s) == 0 || streaming.others_hidden))
}

/// What the stage keeps clear at its top for its own header or full screen's toolbar, which the
/// chat over its corner stays below. A lone stream has neither.
pub fn chat_top(s: &App) -> f32 {
    if s.tab != crate::Tab::Home || !on_stage(s) || solo(s) {
        0.0
    } else if fullscreen(s) {
        TOOLS_CLEARANCE
    } else {
        size::PANEL_HEADER
    }
}

/// The streams around the one on the stage: the others you watch and those you could.
pub fn others(s: &App) -> usize {
    let streaming = &s.server().streaming;
    if streaming.stage().is_none() {
        return 0;
    }
    streaming.shown().count() - 1 + offered(s).len()
}

/// How many streams the tab over a stream on its own brings back: the others that were hidden
/// together, or with none of those the ones put away one by one.
fn tucked_away(s: &App) -> usize {
    match others(s) {
        0 => hidden(s).len(),
        others => others,
    }
}

/// The button over the streams for the ones you put away: it brings the only one back, or lists
/// them.
fn show_hidden(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let hidden = hidden(s);
    let (help, message) = match hidden[..] {
        [] => return None,
        [stream] => (
            format!("Show {} again", publisher_name(s, stream.publisher)),
            Message::ShowStream(Some(stream.id.clone())),
        ),
        _ => {
            let open = s.ui.stream_menu == Some(StreamMenu::Hidden);
            (
                "Show a hidden stream again".to_owned(),
                Message::StreamMore((!open).then_some(StreamMenu::Hidden)),
            )
        }
    };
    let pill = button(
        t,
        "show-hidden",
        format!("{} hidden", hidden.len()),
        Some(&icons::EYE_OFF),
        Variant::Secondary,
        Some(message),
    )
    .help(help);
    let pill = if hidden.len() > 1 {
        let open = s.ui.stream_menu == Some(StreamMenu::Hidden);
        Menu::new(menu_key(&StreamMenu::Hidden))
            .open(open)
            .placement(Placement::BottomEnd)
            .gutter(8.0)
            .trigger(pill.expanded(open))
            .build_trigger(k)
    } else {
        pill
    };
    Some(pill)
}

/// Puts a small stream away, from its own bar.
fn hide_button(t: &Theme, stream: &streaming::StreamInfo, sound: bool) -> El {
    icon_button(
        t,
        "hide-stream",
        &icons::EYE_OFF,
        if sound {
            "Hide this stream · its sound plays on"
        } else {
            "Hide this stream"
        },
        Variant::Floating,
        Some(Message::HideStream(stream.id.clone())),
    )
}

/// The handle that folds the small streams away: how thick it is, and how long.
const FOLD_ACROSS: f32 = 22.0;
const FOLD_ALONG: f32 = 44.0;

/// The handle between the large stream and the small ones, which folds them away. With `folded`
/// of them gone it stands at the edge they went to, turned round and counting them, and brings
/// them back.
fn fold_handle(s: &App, t: &Theme, folded: usize) -> El {
    let streaming = &s.server().streaming;
    let beside = streaming.strip == Strip::Beside;
    let glyph = match (beside, folded > 0) {
        (true, false) => &icons::CHEVRON_RIGHT,
        (true, true) => &icons::CHEVRON_LEFT,
        (false, false) => &icons::CHEVRON_DOWN,
        (false, true) => &icons::CHEVRON_UP,
    };
    // In full screen Escape leaves that first.
    let esc = if fullscreen(s) { "" } else { " · Esc" };
    let help = match folded {
        0 => {
            let large = streaming.stage().map(|watch| watch.generation);
            let heard = streaming
                .shown()
                .any(|watch| Some(watch.generation) != large && has_sound(watch));
            let sound = if heard {
                " · their sound plays on"
            } else {
                ""
            };
            format!("Hide the small streams{sound}")
        }
        1 => format!("Show the other stream again{esc}"),
        count => format!("Show the {count} other streams again{esc}"),
    };
    let button = if beside { col() } else { row() }
        .key("fold-button")
        .role("button")
        .label(help.clone())
        .help(help)
        .w_full()
        .h_full()
        .center()
        .gap(if beside { 1.0 } else { 3.0 })
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.10))
        .press(t.wash(0.16))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            let message = if folded > 0 {
                s.ui.streams_unfolded = Some((std::time::Instant::now(), s.ui.streams_at));
                // For `tick` to let presses through again.
                tx.wake_after(DOUBLE_CLICK);
                Message::ShowOthers
            } else {
                Message::HideOtherStreams(true)
            };
            dispatch(s, tx, message);
        })
        .child(icon(glyph, 16.0).color(t.text).a11y_hidden())
        .children((folded > 0).then(|| {
            text(folded.to_string())
                .key("fold-count")
                .font(ty::NUMERIC)
                .color(t.text)
                .a11y_hidden()
        }));
    let handle = frosted(t, holds_overlays("fold", button))
        .key("fold-streams")
        // Over the large stream, which is over the small ones.
        .paint_order(2)
        .motion(motion::SETTLE)
        .transition(Transition::opacity().springs(motion::BAR));
    // At the pane's edge it is a tab that comes out of it.
    if beside && folded > 0 {
        handle.corners([radius::CARD, 0.0, 0.0, radius::CARD])
    } else {
        handle.radius(radius::CARD)
    }
}

/// The top left corner for a handle of `size` centred `at` a point of the canvas, or where the
/// open chat covers that: above the chat on the same line, no higher than `free`; without room
/// there, beside it, `gap` away. A handle that lies along goes to the middle of what the chat
/// leaves of its line. `chat` is the chat's top left corner on the canvas.
fn clear_of_chat(
    (x, y): (f32, f32),
    (width, height): (f32, f32),
    chat: Option<(f32, f32)>,
    free: f32,
    gap: f32,
) -> [f32; 2] {
    let corner = |x: f32, y: f32| [x - width / 2.0, y - height / 2.0];
    let Some((left, top)) = chat else {
        return corner(x, y);
    };
    let beside = left - gap - width / 2.0;
    let above = top - BAR_GAP - height / 2.0;
    if x <= beside || y <= above {
        corner(x, y)
    } else if width > height {
        corner(left / 2.0, y)
    } else if above - height / 2.0 >= free {
        corner(x, above)
    } else {
        corner(beside, y)
    }
}

/// What of a stream's box is to stay clear of the open chat.
#[derive(Clone, Copy)]
enum Part {
    /// What is said in the middle of it while it has no picture.
    Words,
    /// The bar over its foot.
    Bar,
}

/// What the open chat takes off the right of a stream's box, for a part of it that is centred
/// and would run under the chat: it is centred in what the chat leaves then. Nothing where there
/// is room for both, or where too little is left to stand in. `chat` is the chat's top left
/// corner, measured as the box is.
fn under_chat(
    mode: Mode,
    part: Part,
    [x, y, width, height]: Place,
    chat: Option<(f32, f32)>,
) -> f32 {
    // How far down the box it reaches, how wide it gets, and the least it can do with.
    let (down, wide, least) = match (mode, part) {
        // All of a lone stream stands on one line, so what it says is where its bar will be.
        (Mode::Solo, _) => (height, SOLO_BAR, 0.0),
        (Mode::Stage, Part::Bar) => (height, SOLO_BAR, MIN_PICTURE_WIDTH),
        (Mode::Grid, Part::Bar) => (height, GRID_BAR, MIN_PICTURE_WIDTH),
        (Mode::Thumbnail, Part::Bar) => (height, width, 104.0),
        (_, Part::Words) => (height / 2.0 + 60.0, 300.0, 120.0),
    };
    let Some((left, _)) = chat.filter(|(_, top)| *top < y + down) else {
        return 0.0;
    };
    let free = left - x;
    if free < least || (width + wide.min(width)) / 2.0 <= free {
        0.0
    } else {
        width - free
    }
}

/// Takes the second press of a double one on the handle that brought the small streams back:
/// they lie under the pointer then, with their buttons, and none of that was meant.
fn second_press(s: &App) -> Option<El> {
    const SIDE: f32 = 2.0 * DRAG_START + 8.0;
    let (_, (x, y)) = s.ui.streams_unfolded?;
    Some(
        el().key("second-press")
            .absolute(x - SIDE / 2.0, y - SIDE / 2.0)
            .size(SIDE, SIDE)
            .a11y_hidden()
            .on_press(|_: &mut App| {}),
    )
}

/// Tiles that fit beneath the stage; further streams on offer become "Also live" chips.
const MAX_STRIP: usize = 4;
/// The least height the streams under the large one get: a picture this tall.
const STRIP_HEIGHT: f32 = 120.0;
const GRID_GAP: f32 = 10.0;
/// Below this picture width the grid stops squeezing streams in and scrolls instead.
const MIN_PICTURE_WIDTH: f32 = 200.0;
/// Everything around several streams in the window: the title bar, their header and margins.
const CHROME_HEIGHT: f32 = 108.0;

/// The room the streams have. Reading its layout re-runs the view when the window resizes;
/// until it has been laid out, estimate from the window.
fn pane_size(s: &App, cx: &mut Cx<App>) -> (f32, f32) {
    cx.layout_size("tiles").map_or_else(
        || {
            let (width, height) = s.window_size;
            (
                width - s.side_width() - 2.0 * STAGE_PAD,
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
            // Barely larger would read as crooked rather than as the large one.
            if lead > picture * 1.15 {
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
pub(super) const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);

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
fn movable(s: &App, video: El, watch: &Watching, mode: Mode) -> El {
    moves(s, video, &watch.stream, mode)
        .role("button")
        .label(format!(
            "Move or focus {}",
            in_one_line(bar_lines(s, watch))
        ))
}

/// What a press on a stream does, without naming the element: the picture is the stream's
/// button, while its floating bar passes presses between its own buttons on to the same
/// actions, so the bar costs the picture none of its clicks or drags.
fn moves(s: &App, video: El, stream: &streaming::StreamInfo, mode: Mode) -> El {
    let id = stream.id.clone();
    let on_stage = matches!(mode, Mode::Stage | Mode::Solo);
    let dragged = s.ui.tile_drag.as_ref().is_some_and(|drag| drag.id == id);
    video
        // A single click does nothing to the large stream, so it doesn't ask for one.
        .cursor(if dragged {
            rune::Cursor::Grabbing
        } else if on_stage {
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
    } else if solo(s) && tucked_away(s) > 0 {
        Some(Message::ShowOthers)
    } else if streaming.focused.is_some() && streaming.shown().count() > 1 {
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
        s.server().streaming.watching(id).map_or_else(
            || "Stream".to_owned(),
            |watch| in_one_line(bar_lines(s, watch)),
        )
    };
    let label = match &drag.target {
        Some(target) => format!("{} ⇄ {}", name(&drag.id), name(target)),
        None => name(&drag.id),
    };
    // Beside the pointer, so picking the stream underneath never finds the label: on its other
    // side where the window ends.
    let (window, wide) = (s.window_size, text_width(&label, 12.0) + 42.0);
    let left = if drag.at.0 + 14.0 + wide > window.0 {
        (drag.at.0 - 14.0 - wide).max(0.0)
    } else {
        drag.at.0 + 14.0
    };
    layer.push(
        row()
            .key("stream-drag")
            .absolute(left, (drag.at.1 + 12.0).min(window.1 - 32.0))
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
    /// The only thing in the pane: the whole picture as large as fits, its bar over it on hover.
    Solo,
    /// The focused stream, filling the stage above or beside the others.
    Stage,
    /// One of several equals.
    Grid,
    /// A small tile under the focused stream.
    Thumbnail,
}

/// A watched stream in its `place`, whose width decides what fits on its bar. `chat` is the open
/// chat's top left corner, measured as the place is.
fn tile(
    s: &App,
    t: &Theme,
    k: &Kit,
    watch: &Watching,
    mode: Mode,
    place: Place,
    chat: Option<(f32, f32)>,
) -> El {
    let width = place[2];
    let beside_chat = |part: Part| under_chat(mode, part, place, chat);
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
            super::video::picture(watch.slot, frame.rotation)
                .w_full()
                .h_full(),
        ),
        // Lit from above as the box of a stream on offer is, so a stream still connecting reads
        // as a screen waiting rather than a hole in the pane.
        None if mode != Mode::Solo => video
            .pr(beside_chat(Part::Words))
            .linear_gradient(
                std::f32::consts::PI,
                [
                    (0.0, Color::WHITE.alpha(0.07)),
                    (1.0, Color::WHITE.alpha(0.0)),
                ],
            )
            // A small tile's bar shows it connecting, with a pulsing dot of its own.
            .children((mode != Mode::Thumbnail).then(|| {
                col().gap(10.0).center().child(pulse(t.accent)).child(
                    text(watch.label())
                        .font(ty::SMALL)
                        .color(Color::WHITE.alpha(0.7)),
                )
            })),
        None => video.pr(beside_chat(Part::Words)).child(
            col().gap(10.0).center().child(pulse(t.accent)).child(
                text(watch.label())
                    .font(ty::SMALL)
                    .color(Color::WHITE.alpha(0.7)),
            ),
        ),
    };
    if several {
        video = movable(s, video, watch, mode);
    } else {
        video = double_click_fullscreen(video, &id);
    }
    if hides_pointer(s) {
        video = video.cursor(rune::Cursor::Hidden);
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
                // Below the toolbar that floats over the top right of full screen.
                .pt(
                    if overlays(s) && fullscreen(s) && matches!(mode, Mode::Grid | Mode::Stage) {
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
        // Streams folded away from below it leave their handle above the bar, shown with it while
        // the pointer is over the stream, so nothing covers the picture otherwise.
        let hidden = tucked_away(s);
        let below = s.server().streaming.strip == Strip::Below;
        let bar = lone_bar_up(s, watch);
        // The bar stays clear of the chat's button, and where it would run under the open chat
        // it is centred in what the chat leaves. The picture never moves.
        let chat = beside_chat(Part::Bar);
        let button = if s.chat_options.hidden {
            2.0 * (chat::BUTTON + BAR_GAP)
        } else {
            0.0
        };
        let overlay = bar.then(|| {
            col()
                .key("solo-overlay")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .justify_end()
                .gap(8.0)
                .padding(STAGE_PAD)
                .pr(STAGE_PAD + chat)
                // Those that were beside it have theirs at the pane's right edge.
                .children((below && hidden > 0).then(|| {
                    fold_handle(s, t, hidden)
                        .size(FOLD_ALONG + 6.0, FOLD_ACROSS + 2.0)
                        .self_center()
                }))
                .children(
                    also_live(s, t, supported(s), &tucked(s))
                        .map(|chips| holds_overlays("also-live", chips.justify_center())),
                )
                .child(
                    frosted(
                        t,
                        holds_overlays(
                            "bar",
                            controls(
                                s,
                                t,
                                k,
                                watch,
                                mode,
                                width - chat - button - 2.0 * STAGE_PAD,
                            ),
                        ),
                    )
                    .key("solo-bar")
                    .self_center()
                    .radius(radius::CARD),
                )
                .transition(bar_transition())
        });
        let frame = pane_frame(s, t, &id, video).children(overlay);
        return right_click(frame, StreamMenu::Stream(id));
    }
    let mut frame = tile_frame(t, &id, video);
    if drag.is_some_and(|drag| drag.id == id) {
        frame = frame.opacity(0.45);
    }
    frame = hovered(frame, &id);
    frame = right_click(frame, StreamMenu::Stream(id.clone()));
    let chat = beside_chat(Part::Bar);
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
            .child(hide_preview_button(t, key)),
            None => {
                let turned =
                    s.ui.bar_hold.as_ref().is_some_and(|hold| {
                        hold.volume && hold.of == StreamMenu::Stream(id.clone())
                    });
                thumbnail_label(s, t, watch.stream.publisher, dot)
                    .children(turned.then(|| {
                        let volume = s.server().streaming.volume(&id);
                        text(format!("{volume}%"))
                            .key("turned")
                            .font(ty::NUMERIC)
                            .color(t.text)
                    }))
                    .child(
                        row()
                            .gap(2.0)
                            .child(mute_button(s, t, watch, Variant::Floating))
                            .child(hide_button(t, &watch.stream, has_sound(watch))),
                    )
            }
        }
    } else {
        controls(s, t, k, watch, mode, width - chat - 2.0 * TILE_PAD)
    };
    let bar = if several {
        moves(s, bar, &watch.stream, mode)
    } else {
        bar
    };
    // The bar floats over the bottom of the picture while the pointer is over this stream, and
    // stays while it connects, so the picture has the whole box.
    let pad = if thumbnail { 4.0 } else { TILE_PAD };
    let overlay = (bar_up(s, &id) || !receiving).then(|| {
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
            .padding(pad)
            .pr(pad + chat)
            .child(
                frosted(t, holds_overlays("bar", bar))
                    .key("tile-bar")
                    .self_center()
                    .radius(if thumbnail {
                        radius::CONTROL
                    } else {
                        radius::CARD
                    }),
            )
            .transition(bar_transition())
    });
    frame.children(overlay)
}

/// The frame of a stream that has the pane to itself, which is the pane. As with the box of one
/// among several, a preview and its watched tile share the key.
fn pane_frame(s: &App, t: &Theme, id: &str, video: El) -> El {
    col()
        .key(format!("tile-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(backdrop(s, t))
        .transition(Transition::opacity())
        .motion(motion::SETTLE)
        .child(video)
}

/// The box around a stream's picture. A preview and its watched tile share the key, so pressing
/// Watch keeps the box and swaps what is in it. No border: it would lie over the picture's
/// outermost pixels, where a shared screen has its window buttons and clock.
fn tile_frame(t: &Theme, id: &str, video: El) -> El {
    col()
        .key(format!("tile-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .clip_rounded(radius::CARD)
        .transition(Transition::opacity().combined(Transition::scale(0.98)))
        .motion(motion::SETTLE)
        .child(video)
}

/// Notes the stream the pointer is over, whose bar shows.
fn hovered(frame: El, id: &str) -> El {
    let id = id.to_owned();
    frame.on_hover_change(move |s: &mut App, hovering, _| {
        if hovering {
            s.ui.stream_hover = Some(id.clone());
        } else if s.ui.stream_hover.as_deref() == Some(id.as_str()) {
            s.ui.stream_hover = None;
        }
    })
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

/// The least height of a box with room for the circle over an offer's words.
const OFFER_CIRCLE: f32 = 160.0;

/// A running stream you don't watch: the box it will play in, with Watch in the centre. A press
/// anywhere on the box is that button's. `chat` is the open chat's top left corner, measured as
/// the place is.
fn preview(
    s: &App,
    t: &Theme,
    stream: &streaming::StreamInfo,
    supported: bool,
    mode: Mode,
    place: Place,
    chat: Option<(f32, f32)>,
) -> El {
    let blocked = watch_blocked(s, supported, stream);
    let open = blocked.is_none();
    let thumbnail = mode == Mode::Thumbnail;
    let watch = button(
        t,
        &format!("watch-{}", stream.id),
        match &blocked {
            // A thumbnail is too narrow for the reason, which stays in the tooltip.
            Some(blocked) if !thumbnail => blocked.words.clone(),
            _ => "Watch".to_owned(),
        },
        open.then_some(&icons::MONITOR_PLAY),
        if open {
            Variant::Primary
        } else {
            Variant::Secondary
        },
        open.then(|| Message::WatchStream(stream.id.clone())),
    );
    let watch = match watch_help(s, blocked) {
        Some(help) => watch.help(help),
        None => watch,
    };
    let mut video = el()
        .key("video")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .fill(t.screen)
        .pr(under_chat(mode, Part::Words, place, chat))
        .center();
    // Lit from above, so the box reads as a screen waiting rather than a hole in the pane. A
    // stream with the pane to itself is the pane, before you watch it as after.
    if mode != Mode::Solo {
        video = video.linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, Color::WHITE.alpha(0.07)),
                (1.0, Color::WHITE.alpha(0.0)),
            ],
        );
    }
    let video = if open {
        video
            .cursor(rune::Cursor::Pointer)
            .hover(Color::WHITE.alpha(0.05))
            .on_press(super::send(Message::WatchStream(stream.id.clone())))
    } else {
        video
    };
    let menu = StreamMenu::Offer(stream.id.clone());
    // Around a stream you watch, the offer can be put away: from the corner where a small
    // stream has the same button.
    let around = s.server().streaming.active();
    let hide = (around && bar_up(s, &stream.id)).then(|| {
        let pad = if thumbnail { 4.0 } else { TILE_PAD };
        col()
            .key("offer-overlay")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .items_end()
            .padding(pad)
            .pr(pad + under_chat(mode, Part::Bar, place, chat))
            .child(
                frosted(t, holds_overlays("bar", hide_button(t, stream, false)))
                    .radius(radius::CONTROL),
            )
            .transition(bar_transition())
    });
    if thumbnail {
        // Who it is over the way in, inside the box, so the box is all picture once watched.
        let name = row()
            .max_w_full()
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
        let offer = col()
            .max_w_full()
            .gap(8.0)
            .center()
            .min_w(0.0)
            .child(name)
            .child(watch);
        let frame = tile_frame(t, &stream.id, video.child(offer)).children(hide);
        return right_click(hovered(frame, &stream.id), menu);
    }
    let viewers = match stream.viewers {
        1 => "1 viewer".to_owned(),
        count => format!("{count} viewers"),
    };
    let audio = if stream.has_audio {
        "With sound"
    } else {
        "No sound"
    };
    let (who, what) = names(s, stream);
    let full_name = in_one_line((who.clone(), what.clone()));
    let about: Vec<String> = what
        .into_iter()
        .chain([viewers, audio.to_owned()])
        .collect();
    // Who is sharing, what, and the way in, together where the picture will be. The screen is
    // dark on every palette, so its ink is white rather than the theme's.
    let offer = col()
        .key("controls")
        .max_w(420.0)
        .min_w(0.0)
        .shrink()
        .px(16.0)
        .gap(12.0)
        .center()
        .children((place[3] >= OFFER_CIRCLE).then(|| {
            el().size(44.0, 44.0)
                .radius(22.0)
                .center()
                .fill(super::rail::person_colour(&who))
                .a11y_hidden()
                .child(
                    text(super::home::initials(&who))
                        .font(ty::BODY_STRONG)
                        .color(Color::WHITE),
                )
        }))
        .child(
            col()
                .key("stream-name")
                .max_w_full()
                .gap(3.0)
                .center()
                .min_w(0.0)
                .help(full_name)
                .child(
                    row()
                        .max_w_full()
                        .gap(8.0)
                        .center_y()
                        .min_w(0.0)
                        .child(lit_dot(t.live))
                        .child(
                            text(who)
                                .font(ty::TITLE)
                                .color(Color::WHITE.alpha(0.94))
                                .truncate_fade()
                                .min_w(0.0),
                        ),
                )
                .child(
                    text(about.join(" · "))
                        .font(ty::SMALL)
                        .color(Color::WHITE.alpha(0.6))
                        .max_w_full()
                        .truncate_fade()
                        .min_w(0.0),
                ),
        )
        .child(watch);
    let video = video.child(offer);
    let frame = if mode == Mode::Solo {
        pane_frame(s, t, &stream.id, video)
    } else {
        tile_frame(t, &stream.id, video)
    };
    right_click(hovered(frame.children(hide), &stream.id), menu)
}

/// A stream's volume slider: up to 300%. Each stream has its own, and each streamer's streams
/// start where theirs were left.
const STREAM_VOLUME: Range = Range {
    min: 0,
    max: streaming::MAX_VOLUME as i32,
    step: 1,
    key_step: 5,
};

/// What a watched stream's bar calls it, and the few words after that, if there are any to add.
/// Of several shares of yours, each says what it sends.
fn bar_lines(s: &App, watch: &Watching) -> (String, Option<String>) {
    if let Some(key) = watch.own {
        let shares = &s.server().streaming.sharing.shares;
        return own_share(s, key).map_or_else(
            || ("You".to_owned(), None),
            |share| {
                (
                    share_title(share).to_owned(),
                    (shares.len() > 1 && !share.source.is_empty()).then(|| share.source.clone()),
                )
            },
        );
    }
    names(s, &watch.stream)
}

/// One of your shares, by key.
fn own_share(s: &App, key: u64) -> Option<&Status> {
    s.server().streaming.sharing.share(key)
}

/// Takes your own picture off the stage; the share itself runs on.
fn hide_preview_button(t: &Theme, key: u64) -> El {
    icon_button(
        t,
        "hide-preview",
        &icons::EYE_OFF,
        "Hide your preview · your share carries on",
        Variant::Leave,
        Some(Message::PreviewShare(Some(key), false)),
    )
}

/// Whether a stream has sound. A share can turn its sound on after it was announced without;
/// sound arriving counts.
fn has_sound(watch: &Watching) -> bool {
    watch.stream.has_audio || watch.stats.audio
}

/// How much one notch of the wheel, or one press of Up or Down, changes a stream's volume.
const VOLUME_STEP: f32 = 5.0;

/// The wheel over a stream turns its volume, as players do, and shows the bar with the figure
/// while it does. Its bar is part of the stream, so the wheel works on the slider too.
fn wheel_volume(tile: El, watch: &Watching) -> El {
    if !has_sound(watch) || watch.own.is_some() {
        return tile;
    }
    let id = watch.stream.id.clone();
    tile.on_wheel(move |s: &mut App, wheel: rune::WheelEvent, tx: &mut Tx| {
        if wheel.dy == 0.0 || wheel.momentum || wheel.mods.cmd || wheel.mods.shift {
            return false;
        }
        // A touchpad's small steps add up to whole percents.
        let step = if wheel.precise {
            s.ui.wheel_rest += wheel.dy / 4.0;
            let whole = s.ui.wheel_rest.trunc();
            s.ui.wheel_rest -= whole;
            whole
        } else {
            VOLUME_STEP * wheel.dy.signum()
        };
        turn_volume(s, tx, &id, step);
        true
    })
}

/// Turns a stream's volume by `step` percent and shows it on the stream's bar. Turned up, a
/// muted stream comes back at the volume it had; turned down further, it keeps that volume.
fn turn_volume(s: &mut App, tx: &mut Tx, id: &str, step: f32) {
    let streaming = &s.server().streaming;
    let now = streaming.volume(id);
    let back = step > 0.0 && streaming.muted(id);
    let next = (f32::from(now) + step).clamp(0.0, f32::from(streaming::MAX_VOLUME)) as u16;
    show_overlays(s);
    hold_bar(s, StreamMenu::Stream(id.to_owned()), VOLUME_HOLD, true);
    if back {
        dispatch(s, tx, Message::ToggleStreamMute(id.to_owned()));
    } else if next != now {
        dispatch(s, tx, Message::StreamVolume(id.to_owned(), next));
    }
}

/// The stream a key turns: the one under the pointer, else the large one. Outside full screen
/// only while the pointer is over the streams, so the keys stay free for what else has them.
fn heard(s: &App) -> Option<String> {
    if !fullscreen_allowed(s) || !(fullscreen(s) || s.ui.streams_hover) {
        return None;
    }
    let streaming = &s.server().streaming;
    s.ui.stream_hover
        .as_deref()
        .and_then(|id| streaming.watching(id))
        .or_else(|| streaming.stage())
        .filter(|watch| has_sound(watch) && watch.own.is_none())
        .map(|watch| watch.stream.id.clone())
}

/// Up and Down turn a stream's sound, M mutes it or brings it back. Whether the key was one.
pub fn sound_key(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let mods = &key.mods;
    if mods.cmd || mods.alt || mods.shift || mods.ctrl || mods.logo {
        return false;
    }
    let step = match &key.key {
        rune::Key::Up => VOLUME_STEP,
        rune::Key::Down => -VOLUME_STEP,
        rune::Key::Text(typed) if typed.eq_ignore_ascii_case("m") => 0.0,
        _ => return false,
    };
    let Some(id) = heard(s) else {
        return false;
    };
    if step != 0.0 {
        turn_volume(s, tx, &id, step);
    } else if !tx.key_repeat() {
        show_overlays(s);
        hold_bar(s, StreamMenu::Stream(id.clone()), VOLUME_HOLD, true);
        dispatch(s, tx, Message::ToggleStreamMute(id));
    }
    true
}

/// Mutes a stream's sound, or brings it back; a stream without sound gets nothing. The
/// streamer's other streams keep their own.
fn mute_button(s: &App, t: &Theme, watch: &Watching, variant: Variant) -> El {
    if !has_sound(watch) {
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
            "Unmute stream · M"
        } else {
            "Mute stream · M"
        },
        variant,
        Some(Message::ToggleStreamMute(watch.stream.id.clone())),
    )
}

/// Roughly how wide a line of text is set, in points, for deciding what fits beside it.
pub(super) fn text_width(line: &str, points: f32) -> f32 {
    line.chars().count() as f32 * points * 0.56
}

/// The gap between the groups on a stream's bar.
const BAR_GAP: f32 = 10.0;
/// How far a bar stands off the edges of a stream's box.
const TILE_PAD: f32 = 8.0;
/// Room for the volume in figures, up to 300%.
const VOLUME_FIGURES: f32 = 32.0;
/// The widest a stream's name gets before it is cut short.
const LARGE_NAME: f32 = 300.0;
/// About as wide as a lone stream's bar gets.
const SOLO_BAR: f32 = 640.0;
/// The widest bar over a box in the grid. Past it the name and the buttons drift apart.
const GRID_BAR: f32 = 520.0;

/// Things on a stream's bar that belong together, on one quiet ground as the sidebar's share
/// row is.
fn bar_group(t: &Theme) -> El {
    row()
        .h(size::ICON_BUTTON)
        .center_y()
        .radius(radius::CONTROL)
        .fill(t.wash(0.07))
}

/// A stream's sound on its bar: mute, then as much of the slider and its figure as fit.
fn volume_group(
    s: &App,
    t: &Theme,
    watch: &Watching,
    large: bool,
    slider: Option<f32>,
    figure: bool,
) -> El {
    let id = watch.stream.id.clone();
    let volume = s.server().streaming.volume(&id);
    let mut group =
        bar_group(t)
            .key("stream-sound")
            .child(mute_button(s, t, watch, Variant::Floating));
    if let Some(width) = slider {
        group = group.pr(10.0).child(
            el().w(width).child(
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
                    move |value| {
                        Message::StreamVolume(id.clone(), value.clamp(0, STREAM_VOLUME.max) as u16)
                    },
                )
                .help(format!(
                    "Stream volume: {volume}%{}\nAbove 100% it is amplified; double-click for 100%",
                    if large {
                        " · wheel or ↑ ↓"
                    } else {
                        " · ↑ ↓"
                    }
                )),
            ),
        );
    }
    if figure {
        group = group.child(
            row()
                .w(VOLUME_FIGURES + 8.0)
                .justify_end()
                .a11y_hidden()
                .child(text(format!("{volume}%")).font(ty::NUMERIC).color(t.text)),
        );
    }
    group
}

/// Your own share on its bar: how many watch, who in the tooltip, and whether your PC's sound
/// goes along.
fn share_group(t: &Theme, share: &Status) -> El {
    let count = share.viewers.len();
    let help = share_viewers_text(share);
    let sound = sound_toggle(t, share, Variant::Active);
    bar_group(t)
        .key("own-share")
        .child(
            row()
                .key("own-viewers")
                .h_full()
                .pl(9.0)
                .pr(if sound.is_some() { 6.0 } else { 9.0 })
                .gap(5.0)
                .center_y()
                .label(help.clone())
                .help(help)
                .child(
                    icon(&icons::USER, 14.0)
                        .color(if count == 0 { t.muted } else { t.text })
                        .a11y_hidden(),
                )
                .child(
                    text(count.to_string())
                        .font(ty::NUMERIC)
                        .color(if count == 0 { t.muted } else { t.text })
                        .a11y_hidden(),
                ),
        )
        .children(sound)
}

/// A stream's bar, one slim line in three parts: who it is, its sound (or who watches your own),
/// and the ways to change and leave it. In full screen your own voice comes first. Over a large
/// stream it is as wide as what it holds; `width` is the most it may take. What doesn't fit
/// gives way whole rather than cut short: the words after the name, then the volume's figure,
/// then its slider.
fn controls(s: &App, t: &Theme, k: &Kit, watch: &Watching, mode: Mode, width: f32) -> El {
    let id = watch.stream.id.clone();
    let receiving = watch.phase == streaming::Phase::Receiving;
    let large = matches!(mode, Mode::Stage | Mode::Solo);
    let width = if large { width } else { width.min(GRID_BAR) };
    let voice = mode == Mode::Solo && fullscreen(s);
    let own = watch.own.and_then(|key| own_share(s, key));
    let sound = has_sound(watch) && watch.own.is_none();
    let more = has_more(s, watch);
    let hides = !large && watch.own.is_none();

    let (title, words) = bar_lines(s, watch);
    let lines = watch.frame.as_ref().map_or(0, |frame| frame.height);
    let quality = (large && lines > 0 && watch.own.is_none()).then(|| format!("{lines}p"));
    // Not what the stream is waiting for: its box says that until it has a picture.
    let parts = [words.map(|words| short(&words)), quality];
    let title_width = |title: &str| text_width(title, 13.0);
    let wants = if large {
        title_width(&title)
    } else {
        // Tiles in a grid answer together, from the longest name, so neighbours look alike.
        s.server()
            .streaming
            .watching
            .iter()
            .map(|other| title_width(&bar_lines(s, other).0))
            .fold(0.0, f32::max)
    }
    .min(if large { 220.0 } else { 140.0 });

    // What the bar always holds, so what is left goes to the name and then to the slider.
    let buttons = |count: usize| count as f32 * (size::ICON_BUTTON + 2.0);
    let mut room = width
        - 20.0
        - 18.0
        - BAR_GAP
        - buttons(1 + usize::from(large) + usize::from(more) + usize::from(own.is_some() || hides))
        - if voice {
            buttons(2) + 1.0 + 2.0 * BAR_GAP
        } else {
            0.0
        }
        - if sound {
            size::ICON_BUTTON + BAR_GAP
        } else {
            0.0
        }
        - if own.is_some() {
            32.0 + size::ICON_BUTTON + BAR_GAP
        } else {
            0.0
        };
    let mut fits = |wanted: bool, cost: f32| {
        let fits = wanted && room - cost >= wants;
        if fits {
            room -= cost;
        }
        fits
    };
    let slider_width = if large { 116.0 } else { 64.0 };
    let slider = fits(sound, slider_width + 10.0);
    let figure = fits(slider && large, VOLUME_FIGURES + 8.0);
    let room = room
        .max(wants)
        .min(if large { LARGE_NAME } else { GRID_BAR });
    let detail = parts.into_iter().flatten().fold(None, |said, part| {
        let more = in_one_line(match &said {
            Some(said) => (String::clone(said), Some(part)),
            None => (part, None),
        });
        let fits = title_width(&title) + 8.0 + text_width(&more, 11.5) <= room;
        if fits { Some(more) } else { said }
    });

    let name = row()
        .key("stream-name")
        .min_w(0.0)
        .shrink()
        .gap(8.0)
        .center_y()
        .help(match own {
            Some(share) => format!(
                "{}\nYour own picture, as viewers get it. Only you see it here.",
                share_name(share)
            ),
            None => in_one_line(names(s, &watch.stream)),
        })
        .child(
            text(title)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .shrink()
                .min_w(0.0),
        )
        .children(detail.map(|detail| text(detail).font(ty::SMALL).color(t.muted)));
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
        .h(chat::BUTTON)
        .pl(13.0)
        .pr(5.0)
        .gap(BAR_GAP)
        .center_y();
    if voice {
        bar = bar
            .pl(5.0)
            .child(voice_buttons(s, t))
            .child(vertical_divider(t, 18.0));
    }
    let who = row()
        .min_w(0.0)
        .shrink()
        .gap(9.0)
        .center_y()
        .child(if receiving {
            lit_dot(t.live)
        } else {
            pulse(t.fair)
        })
        .child(name);
    bar = bar
        .child(if large { who } else { who.grow(1.0) })
        .children(
            sound.then(|| volume_group(s, t, watch, large, slider.then_some(slider_width), figure)),
        )
        .children(own.map(|share| share_group(t, share)));
    if !large {
        bar = bar.w_full();
    }
    let ways = row()
        .gap(2.0)
        .center_y()
        .children(own.map(|share| {
            icon_button(
                t,
                "own-options",
                &icons::SLIDERS,
                "Share options",
                Variant::Floating,
                Some(Message::OpenShare(Some(share.key))),
            )
        }))
        .children(more.then(|| {
            more_button(
                s,
                t,
                k,
                StreamMenu::Stream(id.clone()),
                Variant::Floating,
                Placement::TopEnd,
            )
        }))
        .children(large.then(|| fullscreen_button(s, t, &id)))
        .children(hides.then(|| hide_button(t, &watch.stream, has_sound(watch))))
        .child(match watch.own {
            Some(key) => hide_preview_button(t, key),
            None => icon_button(
                t,
                "stop-watching",
                &icons::X,
                "Stop watching",
                Variant::Leave,
                Some(Message::StopWatching(Some(id))),
            ),
        });
    bar.child(ways)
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
        (Trouble::FewerPictures, _) => &icons::GAUGE,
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
            thousands(stats.packets),
            thousands(stats.decoded_frames),
            thousands(s.server().streaming.surfaces.get(watch.slot).presented()),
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
        panel = panel.child(line(format!("Streamer's app: {}", stats.publisher_version)));
    }
    if !watch.detail.is_empty() {
        panel = panel.child(line(watch.detail.clone()));
    }
    let _ = s;
    panel
}

/// What to share, laid out rather than behind a menu: Screen, Window or Camera, then the
/// screens as small pictures to click, or the windows or cameras as rows beside a picture of the
/// chosen one. The main screen starts chosen, so Go Live works at once. `rows` is how many of
/// those rows show at a time.
fn source_picker(s: &App, t: &Theme, k: &Kit, rows: f32) -> El {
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
        Some(group) => picker.child(source_rows(s, t, k, group, rows)),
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
    // The outline lies over the picture's edge, so every tile starts on the dialog's edge,
    // chosen or not.
    el().w(SHARE_TILE_WIDTH)
        .h(SHARE_TILE_HEIGHT)
        .radius(radius::ROW)
        .clip_rounded(radius::ROW)
        .fill(Color::BLACK)
        .center()
        .child(content)
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(radius::ROW)
                .border(
                    if on { 2.0 } else { 1.0 },
                    if on { t.accent } else { t.hairline },
                )
                .a11y_hidden(),
        )
}

/// Windows or cameras as rows, the game being played first, beside a picture of the chosen one.
fn source_rows(s: &App, t: &Theme, k: &Kit, group: SourceGroup, shown: f32) -> El {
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
                        .max_h(SHARE_ROW * shown + 8.0)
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
    "You share this already. Its line above the voice buttons changes or stops it.";

/// How wide the dialog is that chooses and changes what you share.
pub(super) const SHARE_DIALOG: f32 = 560.0;

/// Choosing what to share, who may watch, its sound and its quality; or, for a running share,
/// who watches, and what of that can change while it is live.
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
    let mut body = col().key("share-body").w_full().px(16.0).pb(4.0).gap(14.0);
    if let Some(status) = editing {
        // One line on what runs, then who watches, then the settings that change live.
        body = body.child(running_line(t, status));
        for (id, name, ready) in &status.viewers {
            body = body.child(
                row()
                    .key(format!("viewer-{id}"))
                    .gap(8.0)
                    .center_y()
                    .child(lit_dot(if *ready { t.good } else { t.fair }))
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
            body = body.child(request_inline(s, t, status, *id, name));
        }
        // Sound and quality change while live; what is shared and who may watch stay.
        body = body.child(divider(t)).child(audio_field(s, t, k));
        body = quality_fields(s, t, k, body, &mut menus);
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
        // What people get to see and who they are comes first, and stays in view in the
        // smallest window.
        let rows = if height < 600.0 { 3.5 } else { 4.5 };
        body = body
            .child(source_picker(s, t, k, rows))
            .child(privacy_field(s, t))
            .child(audio_field(s, t, k));
        if sharing.audio && sharing.shares.iter().any(|share| share.asks_sound()) {
            body = body.child(faint(
                t,
                "Your other share sends your PC's sound already; whoever watches both hears it twice.",
            ));
        }
        body = quality_fields(s, t, k, body, &mut menus);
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
                    Some(&icons::SCREEN_SHARE),
                    Variant::Primary,
                    (ready && !sharing.full()).then_some(Message::StartSharing),
                )
                .default_button(),
            );
    }
    Dialog::new(
        "share",
        if editing.is_none() && sharing.active() {
            "Share Something Else"
        } else {
            "Share Options"
        },
    )
    .open(true)
    .fit()
    .width(SHARE_DIALOG)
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
                .max_h((height - SHARE_FRAME - 2.0 * SHARE_MARGIN).max(220.0))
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

/// What the share dialog's title and its buttons take of its height.
const SHARE_FRAME: f32 = 110.0;
/// What stays free over and under the centred dialog. On Windows that is where the in-app
/// window buttons are.
const SHARE_MARGIN: f32 = if cfg!(windows) {
    size::HEADER + 4.0
} else {
    16.0
};

/// A running share in one line: what it shows, how many watch and who may, or that it is on its
/// way and what it waits for.
fn running_line(t: &Theme, status: &Status) -> El {
    let note = if status.live {
        format!("{} · {}", watching_words(status), status.access.label())
    } else {
        format!("Going live · {}", status.detail)
    };
    let part = |words: String| text(words).shrink().min_w(0.0).truncate_fade();
    row()
        .key("share-running")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(if status.live {
            lit_dot(t.live)
        } else {
            pulse(t.live)
        })
        .child(part(share_name(status)).font(ty::BODY_STRONG).color(t.text))
        .child(part(format!("· {note}")).font(ty::SMALL).color(t.muted))
}

/// Who may watch what you are about to share, with what that means beside it.
fn privacy_field(s: &App, t: &Theme) -> El {
    let access = s.server().streaming.sharing.access;
    let options = Access::ALL.iter().map(|access| {
        let glyph = match access {
            Access::Public => &icons::GLOBE,
            Access::Private => &icons::LOCK,
        };
        (glyph, access.label(), Message::ShareAccess(*access))
    });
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
                    options.collect(),
                    Access::ALL.iter().position(|a| *a == access),
                ))
                .child(faint(t, access.help()).grow(1.0).min_w(0.0).truncate_fade()),
        )
}

/// Performance or Quality, with one line saying what it sends and a toggle for every value one
/// by one. Editing a value there makes the line read "Custom" until a preset is picked again.
/// For a camera, what one starts with comes first.
fn quality_fields(s: &App, t: &Theme, k: &Kit, body: El, menus: &mut Vec<El>) -> El {
    let sharing = &s.server().streaming.sharing;
    let quality = sharing.quality;
    let camera = (sharing.subject == Subject::Camera).then(|| {
        (
            &icons::VIDEO,
            "Camera",
            "1080p at 30 fps: a smooth picture that leaves room for a screen beside it",
            Message::ShareQuality(CAMERA_QUALITY),
        )
    });
    let preset = if camera.is_some() && quality == CAMERA_QUALITY {
        Some(0)
    } else {
        let place = Preset::ALL
            .iter()
            .position(|p| Some(*p) == quality.preset());
        place.map(|place| place + usize::from(camera.is_some()))
    };
    let advanced = s.ui.share_advanced;
    let choices = row().w_full().gap(16.0).items_end().child(
        col()
            .gap(10.0)
            .child(field_label(t, "Preset"))
            .child(choice_with_help(
                t,
                "share-preset",
                "Preset",
                camera
                    .into_iter()
                    .chain(Preset::ALL.iter().map(|p| {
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
                    }))
                    .collect(),
                preset,
            )),
    );
    let mut line = format!(
        "{} · {} fps · up to {:.1} Mbit/s per viewer",
        quality.resolution.label(),
        quality.frame_rate,
        quality.upload_mbps(),
    );
    let total = format!(
        "{:.0} Mbit/s of your upload with {} watching",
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
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .child(faint(t, line).truncate_fade().help(total)),
            )
            .child(
                flush_end(button(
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
                ))
                // In a small window they open under the dialog's edge: bring them up.
                .chain_on_press(move |_: &mut App, tx: &mut Tx| {
                    if !advanced {
                        tx.scroll_to_bottom("share-scroll");
                    }
                }),
            ),
    );
    // Right under the toggle that opens them.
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
            format!("{} kbit/s", thousands(quality.video_kbps)),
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
            row().child(choice_of_words(
                t,
                "share-struggle",
                "When the connection struggles",
                Struggle::ALL
                    .iter()
                    .map(|way| (way.label().to_owned(), Message::ShareStruggle(*way)))
                    .collect(),
                Struggle::ALL.iter().position(|s| *s == quality.struggle),
            )),
        );
    if sharing.audio {
        let outputs: Vec<String> = s.devices.outputs.iter().map(|d| d.name.clone()).collect();
        // A chosen output that's unplugged stays chosen, and says so.
        let current = s.share_sound_output().map(|device| {
            if s.devices.outputs.contains(&device) {
                device.name
            } else {
                format!("{} (not connected)", device.name)
            }
        });
        body = body
            .child(field_label(t, "Take the sound from"))
            .child(picker(
                k,
                s,
                "share-output",
                outputs,
                current.as_deref(),
                "Sound output to share",
                true,
                SHARE_WIDTH,
                {
                    let outputs = s.devices.outputs.clone();
                    move |index| Message::ShareAudioOutput(outputs[index].clone())
                },
                menus,
            ))
            .child(quality_slider(
                t,
                "share-audio-bitrate",
                "Sound bitrate per viewer",
                quality.audio_kbps as i32,
                format!("{} kbit/s", quality.audio_kbps),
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

/// Whether your PC's sound goes along, in the words the stage's switch has. While a share runs
/// with it, how loud it is shows right under, or that it can't be had at the moment.
fn audio_field(s: &App, t: &Theme, k: &Kit) -> El {
    let sharing = &s.server().streaming.sharing;
    let now = sharing.editing_share().and_then(|share| {
        if share.sound_lost {
            let words = "It can't be recorded right now. It follows as soon as it can.";
            Some(faint(t, words))
        } else {
            let level = share.audio_level.min(1.0);
            (share.system_audio).then(|| meter(t, "share-audio-level", level, t.live))
        }
    });
    let line = row()
        .w_full()
        .gap(16.0)
        .center_y()
        .help(SYSTEM_AUDIO_NOTE)
        .child(
            text(INCLUDE_SOUND)
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            Switch::new(sharing.audio)
                .label(INCLUDE_SOUND)
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    let next = !s.server().streaming.sharing.audio;
                    dispatch(s, tx, Message::ShareAudio(next));
                })
                .build(k)
                .key("share-audio"),
        );
    col()
        .key("share-audio-field")
        .w_full()
        .gap(8.0)
        .child(line)
        .children(now)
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
        (SHARE_WIDTH - 16.0) / 2.0,
        |index| Message::ShareResolution(Resolution::ALL[index]),
        menus,
    )
}

/// The width inside the share dialog's edges, which its pickers span.
const SHARE_WIDTH: f32 = SHARE_DIALOG - 32.0;
/// Three source pictures fill the dialog's width, 16:9 like most screens.
const SHARE_TILE_GAP: f32 = 12.0;
const SHARE_TILE_WIDTH: f32 = (SHARE_WIDTH - 2.0 * SHARE_TILE_GAP) / 3.0;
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
