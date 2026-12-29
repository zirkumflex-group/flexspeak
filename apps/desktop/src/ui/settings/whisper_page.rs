//! Settings > Whisper: the lists and their keys, the reply key, and the dialog that imports
//! TeamSpeak's. A list itself is edited in `whisper_editor`. What happens to whispers to you is
//! on Settings > Audio, under Advanced.

use rune::{El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, dialog_body, error_text, faint, form_row, group_note, icon_button, labelled,
    muted, pressed_whole, scroll_group, tick_row,
};
use super::bookmarks::{READING, from_teamspeak};
use super::shortcuts_page::{shortcut_field, shortcut_row};
use super::{Action, Row, Section, found_at, item, switch_to, title_key};
use crate::whisper::{Entry, Key, List, Whom};
use crate::whisper_app::{Candidate, Msg, numbered_group};
use crate::{App, Message, keyboard, shortcuts};

fn send(msg: Msg) -> Message {
    Message::Whisper(msg)
}

pub(in crate::ui) fn list_icon(list: &List) -> &'static Icon {
    match &list.to {
        Whom::Group(_) => &icons::SHIELD,
        Whom::Listed(entries)
            if !entries.is_empty()
                && entries
                    .iter()
                    .all(|entry| matches!(entry, Entry::Channel { .. })) =>
        {
            &icons::HASH
        }
        Whom::Listed(_) => &icons::USERS,
    }
}

/// A list's kind in the whisper colour, as the page and dialogs show it.
pub(in crate::ui) fn tile(t: &Theme, glyph: &'static Icon, side: f32) -> El {
    el().size(side, side)
        .radius(radius::CONTROL)
        .center()
        .fill(t.private.alpha(if t.dark { 0.22 } else { 0.12 }))
        .child(icon(glyph, side * 0.5).color(t.private).a11y_hidden())
        .a11y_hidden()
}

/// How wide a list's shortcut is in its row.
const KEY: f32 = 150.0;

/// A word beside a list's name in the accent colour.
fn badge(t: &Theme, label: &str) -> El {
    text(label.to_owned()).font(ty::CAPTION).color(t.accent)
}

