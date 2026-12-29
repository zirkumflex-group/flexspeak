//! Where the chat stands and how large it is: over the stage's corner or in the stage's place.

use rune::{Cx, Drag, El, Phase, Tx, el};

use super::super::dispatch::dispatch;
use super::super::theme::{Theme, size};
use super::{height, width};
use crate::{App, Message};

/// The least the open chat stands: a few lines over its message box.
pub(super) const LEAST: f32 = 220.0;

/// The panel's own line: its conversations, search and the way to fold it.
pub(super) const TOP: f32 = 40.0;

/// The large chat's: its words stand level with the first channel's beside them, and the mark
/// under the open tab on the hairline.
pub(super) const LARGE_TOP: f32 = 32.0;

/// What stands in the panel whatever is said and sent: its own line, the hairline under it, and
/// the space around the message box.
pub(super) const FRAME: f32 = TOP + 1.0 + 4.0 + 10.0;

/// The line in the message box that names who gets what is written.
pub(super) const NAMED: f32 = 26.0;

pub(super) const FIELD_LEAST: f32 = 37.0;

pub(super) const TEXT_LINE: f32 = 20.0;

/// The band along the panel's top edge that resizes it.
const EDGE: f32 = 7.0;

/// The stage's size, as last laid out.
pub(super) fn stage_size(s: &App, cx: &mut Cx<App>) -> (f32, f32) {
    cx.layout_size("main-pane").map_or_else(
        || {
            let (width, height) = s.window_size;
            if super::super::streams::fullscreen(s) {
                (width, height)
            } else {
                (width - s.side_width(), height - size::HEADER)
            }
        },
        |[width, height]| (width, height),
    )
}

/// The top left corner of the open chat on the stage, whose bottom right corner it fills.
pub fn place(s: &App, cx: &mut Cx<App>) -> Option<(f32, f32)> {
    let (across, up) = stage_size(s, cx);
    (!s.chat_options.hidden).then(|| (across - width(across), up - height(s, up).0))
}

/// What the open chat takes off the right of a stage `stage` wide, for something about `content`
/// wide that is centred there and would run under it; nothing where there is room for both.
pub fn clearance(s: &App, stage: f32, content: f32) -> f32 {
    let chat = width(stage);
    if s.chat_options.hidden || (stage + content) / 2.0 <= stage - chat {
        0.0
    } else {
        chat
    }
}

/// The panel's top edge, which drags to make it taller or shorter; a double-click gives it its
/// usual height again.
pub(super) fn resizer(s: &App, t: &Theme, tall: f32, most: f32) -> El {
    let resizing = s.ui.chat_before.is_some();
    el().key("chat-edge")
        .role("separator")
        .label("Resize the chat")
        .help("Drag to resize · double-click for its usual height")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(EDGE)
        .cursor(rune::Cursor::ResizeRow)
        .on_drag(
            move |s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    d.data = tall;
                    if d.clicks == 2 {
                        s.chat_height = None;
                        dispatch(s, tx, Message::SaveChatHeight);
                    } else {
                        s.ui.chat_before = Some(s.chat_height);
                    }
                }
                // The hand's last tremble after a double-click moves nothing.
                Phase::Move if s.ui.chat_before.is_none() => {}
                Phase::Move => {
                    tx.instant();
                    let height = (d.data - d.dy).max(LEAST).min(most);
                    s.chat_height = Some(height.round() as u16);
                }
                Phase::Up => {
                    let Some(before) = s.ui.chat_before.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.chat_height = before;
                    } else if s.chat_height != before {
                        dispatch(s, tx, Message::SaveChatHeight);
                    }
                }
            },
        )
        .children(resizing.then(|| el().w_full().h(2.0).fill(t.accent).a11y_hidden()))
}
