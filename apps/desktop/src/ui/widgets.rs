//! Flexspeak's own building blocks. Every surface shares one bevel: a hairline border that is
//! lighter on top, as if lit from above, over a soft two-layer shadow.

use rune::{Color, Drag, El, Icon, Phase, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Select, TextInput};

use super::theme::{Theme, motion, radius, size, ty};
use super::{dispatch, icons, send};
use crate::{App, Message, usage::Health};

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

/// A grouped box for one task: flat, with a hairline edge. Shadows belong to things that float
/// above the window (menus, dialogs), not to content.
pub fn card(t: &Theme) -> El {
    col()
        .w_full()
        .padding(size::CARD_PAD)
        .gap(12.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
}

/// A settings-style group: rows separated by inset hairlines, no padding of its own.
pub fn group(t: &Theme, rows: impl IntoIterator<Item = El>) -> El {
    let mut g = col()
        .w_full()
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .clip_rounded(radius::CARD);
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            g = g.child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)));
        }
        g = g.child(r);
    }
    g
}

/// A line in a box of its own that opens and folds what stands under it: `words` say what that
/// is, `trailing` how much of it there is or whom it is for.
pub fn fold_row(
    t: &Theme,
    key: &str,
    words: String,
    trailing: String,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> El {
    let trailing = Some(faint(t, trailing));
    group(t, [fold_line(t, key, words, None, trailing, open, toggle)])
}

/// The same line without the box, as one of a group's rows. `inside` says under its words what it
/// opens to, for as long as it is folded.
pub fn fold_line(
    t: &Theme,
    key: &str,
    words: String,
    inside: Option<String>,
    trailing: Option<El>,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> El {
    // As tall open as it is folded, so what is under it comes out from under it.
    let height = if inside.is_some() { 52.0 } else { 44.0 };
    row()
        .key(key.to_owned())
        .role("button")
        .label(words.clone())
        .expanded(open)
        .w_full()
        .min_h(height)
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(toggle)
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .rotate(if open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .a11y_hidden()
                .child(
                    text(words)
                        .font(ty::BODY)
                        .color(t.text)
                        .truncate_fade()
                        .w_full(),
                )
                .children(inside.filter(|_| !open).map(|inside| {
                    text(inside)
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade()
                        .w_full()
                })),
        )
        .children(trailing.map(El::a11y_hidden))
}

/// [`group`] for a list in a dialog: as tall as its rows while the window has room for them, and
/// scrolling inside its frame once it hasn't, so the dialog's buttons stay in reach. It stands
/// in a [`dialog_body`].
pub fn scroll_group(t: &Theme, k: &Kit, key: &str, rows: impl IntoIterator<Item = El>) -> El {
    let mut list = col().w_full();
    for (index, line) in rows.into_iter().enumerate() {
        if index > 0 {
            list = list.child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)));
        }
        list = list.child(line);
    }
    col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .clip_rounded(radius::CARD)
        .child(
            k.scroll_bar(
                col()
                    .key(key.to_owned())
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(12.0)
                    .child(list),
            ),
        )
}

/// A dialog's title with somebody's or something's name in it. The toolkit breaks a title only
/// after a space or a hyphen, so a piece of it no dialog has room for can break after a dot or an
/// underscore as well, and one that is still too long after any of its letters.
pub fn title_with(name: &str) -> String {
    const BREAK: char = '\u{200b}';
    let mut title = String::with_capacity(name.len());
    for piece in name.split_inclusive([' ', '-']) {
        if fits_a_title(piece) {
            title.push_str(piece);
            continue;
        }
        for part in piece.split_inclusive(['.', '_', ':', '/', '@']) {
            let whole = fits_a_title(part);
            let mut letters = part.chars().peekable();
            while let Some(letter) = letters.next() {
                title.push(letter);
                if !whole
                    && stands_alone(letter)
                    && letters.peek().copied().is_some_and(stands_alone)
                {
                    title.push(BREAK);
                }
            }
            title.push(BREAK);
        }
    }
    title
}

