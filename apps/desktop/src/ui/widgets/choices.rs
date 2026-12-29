//! Fields, switches, and one out of several.

use rune::{El, Icon, TextEdit, Tx, el, icon, row, text};
use rune_kit::{Kit, Select, TextInput};

use super::super::dispatch::{dispatch, send};
use super::super::icons;
use super::super::theme::{Theme, motion, radius, size, ty};
use crate::{App, Message};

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
    input(edit, access, placeholder, on_change, on_submit).build(k)
}

/// A [`field`] to search with: led by the magnifier, and Escape empties it before it lets go of
/// the keyboard, or closes what it is in.
pub fn search_field(
    k: &Kit,
    edit: &TextEdit,
    access: fn(&mut App) -> &mut TextEdit,
    placeholder: &str,
    on_change: fn(String) -> Message,
    on_submit: Option<Message>,
) -> El {
    input(edit, access, placeholder, Some(on_change), on_submit)
        .leading_icon(&icons::SEARCH)
        .on_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            if key.key != rune::Key::Escape || access(s).text.is_empty() {
                return false;
            }
            dispatch(s, tx, on_change(String::new()));
            true
        })
        .build(k)
}

fn input(
    edit: &TextEdit,
    access: fn(&mut App) -> &mut TextEdit,
    placeholder: &str,
    on_change: Option<fn(String) -> Message>,
    on_submit: Option<Message>,
) -> TextInput {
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
    input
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

/// [`choice`] whose chosen option says so again when it is pressed: one that may be chosen without
/// anybody having picked it.
pub fn choice_to_confirm(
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
    choices(t, key, label, options, selected, true)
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
    choices(t, key, label, options, selected, false)
}

/// [`choice_of`], with whether pressing the chosen option sends its message again.
fn choices(
    t: &Theme,
    key: &str,
    label: &str,
    options: Vec<(Option<&'static Icon>, String, &'static str, Message)>,
    selected: Option<usize>,
    again: bool,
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
            .checked(on)
            .h_full()
            .px(12.0)
            .gap(6.0)
            .center()
            .radius(radius::CONTROL - 2.0)
            .motion(motion::QUICK)
            .focusable(true)
            .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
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
            let option = option
                .fill(t.raised)
                .border_gradient(1.0, t.bevel_top, t.bevel_bottom);
            let option = if again {
                option.on_press(send(message))
            } else {
                option.on_press(|_: &mut App, tx: &mut Tx| tx.live_only())
            };
            option
                // It keeps the keyboard once it is picked. Pressing it again changes nothing, and
                // Return goes on to what the dialog is for.
                .no_press_on_return()
        } else {
            option
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.06))
                .press(t.wash(0.10))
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
