//! Settings > Shortcuts: the keys that work while another app is in front, and the row that
//! records one, for every page that has a key to choose.

use rune::{El, Tx, col, el, row, text};
use rune_kit::{Kit, TextInput};

use super::super::dispatch::{dispatch, send};
use super::super::icons;
use super::super::keys::alt_gr;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, error_text, faint, form_row, form_row_with, icon_button,
};
use super::{Row, Section, control_width, item, switch, trailing};
use crate::whisper::Key as WhisperKey;
use crate::whisper_app::EDITOR;
use crate::{App, KeyCapture, Message, keyboard, shortcuts, transmission};

pub(super) fn section(s: &App, t: &Theme, k: &Kit) -> Section {
    let drawing = s.extra_on(crate::extras::Extra::Drawing).then(|| {
        item(
            "Let viewers draw",
            "draw drawing annotate viewers stream share marks clear",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::Drawing,
                "Let viewers draw",
                Some("While you share. Off, it also clears what they drew."),
            ),
        )
    });
    let mut rows = vec![
        item(
            "Mute microphone",
            "toggle microphone mute unmute",
            shortcut_row(s, t, k, shortcuts::Binding::Mute, "Mute microphone", None),
        ),
        item(
            "Deafen",
            "toggle deafen undeafen sound output mute",
            shortcut_row(s, t, k, shortcuts::Binding::Deafen, "Deafen", None),
        ),
        item(
            "Push-to-talk key",
            "push to talk ptt hold transmit",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::PushToTalk,
                "Push-to-talk key",
                // While you talk that way it goes without saying.
                (s.transmission.mode != transmission::Mode::PushToTalk)
                    .then_some("Does nothing until you choose Push to Talk in Audio."),
            ),
        ),
    ];
    rows.extend(drawing);
    rows.push(extra_modifiers_row(s, t, k));
    let section = Section::boxed(
        "shortcuts",
        "Keyboard Shortcuts",
        if cfg!(windows) {
            "hotkeys keybinds keybindings keys mouse button"
        } else {
            "hotkeys keybinds keybindings keys"
        },
        rows,
    )
    .untitled();
    // Only trouble needs a note: the rows already say which keys do what.
    match &s.shortcut_error {
        Some(error) => section.note(error_text(t, error.clone()).px(2.0)),
        None => section,
    }
}

/// A shortcut and its Change button; pressed, the row listens for the new key combination.
pub(super) fn shortcut_row(
    s: &App,
    t: &Theme,
    k: &Kit,
    binding: shortcuts::Binding,
    label: &str,
    detail: Option<&str>,
) -> El {
    let Some(capture) = s.key_capture.as_ref().filter(|c| c.binding == binding) else {
        let current = s.whisper_key(binding);
        let current = current.trim();
        // Another app holding the key says so on its row, in place of the explanation.
        let detail = if s.shortcut_taken(binding) {
            Some(faint(t, "In use by another app").color(t.fair))
        } else {
            detail.map(|detail| faint(t, detail))
        };
        // Pressing it is what its button does.
        let shown = key_well(t, current)
            .key("shortcut-value")
            .grow(1.0)
            .min_w(0.0)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.05))
            .press(t.wash(0.09))
            .on_press(send(Message::RecordShortcut(binding)));
        let change = button(
            t,
            &format!("change-{binding:?}"),
            "Change",
            None,
            Variant::Secondary,
            Some(Message::RecordShortcut(binding)),
        )
        .w(CHANGE_WIDTH);
        return form_row_with(
            t,
            label,
            detail,
            trailing(
                s,
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(shown)
                    .child(change),
            ),
        );
    };
    let waiting = match cfg!(windows) {
        true if control_width(s) < size::FORM_CONTROL => "Press a key or button…",
        true => "Press a key or mouse button…",
        false => "Press a shortcut…",
    };
    let recorder = recorder(s, capture, label, waiting).build(k);
    let mut control = col().w_full().gap(4.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(recorder))
            .child(
                button(
                    t,
                    "cancel-recording",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::CancelRecording),
                )
                .w(CHANGE_WIDTH),
            ),
    );
    if let Some(error) = &capture.error {
        control = control.child(error_text(t, error.clone()));
    }
    form_row(
        t,
        label,
        Some("Esc cancels · Backspace clears"),
        trailing(s, control),
    )
}