/// Whether the narrowest dialog has room for this on one line of its title, by about how wide the
/// letters are there, rather more than less.
fn fits_a_title(piece: &str) -> bool {
    let width = |letter| match letter {
        'f' | 'i' | 'j' | 'l' | 'r' | 't' | 'I' | '1' | ' ' | '-' | '_' | '.' | ':' | '/' => 6.7,
        'm' | 'w' => 12.7,
        'a'..='z' => 8.9,
        'M' | 'W' => 14.4,
        'A'..='Z' | '0'..='9' => 10.9,
        _ => 14.4,
    };
    piece.chars().map(width).sum::<f32>() <= 330.0
}

/// Whether this is drawn by itself, so that a line can end between two of them: plain, accented,
/// Greek and Cyrillic letters are, and emoji and joined scripts may not be.
fn stands_alone(letter: char) -> bool {
    letter.is_ascii_graphic()
        || matches!(letter, '\u{c0}'..='\u{2ff}' | '\u{370}'..='\u{482}' | '\u{48a}'..='\u{52f}')
}

/// What a dialog holds under its title. It gives way in a window too short for all of it, which
/// a [`scroll_group`] in it takes up.
pub fn dialog_body() -> El {
    col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
}

/// A group's title, above it.
pub fn group_title(t: &Theme, label: impl Into<String>) -> El {
    text(label.into())
        .font(ty::HEADING)
        .color(t.text)
        .px(2.0)
        .pt(6.0)
}

/// A footnote under a group.
pub fn group_note(t: &Theme, label: impl Into<String>) -> El {
    faint(t, label).px(2.0)
}

/// One row of a group: the label (and an optional explanation) leads, the control trails.
pub fn form_row(t: &Theme, label: impl Into<String>, detail: Option<&str>, control: El) -> El {
    // A folder's path can be one word that is longer than the row has room for.
    let detail = detail.map(|detail| faint(t, detail));
    form_row_with(t, label, detail, control)
}

/// [`form_row`] with an explanation in a look of its own, such as a warning's colour.
pub fn form_row_with(t: &Theme, label: impl Into<String>, detail: Option<El>, control: El) -> El {
    let mut lead = col()
        .grow(1.0)
        .min_w(size::FORM_LABEL)
        .gap(2.0)
        .child(text(label.into()).font(ty::BODY).color(t.text).wrap());
    if let Some(detail) = detail {
        lead = lead.child(detail);
    }
    row()
        .w_full()
        .min_h(44.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(lead)
        .child(control)
}

/// Where the fields of a dialog start: past the longest of the names before them.
pub const LINE_LABEL: f32 = 100.0;
pub const LINE_GAP: f32 = 12.0;

/// A field of a dialog with its name before it.
pub fn line(t: &Theme, label: &str, control: El) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(LINE_GAP)
        .items_start()
        .child(
            row().w(LINE_LABEL).h(size::CONTROL).center_y().child(
                text(label.to_owned())
                    .font(ty::BODY)
                    .color(t.muted)
                    .truncate(),
            ),
        )
        .child(col().grow(1.0).min_w(0.0).gap(6.0).child(control))
}

/// The box before a row that can be ticked, or the ring where only one of them can be picked.
pub fn tick(t: &Theme, on: Option<bool>, one: bool) -> El {
    const SIDE: f32 = 16.0;
    let filled = on != Some(false);
    let inside = match (on, one) {
        (Some(false), _) => None,
        (Some(true), true) => Some(el().size(6.0, 6.0).radius(3.0).fill(t.on_accent)),
        (Some(true), false) => Some(icon(&icons::CHECK, 12.0).color(t.on_accent)),
        // Some of what it stands for is, and some isn't.
        (None, _) => Some(el().size(8.0, 2.0).radius(1.0).fill(t.on_accent)),
    };
    el().size(SIDE, SIDE)
        .shrink_by(0.0)
        .center()
        .radius(if one { SIDE / 2.0 } else { 4.0 })
        .fill(if filled { t.accent } else { t.recess })
        .border(1.0, if filled { t.accent } else { t.faint.alpha(0.6) })
        .motion(motion::PRESS)
        .a11y_hidden()
        .children(inside)
}

