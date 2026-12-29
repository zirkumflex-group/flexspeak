//! Pressing and dragging a stream: focusing it, trading places, and full screen on a double click.

use rune::{Color, Drag, El, Phase, Tx, icon, row, text};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::state::{TileClick, TileDrag};
use super::super::theme::{self, Theme, radius, ty};
use super::controls::{bar_lines, text_width};
use super::names::in_one_line;
use super::overlays::fullscreen;
use super::stage::{solo, tucked_away};
use super::tile::Mode;
use crate::streaming::{self, Watching};
use crate::{App, Message};

/// How far the pointer travels before a press on a stream becomes a drag. A click on something
/// this large is often made on the move, so it takes a little more than a button would.
pub(super) const DRAG_START: f32 = 8.0;

/// How soon a second click makes a double-click, as Windows has it.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);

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
pub(super) fn movable(s: &App, video: El, watch: &Watching, mode: Mode) -> El {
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
pub(super) fn moves(s: &App, video: El, stream: &streaming::StreamInfo, mode: Mode) -> El {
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
pub(super) fn double_click_fullscreen(video: El, id: &str) -> El {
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
pub(super) fn drag_ghost(s: &App, t: &Theme, layer: &mut Vec<El>) {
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
