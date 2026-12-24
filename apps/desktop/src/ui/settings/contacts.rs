//! Settings > Server > Friends and Blocked People: whether they are marked, bringing them over
//! from TeamSpeak 3 and who they are.

use rune::{Color, El, col, el, icon, row, text};
use rune_kit::{Checkbox, Kit};

use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{Variant, button, error_text, faint, form_row, icon_button, labelled};
use super::super::{dispatch, icons};
use super::{Row, Section, item, switch};
use crate::contacts::{Candidate, Contact, Standing};
use crate::contacts_app::Msg;
use crate::{App, Message};

/// How many people the list shows until it is opened to all of them.
const SHOWN: usize = 6;

pub(super) fn section(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows = vec![
        item(
            "Mark friends and blocked people",
            "mark friends blocked people foe contacts colour color green red names mute block enable",
            form_row(
                t,
                "Mark friends and blocked people",
                Some(
                    "Friends' names are green and blocked people's red, each with sounds of their \
                     own. Right-click someone to mark them. Blocking also mutes them, which you \
                     can undo by itself.",
                ),
                switch(
                    "contacts",
                    "Mark friends and blocked people",
                    s.contacts.on,
                    true,
                    k,
                    |_, on| Message::Contacts(Msg::On(on)),
                ),
            ),
        ),
        import_row(s, t),
    ];
    if s.contacts.on {
        let people = s.contacts.listed();
        // One more person takes no more room than the button that would show them.
        let hidden = if s.ui.all_contacts || people.len() <= SHOWN + 1 {
            0
        } else {
            people.len() - SHOWN
        };
        let shown = people.len() - hidden;
        rows.extend(
            people[..shown]
                .iter()
                .map(|(uid, contact)| person_row(s, t, uid, contact)),
        );
        if hidden > 0 {
            rows.push(item("", "", more_row(t, hidden)));
        }
    }
    Section::boxed(
        "contacts",
        "Friends and Blocked People",
        "friends blocked contacts people",
        rows,
    )
}

fn import_row(s: &App, t: &Theme) -> Row {
    let here = crate::contacts::teamspeak3(&s.identities.teamspeak).is_some();
    let import = button(
        t,
        "import-contacts",
        if s.contacts_reading {
            "Reading…"
        } else {
            "Import From TeamSpeak 3"
        },
        Some(&icons::DOWNLOAD),
        Variant::Secondary,
        (here && !s.contacts_reading).then_some(Message::Contacts(Msg::Import)),
    )
    .help(if here {
        "You pick who to bring over. TeamSpeak keeps its own."
    } else {
        "TeamSpeak 3 has no settings on this computer. TeamSpeak 6 keeps its contacts online, \
         out of reach."
    });
    let note = s.contacts_note.as_ref().map(|note| match note {
        Ok(done) => labelled(&icons::CHECK, done.clone(), t.good),
        Err(problem) => error_text(t, problem.clone()),
    });
    item(
        "TeamSpeak contacts",
        "teamspeak ts3 contacts import friends blocked foe",
        col()
            .w_full()
            .child(form_row(
                t,
                "TeamSpeak contacts",
                Some("Brings over the friends and blocked people you have in TeamSpeak 3."),
                import,
            ))
            .children(note.map(|note| note.key("contacts-note").px(size::CARD_PAD).pb(12.0))),
    )
}

