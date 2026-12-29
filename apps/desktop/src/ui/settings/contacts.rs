//! Settings > Friends: bringing friends and blocked people over from TeamSpeak 3, and who they
//! are. Whether they are marked at all is a switch on Settings > Extras.

use rune::{Color, El, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::icons;
use super::super::theme::{Theme, radius, size, ty};
use super::super::widgets::{
    Variant, button, dialog_body, error_text, faint, form_row, icon_button, keeps_return, labelled,
    pressed_whole, scroll_group, tick_row,
};
use super::bookmarks::from_teamspeak;
use super::{Fold, Row, Section, item, unfolded};
use crate::contacts::{Candidate, Contact, Standing};
use crate::contacts_app::Msg;
use crate::{App, Message};

/// How many friends, and how many blocked people, show until their list is opened.
const SHOWN: usize = 8;

pub(super) fn sections(s: &App, t: &Theme) -> Vec<Section> {
    let people = s.contacts.listed();
    let mut rows: Vec<Row> = people.is_empty().then(|| nobody(t)).into_iter().collect();
    rows.extend(import_row(s, t));
    let mut sections = Vec::new();
    if !rows.is_empty() {
        let title = "Friends and Blocked People";
        sections.push(Section::boxed("contacts", title, "contacts people", rows).untitled());
    }
    for standing in [Standing::Friend, Standing::Blocked] {
        sections.extend(list(s, t, standing, &people));
    }
    sections
}

/// What the page says before anybody is marked, and how they are.
fn nobody(t: &Theme) -> Row {
    let e = col()
        .key("contacts-empty")
        .w_full()
        .px(size::CARD_PAD)
        .py(12.0)
        .gap(2.0)
        .child(text("Nobody yet").font(ty::BODY).color(t.text))
        .child(faint(
            t,
            "Right-click someone to add them or block them. Blocking also mutes, which you can undo by itself.",
        ));
    item("", "", e)
}

/// Everyone of `people` marked as `standing`, or nothing where that is nobody.
fn list(s: &App, t: &Theme, standing: Standing, people: &[(&String, &Contact)]) -> Option<Section> {
    let people: Vec<_> = people
        .iter()
        .filter(|(_, contact)| contact.standing == standing)
        .collect();
    if people.is_empty() {
        return None;
    }
    // One more person takes no more room than the button that would show them.
    let many = people.len() > SHOWN + 1;
    let folded = many && !unfolded(s, Fold::Contacts(standing));
    let shown = if folded { SHOWN } else { people.len() };
    let mut rows: Vec<Row> = people
        .iter()
        .enumerate()
        .map(|(index, (uid, contact))| Row {
            // Those behind the button are still found by search, which opens the list for them.
            el: (index < shown).then(|| person_row(s, t, uid, contact)),
            fold: Some(Fold::Contacts(standing)),
            // Names can be alike.
            id: Some((*uid).clone()),
            ..item(contact.name.clone(), "friend blocked contact", el())
        })
        .collect();
    if many {
        rows.push(item("", "", more_row(t, standing, people.len() - shown)));
    }
    let (key, title) = match standing {
        Standing::Friend => ("friends", "Friends"),
        Standing::Blocked => ("blocked", "Blocked"),
    };
    Some(Section::boxed(key, title, "contacts people", rows))
}

/// Bringing them over, where there is a TeamSpeak 3 to bring them from, and how that went.
/// TeamSpeak 6 keeps its contacts online, out of reach.
fn import_row(s: &App, t: &Theme) -> Option<Row> {
    crate::contacts::teamspeak3(&s.identities.teamspeak)?;
    let import = from_teamspeak(
        t,
        "import-contacts",
        s.contacts_reading,
        Message::Contacts(Msg::Import),
    )
    .help("From TeamSpeak 3 on this computer, which keeps its own");
    let note = s.contacts_note.as_ref().map(|note| match note {
        Ok(done) => labelled(&icons::CHECK, done.clone(), t.good),
        Err(problem) => error_text(t, problem.clone()),
    });
    let title = "Friends and blocked people";
    Some(item(
        title,
        "ts3 contacts import friends blocked foe",
        col()
            .w_full()
            .child(form_row(t, title, None, import))
            .children(note.map(|note| note.key("contacts-note").px(size::CARD_PAD).pb(12.0))),
    ))
}

/// One person you marked: their name in its colour, and the way to take the mark back.
fn person_row(s: &App, t: &Theme, uid: &str, contact: &Contact) -> El {
    let name = contact.name.clone();
    // Blocking mutes, so only somebody unmuted since says so.
    let heard = contact.standing == Standing::Blocked && !s.user_audio(uid).muted;
    let forget = Some(Message::Contacts(Msg::Forget(uid.to_owned())));
    let key = format!("forget-contact-{uid}");
    let (what, again) = match contact.standing {
        Standing::Friend => (
            format!("Remove {name} from your friends"),
            "Press Again to Remove",
        ),
        Standing::Blocked => (format!("Unblock {name}"), "Press Again to Unblock"),
    };
    let forget = if s
        .contacts_removing
        .as_ref()
        .is_some_and(|(asked, _)| asked == uid)
    {
        button(t, &key, again, None, Variant::Danger, forget)
            .help(what)
            .on_key(keeps_return(true))
    } else {
        icon_button(t, &key, &icons::X, what, Variant::Ghost, forget)
    };
    row()
        .key(format!("contact-{uid}"))
        .w_full()
        .min_h(40.0)
        .px(size::CARD_PAD)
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
        .children(heard.then(|| faint(t, "Not muted")))
        .child(forget.shrink_by(0.0))
}

/// Opens a long list, or folds it again while nobody is `hidden`.
fn more_row(t: &Theme, standing: Standing, hidden: usize) -> El {
    let open = hidden == 0;
    let label = if open {
        "Show Fewer".to_owned()
    } else {
        format!("Show {hidden} More")
    };
    row()
        .key(format!("contacts-more-{}", standing.title()))
        .role("button")
        .label(label.clone())
        .expanded(open)
        .w_full()
        .min_h(40.0)
        .px(size::CARD_PAD)
        .gap(8.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App| {
            let fold = Fold::Contacts(standing);
            if open {
                s.ui.unfolded.remove(&fold);
            } else {
                s.ui.unfolded.insert(fold);
            }
        })
        .child(
            icon(&icons::CHEVRON_DOWN, 14.0)
                .color(t.faint)
                .rotate(if open { std::f32::consts::PI } else { 0.0 })
                .a11y_hidden(),
        )
        .child(text(label).font(ty::BODY).color(t.muted).a11y_hidden())
}

/// What TeamSpeak 3 has, to pick from.
pub(super) fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(import) = &s.contacts_import else {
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
            .default_button()
            .autofocus(),
        );
    let mut body = dialog_body()
        .children((import.found.len() > 1).then(|| everyone_row(t, picked, import.found.len())))
        .child(scroll_group(t, k, "contacts-import-list", rows));
    if !s.contacts.on {
        body = body.child(faint(
            t,
            "This also turns on marking friends and blocked people.",
        ));
    }
    rune_kit::Dialog::new("contacts-import", "Import Friends From TeamSpeak")
        .description("Nothing in TeamSpeak is changed. Pick the people to bring over.")
        .open(true)
        .fit()
        .layer_margin(size::HEADER)
        .width(480.0)
        .on_close(|s: &mut App| {
            let _ = s.update(Message::Contacts(Msg::Cancel));
        })
        .child(body.child(buttons))
        .build(k, layer);
}