/// A recessed well: charts, readings and code-like details sit in one.
pub fn well(t: &Theme) -> El {
    col()
        .w_full()
        .radius(radius::ROW)
        .fill(t.recess)
        .border(1.0, t.hairline)
}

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

pub fn divider(t: &Theme) -> El {
    el().h(1.0).w_full().fill(t.hairline).a11y_hidden()
}

pub fn vertical_divider(t: &Theme, height: f32) -> El {
    el().w(1.0).h(height).fill(t.hairline).a11y_hidden()
}

/// A lit dot in the health colour, with its explanation as the tooltip.
/// Connection health as a globe in the health colour; the tooltip carries the details.
pub fn health_dot(t: &Theme, health: Health, help: impl Into<String>) -> El {
    el().w(16.0).h(20.0).center().help(help).child(
        icon(&icons::GLOBE, 13.0)
            .color(t.health(health))
            .motion(motion::READING)
            .a11y_hidden(),
    )
}

/// A bar from 0 to 1.
pub fn meter(t: &Theme, key: &str, level: f32, color: Color) -> El {
    let level = level.clamp(0.0, 1.0);
    meter_track(t, key)
        .range_value(f64::from(level), 0.0, 1.0)
        .child(meter_fill(color).w_frac(level))
}

/// A [`meter`] that follows `level` by itself. Readings arrive about ten times a second, all
/// through a call, so the bar moves without the window's view being built again, and it steps to
/// each one rather than springing: a spring would keep the window drawing in between.
pub fn live_meter(t: &Theme, key: &str, level: &rune::Live<f32>, color: Color) -> El {
    meter_track(t, key)
        .range_value(f64::from(level.get()), 0.0, 1.0)
        .live_range_value(level)
        .child(
            meter_fill(color)
                .w_full()
                .origin(0.0, 0.5)
                .live_w_frac(level),
        )
}

fn meter_track(t: &Theme, key: &str) -> El {
    el().key(key.to_owned())
        .role("progressbar")
        .w_full()
        .h(4.0)
        .radius(2.0)
        .fill(t.wash(0.08))
        .clip_rounded(2.0)
}

fn meter_fill(color: Color) -> El {
    el().key("fill")
        .h_full()
        .radius(3.0)
        .fill(color)
        .a11y_hidden()
}

/// The values a [`slider`] covers. `step` snaps dragging; `key_step` is one arrow-key press.
#[derive(Clone, Copy)]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub key_step: i32,
}

impl Range {
    pub const PERCENT: Range = Range {
        min: 0,
        max: 100,
        step: 1,
        key_step: 5,
    };

    /// How far along the range a value is, from 0 to 1.
    pub fn fraction(self, value: i32) -> f32 {
        ((value - self.min) as f32 / (self.max - self.min).max(1) as f32).clamp(0.0, 1.0)
    }

    fn snap(self, value: f32) -> i32 {
        let steps = ((value - self.min as f32) / self.step as f32).round() as i32;
        (self.min + steps * self.step).clamp(self.min, self.max)
    }
}

