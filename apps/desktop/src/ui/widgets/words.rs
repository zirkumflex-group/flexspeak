//! Text in the styles the app has.

use rune::{Color, El, Icon, el, icon, row, text};

use super::super::theme::{Theme, ty};

pub fn heading(t: &Theme, label: impl Into<String>) -> El {
    text(label.into()).font(ty::HEADING).color(t.text)
}

pub fn title(t: &Theme, label: impl Into<String>) -> El {
    text(label.into()).font(ty::TITLE).color(t.text)
}

pub fn display(t: &Theme, label: impl Into<String>) -> El {
    text(label.into()).font(ty::DISPLAY).color(t.text)
}

pub fn body(t: &Theme, label: impl Into<String>) -> El {
    text(label.into()).font(ty::BODY).color(t.text).wrap()
}

pub fn muted(t: &Theme, label: impl Into<String>) -> El {
    text(label.into())
        .font(ty::SMALL)
        .color(t.muted)
        .wrap()
        .wrap_anywhere()
}

pub fn faint(t: &Theme, label: impl Into<String>) -> El {
    text(label.into())
        .font(ty::CAPTION)
        .color(t.faint)
        .wrap()
        .wrap_anywhere()
}

pub fn error_text(t: &Theme, label: impl Into<String>) -> El {
    text(label.into())
        .font(ty::SMALL)
        .color(t.poor)
        .wrap()
        .wrap_anywhere()
        .live_region(rune::LiveRegion::Polite)
}

/// An icon beside a label.
pub fn labelled(glyph: &'static Icon, label: impl Into<String>, color: Color) -> El {
    row()
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 15.0).color(color).a11y_hidden())
        .child(text(label.into()).font(ty::LABEL).color(color))
}

/// Something switched off, drawn as TeamSpeak does: the glyph stays neutral and only its mark
/// is red, so a tree full of muted people doesn't turn red. `glyph` and `mark` are the two
/// halves of one icon, such as `icons::MIC_OFF_GLYPH` and `icons::STRIKE`.
pub fn struck(t: &Theme, glyph: &'static Icon, mark: &'static Icon, size: f32) -> El {
    el().size(size, size)
        .a11y_hidden()
        .child(icon(glyph, size).color(t.muted).a11y_hidden())
        .child(
            icon(mark, size)
                .absolute(0.0, 0.0)
                .color(t.poor)
                .a11y_hidden(),
        )
}
