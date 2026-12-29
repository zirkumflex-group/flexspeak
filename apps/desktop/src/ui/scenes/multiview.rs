//! Several streams at once: the grid, the strip beside a large one, and what is folded away.

use super::connected::connected;
use super::watching::{joins_you, watch, watching};
use crate::{App, settings};

pub fn watching_grid(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Negotiating),
            ("s3", 3, "Theo’s window", Phase::Requesting),
        ],
    );
    joins_you(s, 4, "Ines");
}

/// Every stream playing: pictures fill their boxes, no bar under them.
pub fn watching_grid_live(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s screen", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s window", Phase::Receiving),
        ],
    );
    joins_you(s, 4, "Ines");
}

/// Three streams playing with the chat folded away: render at `--size 2000x1100`, a wide pane.
pub fn multiview_three(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s camera", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s camera", Phase::Receiving),
        ],
    );
    joins_you(s, 4, "Ines");
    s.chat_options.hidden = true;
}

/// Four streams playing with the chat folded away, the fourth a 4:3 camera.
pub fn multiview_four(s: &mut App) {
    use crate::streaming::Phase;
    watch(
        s,
        &[
            ("s1", 2, "Mara’s camera", Phase::Receiving),
            ("s2", 4, "Ines’s game", Phase::Receiving),
            ("s3", 3, "Theo’s camera", Phase::Receiving),
            ("s4", 5, "Kai’s screen", Phase::Receiving),
        ],
    );
    joins_you(s, 4, "Ines");
    joins_you(s, 5, "Kai");
    s.chat_options.hidden = true;
}

/// Four streams full screen as the grid lays them out: nothing else on the screen.
pub fn multiview_fullscreen(s: &mut App) {
    multiview_four(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
}

/// Four streams full screen with the pointer moving over them: the stage's tools float.
pub fn multiview_fullscreen_hover(s: &mut App) {
    multiview_fullscreen(s);
    s.ui.streams_hover = true;
}

/// More streams than the pane holds: the grid scrolls in pairs.
pub fn streams_crowded(s: &mut App) {
    connected(s);
    let base = s.server().streaming.catalog[0].clone();
    for id in 0..12 {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: format!("extra-{id}"),
                name: format!("Screen {id}"),
                ..base.clone()
            });
    }
}