/// A 0–100 slider whose value travels with the pointer and the arrow keys.
pub fn percent_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: u8,
    current: fn(&App) -> u8,
    on_change: fn(u8) -> Message,
) -> El {
    slider(
        t,
        key,
        label,
        i32::from(value),
        format!("{value}%"),
        Range::PERCENT,
        move |s| i32::from(current(s)),
        move |value| on_change(value.clamp(0, 100) as u8),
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

/// A stepped slider whose value travels with the pointer and the arrow keys. `current` reads
/// the live value back from the app, so a drag or key repeat starts from what is applied.
#[allow(clippy::too_many_arguments)]
pub fn slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    current: impl Fn(&App) -> i32 + Copy + 'static,
    on_change: impl Fn(i32) -> Message + Copy + 'static,
) -> El {
    slider_with_home(
        t, key, label, value, spoken, range, None, current, on_change,
    )
}

/// [`slider`] with a resting value, such as 100% on a volume: a tick marks it, a drag that
/// passes close to it settles on it, and a double-click goes back to it. Its callbacks may
/// hold what they name, such as a stream's ID.
#[allow(clippy::too_many_arguments)]
pub fn slider_with_home(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    home: Option<i32>,
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let reached = el()
        .key("fill")
        .absolute(0.0, (SLIDER - TRACK) / 2.0)
        .w_frac(range.fraction(value))
        .h(TRACK)
        .radius(TRACK / 2.0)
        .fill(t.accent)
        .motion(motion::QUICK)
        .a11y_hidden();
    slider_over(
        t, key, label, value, spoken, range, home, reached, current, on_change,
    )
}

/// [`slider`] for the least a level must reach, with that level in its track: grey up to the
/// handle and green past it. It follows `level` by itself, as a [`live_meter`] does: how much of
/// the way to the handle it fills, and how much of the way from there to the end.
#[allow(clippy::too_many_arguments)]
pub fn threshold_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    level: &[rune::Live<f32>; 2],
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let at = range.fraction(value);
    let sides = [("under", at, t.faint), ("over", 1.0 - at, t.good)];
    let level = row()
        .key("level")
        .absolute(0.0, (SLIDER - TRACK) / 2.0)
        .w_full()
        .h(TRACK)
        // The two meet at the middle of the handle, which stops half its width from either end.
        .children(
            sides
                .into_iter()
                .zip(level)
                .map(|((key, share, color), level)| {
                    el().w(KNOB / 2.0).grow(share).h_full().child(
                        meter_fill(color)
                            .key(key)
                            .w_full()
                            .origin(0.0, 0.5)
                            .live_w_frac(level),
                    )
                }),
        )
        .a11y_hidden();
    slider_over(
        t, key, label, value, spoken, range, None, level, current, on_change,
    )
}

/// A slider's height, and its track's and its handle's.
const SLIDER: f32 = 22.0;
const TRACK: f32 = 4.0;
const KNOB: f32 = 16.0;

