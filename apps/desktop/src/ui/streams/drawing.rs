//! Drawing on a stream you watch: the pencil on its bar, the tools that turns into, and their
//! keys. What the mouse does on the picture is in [`hand`], and what stands on it besides the
//! lines in [`words`].

mod cursor;
mod hand;
mod words;

use std::time::Duration;

use rune::{Color, Drag, El, Phase, Transition, Tx, col, el, row, text};

use super::super::dispatch::{dispatch, send};
use super::super::state::{Hold, StreamMenu};
use super::super::theme::{Theme, motion, radius, rgb, size, ty};
use super::super::widgets::{Variant, icon_button, icon_button_with, vertical_divider};
use super::super::{chat, icons};
use super::names::{publisher_name, short};
use super::overlays::{
    bar_transition, frosted, fullscreen, fullscreen_allowed, hold_bar, holds_overlays,
    show_overlays,
};
use crate::app::drawing::Msg;
use crate::streaming::draw::{COLOURS, Tool, colour};
use crate::streaming::{Surface, Watching};
use crate::{App, Message};

pub(super) use hand::hand;
pub(super) use words::over;

/// The gap between the groups of tools, and between those that belong together.
const GAP: f32 = 8.0;
const CLOSE: f32 = 2.0;

/// How wide so many buttons are.
const fn buttons(count: usize) -> f32 {
    count as f32 * (size::ICON_BUTTON + CLOSE) - CLOSE
}

/// How wide the tools are by themselves, with the colour, and with Undo and Clear as well.
const TOOLS: [f32; 3] = [
    buttons(4),
    buttons(4) + 2.0 * GAP + 1.0 + buttons(1),
    buttons(4) + 2.0 * GAP + 1.0 + buttons(3),
];

/// Whether the tools are out on this stream.
pub(super) fn on(s: &App, id: &str) -> bool {
    s.ui.drawing.on.as_deref() == Some(id)
}

/// What the tools take of the `most` there is for them on a stream's bar. `None` where it has no
/// pencil: it can't be drawn on, or its box is too small.
pub(super) fn room(s: &App, watch: &Watching, most: f32) -> Option<f32> {
    let fits = TOOLS.into_iter().rev().find(|room| *room <= most);
    fits.filter(|_| s.can_draw(&watch.stream.id))
}

/// Takes the tools out, and puts them away again from the same place.
pub(super) fn pencil(s: &App, t: &Theme, id: &str) -> El {
    let on = on(s, id);
    icon_button(
        t,
        "draw",
        &icons::PENCIL,
        if on {
            "Stop drawing · D"
        } else {
            "Draw on this stream · D"
        },
        if on {
            Variant::Active
        } else {
            Variant::Floating
        },
        Some(Message::Drawing(Msg::On((!on).then(|| id.to_owned())))),
    )
}

/// Where a stream's bar has the button that stops watching, as long as the tools are out: it
/// puts those away, so that a press meant for them never ends the stream.
pub(super) fn done(t: &Theme) -> El {
    icon_button(
        t,
        "stop-drawing",
        &icons::X,
        "Stop drawing · Esc",
        Variant::Floating,
        Some(Message::Drawing(Msg::On(None))),
    )
}

fn paint([r, g, b]: [u8; 3]) -> Color {
    rgb(u32::from_be_bytes([0, r, g, b]))
}

fn tool_button(s: &App, t: &Theme, tool: Tool) -> El {
    let (key, glyph, help) = match tool {
        Tool::Pointer => (
            "draw-pointer",
            &icons::POINTER,
            "Pointer · 1\nClick to point something out, or draw a line that goes by itself",
        ),
        Tool::Pen => (
            "draw-pen",
            &icons::SQUIGGLE,
            "Pen · 2\nStays until you or the streamer take it away",
        ),
        Tool::Eraser => (
            "draw-eraser",
            &icons::ERASER,
            "Eraser · 3\nTakes away what you drew",
        ),
        Tool::Words => (
            "draw-words",
            &icons::TYPE,
            "Text · 4\nClick on the picture, then type",
        ),
    };
    let variant = if s.ui.drawing.tool == tool {
        Variant::Active
    } else {
        Variant::Floating
    };
    icon_button(
        t,
        key,
        glyph,
        help,
        variant,
        Some(Message::Drawing(Msg::Tool(tool))),
    )
}

