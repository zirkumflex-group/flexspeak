//! Flexspeak's own building blocks. Every surface shares one bevel: a hairline border that is
//! lighter on top, as if lit from above, over a soft two-layer shadow.

mod buttons;
mod choices;
mod layout;
mod levels;
mod words;

use rune::{El, el, icon, row, text};

use super::icons;
use super::theme::{Theme, size, ty};

pub use buttons::{
    Variant, button, close_leaves_return, icon_button, icon_button_with, keeps_return,
};
pub use choices::{
    choice, choice_of, choice_of_words, choice_to_confirm, choice_with_help, field, picker,
    search_field, select_field, switch_line,
};
pub use layout::{
    LINE_GAP, LINE_LABEL, card, dialog_body, divider, fold_button, fold_line, fold_row, form_row,
    form_row_with, group, group_note, group_title, line, pressed_whole, scroll_group, scroll_list,
    scroll_page, tick, tick_row, title_with, vertical_divider, well,
};
pub use levels::{
    Range, health_dot, lit_dot, live_meter, meter, percent_slider, pulse, slider, slider_with_home,
    threshold_slider,
};
pub use words::{body, display, error_text, faint, heading, labelled, muted, struck, title};

/// Your microphone where it is on, but the channel doesn't let you talk: neither open nor
/// struck, since unmuting would change nothing.
pub fn blocked_microphone(t: &Theme, size: f32) -> El {
    el().size(size, size)
        .a11y_hidden()
        .child(
            icon(&icons::MIC_DEACTIVATED_GLYPH, size)
                .color(t.muted)
                .a11y_hidden(),
        )
        .child(
            icon(&icons::MIC_BLOCKED_LOCK, size)
                .absolute(0.0, 0.0)
                .color(t.fair)
                .a11y_hidden(),
        )
}

/// A slider with its value at its end, as a stream's volume has it. The figure has a width of
/// its own, so the slider keeps its length whatever it says.
pub fn with_figure(t: &Theme, slider: El, figure: impl Into<String>) -> El {
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(slider))
        .child(
            row().w(48.0).justify_end().child(
                text(figure.into())
                    .font(ty::NUMERIC)
                    .color(t.text)
                    .a11y_hidden(),
            ),
        )
}

/// Puts a [`Variant::Ghost`] button's words, rather than its unseen edge, on the line where
/// its row ends.
pub fn flush_end(button: El) -> El {
    button.mr(-12.0)
}

/// [`flush_end`] for one that starts its row.
pub fn flush_start(button: El) -> El {
    button.ml(-12.0)
}

/// The mark that leads a line of the window's frame, centred in the column every such mark
/// shares (`size::LEAD`): the logo, the server's glyph, a chevron, a status dot.
pub fn lead(mark: El) -> El {
    el().w(size::LEAD).center().child(mark)
}
