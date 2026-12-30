//! The stage's tools: layouts, hidden streams, and the menus a stream and the stage open.

use rune::{El, Transition, Tx, el, row};
use rune_kit::{Kit, Menu, MenuItem, Placement};

use super::super::dispatch::dispatch;
use super::super::state::StreamMenu;
use super::super::theme::{Theme, motion, radius, size};
use super::super::widgets::{Variant, icon_button, vertical_divider};
use super::super::{chat, icons};
use super::controls::has_sound;
use super::drawing;
use super::live_bar::own_live;
use super::names::{
    channel_title, hidden, in_one_line, names, offered, short, unwatched, watch_blocked,
};
use super::overlays::{close_menu, frosted, fullscreen, holds_overlays};
use super::quick_share::voice_buttons;
use super::stage::{STAGE_PAD, lone_offer, others, show_hidden, solo};
use super::{on_stage, supported};
use crate::app::drawing::Msg;
use crate::streaming::{Strip, Watching};
use crate::{App, Message};

/// The line over several streams: the channel and how many streams run in it, your own share
/// while you are live, and the stage's tools, which then stay off the pictures. A lone stream,
/// watched or not, needs none of it and gets the whole pane.
pub(super) fn stage_header(s: &App, t: &Theme, k: &Kit) -> El {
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

/// The toolbar floating over several streams in full screen, at the top right: the stage's tools
/// and your voice.
pub(super) fn stage_tools(s: &App, t: &Theme, k: &Kit) -> El {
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
pub(super) fn has_more(s: &App, watch: &Watching) -> bool {
    watch.own.is_none() || s.server().streaming.watching.len() > 1 || !unwatched(s).is_empty()
}

/// The key of a ⋯ menu, which its button and its open list share.
pub(super) fn menu_key(menu: &StreamMenu) -> String {
    match menu {
        StreamMenu::Stage => "stage-more".to_owned(),
        StreamMenu::Hidden => "hidden-streams".to_owned(),
        StreamMenu::Stream(id) | StreamMenu::Offer(id) => format!("stream-more-{id}"),
    }
}

/// The ⋯ button: everything about a stream or the stage that isn't needed at a glance.
pub(super) fn more_button(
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
pub(super) fn right_click(tile: El, menu: StreamMenu) -> El {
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
pub(super) fn open_menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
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
        Some(point) => super::super::menus::at_pointer(s, "stream-menu", point, layer),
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
    let large = watch.is_some_and(|watch| {
        streaming
            .stage()
            .is_some_and(|main| main.generation == watch.generation)
    });
    // The large one's bar has the button for this.
    if let Some(watch) = watch.filter(|_| pointed.is_some() || !large) {
        let id = &watch.stream.id;
        if pointed.is_some() && has_sound(watch) && watch.own.is_none() {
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
        // Yours to draw on, or already with the tools out.
        let draws = drawing::on(s, id);
        if draws || s.can_draw(id) {
            menu = menu.item(pick(
                MenuItem::new(if draws {
                    "Stop Drawing"
                } else {
                    "Draw on Stream"
                })
                .key("stream-draw")
                .shortcut("D"),
                Message::Drawing(Msg::On((!draws).then(|| id.clone()))),
            ));
        }
        menu = menu.item(if fullscreen(s) && !solo(s) {
            pick(
                MenuItem::new("This Stream Alone").key("stream-fullscreen"),
                Message::StreamAlone(id.clone()),
            )
        } else if fullscreen(s) {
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
        if let Some(key) = watch.own.filter(|_| pointed.is_some()) {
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
        if several || (large && others(s) > 0) {
            menu = menu.separator();
        }
        if several && large {
            let item = MenuItem::new("Show All in a Grid").key("unfocus");
            menu = menu.item(pick(
                // In full screen Escape leaves that first.
                if fullscreen(s) {
                    item
                } else {
                    item.shortcut("Esc")
                },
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