/// The tools, where a stream's name and volume are otherwise, in as much `room` as [`room`] said.
pub(super) fn tools(s: &App, t: &Theme, surface: &Surface, room: f32) -> El {
    let sheet = surface.sheet();
    let pressed = |msg: Msg, can: bool| can.then_some(Message::Drawing(msg));
    let mine = room >= TOOLS[2];
    row()
        .key("draw-tools")
        .role("toolbar")
        .label("Drawing")
        .absolute(0.0, 0.0)
        .h_full()
        .gap(GAP)
        .center_y()
        .child(
            row()
                .gap(CLOSE)
                .children(Tool::ALL.map(|tool| tool_button(s, t, tool))),
        )
        .children((room >= TOOLS[1]).then(|| vertical_divider(t, 18.0)))
        .children((room >= TOOLS[1]).then(|| {
            row()
                .gap(CLOSE)
                .child(colour_button(s, t, sheet.colour()))
                .children(mine.then(|| {
                    icon_button(
                        t,
                        "draw-undo",
                        &icons::UNDO,
                        "Undo · Ctrl+Z",
                        Variant::Floating,
                        pressed(Msg::Undo, sheet.steps().0),
                    )
                }))
                .children(mine.then(|| {
                    icon_button(
                        t,
                        "draw-clear",
                        &icons::TRASH,
                        "Clear what you drew",
                        Variant::Floating,
                        pressed(Msg::ClearMine, sheet.has_mine()),
                    )
                }))
        }))
        .transition(Transition::opacity().springs(motion::BAR))
}

/// One of the colours. Its edge shows where the bar under it is as light or as dark.
fn dot(t: &Theme, colour: [u8; 3]) -> El {
    el().size(14.0, 14.0)
        .radius(7.0)
        .fill(paint(colour))
        .border(1.0, t.wash(0.3))
}

/// Your colour, which opens the others beside it.
fn colour_button(s: &App, t: &Theme, now: u8) -> El {
    let open = s.ui.drawing.colours;
    let (name, _) = COLOURS[usize::from(now) % COLOURS.len()];
    let button = icon_button_with(
        t,
        "draw-colour",
        dot(t, colour(now)),
        format!("Colour: {name}"),
        if open {
            Variant::Active
        } else {
            Variant::Floating
        },
        Some(Message::Drawing(Msg::Colours(!open))),
    )
    .expanded(open);
    el().child(button)
        .children(open.then(|| colours(t, now, s.ui.drawing.place[1] > 0.5)))
}

/// All colours in a row over the button, or under it where the bar is near the top.
fn colours(t: &Theme, now: u8, under: bool) -> El {
    const PAD: f32 = 4.0;
    let wide = COLOURS.len() as f32 * size::ICON_BUTTON + 2.0 * PAD;
    let high = size::ICON_BUTTON + 2.0 * PAD;
    let dots = COLOURS.iter().enumerate().map(|(n, (name, is))| {
        let picked = n == usize::from(now) % COLOURS.len();
        el().key(format!("draw-colour-{n}"))
            .role("menuitemradio")
            .checked(picked)
            .label(*name)
            .help(*name)
            .size(size::ICON_BUTTON, size::ICON_BUTTON)
            .center()
            .radius(radius::CONTROL)
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.10))
            .press(t.wash(0.16))
            .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
            .on_press(send(Message::Drawing(Msg::Colour(n as u8))))
            .child(
                el().size(22.0, 22.0)
                    .center()
                    .radius(11.0)
                    .border(2.0, if picked { t.text } else { Color::TRANSPARENT })
                    .child(dot(t, *is)),
            )
    });
    let row = row().key("draw-colours").padding(PAD).children(dots);
    frosted(t, holds_overlays("colours", row))
        .radius(radius::CARD)
        .absolute(
            (size::ICON_BUTTON - wide) * 0.5,
            if under {
                size::ICON_BUTTON + 10.0
            } else {
                -(high + 10.0)
            },
        )
        .transition(bar_transition())
}

/// A stream's bar at its place. With the tools on it, anything but its buttons drags it out of
/// the way of the picture, within the `free` space it lies at the bottom of.
pub(super) fn placed(s: &App, id: &str, bar: El, free: [f32; 2]) -> El {
    let place = row().key("bar-place").w_full().justify_center();
    if !on(s, id) {
        return place.child(bar);
    }
    let dragged = matches!(s.ui.drawing.hold, Some(Hold::Bar(_)));
    let bar = bar
        .cursor(if dragged {
            rune::Cursor::Grabbing
        } else {
            rune::Cursor::Grab
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let drawing = &mut s.ui.drawing;
            match (d.phase, drawing.hold) {
                (Phase::Down, _) => drawing.hold = Some(Hold::Bar(s.ui.bar_moved.get())),
                (Phase::Move, Some(Hold::Bar([x, y]))) => {
                    let ways = ways(drawing.bar, free);
                    let part = |by: f32, way: f32| if way > 0.0 { by / way } else { 0.0 };
                    drawing.place = [
                        part(x + d.dx, ways[0]).clamp(-1.0, 1.0),
                        part(-(y + d.dy), ways[1]).clamp(0.0, 1.0),
                    ];
                    s.ui.bar_moved.set(moved(drawing.place, ways));
                    s.ui.streams_moved = std::time::Instant::now();
                    tx.live_only();
                }
                (Phase::Move, _) => tx.live_only(),
                (Phase::Up, _) => drawing.hold = None,
            }
        })
        .on_drawn_layout_tx(move |s: &mut App, bar, tx: &mut Tx| {
            let drawing = &mut s.ui.drawing;
            drawing.bar = bar;
            // Where it was dragged to is there in a box of another size, too.
            s.ui.bar_moved.set(moved(drawing.place, ways(bar, free)));
            tx.live_only();
        });
    place.child(bar).live_offset(&s.ui.bar_moved)
}