/// The same in a light palette: full screen still sits on the dark the pictures do.
pub fn multiview_fullscreen_light(s: &mut App) {
    multiview_fullscreen(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The pointer over a small tile under the large stream: its name and sound float over it.
pub fn multiview_strip_hover(s: &mut App) {
    multiview_three_below(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

/// The pointer over the large stream: the handle that folds the small ones away stands between
/// them.
pub fn multiview_fold_beside(s: &mut App) {
    multiview_three_beside(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The same with the small ones below.
pub fn multiview_fold_below(s: &mut App) {
    multiview_fold_beside(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Below;
}

/// A grid with the chat open over its bottom right: a bar that would run under it is centred in
/// what it leaves of the box.
pub fn multiview_grid_chat(s: &mut App) {
    multiview_three(s);
    s.chat_options.hidden = false;
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

/// The same with the chat open as tall as it goes, over the small streams and the handle's place.
pub fn multiview_fold_chat(s: &mut App) {
    multiview_fold_beside(s);
    s.chat_options.hidden = false;
    s.chat_height = Some(5000);
}

/// The small ones folded away from beside the large one: the handle is at the pane's edge.
pub fn multiview_folded_beside(s: &mut App) {
    multiview_fold_beside(s);
    s.server_mut().streaming.others_hidden = true;
}

/// Folded away from below it: the handle is above the bar.
pub fn multiview_folded_below(s: &mut App) {
    multiview_fold_below(s);
    s.server_mut().streaming.others_hidden = true;
}

/// Folded away with the chat open over the edge the handle is at.
pub fn multiview_folded_chat(s: &mut App) {
    multiview_fold_chat(s);
    s.server_mut().streaming.others_hidden = true;
}

pub fn multiview_folded_fullscreen(s: &mut App) {
    multiview_fold_beside(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.server_mut().streaming.others_hidden = true;
}

pub fn multiview_folded_light(s: &mut App) {
    multiview_folded_beside(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// One small stream put away: the others take its room, and a button in the header has it.
pub fn multiview_hidden_one(s: &mut App) {
    multiview_four(s);
    s.server_mut().streaming.focused = Some("s2".into());
    s.server_mut().streaming.hide("s3");
}

/// Two put away, and the list that brings them back.
pub fn multiview_hidden_menu(s: &mut App) {
    multiview_hidden_one(s);
    s.server_mut().streaming.hide("s4");
    s.ui.stream_menu = Some(super::super::StreamMenu::Hidden);
}

/// The grid without the one put away, and the pointer over another, whose bar has the button.
pub fn multiview_hidden_grid(s: &mut App) {
    multiview_four(s);
    s.server_mut().streaming.show_grid();
    s.server_mut().streaming.hide("s3");
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

/// The ⋯ menu of a stream in the grid, which has the way to full screen its bar has no room for.
pub fn multiview_grid_menu(s: &mut App) {
    multiview_hidden_grid(s);
    s.ui.stream_menu = Some(super::super::StreamMenu::Stream("s1".into()));
}

/// The same button in full screen, on the toolbar that floats over the streams.
pub fn multiview_hidden_fullscreen(s: &mut App) {
    multiview_hidden_one(s);
    s.ui.fullscreen = Some(s.server().streaming.arrangement());
    s.ui.window_fullscreen = true;
    s.ui.streams_hover = true;
}

/// The pointer over a stream you don't watch, beside the one you do.
pub fn multiview_offer_hover(s: &mut App) {
    watching(s);
    s.stream_view.hide_unjoined = false;
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The wheel turning a small tile's sound: its bar says how loud it is meanwhile.
pub fn multiview_strip_turned(s: &mut App) {
    multiview_strip_hover(s);
    s.server_mut().streaming.set_volume("s1", 85);
    s.ui.bar_hold = Some(super::super::state::BarHold {
        of: super::super::StreamMenu::Stream("s1".into()),
        until: std::time::Instant::now() + std::time::Duration::from_secs(600),
        volume: true,
    });
}

/// A right-click on a small tile: everything its little bar has no room for.
pub fn multiview_strip_menu(s: &mut App) {
    multiview_strip_hover(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
    s.ui.stream_menu = Some(super::super::StreamMenu::Stream("s1".into()));
    s.ui.stream_menu_at = Some(rune::PointerPress {
        x: 1010.0,
        y: 350.0,
    });
}

/// A right-click on a stream you don't watch.
pub fn watching_offer_menu(s: &mut App) {
    watching(s);
    if let Some(stream) = s.server_mut().streaming.catalog.last_mut() {
        stream.publisher = 3;
        stream.name = "Theo’s game".into();
    }
    s.stream_view.hide_unjoined = false;
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
    s.ui.stream_menu = Some(super::super::StreamMenu::Offer("s2".into()));
    s.ui.stream_menu_at = Some(rune::PointerPress {
        x: 1010.0,
        y: 440.0,
    });
}

/// The same in a light palette.
pub fn multiview_strip_hover_light(s: &mut App) {
    multiview_strip_hover(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Three streams with one on the stage and the others below it, in a wide pane.
pub fn multiview_three_below(s: &mut App) {
    multiview_three(s);
    s.server_mut().streaming.focused = Some("s2".into());
}

/// Three streams with one on the stage and the others beside it, in a wide pane.
pub fn multiview_three_beside(s: &mut App) {
    multiview_three_below(s);
    s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
}

/// The pointer over one stream in the grid: its bar floats over the bottom of its picture.
pub fn watching_grid_hover(s: &mut App) {
    watching_grid_live(s);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s2".into());
}

/// The pointer over the stream on the stage: its bar floats over its picture.
pub fn watching_grid_hover_light(s: &mut App) {
    watching_grid_hover(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

pub fn watching_focus_hover(s: &mut App) {
    watching_grid_live(s);
    s.server_mut().streaming.focused = Some("s1".into());
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
}

pub fn watching_focus(s: &mut App) {
    watching_grid(s);
    s.server_mut().streaming.focused = Some("s2".into());
    s.server_mut().streaming.set_volume("s2", 40);
}