/// Ticks or unticks all of them at once, over the list and in line with its boxes.
fn everyone_row(t: &Theme, picked: usize, all: usize) -> El {
    let on = match picked {
        0 => Some(false),
        n => (n == all).then_some(true),
    };
    let label = format!("All {all} people");
    let line = tick_row(t, "contacts-import-all".into(), label.clone(), on, false);
    let pick = Message::Contacts(Msg::PickAll(on != Some(true)));
    pressed_whole(t, line, pick)
        .h(size::CONTROL)
        .shrink_by(0.0)
        .gap(12.0)
        .radius(radius::CONTROL)
        .child(text(label).font(ty::BODY).color(t.muted).a11y_hidden())
}

fn candidate_row(t: &Theme, index: usize, candidate: &Candidate) -> El {
    let found = &candidate.found;
    let picked = candidate.picked;
    let (what, ink): (&str, Color) = match (candidate.here, found.standing) {
        (Some(Standing::Friend), _) => ("Blocked in TeamSpeak, friend here", t.fair),
        (Some(Standing::Blocked), _) => ("Friend in TeamSpeak, blocked here", t.fair),
        (None, Standing::Blocked) if !found.muted => ("Blocked · Not muted", t.muted),
        (None, standing) => (standing.title(), t.muted),
    };
    let line = tick_row(
        t,
        format!("contacts-import-pick-{index}"),
        format!("Import {}, {what}", found.name),
        Some(picked),
        false,
    );
    let pick = Message::Contacts(Msg::Pick(index, !picked));
    pressed_whole(t, line, pick)
        .min_h(40.0)
        .gap(12.0)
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
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(text(what).font(ty::CAPTION).color(ink).a11y_hidden())
}
