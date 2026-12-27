//! Settings > Permissions, where the system asks for more than the microphone. Setup shows it too.

use rune::{El, col, icon, row, text};

use super::super::icons;
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{Variant, button, form_row, group, group_note, icon_button, pulse};
use super::{Row, Section, item};
use crate::permissions::{self, Status};
use crate::{App, Message};

/// The permission rows for setup, whose step title already says Permissions.
pub fn permissions(s: &App, t: &Theme) -> El {
    let section = section(s, t);
    col()
        .key(section.key)
        .w_full()
        .gap(8.0)
        .child(group(t, section.rows.into_iter().filter_map(|row| row.el)))
        .children(section.note)
}

pub(super) fn section(s: &App, t: &Theme) -> Section {
    let rows = permissions::Kind::ALL
        .map(|kind| permission_row(s, t, kind, kind.title(), kind.detail()))
        .into();
    let section = Section::boxed("permissions", "Permissions", "privacy access", rows).untitled();
    let asks = |status: &Status| matches!(status, Status::NotDetermined | Status::Unknown);
    // Only what stands in the way, or comes as a surprise, needs a note.
    if !s.idle() && s.permissions.status.iter().any(asks) {
        section.note(group_note(
            t,
            "Disconnect or stop the microphone test, and Flexspeak can ask for access.",
        ))
    } else if cfg!(target_os = "macos") {
        section.note(group_note(
            t,
            "macOS may ask you to reopen Flexspeak after allowing screen recording.",
        ))
    } else {
        section
    }
}

/// What the system says about one thing Flexspeak wants to use, and the way to be let in.
pub(super) fn permission_row(
    s: &App,
    t: &Theme,
    kind: permissions::Kind,
    title: &str,
    detail: &str,
) -> Row {
    let free = s.permissions.pending.is_none();
    let status = s.permissions.status[kind.index()];
    let detail = match &s.permissions.messages[kind.index()] {
        Some(message) => format!("{detail} {message}"),
        None => detail.to_owned(),
    };
    let mut controls = row().gap(size::GAP).center_y();
    if s.permissions.pending == Some(kind) {
        controls = controls.child(pulse(t.accent));
    }
    controls = controls.child(status_pill(t, status));
    // Once denied, the OS won't ask again: the switch lives in its privacy settings, which can
    // be opened at any time. It asks only while no server or test uses the microphone.
    controls = controls.children(match status {
        Status::NotDetermined | Status::Unknown => Some(button(
            t,
            "request",
            "Give Access",
            None,
            Variant::Secondary,
            (free && s.idle()).then_some(Message::RequestPermission(kind)),
        )),
        Status::Denied => Some(button(
            t,
            "request",
            "Give Access",
            None,
            Variant::Secondary,
            free.then_some(Message::OpenPermissionSettings(kind)),
        )),
        Status::Granted if cfg!(any(target_os = "macos", windows)) => Some(icon_button(
            t,
            "os-settings",
            &icons::SETTINGS,
            "Open system settings",
            Variant::Secondary,
            free.then_some(Message::OpenPermissionSettings(kind)),
        )),
        Status::Granted | Status::NotRequired => None,
    });
    item(
        title,
        format!("{title} {detail} {} access privacy", status.label()),
        form_row(t, title, Some(detail.as_str()), controls)
            .key(format!("permission-{}", kind.index())),
    )
}

/// The system's current answer as an icon and a word in its colour, so the row reads at a glance.
fn status_pill(t: &Theme, status: Status) -> El {
    let (glyph, color) = match status {
        Status::Granted => (&icons::CHECK, t.good),
        Status::Denied => (&icons::CLOSE, t.poor),
        Status::NotDetermined => (&icons::LOCK, t.fair),
        Status::NotRequired => (&icons::CHECK, t.muted),
        Status::Unknown => (&icons::LOCK, t.faint),
    };
    row()
        .h(22.0)
        .gap(5.0)
        .center_y()
        .label(status.label())
        .child(icon(glyph, 12.0).color(color).a11y_hidden())
        .child(
            text(status.label())
                .font(ty::LABEL)
                .color(color)
                .a11y_hidden(),
        )
}