/// The slider under all of these, with `filling` over its track and under the handle.
#[allow(clippy::too_many_arguments)]
fn slider_over(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    home: Option<i32>,
    filling: El,
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let fraction = range.fraction(value);
    let knob = KNOB;
    let height = SLIDER;
    // Within 3% of the whole range of the resting value, a drag lands on it.
    let pull = (range.max - range.min) as f32 * 0.03;
    let to_value = move |x: f32, w: f32| {
        let share = ((x - knob / 2.0) / (w - knob).max(1.0)).clamp(0.0, 1.0);
        let raw = range.min as f32 + share * (range.max - range.min) as f32;
        match home {
            Some(home) if (raw - home as f32).abs() <= pull => home,
            _ => range.snap(raw),
        }
    };
    let tick = home.map(|home| {
        let at = range.fraction(home);
        row()
            .key("home-lane")
            .absolute(0.0, 0.0)
            .w_full()
            .h(height)
            .child(el().w_frac(at).h(1.0))
            .child(
                el().w(knob).h(height).ml(-knob * at).center().child(
                    el().key("home")
                        .w(2.0)
                        .h(10.0)
                        .radius(1.0)
                        .fill(t.wash(0.28)),
                ),
            )
            .a11y_hidden()
    });
    el().key(key.to_owned())
        .role("slider")
        .label(label.to_owned())
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .range_value(f64::from(value), f64::from(range.min), f64::from(range.max))
        .range_step(f64::from(range.step))
        .a11y_value(spoken)
        .w_full()
        .h(height)
        .cursor(rune::Cursor::Pointer)
        .on_step({
            let (current, on_change) = (current.clone(), on_change.clone());
            move |s: &mut App, steps, tx| {
                let next = (current(s) + steps * range.key_step).clamp(range.min, range.max);
                dispatch(s, tx, on_change(next));
            }
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let next = to_value(d.x, d.w);
            match d.phase {
                // A double-click goes back to the resting value and ignores the jitter after.
                Phase::Down if d.clicks >= 2 && home.is_some() => {
                    d.data = f32::NAN;
                    dispatch(s, tx, on_change(home.unwrap_or(next)));
                }
                Phase::Down => {
                    d.data = current(s) as f32;
                    dispatch(s, tx, on_change(next));
                }
                Phase::Move if d.data.is_nan() => {}
                Phase::Move => {
                    tx.instant();
                    dispatch(s, tx, on_change(next));
                }
                Phase::Up => {
                    if d.cancelled() && !d.data.is_nan() {
                        dispatch(s, tx, on_change(d.data as i32));
                    }
                }
            }
        })
        .child(
            el().key("track")
                .absolute(0.0, (height - TRACK) / 2.0)
                .w_full()
                .h(TRACK)
                .radius(TRACK / 2.0)
                .fill(t.wash(0.08))
                .a11y_hidden(),
        )
        .child(filling)
        .children(tick)
        .child(
            row()
                .key("knob-lane")
                .absolute(0.0, 0.0)
                .w_full()
                .h(height)
                // The spacer takes `fraction` of the lane and the knob pulls back by the same
                // share of its own width, so it travels from flush left to flush right.
                .child(el().w_frac(fraction).h(1.0).motion(motion::QUICK))
                .child(
                    el().key("knob")
                        .size(knob, knob)
                        .mt((height - knob) / 2.0)
                        .ml(-knob * fraction)
                        .radius(knob / 2.0)
                        .fill(t.knob)
                        .border_gradient(1.0, Color::WHITE, Color::BLACK.alpha(0.15))
                        .box_shadow(super::theme::shadow(0.0, 1.0, 4.0, Color::BLACK.alpha(0.5)))
                        .motion(motion::QUICK),
                )
                .a11y_hidden(),
        )
}

/// A vertical page that scrolls inside the space its parent gives it, with Rune's overlay
/// scroll bar and soft edges where content is hidden.
///
/// The viewport is a column: in a row (`el()`), the content stretches to the viewport's own
/// height, nothing overflows and the wheel does nothing.
pub fn scroll_page(k: &Kit, key: &str, content: El) -> El {
    k.scroll_bar(page(key, content))
}

/// A [`scroll_page`] whose rows come and go by themselves: what you have scrolled to stays where
/// it is while they do above it. A row brought into view is clear of the faded edge, and of a
/// heading that stays there. `scrolled` hears of every frame in which somebody scrolls it.
pub fn scroll_list(k: &Kit, key: &str, content: El, scrolled: fn(&mut App, &Tx)) -> El {
    let list = page(key, content).scroll_anchor().scroll_margin(30.0);
    k.scroll_bar(
        list.on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
            use rune::ScrollSource::{Direct, EdgeReturn, Momentum};
            if matches!(at.source, Direct | Momentum | EdgeReturn) {
                scrolled(s, tx);
            }
            tx.live_only();
        }),
    )
}

fn page(key: &str, content: El) -> El {
    col()
        .key(key.to_owned())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(18.0)
        .child(content)
}

/// A single-line field bound to one of the editors in `UiState`.
#[allow(clippy::too_many_arguments)]
pub fn field(
    k: &Kit,
    edit: &TextEdit,
    access: fn(&mut App) -> &mut TextEdit,
    placeholder: &str,
    on_change: Option<fn(String) -> Message>,
    on_submit: Option<Message>,
) -> El {
    let mut input = TextInput::new(edit)
        .placeholder(placeholder)
        .label(placeholder)
        .width(None)
        .height(size::CONTROL)
        .on_edit(access);
    match on_change {
        Some(change) => {
            input = input.on_change(move |s: &mut App, tx: &mut Tx| {
                let value = access(s).text.clone();
                dispatch(s, tx, change(value));
            });
        }
        None => input = input.disabled(true),
    }
    if let Some(submit) = on_submit {
        input = input.on_submit(send(submit));
    }
    input.build(k)
}

