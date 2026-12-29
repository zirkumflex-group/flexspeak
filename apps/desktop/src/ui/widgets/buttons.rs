//! Buttons, with words or with an icon.

use rune::{Color, El, Icon, Tx, el, icon, row, text};

use super::super::dispatch::send;
use super::super::theme::{Theme, motion, radius, size, ty};
use crate::{App, Message};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Danger,
    Ghost,
    /// A [`Variant::Ghost`] on a bar that floats over a picture, in primary ink: whatever the
    /// picture shows through the bar, its controls stay easy to make out.
    Floating,
    /// A toggled-on control (a selected page).
    Active,
    /// A toggled-on [`Variant::Ghost`] on the sidebar's live bar: its ink says so, with no box on
    /// the bar's own.
    Lit,
    /// What you press at the sidebar's foot: flat on the frame, with no edges of its own.
    Quiet,
    /// Ending the call: a [`Variant::Quiet`] that turns red under the pointer, so at rest the
    /// only red beside the voice buttons is a share that is live.
    Hangup,
    /// The way out on a bar that floats over a picture: a [`Variant::Floating`] that turns red
    /// under the pointer, as the call's does.
    Leave,
}

struct Skin {
    fill: Color,
    top: Color,
    bottom: Color,
    ink: Color,
    hover: Color,
    press: Color,
}

fn skin(t: &Theme, v: Variant) -> Skin {
    match v {
        Variant::Primary => Skin {
            fill: t.accent,
            top: Color::WHITE.alpha(0.35),
            bottom: Color::BLACK.alpha(0.12),
            ink: t.on_accent,
            hover: Color::WHITE.alpha(0.10),
            press: Color::BLACK.alpha(0.10),
        },
        Variant::Secondary => Skin {
            fill: t.raised,
            top: t.bevel_top,
            bottom: t.bevel_bottom,
            ink: t.text,
            hover: t.wash(0.05),
            press: t.wash(0.09),
        },
        Variant::Danger => Skin {
            fill: t.poor.alpha(0.13),
            top: t.poor.alpha(0.40),
            bottom: t.poor.alpha(0.12),
            ink: t.poor,
            hover: t.poor.alpha(0.10),
            press: t.poor.alpha(0.18),
        },
        Variant::Ghost => Skin {
            fill: Color::TRANSPARENT,
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.muted,
            hover: t.wash(0.06),
            press: t.wash(0.10),
        },
        Variant::Lit => Skin {
            fill: Color::TRANSPARENT,
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.accent,
            hover: t.wash(0.06),
            press: t.wash(0.10),
        },
        Variant::Floating => Skin {
            fill: Color::TRANSPARENT,
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.text,
            hover: t.wash(0.10),
            press: t.wash(0.16),
        },
        Variant::Quiet => Skin {
            fill: t.wash(0.07),
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.text,
            hover: t.wash(0.05),
            press: t.wash(0.09),
        },
        Variant::Hangup => Skin {
            fill: t.wash(0.07),
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.text,
            hover: t.poor.alpha(0.32),
            press: t.poor.alpha(0.44),
        },
        Variant::Leave => Skin {
            fill: Color::TRANSPARENT,
            top: Color::TRANSPARENT,
            bottom: Color::TRANSPARENT,
            ink: t.text,
            hover: t.poor.alpha(0.32),
            press: t.poor.alpha(0.44),
        },
        Variant::Active => Skin {
            fill: t.accent.alpha(0.16),
            top: t.accent.alpha(0.45),
            bottom: t.accent.alpha(0.12),
            ink: t.accent,
            hover: t.accent.alpha(0.08),
            press: t.accent.alpha(0.16),
        },
    }
}

