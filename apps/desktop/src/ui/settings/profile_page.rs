//! Settings > Profile: who you are. What you are called, your Flexspeak account, and the
//! identities servers know you by.

use rune::{El, col, icon, row, text};
use rune_kit::Kit;

use super::super::icons;
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{Variant, button, error_text, field, form_row, labelled};
use super::{Row, Section, account_page, control_width, item};
use crate::{App, Message, identities};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    // A build that knows no backend has no accounts, and nothing to say about them.
    let online = s.monster.online();
    let mut sections: Vec<Section> = account_page::sync(s, t).into_iter().collect();
    sections.push(you(s, t, k));
    if online {
        sections.push(account_page::account(s, t, k));
    }
    sections.push(teamspeak(s, t));
    if online {
        sections.push(account_page::privacy(s, t, k));
    }
    sections
}

/// What you are called.
fn you(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut control = col().w(control_width(s)).gap(4.0).child(field(
        k,
        &s.ui.nickname,
        |s| &mut s.ui.nickname,
        "Nickname",
        Some(Message::Nickname as fn(String) -> Message),
        Some(Message::CommitNickname),
    ));
    if let Some(error) = &s.nickname_error {
        control = control.child(error_text(t, error.clone()).key("nickname-error"));
    }
    // Changing it here does nothing on a server that has one of its own.
    let own: Vec<_> = s
        .servers
        .iter()
        .filter(|server| server.own_nickname().is_some())
        .collect();
    let elsewhere = match own[..] {
        [] => None,
        [server] => Some(format!("{} has its own.", server.title())),
        _ => Some(format!("{} servers have their own.", own.len())),
    };
    let nickname = item(
        "Nickname",
        "nickname name username called",
        form_row(t, "Nickname", elsewhere.as_deref(), control),
    );
    Section::boxed("you", "You", "profile", vec![nickname]).untitled()
}

/// The identities brought over from TeamSpeak, and the ways to bring one over.
fn teamspeak(s: &App, t: &Theme) -> Section {
    let importing = s.identities.importing;
    let here = !s.identities.teamspeak.is_empty();
    let import = here.then(|| {
        button(
            t,
            "import-identities",
            if importing {
                "Reading TeamSpeak…"
            } else {
                "Import"
            },
            Some(&icons::DOWNLOAD),
            Variant::Secondary,
            (!importing).then_some(Message::ImportIdentities),
        )
        .help("From TeamSpeak on this computer, which keeps its own")
    });
    let file = button(
        t,
        "import-identity-file",
        "From a File…",
        None,
        Variant::Secondary,
        (!importing).then_some(Message::PickIdentityFiles),
    )
    .help("A file TeamSpeak 3 exported in Tools, Identities");
    let name = "Bring over from TeamSpeak";
    let mut rows = vec![item(
        name,
        "teamspeak identities identity import export file ini groups permissions rights rank uid \
         unique id key old",
        col()
            .w_full()
            .child(form_row(
                t,
                name,
                Some(
                    "Your groups and permissions on a server belong to an identity. Edit a server \
                     to choose the one it knows you by.",
                ),
                row().gap(size::GAP).children(import).child(file),
            ))
            .children(
                identity_note(s, t)
                    .map(|note| note.key("identities-note").px(size::CARD_PAD).pb(12.0)),
            ),
    )];
    let names = identities::names(&s.identities.kept);
    rows.extend(
        s.identities
            .kept
            .iter()
            .zip(names)
            .map(|(kept, name)| identity_row(s, t, kept, name)),
    );
    Section::boxed(
        "identities",
        "TeamSpeak Identities",
        "identity permissions groups",
        rows,
    )
}

/// How the last import or removal went.
pub(super) fn identity_note(s: &App, t: &Theme) -> Option<El> {
    Some(match s.identities.note.as_ref()? {
        Ok(done) => labelled(&icons::CHECK, done.clone(), t.good),
        Err(problem) => error_text(t, problem.clone()),
    })
}

/// One identity brought over from TeamSpeak: its name, the servers it is used on, its uid, and
/// the way to remove it.
fn identity_row(s: &App, t: &Theme, kept: &identities::Kept, name: String) -> Row {
    let used = s.servers_with_identity(&kept.id);
    let armed = s.identities.removing.as_ref() == Some(&kept.id);
    let line = |words: String| text(words).font(ty::CAPTION).color(t.faint).truncate_fade();
    let e = row()
        .key(format!("identity-{}", kept.id))
        .w_full()
        .min_h(52.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(icon(&icons::KEY_ROUND, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name.clone())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .truncate_fade(),
                )
                .child(line(if used.is_empty() {
                    "Not used yet".to_owned()
                } else {
                    format!("Used on {}", used.join(", "))
                }))
                .child(line(kept.uid.clone()).help(format!(
                    "Unique ID on TeamSpeak 3 servers. Security level {}.",
                    kept.level
                ))),
        )
        .child(
            button(
                t,
                &format!("remove-identity-{}", kept.id),
                if armed {
                    "Press Again to Remove"
                } else {
                    "Remove"
                },
                Some(&icons::TRASH),
                if armed {
                    Variant::Danger
                } else {
                    Variant::Ghost
                },
                used.is_empty()
                    .then(|| Message::RemoveIdentity(kept.id.clone())),
            )
            .help(if used.is_empty() {
                format!("Removes {name} from Flexspeak only")
            } else {
                "Choose another identity for its servers first".to_owned()
            }),
        );
    item(&name, "teamspeak identity remove", e)
}
