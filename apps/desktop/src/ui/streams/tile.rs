//! One stream's box, as a picture or as an offer to watch it.

use rune::{Color, El, Transition, col, el, row, text};
use rune_kit::Kit;

use super::super::state::StreamMenu;
use super::super::theme::{Theme, motion, radius, ty};
use super::super::widgets::{Variant, button, lit_dot, pulse};
use super::super::{chat, icons};
use super::arrange::Place;
use super::controls::{
    BAR_GAP, TILE_PAD, bar_lines, controls, has_sound, hide_preview_button, mute_button, own_share,
    stop_button,
};
use super::details::{TOOLS_CLEARANCE, stats, trouble};
use super::drawing;
use super::live_bar::share_title;
use super::moving::{double_click_fullscreen, movable, moves};
use super::names::{in_one_line, names, publisher_name, tucked, watch_blocked};
use super::overlays::{
    bar_transition, bar_up, follows_keyboard, frosted, fullscreen, hides_pointer, holds_overlays,
    lone_bar_up, overlays,
};
use super::stage::{
    FOLD_ACROSS, FOLD_ALONG, Part, STAGE_PAD, also_live, chat_over_corner, fold_handle,
    hide_button, tucked_away, under_chat, watch_help,
};
use super::tools::right_click;
use super::{backdrop, supported};
use crate::streaming::{self, Strip, Watching};
use crate::{App, Message};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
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
pub(super) fn tile(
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
            super::super::video::picture(watch.slot, frame.rotation)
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
            .children(if mode != Mode::Thumbnail {
                Some(
                    col().gap(10.0).center().child(pulse(t.accent)).child(
                        text(watch.label())
                            .font(ty::SMALL)
                            .color(Color::WHITE.alpha(0.7)),
                    ),
                )
            } else if watch.own.is_none() {
                // In what its bar leaves of the box.
                Some(
                    text(watch.label())
                        .key("waiting")
                        .font(ty::SMALL)
                        .color(Color::WHITE.alpha(0.7))
                        .max_w_full()
                        .truncate_fade()
                        .mx(8.0)
                        .mb(SMALL_BAR),
                )
            } else {
                None
            }),
        None => video.pr(beside_chat(Part::Words)).child(
            col().gap(10.0).center().child(pulse(t.accent)).child(
                text(watch.label())
                    .font(ty::SMALL)
                    .color(Color::WHITE.alpha(0.7)),
            ),
        ),
    };
    // Drawing on it, the mouse does nothing else to the stream.
    let draws = drawing::on(s, &id);
    if draws {
        video = drawing::hand(s, video);
    } else if several {
        video = movable(s, video, watch, mode);
    } else {
        video = double_click_fullscreen(video, &id);
    }
    let small = mode == Mode::Thumbnail;
    video = video.children(drawing::over(s, watch, [width, place[3]], small));
    if hides_pointer(s) {
        video = video.cursor(rune::Cursor::Hidden);
    }
    if s.server().streaming.show_stats && mode != Mode::Thumbnail && watch.own.is_none() {
        video = video.child(stats(s, watch).absolute(10.0, 10.0));
    }
    if let Some(problem) = s.stream_problem(watch) {
        let pad = if mode == Mode::Thumbnail { 6.0 } else { 10.0 };
        video = video.child(
            row()
                .key("trouble-corner")
                .absolute(0.0, 0.0)
                .w_full()
                .padding(pad)
                // Below the toolbar that floats over the top right of full screen.
                .pt(
                    if overlays(s) && fullscreen(s) && matches!(mode, Mode::Grid | Mode::Stage) {
                        TOOLS_CLEARANCE
                    } else {
                        pad
                    },
                )
                // Clear of an open chat that reaches this high.
                .pr(pad + chat_over_corner(place, pad + TROUBLE_HEIGHT, chat))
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
        let bar = lone_bar_up(s, watch) && !drawing::aside(s, &id);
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
                .child(drawing::placed(
                    s,
                    &id,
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
                    .radius(radius::CARD),
                    [width - chat, place[3]].map(|room| room - 2.0 * STAGE_PAD),
                ))
                .transition(bar_transition())
        });
        let frame = focusable(s, t, pane_frame(s, t, &id, video), watch)
            .children(overlay)
            .children(drawing::closed(s, t, watch, STAGE_PAD, chat));
        return right_click(frame, StreamMenu::Stream(id));
    }
    let mut frame = tile_frame(t, &id, video);
    if drag.is_some_and(|drag| drag.id == id) {
        frame = frame.opacity(0.45);
    }
    if mode != Mode::Thumbnail {
        frame = focusable(s, t, frame, watch);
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
                            // Until it has a picture the way out is to stop it: put away, it
                            // would only go on asking where nobody sees it.
                            .child(if receiving {
                                hide_button(t, &watch.stream, has_sound(watch))
                            } else {
                                stop_button(t, id.clone())
                            }),
                    )
            }
        }
    } else {
        controls(s, t, k, watch, mode, width - chat - 2.0 * TILE_PAD)
    };
    let bar = if several && !draws {
        moves(s, bar, &watch.stream, mode)
    } else {
        bar
    };
    // The bar floats over the bottom of the picture while the pointer is over this stream, and
    // stays while it connects, so the picture has the whole box.
    let pad = if thumbnail { 4.0 } else { TILE_PAD };
    let up = (bar_up(s, &id) || !receiving) && !drawing::aside(s, &id);
    let overlay = up.then(|| {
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
            .child(drawing::placed(
                s,
                &id,
                frosted(t, holds_overlays("bar", bar))
                    .key("tile-bar")
                    .radius(if thumbnail {
                        radius::CONTROL
                    } else {
                        radius::CARD
                    }),
                [width - chat, place[3]].map(|room| room - 2.0 * pad),
            ))
            .transition(bar_transition())
    });
    frame
        .children(overlay)
        .children(drawing::closed(s, t, watch, pad, chat))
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

/// Lets Tab reach a stream's box, which brings up its bar for as long as the keyboard is on the
/// box or in the bar. The pointer has the bar anyway, so a click doesn't.
fn focusable(s: &App, t: &Theme, frame: El, watch: &Watching) -> El {
    follows_keyboard(frame, &watch.stream.id)
        .role("group")
        .label(in_one_line(bar_lines(s, watch)))
        .focusable(true)
        .keyboard_focus_only()
        // Inside, as the pane's own edge would cut it off.
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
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

/// About how tall a small tile's bar is with the space under it.
const SMALL_BAR: f32 = 36.0;

/// About how tall the sign of a stream's trouble is.
const TROUBLE_HEIGHT: f32 = 28.0;

/// The least height of a box with room for the circle over an offer's words.
const OFFER_CIRCLE: f32 = 160.0;

/// A running stream you don't watch: the box it will play in, with Watch in the centre. A press
/// anywhere on the box is that button's. `chat` is the open chat's top left corner, measured as
/// the place is.
pub(super) fn preview(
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
            .on_press(super::super::send(Message::WatchStream(stream.id.clone())))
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
                .fill(super::super::rail::person_colour(&who))
                .a11y_hidden()
                .child(
                    text(super::super::home::initials(&who))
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