fn surface(t: &Theme, e: El, v: Variant, enabled: bool, on: Option<Message>) -> El {
    let s = skin(t, v);
    let mut e = e
        .fill(s.fill)
        .border_gradient(1.0, s.top, s.bottom)
        .motion(motion::QUICK);
    if v == Variant::Primary {
        // The faint top-down sheen of a default push button; no halo.
        e = e.linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, Color::WHITE.alpha(0.10)),
                (1.0, Color::WHITE.alpha(0.0)),
            ],
        );
    }
    match on.filter(|_| enabled) {
        Some(message) => e
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(s.hover)
            .press(s.press)
            .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
            .on_press(send(message)),
        None => e.disabled(true).dim(0.42),
    }
}

/// A labelled button, optionally led by an icon. `on` is `None` while it can't be used.
pub fn button(
    t: &Theme,
    key: &str,
    label: impl Into<String>,
    glyph: Option<&'static Icon>,
    v: Variant,
    on: Option<Message>,
) -> El {
    let label = label.into();
    let ink = skin(t, v).ink;
    let mut e = row()
        .key(key.to_owned())
        .role("button")
        .label(label.clone())
        .h(size::CONTROL)
        .px(12.0)
        .gap(6.0)
        .center()
        .radius(radius::CONTROL);
    if let Some(glyph) = glyph {
        e = e.child(icon(glyph, 14.0).color(ink).a11y_hidden());
    }
    // Given less room than its words need, as one named after a stream can be, it cuts them.
    let e = e.child(
        text(label)
            .font(ty::LABEL)
            .color(ink)
            .truncate_fade()
            .a11y_hidden(),
    );
    surface(t, e, v, true, on)
}

/// For the keys of a button that deletes something at its second press: while it is `armed`, a
/// Return does nothing, as the first press may have been a click and the Return meant for
/// something else. Space presses it.
pub fn keeps_return(armed: bool) -> impl Fn(&mut App, &rune::KeyEvent, &mut Tx) -> bool {
    move |_, key, _| armed && key.key == rune::Key::Enter
}

/// Makes the × of every dialog in `layer` that has a default button leave Return to that one. The
/// keyboard gets to a dialog's first control, its ×, without anybody choosing it, whenever what it
/// was on goes away or is disabled, and Return would then throw away what the dialog holds. Space
/// and Escape still close it, and without a default button so does Return.
pub fn close_leaves_return(layer: &mut [El]) {
    fn answers(el: &El) -> bool {
        el.cold.focus.default || el.children.iter().any(answers)
    }
    /// The × is `close` inside the `header` that rune-kit's dialogs begin with.
    fn leave(el: &mut El, in_header: bool) {
        let key = el.key.as_deref();
        if in_header && key == Some("close") {
            *el = std::mem::replace(el, rune::el()).no_press_on_return();
            return;
        }
        let in_header = in_header || key == Some("header");
        el.children
            .iter_mut()
            .for_each(|child| leave(child, in_header));
    }
    for dialog in layer.iter_mut().filter(|dialog| answers(dialog)) {
        leave(dialog, false);
    }
}

/// A square icon button. `help` names it for tooltips and screen readers.
pub fn icon_button(
    t: &Theme,
    key: &str,
    glyph: &'static Icon,
    help: impl Into<String>,
    v: Variant,
    on: Option<Message>,
) -> El {
    let ink = skin(t, v).ink;
    icon_button_with(
        t,
        key,
        icon(glyph, 16.0).color(ink).a11y_hidden(),
        help,
        v,
        on,
    )
}

/// A square icon button around a glyph drawn by the caller: a two-tone one, or one in a
/// colour of its own.
pub fn icon_button_with(
    t: &Theme,
    key: &str,
    glyph: El,
    help: impl Into<String>,
    v: Variant,
    on: Option<Message>,
) -> El {
    let help = help.into();
    let e = el()
        .key(key.to_owned())
        .role("button")
        .label(help.clone())
        .help(help)
        .size(size::ICON_BUTTON, size::ICON_BUTTON)
        .center()
        .radius(radius::CONTROL)
        .child(glyph);
    surface(t, e, v, true, on)
}
