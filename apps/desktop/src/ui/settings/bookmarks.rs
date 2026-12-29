//! Bringing over the servers TeamSpeak has bookmarked, where there is a TeamSpeak on this
//! computer: from Settings > Servers, and from the dialog that adds one.

use rune::{El, col, el, row, text};
use rune_kit::Kit;

use super::super::icons;
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{
    Variant, button, dialog_body, error_text, faint, labelled, pressed_whole, scroll_group,
    tick_row,
};
use crate::teamspeak_app::{Candidate, Msg, servers, unread_problem};
use crate::{App, Message};

/// What search calls it.
pub(super) const IMPORT: &str = "Import servers from TeamSpeak";

/// The button that brings something over from TeamSpeak, the same for servers, friends, whisper
/// lists and identities. `reading` is while that goes on.
pub(super) fn from_teamspeak(t: &Theme, key: &str, reading: bool, import: Message) -> El {
    button(
        t,
        key,
        if reading { READING } else { FROM_TEAMSPEAK },
        Some(&icons::DOWNLOAD),
        Variant::Secondary,
        (!reading).then_some(import),
    )
}

const FROM_TEAMSPEAK: &str = "Import From TeamSpeak…";
pub(super) const READING: &str = "Reading TeamSpeak…";

/// The one for servers, wherever they are added.
pub(in crate::ui) fn import_button(s: &App, t: &Theme, key: &str) -> Option<El> {
    if s.identities.teamspeak.is_empty() {
        return None;
    }
    let import = Message::TeamSpeak(Msg::Import);
    Some(
        from_teamspeak(t, key, s.teamspeak.reading, import)
            .help("The servers you have bookmarked there"),
    )
}

/// How the last import went, or why it didn't work.
pub(in crate::ui) fn note(s: &App, t: &Theme) -> Option<El> {
    let note = match s.teamspeak.note.as_ref()? {
        Ok(done) => labelled(&icons::CHECK, done.clone(), t.good),
        Err(problem) => error_text(t, problem.clone()),
    };
    Some(note.key("servers-note").px(2.0))
}

/// The bookmarks that aren't saved here yet, to pick from.
pub(super) fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(import) = &s.teamspeak.import else {
        return;
    };
    let rows = import.found.iter().enumerate();
    let rows = rows.map(|(index, candidate)| candidate_row(t, index, candidate));
    let picked = import.picked();
    let buttons = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .pt(4.0)
        .child(el().grow(1.0))
        .child(button(
            t,
            "servers-import-cancel",
            "Cancel",
            None,
            Variant::Secondary,
            Some(Message::TeamSpeak(Msg::Cancel)),
        ))
        .child(
            button(
                t,
                "servers-import-confirm",
                match picked {
                    0 => "Import".to_owned(),
                    1 => "Import 1 Server".to_owned(),
                    n => format!("Import {n} Servers"),
                },
                None,
                Variant::Primary,
                (picked > 0).then_some(Message::TeamSpeak(Msg::Confirm)),
            )
            .default_button()
            .autofocus(),
        );
    let saved = (import.saved > 0).then(|| {
        let are = if import.saved == 1 { "is" } else { "are" };
        faint(
            t,
            format!("{} {are} saved here already.", servers(import.saved)),
        )
        .key("servers-import-saved")
    });
    let body = dialog_body()
        .child(scroll_group(t, k, "servers-import-list", rows))
        .children(saved)
        .children(unread_problem(&import.unread).map(|problem| error_text(t, problem)))
        .child(buttons);
    rune_kit::Dialog::new("servers-import", "Import Servers From TeamSpeak")
        .description(
            "Each comes with the identity you use there, but without its password. Nothing in \
             TeamSpeak is changed.",
        )
        .open(true)
        .fit()
        .layer_margin(size::HEADER)
        .width(480.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::TeamSpeak(Msg::Cancel));
        })
        .child(body)
        .build(k, layer);
}

fn candidate_row(t: &Theme, index: usize, candidate: &Candidate) -> El {
    let bookmark = &candidate.bookmark;
    let picked = candidate.picked;
    let ink = if picked { t.text } else { t.muted };
    // The address on a line of its own, so that neither is cut for the other.
    let address = (!bookmark.name.is_empty()).then(|| {
        text(bookmark.address.clone())
            .font(ty::CAPTION)
            .color(t.faint)
            .truncate_fade()
            .a11y_hidden()
    });
    let line = tick_row(
        t,
        format!("servers-import-pick-{index}"),
        format!("Import {}", bookmark.title()),
        Some(picked),
        false,
    );
    let pick = Message::TeamSpeak(Msg::Pick(index, !picked));
    pressed_whole(t, line, pick)
        .min_h(44.0)
        .py(6.0)
        .gap(12.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(bookmark.title().to_owned())
                        .font(ty::BODY)
                        .color(ink)
                        .truncate_fade()
                        .a11y_hidden(),
                )
                .children(address),
        )
}