/// A choice of a few, side by side: each an icon and a word, the chosen one raised with its
/// icon in the accent colour. `label` names the choice for screen readers.
pub fn choice(
    t: &Theme,
    key: &str,
    label: &str,
    options: Vec<(&'static Icon, &'static str, Message)>,
    selected: Option<usize>,
) -> El {
    let options = options
        .into_iter()
        .map(|(glyph, name, message)| (Some(glyph), name.to_owned(), "", message))
        .collect();
    choice_of(t, key, label, options, selected)
}

/// [`choice`] between words alone, such as sizes.
pub fn choice_of_words(
    t: &Theme,
    key: &str,
    label: &str,
    options: Vec<(String, Message)>,
    selected: Option<usize>,
) -> El {
    let options = options
        .into_iter()
        .map(|(name, message)| (None, name, "", message))
        .collect();
    choice_of(t, key, label, options, selected)
}

/// [`choice`] with a one-line tooltip on each option; an empty one shows none.
pub fn choice_with_help(
    t: &Theme,
    key: &str,
    label: &str,
    options: Vec<(&'static Icon, &'static str, &'static str, Message)>,
    selected: Option<usize>,
) -> El {
    let options = options
        .into_iter()
        .map(|(glyph, name, help, message)| (Some(glyph), name.to_owned(), help, message))
        .collect();
    choice_of(t, key, label, options, selected)
}

/// What every [`choice`] is made of: options with an icon, a word and a tooltip each, of which
/// only the word has to be.
pub fn choice_of(
    t: &Theme,
    key: &str,
    label: &str,
    options: Vec<(Option<&'static Icon>, String, &'static str, Message)>,
    selected: Option<usize>,
) -> El {
    let mut group = row()
        .key(key.to_owned())
        .role("radiogroup")
        .label(label.to_owned())
        .equal_columns(options.len())
        .h(size::CONTROL)
        .padding(2.0)
        .gap(2.0)
        .radius(radius::CONTROL)
        .fill(t.recess)
        .border(1.0, t.hairline);
    for (index, (glyph, name, help, message)) in options.into_iter().enumerate() {
        let on = selected == Some(index);
        let mut option = row()
            .key(format!("{key}-{index}"))
            .role("radio")
            .label(name.clone())
            .h_full()
            .px(12.0)
            .gap(6.0)
            .center()
            .radius(radius::CONTROL - 2.0)
            .motion(motion::QUICK)
            .children(glyph.map(|glyph| {
                icon(glyph, 14.0)
                    .color(if on { t.accent } else { t.muted })
                    .a11y_hidden()
            }))
            .child(
                text(name)
                    .font(ty::LABEL)
                    .color(if on { t.text } else { t.muted })
                    .a11y_hidden(),
            );
        option = if on {
            option
                .fill(t.raised)
                .border_gradient(1.0, t.bevel_top, t.bevel_bottom)
        } else {
            option
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.06))
                .press(t.wash(0.10))
                .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                .on_press(send(message))
        };
        if !help.is_empty() {
            option = option.help(help);
        }
        group = group.child(option);
    }
    group
}

