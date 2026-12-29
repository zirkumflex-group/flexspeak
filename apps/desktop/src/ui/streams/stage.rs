//! The pane that holds the streams, the offers beside them, and the handle that folds those away.

use rune::{El, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, Placement};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::state::StreamMenu;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{Variant, button, faint, icon_button, scroll_page};
use super::arrange::{
    GRID_GAP, MAX_STRIP, MIN_PICTURE_WIDTH, Place, WIDE, aspect, grid_layout, grid_places, placed,
    strip_places,
};
use super::controls::{BAR_GAP, GRID_BAR, SOLO_BAR, has_sound, wheel_volume};
use super::details::TOOLS_CLEARANCE;
use super::moving::{DOUBLE_CLICK, DRAG_START};
use super::names::{
    Blocked, hidden, in_one_line, names, offered, publisher_name, tucked, watch_blocked,
};
use super::on_stage;
use super::overlays::{frosted, fullscreen, holds_overlays, lone_bar_up, overlays};
use super::tile::{Mode, preview, tile};
use super::tools::menu_key;
use crate::streaming::{self, Strip, Watching};
use crate::{App, Message};

/// Streams you watch and streams you could: one on the stage with the rest beneath it, or a grid.
/// Every box sits on one canvas at a place worked out here, so a box is the same element in
/// every layout and glides from its old place to its new one when the layout changes.
/// `chat` is the open chat's top left corner on the pane.
pub(super) fn stage(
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
pub(super) fn also_live(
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
pub(super) fn live_chip(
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
pub(super) fn watch_help(s: &App, blocked: Option<Blocked>) -> Option<String> {
    match blocked {
        Some(blocked) => Some(blocked.why),
        None if s.server().streaming.watched() > 0 => Some("Watch beside the others".to_owned()),
        None => None,
    }
}

/// The margin around several streams on the stage.
pub(super) const STAGE_PAD: f32 = 12.0;

/// The only stream there is, while you don't watch it yet. It has the pane to itself then as it
/// will once you do, so nothing moves for that.
pub(super) fn lone_offer(s: &App) -> Option<&streaming::StreamInfo> {
    if s.server().streaming.active() {
        return None;
    }
    let mut offered = offered(s).into_iter();
    offered.next().filter(|_| offered.next().is_none())
}

/// Whether one stream is all the pane shows: it is the only one, whether you watch it yet or
/// not, or the others are tucked away.
pub(super) fn solo(s: &App) -> bool {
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
pub(super) fn tucked_away(s: &App) -> usize {
    match others(s) {
        0 => hidden(s).len(),
        others => others,
    }
}

/// The button over the streams for the ones you put away: it brings the only one back, or lists
/// them.
pub(super) fn show_hidden(s: &App, t: &Theme, k: &Kit) -> Option<El> {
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
pub(super) fn hide_button(t: &Theme, stream: &streaming::StreamInfo, sound: bool) -> El {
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
pub(super) const FOLD_ACROSS: f32 = 22.0;

pub(super) const FOLD_ALONG: f32 = 44.0;

/// The handle between the large stream and the small ones, which folds them away. With `folded`
/// of them gone it stands at the edge they went to, turned round and counting them, and brings
/// them back.
pub(super) fn fold_handle(s: &App, t: &Theme, folded: usize) -> El {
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
pub(super) enum Part {
    /// What is said in the middle of it while it has no picture.
    Words,
    /// The bar over its foot.
    Bar,
}

/// What the open chat takes off the right of a stream's box, for a part of it that is centred
/// and would run under the chat: it is centred in what the chat leaves then. Nothing where there
/// is room for both, or where too little is left to stand in. `chat` is the chat's top left
/// corner, measured as the box is.
pub(super) fn under_chat(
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

/// What the open chat takes off the right of a stream's box for a sign in its top right corner,
/// which reaches `down` that far. Nothing where the chat stays below it or beside the box, nor
/// where it has the whole width.
pub(super) fn chat_over_corner(
    [x, y, width, _]: Place,
    down: f32,
    chat: Option<(f32, f32)>,
) -> f32 {
    match chat {
        Some((left, top)) if top < y + down && left > x => (x + width - left).max(0.0),
        _ => 0.0,
    }
}

/// Takes the second press of a double one on the handle that brought the small streams back:
/// they lie under the pointer then, with their buttons, and none of that was meant.
pub(super) fn second_press(s: &App) -> Option<El> {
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