/// Whom a list whispers to, but for what its name says already, and on which server if it is for
/// one of several.
fn reach(s: &App, list: &List) -> Option<String> {
    let mut parts = Vec::new();
    let named = s.whisper_unnamed(list);
    match &list.to {
        Whom::Group(group) if named && !group.unchosen() => {
            parts.push(group.kind.title().to_owned());
        }
        Whom::Listed(entries) if named && !entries.is_empty() => {}
        _ => parts.push(s.whisper_summary(list)),
    }
    // Without a group it isn't for any server either.
    let placed = !list.server.trim().is_empty() && numbered_group(list) != Some(0);
    if placed && s.whisper_servers_differ(list) {
        parts.push(s.whisper_server_name(&list.server));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn list_row(s: &App, t: &Theme, k: &Kit, index: usize, list: &List) -> Row {
    let binding = shortcuts::Binding::Whisper(Key::List(index));
    let recording = s.key_capture.as_ref().filter(|c| c.binding == binding);
    let detail = match recording {
        // The row is too short to say it beside the field.
        Some(capture) => Some(match &capture.error {
            Some(error) => error_text(t, error.clone()),
            None => faint(t, "Esc cancels · Backspace clears"),
        }),
        None => {
            reach(s, list).map(|reach| text(reach).font(ty::CAPTION).color(t.faint).truncate_fade())
        }
    };
    let taken = (recording.is_none() && s.shortcut_taken(binding))
        .then(|| faint(t, "In use by another app").color(t.fair).px(2.0));
    let shortcut = col()
        .w(KEY)
        .gap(2.0)
        .child(shortcut_field(s, t, k, binding, &list.name, false))
        .children(taken);
    let e = row()
        .key(format!("whisper-list-{index}"))
        .w_full()
        .min_h(52.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(tile(t, list_icon(list), 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(list.name.clone())
                                .font(ty::BODY)
                                .color(t.text)
                                .truncate_fade()
                                .min_w(0.0),
                        )
                        .children(list.toggle.then(|| badge(t, "Toggle"))),
                )
                .children(detail),
        )
        .children(shortcuts::supported().then_some(shortcut))
        .child(icon_button(
            t,
            &format!("edit-whisper-{index}"),
            &icons::PENCIL,
            format!("Edit {}", list.name),
            Variant::Secondary,
            Some(send(Msg::Edit(index))),
        ));
    item(
        list.name.clone(),
        format!("whisper list {}", list.summary()),
        e,
    )
}

/// What search calls bringing over TeamSpeak's.
const IMPORT: &str = "Import whisper lists from TeamSpeak";

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let reading = s.whisper_reading;
    let mut rows: Vec<Row> = s
        .whisper
        .lists
        .iter()
        .enumerate()
        .map(|(index, list)| list_row(s, t, k, index, list))
        .collect();
    if rows.is_empty() {
        rows.push(item(
            "",
            "",
            row()
                .key("whisper-empty")
                .w_full()
                .px(size::CARD_PAD)
                .py(14.0)
                .gap(12.0)
                .center_y()
                // As in a row of a form, the buttons go under the words where there is no room.
                .flex_wrap()
                .child(
                    row()
                        .grow(1.0)
                        .min_w(240.0)
                        .gap(12.0)
                        .center_y()
                        .child(tile(t, &icons::EAR, 28.0))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(text("No whisper lists yet").font(ty::BODY).color(t.text))
                                .child(faint(t, "Talk to chosen people, wherever they are.")),
                        ),
                )
                .child(
                    from_teamspeak(t, "import-whisper-first", reading, send(Msg::ImportOpen)).help(
                        "The lists in its settings here, or a .whisperlist file TeamSpeak 3 \
                             exported",
                    ),
                )
                .child(button(
                    t,
                    "new-whisper-first",
                    "New List…",
                    None,
                    Variant::Primary,
                    Some(send(Msg::New)),
                )),
        ));
    }
    rows.push(found_at("New list", title_key("whisper-lists")));
    rows.push(found_at(IMPORT, title_key("whisper-lists")));
    let mut lists = Section::boxed(
        "whisper-lists",
        "Whisper Lists",
        "whisper lists push to whisper talk to people channels groups new add import teamspeak ts3 whisperlist",
        rows,
    )
    .note(lists_note(
        s,
        t,
        if shortcuts::supported() {
            "Hold a list's shortcut to talk only to the people and channels on it. Nobody else hears you meanwhile, on any server. Without a list, right-click a person or a channel and pick Whisper."
        } else {
            "Lists need global shortcuts, which don't work here. You can still right-click a person or a channel and pick Whisper."
        },
    ));
    // Without a list, the row that says so has both as buttons.
    if !s.whisper.lists.is_empty() {
        let both = row()
            .gap(2.0)
            .child(icon_button(
                t,
                "import-whisper",
                &icons::DOWNLOAD,
                if reading {
                    READING
                } else {
                    "Import from TeamSpeak…"
                },
                Variant::Ghost,
                (!reading).then(|| send(Msg::ImportOpen)),
            ))
            .child(icon_button(
                t,
                "new-whisper",
                &icons::PLUS,
                "New list…",
                Variant::Ghost,
                Some(send(Msg::New)),
            ));
        lists = lists.action(Action::Icons(both));
    }
    let reply = Section::boxed(
        "whisper-reply",
        "Reply",
        "whisper reply back answer",
        vec![item(
            "Whisper back",
            "whisper reply back answer last",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::Whisper(Key::Reply),
                "Whisper back",
                Some("Hold it to talk to whoever whispered to you last."),
            ),
        )],
    );
    let mut sections = vec![lists];
    if shortcuts::supported() {
        sections.push(reply);
    }
    sections
}

/// How the last import went, and under it what the lists are for.
fn lists_note(s: &App, t: &Theme, about: &str) -> El {
    let came = s.whisper_note.as_ref().map(|came| {
        labelled(&icons::CHECK, came.clone(), t.good)
            .key("whisper-note")
            .px(2.0)
    });
    col()
        .w_full()
        .gap(8.0)
        .children(came)
        .child(group_note(t, about))
}

/// What happens to whispers to you, whether you whisper yourself or not, for Settings > Audio.
pub(super) fn to_you(s: &App, t: &Theme, k: &Kit) -> [Row; 2] {
    let accept = s.whisper.accept;
    let duck = s.whisper.duck;
    [
        item(
            "Accept whispers",
            "accept allow block incoming whispers to you receive hear",
            form_row(
                t,
                "Accept whispers",
                Some("Off: whispers to you are dropped, with no sound."),
                switch_to(
                    "whisper-accept",
                    "Accept whispers",
                    accept,
                    true,
                    k,
                    send(Msg::Accept(!accept)),
                ),
            ),
        ),
        item(
            "Quieter channel while someone whispers",
            "duck lower quieter volume whispers to you",
            form_row(
                t,
                "Quieter channel while someone whispers",
                Some("Everyone else plays at half volume until the whisper ends."),
                switch_to(
                    "whisper-duck",
                    "Quieter channel while someone whispers",
                    duck,
                    accept,
                    k,
                    send(Msg::Duck(!duck)),
                ),
            ),
        ),
    ]
}

/// The page's own column takes dropped `.whisperlist` files.
pub(super) fn drop_zone(page: El) -> El {
    page.accepts_extensions(&["whisperlist"])
        .on_drop_files(|s: &mut App, files, tx| {
            dispatch(s, tx, send(Msg::ImportFiles(files.to_vec())));
        })
}

