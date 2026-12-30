//! The bar on a stream: its volume and its buttons, by mouse, wheel and keyboard.

use rune::{El, Tx, el, icon, row, text};
use rune_kit::{Kit, Placement};

use super::super::dispatch::dispatch;
use super::super::state::StreamMenu;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Range, Variant, icon_button, lit_dot, pulse, slider_with_home, vertical_divider,
};
use super::super::{chat, icons};
use super::drawing;
use super::live_bar::{share_name, share_title, share_viewers_text, sound_toggle};
use super::names::{in_one_line, names, short};
use super::overlays::{
    VOLUME_HOLD, fullscreen, fullscreen_allowed, fullscreen_button, hold_bar, show_overlays,
};
use super::quick_share::voice_buttons;
use super::stage::hide_button;
use super::tile::Mode;
use super::tools::{has_more, more_button};
use crate::streaming::publishing::Status;
use crate::streaming::{self, Watching};
use crate::{App, Message};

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
pub(super) fn bar_lines(s: &App, watch: &Watching) -> (String, Option<String>) {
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
pub(super) fn own_share(s: &App, key: u64) -> Option<&Status> {
    s.server().streaming.sharing.share(key)
}

/// Takes your own picture off the stage; the share itself runs on.
pub(super) fn hide_preview_button(t: &Theme, key: u64) -> El {
    icon_button(
        t,
        "hide-preview",
        &icons::EYE_OFF,
        "Hide your preview · your share carries on",
        Variant::Leave,
        Some(Message::PreviewShare(Some(key), false)),
    )
}

/// Stops watching one stream.
pub(super) fn stop_button(t: &Theme, id: String) -> El {
    icon_button(
        t,
        "stop-watching",
        &icons::X,
        "Stop watching",
        Variant::Leave,
        Some(Message::StopWatching(Some(id))),
    )
}

/// Whether a stream has sound. A share can turn its sound on after it was announced without;
/// sound arriving counts.
pub(super) fn has_sound(watch: &Watching) -> bool {
    watch.stream.has_audio || watch.stats.audio
}

/// How much one notch of the wheel, or one press of Up or Down, changes a stream's volume.
const VOLUME_STEP: f32 = 5.0;

/// The wheel over a stream turns its volume, as players do, and shows the bar with the figure
/// while it does. Its bar is part of the stream, so the wheel works on the slider too.
pub(super) fn wheel_volume(tile: El, watch: &Watching) -> El {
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
/// only while the pointer or the keyboard is on the streams, so the keys stay free for what else
/// has them.
pub(super) fn heard(s: &App) -> Option<String> {
    let here = fullscreen(s) || s.ui.streams_hover || s.ui.stream_focus.is_some();
    if !fullscreen_allowed(s) || !here {
        return None;
    }
    let streaming = &s.server().streaming;
    s.ui.stream_hover
        .as_deref()
        .or(s.ui.stream_focus.as_deref())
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
pub(super) fn mute_button(s: &App, t: &Theme, watch: &Watching, variant: Variant) -> El {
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
pub fn text_width(line: &str, points: f32) -> f32 {
    line.chars().count() as f32 * points * 0.56
}

/// The gap between the groups on a stream's bar.
pub(super) const BAR_GAP: f32 = 10.0;

/// How far a bar stands off the edges of a stream's box.
pub(super) const TILE_PAD: f32 = 8.0;

/// Room for the volume in figures, up to 300%.
const VOLUME_FIGURES: f32 = 32.0;

/// The widest a stream's name gets before it is cut short.
const LARGE_NAME: f32 = 300.0;

/// About as wide as a lone stream's bar gets.
pub(super) const SOLO_BAR: f32 = 640.0;

/// The widest bar over a box in the grid. Past it the name and the buttons drift apart.
pub(super) const GRID_BAR: f32 = 520.0;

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
/// and the ways to change and leave it. While you draw on the stream, the tools for that are in
/// place of the first two. In full screen your own voice comes first. Over a large
/// stream it is as wide as what it holds; `width` is the most it may take. What doesn't fit
/// gives way whole rather than cut short: the words after the name, then the volume's figure,
/// then its slider.
pub(super) fn controls(
    s: &App,
    t: &Theme,
    k: &Kit,
    watch: &Watching,
    mode: Mode,
    width: f32,
) -> El {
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
    let ways = 1 + usize::from(large) + usize::from(more) + usize::from(own.is_some() || hides);
    let voices = if voice {
        buttons(2) + 1.0 + 2.0 * BAR_GAP
    } else {
        0.0
    };
    // The tools to draw with take the place of name and sound. That much is there before they
    // are out, so the pencil that brings them stays under the pointer.
    let tools = drawing::room(
        s,
        watch,
        width - 20.0 - BAR_GAP - voices - buttons(ways + 1),
    );
    let mut room = width
        - 20.0
        - 18.0
        - BAR_GAP
        - buttons(ways + usize::from(tools.is_some()))
        - voices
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
    let about = row()
        .key("about")
        .min_w(0.0)
        .shrink()
        .gap(BAR_GAP)
        .center_y()
        .child(if large { who } else { who.grow(1.0) })
        .children(
            sound.then(|| volume_group(s, t, watch, large, slider.then_some(slider_width), figure)),
        )
        .children(own.map(|share| share_group(t, share)));
    // The wheel or a key that turns the sound shows that for a moment, over the tools as well.
    let turned =
        s.ui.bar_hold.as_ref().is_some_and(|hold| {
            hold.volume && matches!(&hold.of, StreamMenu::Stream(of) if *of == id)
        });
    let out = tools.filter(|_| drawing::on(s, &id) && !turned);
    let surface = s.server().streaming.surfaces.get(watch.slot);
    let about = if out.is_some() {
        about.opacity(0.0).inert()
    } else {
        about
    };
    let mut left = row()
        .key("bar-left")
        .h(size::ICON_BUTTON)
        .min_w(tools.unwrap_or(0.0))
        .shrink()
        .center_y()
        .child(if large { about } else { about.grow(1.0) })
        .children(out.map(|room| drawing::tools(s, t, surface, room)));
    if !large {
        left = left.grow(1.0);
        bar = bar.w_full();
    }
    bar = bar.child(left);
    let ways = row()
        .gap(2.0)
        .center_y()
        .children(tools.map(|_| drawing::pencil(s, t, &id)))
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
            None if drawing::on(s, &id) => drawing::done(t),
            None => stop_button(t, id),
        });
    bar.child(ways)
}
