//! The sidebar: its width, the bar over several picked people, and what stands at its foot.

use rune::{Cx, Drag, El, Phase, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::dispatch;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{Variant, icon_button, scroll_list};
use super::super::{icons, log, members, streams};
use super::channel_menu::channel_menu;
use super::channels::{ROW_EDGE, channel_tree};
use super::connecting::needs_connection;
use super::pane;
use super::voice_controls::voice_controls;
use crate::{App, Message};

/// How far the line beside the sidebar can be taken hold of, most of it on the stage's side: the
/// channels' scroll bar runs along the other.
const HANDLE: f32 = 7.0;

/// The line between the sidebar and the large chat, which drags to make the sidebar wider or
/// narrower; a double-click gives it its usual width again.
pub(super) fn side_handle(s: &App, t: &Theme) -> El {
    let wide = s.side_width();
    let resizing = s.ui.side_before.is_some();
    el().key("sidebar-handle")
        .role("separator")
        .label("Resize the channel list")
        .help("Drag to resize · double-click for its usual width")
        .pin(Some(wide - 1.0), Some(0.0), None, Some(0.0))
        .w(HANDLE)
        .hover(t.wash(0.06))
        .cursor(rune::Cursor::ResizeColumn)
        .on_drag(
            move |s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    d.data = wide;
                    if d.clicks == 2 {
                        s.sidebar_width = None;
                        dispatch(s, tx, Message::SaveSideWidth);
                    } else {
                        s.ui.side_before = Some(s.sidebar_width);
                    }
                }
                // The hand's last tremble after a double-click moves nothing.
                Phase::Move if s.ui.side_before.is_none() => {}
                Phase::Move => {
                    tx.instant();
                    s.sidebar_width = Some(s.side_within(d.data + d.dx) as u16);
                }
                Phase::Up => {
                    let Some(before) = s.ui.side_before.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.sidebar_width = before;
                    } else if s.sidebar_width != before {
                        dispatch(s, tx, Message::SaveSideWidth);
                    }
                }
            },
        )
        .children(resizing.then(|| el().w(2.0).h_full().fill(t.accent).a11y_hidden()))
}

/// The sidebar, `size::SIDEBAR` wide but where the large chat lets it be dragged: the channels and
/// who is in them, then the log, then what is yours: your share and your voice.
pub(super) fn sidebar(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    members::menu(s, t, k, layer);
    channel_menu(s, t, k, layer);
    streams::share_menu(s, t, k, layer);
    log::people_menu(s, t, k, layer);
    members::ghost(s, t, layer);
    let log = log::view(s, cx, t, k);
    pane(t)
        .key("sidebar")
        .w(s.side_width())
        // The channel list takes the free height, so the voice controls sit at the bottom. Its
        // scroll bar runs along the sidebar's edge, past whatever a row ends in.
        .child(needs_connection(
            s,
            col().grow(1.0).min_h(0.0).w_full().child(scroll_list(
                k,
                "channel-scroll",
                channel_tree(s, t).px(ROW_EDGE).pt(2.0).pb(8.0),
                // People dragged to its edge reach the channels beyond it.
                s.ui.drag.is_some(),
                |s, tx| s.ui.tree.scrolled(tx),
            )),
        ))
        .children(selection_bar(s, t))
        .child(needs_connection(s, log))
        .child(voice_controls(s, t, k))
}

/// The line between the sidebar and the stage.
pub(super) const EDGE_LINE: f32 = 1.0;

/// Where words start in the sidebar, from its left edge.
pub const WORDS: f32 = size::EDGE + size::LEAD + size::LEAD_GAP;

/// The chevron that folds a channel, turned down while it is open.
pub(super) fn chevron(t: &Theme, collapsed: bool) -> El {
    icon(&icons::CHEVRON_RIGHT, 12.0)
        .color(t.faint)
        .rotate(if collapsed {
            0.0
        } else {
            std::f32::consts::FRAC_PI_2
        })
        .motion(motion::QUICK)
        .a11y_hidden()
}

/// While several members are picked: how many, and how to drop the selection.
fn selection_bar(s: &App, t: &Theme) -> Option<El> {
    let picked = s.server().selected_members.len();
    if picked < 2 {
        return None;
    }
    Some(
        row()
            .key("selection")
            .mx(size::EDGE)
            .mb(8.0)
            .gap(8.0)
            .pl(10.0)
            .pr(2.0)
            .py(2.0)
            .center_y()
            .radius(radius::ROW)
            .fill(t.accent.alpha(0.10))
            .transition(Transition::opacity())
            .help(if cfg!(target_os = "macos") {
                "Drag them onto a channel, or right-click for options\n\
                 ⌘-click adds or leaves out one, Shift-click takes all up to there"
            } else {
                "Drag them onto a channel, or right-click for options\n\
                 Ctrl-click adds or leaves out one, Shift-click takes all up to there"
            })
            .child(
                text(format!("{picked} selected"))
                    .font(ty::BODY)
                    .color(t.text)
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(icon_button(
                t,
                "clear-selection",
                &icons::X,
                "Clear selection · Esc",
                Variant::Ghost,
                Some(Message::ClearSelection),
            )),
    )
}