pub(super) fn import_dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(import) = &s.whisper_import else {
        return;
    };
    let mut body = dialog_body();
    if import.found.is_empty() {
        const FILE: &str = "Choose a .whisperlist file TeamSpeak 3 exported (Tools › Whisper Lists › Export), or drop one on this window.";
        // What couldn't be read may still hold some.
        body = match &import.error {
            Some(error) => body
                .child(error_text(t, error.clone()))
                .child(muted(t, FILE)),
            None => body.child(muted(t, format!("No lists found. {FILE}"))),
        };
    } else {
        let rows = 0..import.found.len();
        let rows = rows.map(|index| candidate_row(s, t, &import.found, index));
        body = body
            .child(scroll_group(t, k, "whisper-import-list", rows))
            .children(import.error.clone().map(|error| error_text(t, error)));
    }
    let picked = import
        .found
        .iter()
        .filter(|candidate| candidate.picked)
        .count();
    let choose = |look| {
        button(
            t,
            "whisper-import-file",
            "Choose File…",
            Some(&icons::FOLDER_OPEN),
            look,
            Some(send(Msg::ImportChoose)),
        )
    };
    let cancel = button(
        t,
        "whisper-import-cancel",
        "Cancel",
        None,
        Variant::Secondary,
        Some(send(Msg::ImportCancel)),
    );
    let mut buttons = row().w_full().gap(size::GAP).center_y().pt(4.0);
    let mut dialog = rune_kit::Dialog::new("whisper-import", "Import Whisper Lists From TeamSpeak");
    if import.found.is_empty() {
        buttons = buttons
            .child(el().grow(1.0))
            .child(cancel)
            .child(choose(Variant::Primary).default_button().autofocus());
    } else {
        let import = button(
            t,
            "whisper-import-confirm",
            match picked {
                0 => "Import".to_owned(),
                1 => "Import 1 List".to_owned(),
                n => format!("Import {n} Lists"),
            },
            None,
            Variant::Primary,
            (picked > 0).then(|| send(Msg::ImportConfirm)),
        );
        buttons = buttons
            .child(choose(Variant::Secondary))
            .child(el().grow(1.0))
            .child(cancel)
            .child(import.default_button().autofocus());
        dialog =
            dialog.description("Nothing in TeamSpeak is changed. Pick the lists to bring over.");
    }
    dialog
        .open(true)
        .fit()
        .layer_margin(size::HEADER)
        .width(640.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::Whisper(Msg::ImportCancel));
        })
        .child(
            body.accepts_extensions(&["whisperlist"])
                .on_drop_files(|s: &mut App, files, tx| {
                    dispatch(s, tx, send(Msg::ImportFiles(files.to_vec())));
                })
                .child(buttons),
        )
        .build(k, layer);
}

/// One of the lists found, as it will be here.
fn candidate_row(s: &App, t: &Theme, all: &[Candidate], index: usize) -> El {
    let candidate = &all[index];
    let list = &s.imported(&candidate.found);
    let mut detail: Vec<String> = reach(s, list).into_iter().collect();
    if !list.key.is_empty() {
        detail.push(keyboard::label(&list.key));
    }
    let detail = (!detail.is_empty()).then(|| {
        text(detail.join(" · "))
            .font(ty::CAPTION)
            .color(t.faint)
            .truncate_fade()
            .a11y_hidden()
    });
    let note = import_note(s, all, index);
    let picked = candidate.picked;
    let label = match &note {
        Some(note) => format!("Import {}, {note}", list.name),
        None => format!("Import {}", list.name),
    };
    let key = format!("whisper-import-pick-{index}");
    let line = tick_row(t, key, label, Some(picked), false);
    pressed_whole(t, line, send(Msg::ImportPick(index, !picked)))
        .min_h(52.0)
        .py(8.0)
        .gap(12.0)
        .child(tile(t, list_icon(list), 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(list.name.clone())
                        .font(ty::BODY)
                        .color(if picked { t.text } else { t.muted })
                        .truncate_fade()
                        .a11y_hidden(),
                )
                .children(detail),
        )
        .children(note.map(|note| text(note).font(ty::CAPTION).color(t.fair).a11y_hidden()))
}

/// What importing one list will do beyond copying it, if anything.
fn import_note(s: &App, found: &[Candidate], index: usize) -> Option<String> {
    let candidate = &found[index];
    let list = &candidate.found.list;
    if s.whisper.lists.iter().any(|saved| saved.id == list.id) {
        return Some("Replaces the one you have".into());
    }
    if candidate.found.unmapped_key.is_some() {
        return Some("Its shortcut can't be carried over".into());
    }
    if !list.key.is_empty() {
        let mut next = s.whisper.clone();
        // The ones above it come first, and keep their shortcuts.
        let above = found[..index].iter().filter(|other| other.picked);
        next.lists
            .extend(above.map(|other| other.found.list.clone()));
        let before = s.keybinds.parse_with(&next).is_ok();
        next.lists.push(list.clone());
        if before && s.keybinds.parse_with(&next).is_err() {
            return Some(format!(
                "{} is taken here, so no shortcut",
                keyboard::in_words(&list.key)
            ));
        }
    }
    None
}