/// A setting that is on or off, on one line: its glyph, its words and the switch. Only the
/// switch and the glyph change with it, never the words or their width, so nothing beside it
/// moves. `glyphs` are the two states' own, on first.
pub fn switch_line(
    t: &Theme,
    key: &str,
    glyphs: [&'static Icon; 2],
    label: &str,
    help: impl Into<String>,
    on: bool,
    message: Message,
) -> El {
    const TRACK: [f32; 2] = size::SWITCH;
    const KNOB: f32 = size::SWITCH_KNOB;
    const INSET: f32 = (TRACK[1] - KNOB) / 2.0;
    let track = el()
        .size(TRACK[0], TRACK[1])
        .radius(TRACK[1] / 2.0)
        .fill(if on { t.accent } else { t.wash(0.16) })
        .motion(motion::PRESS)
        .a11y_hidden()
        .child(
            el().key("knob")
                .size(KNOB, KNOB)
                .radius(KNOB / 2.0)
                .absolute(if on { TRACK[0] - KNOB - INSET } else { INSET }, INSET)
                .fill(t.knob)
                .motion(motion::PRESS),
        );
    row()
        .key(key.to_owned())
        .role("switch")
        .label(label.to_owned())
        .help(help)
        .checked(on)
        .h(size::CONTROL + 4.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(send(message))
        .child(
            icon(glyphs[usize::from(!on)], 16.0)
                .color(if on { t.accent } else { t.muted })
                .a11y_hidden(),
        )
        .child(
            text(label.to_owned())
                .font(ty::LABEL)
                .color(if on { t.text } else { t.muted })
                .a11y_hidden(),
        )
        .child(track.ml(4.0))
}

/// A device or source picker. Options are shown by name; choosing one sends its index.
#[allow(clippy::too_many_arguments)]
pub fn picker(
    k: &Kit,
    s: &App,
    key: &'static str,
    names: Vec<String>,
    current: Option<&str>,
    placeholder: &str,
    enabled: bool,
    width: f32,
    on_choose: impl Fn(usize) -> Message + Clone + 'static,
    layer: &mut Vec<El>,
) -> El {
    let lookup = names.clone();
    let select = Select::new(key, &names)
        .current(current)
        .placeholder(placeholder)
        .label(placeholder)
        .disabled(!enabled || names.is_empty())
        .on_choose(move |s: &mut App, name: &str, tx: &mut Tx| {
            s.ui.open = None;
            if let Some(index) = lookup.iter().position(|option| option == name) {
                dispatch(s, tx, on_choose(index));
            }
        });
    select_field(k, s, key, select, width, layer)
}

/// A select in the look of a field. The app keeps which one is open, by its key.
pub fn select_field(
    k: &Kit,
    s: &App,
    key: &'static str,
    select: Select,
    width: f32,
    layer: &mut Vec<El>,
) -> El {
    let width = width.max(160.0);
    let before = layer.len();
    let field = select
        .width(width)
        .appearance(rune_kit::SelectAppearance::Field)
        .open(s.ui.open == Some(key))
        .on_toggle(move |s: &mut App| {
            s.ui.open = if s.ui.open == Some(key) {
                None
            } else {
                Some(key)
            };
        })
        .on_close(|s: &mut App| s.ui.open = None)
        .build(k, layer);
    // rune-kit sizes the open list to its truncated labels; keep it as wide as the field, so a
    // long device name reads in full rather than as "Microphone (H…".
    if layer.len() > before
        && let Some(menu) = layer.pop()
    {
        layer.push(menu.min_w(width));
    }
    field
}

/// A pulsing dot for short-lived work (connecting, pending, recording). The loop samples at
/// 12 fps, so the window wakes rarely while it shows and sleeps again once it's gone.
pub fn pulse(color: Color) -> El {
    lit_dot(color).cycle(rune::Cycle {
        period: 1.6,
        phase: 0.0,
        stops: &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)],
        still: 1.0,
        fps: 12.0,
    })
}

/// The mark that leads a line of the window's frame, centred in the column every such mark
/// shares (`size::LEAD`): the logo, the server's glyph, a chevron, a status dot.
pub fn lead(mark: El) -> El {
    el().w(size::LEAD).center().child(mark)
}

/// A steady lit dot for long-lived states (a live stream, sharing).
pub fn lit_dot(color: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(color).a11y_hidden()
}