/// One person you marked: their name in its colour, what they are, and the way to take it back.
fn person_row(s: &App, t: &Theme, uid: &str, contact: &Contact) -> Row {
    let name = contact.name.clone();
    let muted = s.user_audio(uid).muted;
    let what = match contact.standing {
        Standing::Blocked if muted => "Blocked · Muted".to_owned(),
        standing => standing.title().to_owned(),
    };
    let e = row()
        .key(format!("contact-{uid}"))
        .w_full()
        .min_h(40.0)
        .pl(size::CARD_PAD)
        .pr(size::CARD_PAD)
        .gap(12.0)
        .center_y()
        .child(
            text(name.clone())
                .font(ty::BODY)
                .color(t.name_ink(Some(contact.standing), t.text))
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(faint(t, what))
        .child(icon_button(
            t,
            &format!("forget-contact-{uid}"),
            &icons::X,
            match contact.standing {
                Standing::Friend => format!("Remove {name} from your friends"),
                Standing::Blocked => format!("Unblock {name}"),
            },
            Variant::Ghost,
            Some(Message::Contacts(Msg::Forget(uid.to_owned()))),
        ));
    Row {
        // Names can be alike.
        id: Some(uid.to_owned()),
        ..item(name, "friend blocked contact", e)
    }
}

fn more_row(t: &Theme, hidden: usize) -> El {
    row()
        .key("contacts-more")
        .role("button")
        .label(format!("Show {hidden} more"))
        .w_full()
        .min_h(40.0)
        .px(size::CARD_PAD)
        .gap(8.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(|s: &mut App| s.ui.all_contacts = true)
        .child(
            icon(&icons::CHEVRON_DOWN, 14.0)
                .color(t.faint)
                .a11y_hidden(),
        )
        .child(
            text(format!("Show {hidden} more"))
                .font(ty::BODY)
                .color(t.muted)
                .a11y_hidden(),
        )
}

/// What TeamSpeak 3 has, to pick from.
pub(super) fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(import) = &s.contacts_import else {
        return;
    };
    let mut card = col()
        .key("contacts-import-list")
        .w_full()
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline);
    for (index, candidate) in import.found.iter().enumerate() {
        if index > 0 {
            card = card.child(el().w_full().h(1.0).fill(t.hairline).a11y_hidden());
        }
        card = card.child(candidate_row(t, k, index, candidate));
    }
    let picked = import.picked();
    let buttons = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .pt(4.0)
        .child(el().grow(1.0))
        .child(button(
            t,
            "contacts-import-cancel",
            "Cancel",
            None,
            Variant::Secondary,
            Some(Message::Contacts(Msg::Cancel)),
        ))
        .child(
            button(
                t,
                "contacts-import-confirm",
                match picked {
                    0 => "Import".to_owned(),
                    1 => "Import 1 Person".to_owned(),
                    n => format!("Import {n} People"),
                },
                None,
                Variant::Primary,
                (picked > 0).then_some(Message::Contacts(Msg::Confirm)),
            )
            .default_button(),
        );
    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0).child(card);
    if !s.contacts.on {
        body = body.child(faint(
            t,
            "This also turns on marking friends and blocked people.",
        ));
    }
    rune_kit::Dialog::new("contacts-import", "Import from TeamSpeak 3")
        .description("Nothing in TeamSpeak is changed. Pick the people to bring over.")
        .open(true)
        .fit()
        .width(480.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::Contacts(Msg::Cancel));
        })
        .child(body.child(buttons))
        .build(k, layer);
}

fn candidate_row(t: &Theme, k: &Kit, index: usize, candidate: &Candidate) -> El {
    let found = &candidate.found;
    let picked = candidate.picked;
    let (what, ink): (String, Color) = match (candidate.here, found.standing) {
        (Some(here), _) => (format!("{} here", here.title()), t.fair),
        (None, Standing::Blocked) if found.muted => ("Blocked · Muted".into(), t.muted),
        (None, standing) => (standing.title().into(), t.muted),
    };
    row()
        .key(format!("contacts-import-{index}"))
        .w_full()
        .min_h(40.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .child(
            Checkbox::new(picked)
                .label(format!("Import {}, {what}", found.name))
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    dispatch(s, tx, Message::Contacts(Msg::Pick(index, !picked)));
                })
                .build(k)
                .key(format!("contacts-import-pick-{index}")),
        )
        .child(
            text(found.name.clone())
                .font(ty::BODY)
                .color(if picked {
                    t.name_ink(Some(found.standing), t.text)
                } else {
                    t.muted
                })
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(text(what).font(ty::CAPTION).color(ink))
}