/// How far a bar can go from its place, to either side and up.
fn ways([_, _, w, h]: [f32; 4], free: [f32; 2]) -> [f32; 2] {
    [
        ((free[0] - w) * 0.5).max(0.0).floor(),
        (free[1] - h).max(0.0).floor(),
    ]
}

fn moved(place: [f32; 2], ways: [f32; 2]) -> [f32; 2] {
    [place[0] * ways[0], -place[1] * ways[1]]
}

/// Whether what covers this part of the window, given by its left, top, right and bottom, comes
/// near the bar.
fn meets_bar(s: &App, [left, top, right, bottom]: [f32; 4]) -> bool {
    const NEAR: f32 = 10.0;
    let [x, y, w, h] = s.ui.drawing.bar;
    left < x + w + NEAR && right > x - NEAR && top < y + h + NEAR && bottom > y - NEAR
}

/// Whether this stream's bar is out of the way of what you draw or type.
pub(super) fn aside(s: &App, id: &str) -> bool {
    s.ui.drawing.aside && on(s, id)
}

/// Says over a stream that whoever shares it has just turned drawing off. It is over the bar,
/// with room between for a tooltip: a mouse that was on the tools is now on what is there again.
/// The open chat takes `chat` of the box's width.
pub(super) fn closed(s: &App, t: &Theme, watch: &Watching, pad: f32, chat: f32) -> Option<El> {
    const TOOLTIP: f32 = 48.0;
    let (id, _) = s.ui.drawing.closed.as_ref()?;
    (*id == watch.stream.id).then(|| {
        let who = short(&publisher_name(s, watch.stream.publisher));
        let said = text(format!("{who} turned drawing off"))
            .font(ty::SMALL)
            .color(t.text);
        col()
            .key("draw-closed")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .justify_end()
            .items_center()
            .pl(pad)
            .pr(pad + chat)
            .pb(pad + chat::BUTTON + TOOLTIP)
            .inert()
            .child(
                frosted(t, row().h(size::CONTROL).px(12.0).center_y().child(said))
                    .radius(radius::CONTROL),
            )
            .transition(bar_transition())
    })
}

/// The stream D takes the tools out on: the one under the pointer or with the keyboard on it,
/// else the large one. As with the keys for its sound, outside full screen only while either is
/// on the streams.
fn pointed(s: &App) -> Option<String> {
    let here = fullscreen(s) || s.ui.streams_hover || s.ui.stream_focus.is_some();
    if !fullscreen_allowed(s) || !here {
        return None;
    }
    let near = s.ui.stream_hover.as_ref().or(s.ui.stream_focus.as_ref());
    let large = s.server().streaming.stage().map(|watch| &watch.stream.id);
    let mut both = near.into_iter().chain(large);
    both.find(|id| s.can_draw(id)).cloned()
}

/// D takes the tools out and puts them away. While they are out, 1 to 4 choose one, Ctrl+Z and
/// Ctrl+Y take back and do again, and Escape puts them away. Whether the key was one of these.
pub fn key(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let mods = &key.mods;
    let plain = !mods.cmd && !mods.alt && !mods.ctrl && !mods.logo && !mods.shift;
    let typed = |letter: &str| {
        plain && matches!(&key.key, rune::Key::Text(typed) if typed.eq_ignore_ascii_case(letter))
    };
    if s.ui.drawing.on.is_none() {
        let Some(id) = typed("d").then(|| pointed(s)).flatten() else {
            return false;
        };
        if !tx.key_repeat() {
            // The tools show wherever the mouse rests.
            show_overlays(s);
            hold_bar(s, StreamMenu::Stream(id.clone()), HOLD, false);
            dispatch(s, tx, Message::Drawing(Msg::On(Some(id))));
        }
        return true;
    }
    let tool = (Tool::ALL.into_iter().zip(["1", "2", "3", "4"])).find(|(_, digit)| typed(digit));
    let msg = if key.key == rune::Key::Escape && s.ui.drawing.colours {
        Msg::Colours(false)
    } else if key.key == rune::Key::Escape || typed("d") {
        Msg::On(None)
    } else if let Some((tool, _)) = tool {
        Msg::Tool(tool)
    } else if key.is_command('y') || (key.is_command('z') && mods.shift) {
        Msg::Redo
    } else if key.is_command('z') {
        Msg::Undo
    } else {
        return false;
    };
    // Held down, only taking back goes on.
    if !tx.key_repeat() || matches!(msg, Msg::Undo | Msg::Redo) {
        show_overlays(s);
        dispatch(s, tx, Message::Drawing(msg));
    }
    true
}

/// How long the bar stays where the tools were taken out by their key.
const HOLD: Duration = Duration::from_millis(2500);

#[cfg(test)]
mod tests;