/// The field that takes the new shortcut for `label`, as it says while it waits.
fn recorder(s: &App, capture: &KeyCapture, label: &str, waiting: &str) -> TextInput {
    // Without the focus nothing says when a held one is let go.
    let held = capture
        .held
        .shown()
        .filter(|_| s.ui.key_capture.focused)
        .unwrap_or_else(|| waiting.to_owned());
    TextInput::new(&s.ui.key_capture)
        .placeholder(held)
        .label(format!("Press the new shortcut for {label}"))
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.key_capture)
        // Taking Return here keeps it from pressing the window's default button.
        .on_submit(|_: &mut App, _: &mut Tx| {})
        .on_physical_input(|s: &mut App, input: &rune::PhysicalInput, tx: &mut Tx| {
            let alt_gr = alt_gr(tx);
            let recorded = shortcuts::record_physical(input, alt_gr);
            if recorded.is_some() {
                keyboard::forget_accent();
            }
            let held = || s.key_capture.as_mut()?.follow(input, alt_gr);
            let Some(recorded) = recorded.or_else(held) else {
                return false;
            };
            dispatch(s, tx, Message::Recorded(recorded));
            true
        })
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            // A dialog that asks for one by itself is still answered with Return.
            let asked = s.key_capture.as_ref().is_some_and(|capture| {
                capture.binding == shortcuts::Binding::Whisper(WhisperKey::List(EDITOR))
            });
            if asked && key.key == rune::Key::Enter && key.mods == rune::Mods::default() {
                dispatch(s, tx, Message::Whisper(crate::whisper_app::Msg::Save));
                return true;
            }
            let recorded = shortcuts::record(key, tx.physical_key(), alt_gr(tx));
            dispatch(s, tx, Message::Recorded(recorded));
            true
        })
}

/// A shortcut that is pressed to set or change it. Then it is the field that takes the new one,
/// with the way out at its end. `wide`, it has room to say what else than a key it takes.
pub(super) fn shortcut_field(
    s: &App,
    t: &Theme,
    k: &Kit,
    binding: shortcuts::Binding,
    label: &str,
    wide: bool,
) -> El {
    let key = format!("change-{binding:?}");
    if let Some(capture) = s.key_capture.as_ref().filter(|c| c.binding == binding) {
        let cancel = icon_button(
            t,
            "cancel-recording",
            &icons::X,
            "Cancel",
            Variant::Ghost,
            Some(Message::CancelRecording),
        );
        let waiting = if wide && cfg!(windows) {
            "Press a key or mouse button…"
        } else {
            "Press a key…"
        };
        // The keys stay here afterwards. A dialog would give them to its Close button, where
        // Space throws away what was done in it.
        return row().w_full().focus_return(key).child(
            recorder(s, capture, label, waiting)
                .autofocus()
                .trailing(cancel)
                .build(k),
        );
    }
    let record = Message::RecordShortcut(binding);
    let current = s.whisper_key(binding);
    let current = current.trim();
    if current.is_empty() {
        let set = "Set Shortcut";
        return button(t, &key, set, None, Variant::Secondary, Some(record))
            .w_full()
            .label(format!("Set the shortcut for {label}"));
    }
    key_well(t, current)
        .key(key)
        .w_full()
        .role("button")
        .label(format!(
            "Shortcut for {label}: {}",
            keyboard::in_words(current)
        ))
        .help("Change the shortcut")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(send(record))
}

/// A shortcut as the rows show it, set or not.
fn key_well(t: &Theme, shortcut: &str) -> El {
    let shortcut = shortcut.trim();
    let (words, ink) = if shortcut.is_empty() {
        ("Not set".to_owned(), t.faint)
    } else {
        (keyboard::label(shortcut), t.text)
    };
    row()
        .h(size::CONTROL)
        .px(10.0)
        .center_y()
        .radius(radius::CONTROL)
        .fill(t.recess)
        .border(1.0, t.hairline)
        .child(text(words).font(ty::NUMERIC).color(ink).truncate_fade())
}

/// The width of a shortcut's Change button and of the Cancel that takes its place, so the field
/// beside them keeps its own.
const CHANGE_WIDTH: f32 = 74.0;

/// Whether shortcuts work while Shift, Ctrl or Alt is held for something else.
fn extra_modifiers_row(s: &App, t: &Theme, k: &Kit) -> Row {
    let label = if cfg!(target_os = "macos") {
        "Also while holding Shift, Control or Option"
    } else {
        "Also while holding Shift, Ctrl or Alt"
    };
    let on = s.keybind_draft.extra_modifiers;
    let detail = if on && s.keybind_draft.shift_renames_one(&s.whisper_in_use()) {
        "With number pad digits only Ctrl and Alt work. Shift makes them other keys."
    } else {
        "So your shortcuts work while you run in a game, for example."
    };
    item(
        label,
        "extra modifiers modifier shift ctrl control alt option held hotkey game",
        form_row(
            t,
            label,
            Some(detail),
            switch(
                "extra-modifiers",
                label,
                on,
                shortcuts::supported(),
                k,
                |_, on| Message::ExtraModifiers(on),
            ),
        ),
    )
}
