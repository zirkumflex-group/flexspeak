//! The Rune interface: the window, effects that leave the UI thread, and every view.
//!
//! `App::update` keeps the application's rules. Views turn presses into `Message`s through
//! [`send`]; [`dispatch()`] runs the message, carries out the returned [`Task`] with the frame's
//! `Tx`, and mirrors the app's text values into the fields that edit them.

mod can3d;
pub mod channel_info;
mod charts;
mod chat;
mod connection;
mod dispatch;
mod file_card;
mod file_lists;
mod fx;
pub mod groups;
mod home;
mod hover_list;
pub mod icons;
mod keys;
mod launch;
mod log;
pub mod lyl;
mod marks;
mod members;
mod menus;
mod modals;
pub mod monster;
pub mod notices;
mod onboarding;
mod opening;
mod places;
mod polling;
mod rail;
pub mod scenes;
pub mod sections;
pub mod settings;
mod state;
mod statistics;
mod streams;
mod style;
mod tasks;
mod theme;
mod updates;
mod video;
mod widgets;
#[cfg(windows)]
mod window_controls;

pub(crate) use home::people_shown;
pub(crate) use rail::width as rail_width;
pub(crate) use theme::rgb;
pub(crate) use theme::size::SIDEBAR;

use rune::{Cx, El, Tx, col, el};

use crate::{App, Message, shortcuts};

pub use chat::{SHOWN as CHAT_LINES, view as chat_view};
pub use streams::{fullscreen_allowed, others, share_in_words};
pub use theme::Theme;

use dispatch::dispatch;
pub use dispatch::{MARKED, send};
use keys::alt_gr;
use launch::blur_warm_up;
pub use launch::{Launch, STARTED_HIDDEN, headless, is_tool_flag, requested_size, run, tooling};
pub use polling::{DEVICE_REFRESH, forward_settings_reports, forward_shortcuts};
pub use state::{
    ChatToast, Drawing, Field, GroupsTab, JUST_MUTED, MIC_NOTICE, MUTED_TALK_GAP, MemberDrag,
    MicOpen, ShareMenu, StreamMenu, UiState, UserVolumeTarget,
};
use style::{interface_zoom, style};
pub use tasks::Task;
#[cfg(windows)]
use window_controls::window_controls;

/// The palette for the chosen scheme and theme.
pub fn theme(s: &App) -> Theme {
    if !s.appearance.ignore_omarchy
        && let Some(current) = &s.omarchy
    {
        return Theme::extra(&current.colors, current.dark);
    }
    chosen_theme(s, s.appearance.is_dark(s.system_dark))
}

/// The palette chosen for light or for dark, built in or from More Themes.
fn chosen_theme(s: &App, dark: bool) -> Theme {
    s.appearance
        .extra_theme(dark)
        .and_then(|id| s.theme_library.find(id)?.colors(dark))
        .map_or_else(
            || Theme::new(s.appearance.theme(dark), dark),
            |colors| Theme::extra(colors, dark),
        )
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let _trace = crate::profiler::scope(crate::profiler::Category::Ui, "ui.view");
    // Left off, the system's own Reduce Motion setting still applies.
    let reduced = s.appearance.disable_animations || cx.system_reduced_motion();
    cx.reduced_motion(reduced);
    // Return presses the control that has the keyboard, as everywhere on Windows, and only
    // without one the dialog's default button. On a Mac it is always the default button's.
    if !cfg!(target_os = "macos") {
        cx.press_on_return();
    }
    let zoom = interface_zoom(s);
    cx.zoom(zoom);
    let style = style(s);
    let t = style.0;
    let k = &style.1;
    let mut layer = Vec::new();
    let content = if let Some(step) = s.onboarding {
        onboarding::view(s, &t, k, &mut layer, step)
    } else {
        home::normal(s, cx, &t, k, &mut layer)
    };
    #[cfg(windows)]
    let content = if s.onboarding.is_some() {
        col()
            .w_full()
            .h_full()
            .child(rune::row().w_full().h(theme::size::HEADER).window_drag())
            .child(rune::el().grow(1.0).min_h(0.0).w_full().child(content))
    } else {
        content
    };
    // Over Settings, so a problem there shows; under any dialog, whose scrim covers it too.
    let notices = notices::stack(s, &t, k);
    if s.settings_page.is_some() {
        settings::window(s, &t, k, notices, &mut layer);
        layer.push(notices::over_settings());
    } else {
        layer.extend(notices);
    }
    settings::page_dialogs(s, &t, k, &mut layer);
    // Over everything but a dialog, which may be about closing: a picture from chat, full size.
    layer.extend(file_card::viewer(s, &t, k, reduced));
    modals::build(s, &t, k, &mut layer);
    let base = el()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.canvas)
        // Settings reads it for its margins. Recording it must not commit: a committing layout
        // handler would re-run layout every frame.
        .on_layout_tx(move |s: &mut App, r: [f32; 4], tx: &mut Tx| {
            s.window_size = (r[2], r[3]);
            s.ui.window_zoom = zoom;
            s.ui.reduced_motion = reduced;
            // Views that follow the window's size read its layout themselves; only growing or
            // shrinking past what the interface size fits in changes the rest.
            if interface_zoom(s) == zoom {
                tx.live_only();
            }
        });
    let base = base.child(
        col()
            .key("content")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .child(content),
    );
    #[cfg(windows)]
    if !streams::fullscreen(s) {
        layer.push(window_controls(s, &t));
    }
    if s.ui.warm_blur {
        layer.push(blur_warm_up(&t));
    }
    widgets::close_leaves_return(&mut layer);
    take_buttons(s, rune_kit::root(base, layer))
        .hover_motion_within(rune::Spring::new(0.12, 0.0), rune::Spring::new(0.28, 0.0))
        // Messages that arrive while another app is in front wait as unread.
        .on_window_focus(|s: &mut App, focused, tx: &mut Tx| {
            dispatch(s, tx, Message::WindowFocus(focused));
        })
}

/// Takes a press of a mouse button anywhere in `el` as the new shortcut, while one is being
/// recorded. Only Windows tells the app about the mouse while it's in another window.
pub(super) fn take_buttons(s: &App, el: El) -> El {
    if !cfg!(windows) || s.key_capture.is_none() {
        return el;
    }
    el.on_button(|s: &mut App, button, tx: &mut Tx| {
        let recorded = shortcuts::record_button(button, tx.mods(), alt_gr(tx));
        let taken = recorded != shortcuts::Recorded::Ignored;
        dispatch(s, tx, Message::Recorded(recorded));
        taken
    })
}
