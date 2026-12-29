//! The window's own buttons, where the system draws none.

use rune::{El, el};

use super::dispatch::send;
use super::icons;
use super::theme::{self, Theme};
use crate::{App, Message};

/// Keep native window actions reachable in setup, Settings and modal dialogs too, where a press
/// outside only closes what is open. They follow Windows 11's caption buttons: 46 pt wide, thin 10 pt glyphs, a soft wash on hover, and the
/// system's red under a white glyph on Close. Maximize turns into Restore while maximized.
#[cfg(windows)]
pub(super) fn window_controls(s: &App, t: &Theme) -> El {
    use rune::{Color, icon, row};
    let control = |key: &str, label: &str| {
        el().key(key.to_owned())
            .role("button")
            .label(label.to_owned())
            .help(label.to_owned())
            .size(46.0, theme::size::HEADER)
            .center()
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(if t.dark { 0.06 } else { 0.05 }))
            .press(t.wash(if t.dark { 0.04 } else { 0.03 }))
    };
    let maximized = crate::window_icon::is_maximized();
    let glyph = if s.ui.close_hover {
        Color::WHITE
    } else {
        t.text
    };
    row()
        .key("window-controls")
        .modal_exempt(true)
        .pin(None, Some(0.0), Some(0.0), None)
        .child(
            control("window-minimize", "Minimize")
                .child(
                    icon(&icons::CAPTION_MINIMIZE, 10.0)
                        .color(t.text)
                        .a11y_hidden(),
                )
                .on_press(|_: &mut App| crate::window_icon::minimize()),
        )
        .child(
            control(
                "window-maximize",
                if maximized {
                    "Restore down"
                } else {
                    "Maximize"
                },
            )
            .child(
                icon(
                    if maximized {
                        &icons::CAPTION_RESTORE
                    } else {
                        &icons::CAPTION_MAXIMIZE
                    },
                    10.0,
                )
                .color(t.text)
                .a11y_hidden(),
            )
            .on_press(|_: &mut App| crate::window_icon::toggle_maximized()),
        )
        .child(
            control("window-close", "Close Flexspeak")
                .hover(theme::rgb(0xc42b1c))
                .press(theme::rgb(0xc42b1c).alpha(0.9))
                .on_hover_change(|s: &mut App, hovering, _| s.ui.close_hover = hovering)
                .child(icon(&icons::CAPTION_CLOSE, 10.0).color(glyph).a11y_hidden())
                .on_press(send(Message::Close)),
        )
}
