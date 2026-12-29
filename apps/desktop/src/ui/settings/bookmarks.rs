//! Bringing over the servers TeamSpeak has bookmarked, where there is a TeamSpeak on this
//! computer: from Settings > Servers, and from the dialog that adds one.

use rune::{El, col, el, row, text};
use rune_kit::{Checkbox, Kit};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{
    Variant, button, dialog_body, error_text, faint, labelled, scroll_group,
};
use crate::teamspeak_app::{Candidate, Msg, servers, unread_problem};
use crate::{App, Message};

/// What search calls it.
pub(super) const IMPORT: &str = "Import servers from TeamSpeak";

/// The button that does, wherever servers are added.
pub(in crate::ui) fn import_button(s: &App, t: &Theme, key: &str) -> Option<El> {
    if s.identities.teamspeak.is_empty() {
        return None;
    }
    let reading = s.teamspeak.reading;
    Some(
        button(
            t,
            key,
            if reading {
                "Reading TeamSpeak…"
            } else {
                "Import From TeamSpeak…"
            },
            Some(&icons::DOWNLOAD),
            Variant::Secondary,
            (!reading).then_some(Message::TeamSpeak(Msg::Import)),
        )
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
    let rows = rows.map(|(index, candidate)| candidate_row(t, k, index, candidate));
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
            .default_button(),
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

fn candidate_row(t: &Theme, k: &Kit, index: usize, candidate: &Candidate) -> El {
    let bookmark = &candidate.bookmark;
    let picked = candidate.picked;
    let ink = if picked { t.text } else { t.muted };
    // The address on a line of its own, so that neither is cut for the other.
    let address = (!bookmark.name.is_empty()).then(|| {
        text(bookmark.address.clone())
            .font(ty::CAPTION)
            .color(t.faint)
            .truncate_fade()
    });
    row()
        .key(format!("servers-import-{index}"))
        .w_full()
        .min_h(44.0)
        .px(size::CARD_PAD)
        .py(6.0)
        .gap(12.0)
        .center_y()
        .child(
            Checkbox::new(picked)
                .label(format!("Import {}", bookmark.title()))
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    dispatch(s, tx, Message::TeamSpeak(Msg::Pick(index, !picked)));
                })
                .build(k)
                .key(format!("servers-import-pick-{index}")),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(bookmark.title().to_owned())
                        .font(ty::BODY)
                        .color(ink)
                        .truncate_fade(),
                )
                .children(address),
        )
}
