//! The update notice in the window's top-right corner and the Updates group in Settings.

use std::f32::consts::{FRAC_PI_2, TAU};

use rune::{El, LineCap, Shape, Transition, canvas, col, el, icon, row, text};
use rune_kit::Kit;

use super::icons;
use super::monster::words::day;
use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{Variant, button, divider, faint, form_row, pulse};
use crate::changelog::{self, Entry};
use crate::updater::{Event, Notes, Phase, Progress, Retry};
use crate::usage::format_bytes;
use crate::{App, Message};

fn send(event: Event) -> Option<Message> {
    Some(Message::Updater(event))
}

/// A ring that fills clockwise from twelve o'clock, with the percentage inside.
pub fn ring(t: &Theme, key: &str, progress: &Progress, diameter: f32, label: bool) -> El {
    let stroke = if diameter >= 30.0 { 3.0 } else { 2.5 };
    let centre = diameter / 2.0;
    let r = centre - stroke / 2.0 - 0.5;
    let point = |angle: f32| [centre + r * angle.cos(), centre + r * angle.sin()];
    let track: Vec<_> = (0..72).map(|i| point(i as f32 / 72.0 * TAU)).collect();
    let mut shape =
        Shape::new().stroke_with(track, true, stroke, LineCap::Butt, t.text.alpha(0.12));
    let fraction = progress.fraction();
    // Without a known size, a quarter arc says "working" without claiming an amount.
    let sweep = fraction.unwrap_or(0.25);
    if sweep > 0.0 {
        let steps = ((72.0 * sweep).ceil() as usize).max(2);
        let arc: Vec<_> = (0..=steps)
            .map(|i| point(-FRAC_PI_2 + sweep * TAU * i as f32 / steps as f32))
            .collect();
        shape = shape.stroke(arc, stroke, t.accent);
    }
    let mut e = el()
        .key(key.to_owned())
        .role("progressbar")
        .label("Update download")
        .size(diameter, diameter)
        .center()
        .child(
            canvas(shape)
                .size(diameter, diameter)
                .absolute(0.0, 0.0)
                .a11y_hidden(),
        );
    if let Some(fraction) = fraction {
        e = e
            .range_value(f64::from(fraction), 0.0, 1.0)
            .a11y_value(format!("{}%", (fraction * 100.0).round()));
        if label {
            e = e.child(
                text(format!("{}", (fraction * 100.0).floor()))
                    .font(ty::NUMERIC)
                    .color(t.text)
                    .a11y_hidden(),
            );
        }
    }
    e
}

fn amount(progress: &Progress) -> String {
    match progress.total {
        Some(total) => format!(
            "{} of {}",
            format_bytes(progress.received as f64),
            format_bytes(total as f64)
        ),
        None => format_bytes(progress.received as f64),
    }
}

fn speed(progress: &Progress) -> String {
    match progress.bytes_per_second {
        Some(rate) => format!("{}/s", format_bytes(rate)),
        None => "Starting…".into(),
    }
}

fn shorten(detail: &str) -> String {
    const LIMIT: usize = 180;
    if detail.chars().count() <= LIMIT {
        detail.to_owned()
    } else {
        let cut: String = detail.chars().take(LIMIT).collect();
        format!("{}…", cut.trim_end())
    }
}

/// How tall the notice's list of what's new gets before it scrolls.
const NOTES_HEIGHT: f32 = 260.0;

/// What a release brings, under New, Fixed and Changed.
fn whats_new(t: &Theme, notes: &Notes) -> El {
    let sections = [
        ("New", t.accent, &notes.new),
        ("Fixed", t.good, &notes.fixed),
        ("Changed", t.fair, &notes.changed),
    ];
    let mut list = col().key("update-notes").w_full().gap(10.0);
    for (name, tint, items) in sections {
        if items.is_empty() {
            continue;
        }
        let mut section = col()
            .key(name)
            .w_full()
            .gap(3.0)
            .child(text(name).font(ty::SMALL).color(tint));
        for item in items {
            section = section.child(
                text(format!("• {item}"))
                    .font(ty::SMALL)
                    .color(t.text)
                    .wrap()
                    .w_full(),
            );
        }
        list = list.child(section);
    }
    list
}

/// Opens and folds what's new in the notice.
fn notes_toggle(t: &Theme, open: bool) -> El {
    row()
        .key("update-whats-new")
        .role("button")
        .label("What's new")
        .expanded(open)
        .h(size::CONTROL)
        // Its words start under the badge's edge, as the card's other lines keep to theirs.
        .ml(-8.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(|s: &mut App| s.ui.update_notes = !s.ui.update_notes)
        .child(
            text("What's New")
                .font(ty::LABEL)
                .color(t.muted)
                .a11y_hidden(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 11.0)
                .color(t.faint)
                .rotate(if open { std::f32::consts::PI } else { 0.0 })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
}

/// What Restart says it does, since it asks nothing first.
fn what_restarting_does(s: &App) -> String {
    let back = if s.shares_go_on() {
        "Reopens Flexspeak, rejoins your servers and shares again what you share now"
    } else {
        "Reopens Flexspeak and rejoins your servers"
    };
    // A file on its way doesn't go on afterwards.
    super::modals::files_on_their_way(s.cut_off(None))
        .fold(back.to_owned(), |said, files| format!("{said}\n{files}"))
}

/// The floating notice, while there's an update to act on and it hasn't been dismissed. It keeps
/// its size under the pointer: what's new opens with a press, on the far side of the buttons
/// from the card's fixed edge, so the buttons stay where they are.
pub fn notice(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let u = &s.updater;
    if s.onboarding.is_some() || !u.notice_visible() {
        return None;
    }
    let release = u.release.as_ref()?;
    let version = format!("Flexspeak {}", release.build.label());
    let has_notes = matches!(
        u.phase,
        Phase::Available | Phase::Downloading(_) | Phase::Ready
    ) && !release.notes.is_empty();
    let badged = |glyph, tint, title: &'static str, detail: String| {
        let close = send(Event::Dismiss);
        let top = super::notices::top(t, glyph, tint, title, detail, "dismiss-update", close);
        (title, top)
    };
    let (title, top) = match &u.phase {
        Phase::Idle => return None,
        Phase::Available => badged(&icons::DOWNLOAD, t.accent, "Update available", version),
        // The ring stands where the other cards have their badge, a little larger than it.
        Phase::Downloading(progress) => {
            let title = "Downloading update";
            let ring = ring(t, "update-ring", progress, 36.0, true);
            let ring = ring.mt(-2.0).mb(-2.0).ml(-2.0).mr(-2.0);
            let detail = format!("{} · {}", amount(progress), speed(progress));
            let top = super::notices::heading(t, ring, title, detail).child(
                super::notices::close_button(t, "dismiss-update", send(Event::Dismiss)),
            );
            (title, top)
        }
        Phase::Ready => badged(&icons::ROTATE_CW, t.good, "Update ready", version),
        // Nothing can be put off any more, so there is nothing to press.
        Phase::Installing => {
            let title = "Installing update…";
            let detail = "Flexspeak reopens in a moment.".to_owned();
            let busy = super::notices::busy_badge(t);
            (title, super::notices::heading(t, busy, title, detail))
        }
        Phase::Installed => badged(
            &icons::CHECK,
            t.good,
            "Update installed",
            "Flexspeak can't reopen itself. Quit it, then open it again.".into(),
        ),
        Phase::Failed { retry, detail } => badged(
            &icons::TRIANGLE_ALERT,
            t.poor,
            match retry {
                Retry::Download => "Couldn't download the update",
                Retry::Install => "Couldn't install the update",
            },
            shorten(detail),
        ),
    };
    let open = has_notes && s.ui.update_notes;
    let in_settings = s.settings_page.is_some();
    // What it offers is never the window's default button: Return in a search field, or with
    // nothing focused, must not restart the app.
    let actions = |action: El| {
        row()
            .key("update-actions")
            .w_full()
            .gap(size::GAP)
            .children(has_notes.then(|| notes_toggle(t, open)))
            .child(el().grow(1.0))
            .child(action)
    };
    let footer = Some(match &u.phase {
        Phase::Idle | Phase::Installing => None,
        Phase::Available => Some(button(
            t,
            "download-update",
            "Download",
            Some(&icons::DOWNLOAD),
            Variant::Primary,
            send(Event::Download),
        )),
        Phase::Downloading(_) => Some(button(
            t,
            "cancel-update",
            "Cancel",
            None,
            Variant::Ghost,
            send(Event::Cancel),
        )),
        Phase::Ready => Some(
            button(
                t,
                "restart-update",
                "Restart",
                Some(&icons::ROTATE_CW),
                Variant::Primary,
                send(Event::Restart),
            )
            .help(what_restarting_does(s)),
        ),
        Phase::Installed => Some(button(
            t,
            "quit-for-update",
            "Quit",
            None,
            Variant::Primary,
            send(Event::Quit),
        )),
        Phase::Failed { retry, .. } => Some(button(
            t,
            "retry-update",
            "Retry",
            Some(&icons::REFRESH),
            Variant::Primary,
            send(match retry {
                Retry::Download => Event::Download,
                Retry::Install => Event::Restart,
            }),
        )),
    })
    .flatten()
    .map(actions);
    let notes = open.then(|| {
        col()
            .key("update-notes-pane")
            .w_full()
            .transition(Transition::opacity().springs(motion::PROMPT))
            .child(
                k.scroll_bar(
                    col()
                        .key("update-notes-scroll")
                        .w_full()
                        .max_h(NOTES_HEIGHT)
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(12.0)
                        .child(whats_new(t, &release.notes)),
                ),
            )
    });
    let card = super::notices::card(t, "update-notice", title).child(top);
    // Under the title bar the card hangs from its top edge, over Settings it stands on its foot.
    Some(if in_settings {
        card.children(notes).children(footer)
    } else {
        card.children(footer)
            .children(open.then(|| divider(t)))
            .children(notes)
    })
}

/// This build, what is known of the next one, and what can be done about it, for Settings.
pub fn status_row(s: &App, t: &Theme) -> El {
    let u = &s.updater;
    let version = match &u.running {
        Some(build) => format!("Flexspeak {}", build.label()),
        None => format!("Flexspeak {} · development", env!("CARGO_PKG_VERSION")),
    };
    let next = u.release.as_ref().map(|release| release.build.label());
    let next = next.as_deref().unwrap_or("A newer build");
    let status = if let Some(reason) = u.unsupported() {
        reason.to_owned()
    } else {
        match &u.phase {
            Phase::Available => format!("{next} is available."),
            Phase::Downloading(progress) => {
                format!(
                    "Downloading {next} · {} · {}",
                    amount(progress),
                    speed(progress)
                )
            }
            Phase::Ready => {
                format!("{next} is ready.")
            }
            Phase::Installing => format!("Installing {next}…"),
            Phase::Installed => {
                format!("{next} is installed. Quit Flexspeak, then open it again.")
            }
            Phase::Failed { detail, .. } => shorten(detail),
            Phase::Idle if u.checking => "Checking for updates…".into(),
            Phase::Idle => match &u.check_error {
                Some(error) => format!("Couldn't check for updates. {}", shorten(error)),
                None if u.up_to_date => "Up to date.".into(),
                None => "New builds show up here as soon as they're out.".into(),
            },
        }
    };
    let mut controls = row().gap(size::GAP).center_y().flex_wrap();
    let action = match &u.phase {
        Phase::Available => Some(button(
            t,
            "settings-download",
            "Download",
            Some(&icons::DOWNLOAD),
            Variant::Primary,
            send(Event::Download),
        )),
        Phase::Downloading(progress) => Some(
            row()
                .gap(size::GAP)
                .center_y()
                .child(ring(t, "settings-ring", progress, 24.0, false))
                .child(button(
                    t,
                    "settings-cancel-download",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    send(Event::Cancel),
                )),
        ),
        Phase::Ready => Some(
            button(
                t,
                "settings-restart",
                "Restart",
                Some(&icons::ROTATE_CW),
                Variant::Primary,
                send(Event::Restart),
            )
            .help(what_restarting_does(s)),
        ),
        Phase::Installed => Some(button(
            t,
            "settings-quit-for-update",
            "Quit",
            None,
            Variant::Primary,
            send(Event::Quit),
        )),
        Phase::Failed { retry, .. } => Some(button(
            t,
            "settings-retry",
            "Retry",
            Some(&icons::REFRESH),
            Variant::Secondary,
            send(match retry {
                Retry::Download => Event::Download,
                Retry::Install => Event::Restart,
            }),
        )),
        Phase::Idle | Phase::Installing => None,
    };
    if u.checking {
        controls = controls.child(pulse(t.accent));
    }
    let can_check = u.unsupported().is_none()
        && !u.checking
        && !matches!(u.phase, Phase::Installing | Phase::Installed);
    // While one is on its way there is nothing to look for.
    if !matches!(u.phase, Phase::Downloading(_)) {
        controls = controls.child(button(
            t,
            "check-updates",
            "Check Now",
            None,
            Variant::Secondary,
            can_check.then_some(Message::Updater(Event::Check)),
        ));
    }
    if let Some(action) = action {
        controls = controls.child(action);
    }
    form_row(t, version, Some(status.as_str()), controls).key("update-status")
}

/// One release in the changelog: its build, its date and everything it changed.
fn release(t: &Theme, entry: &Entry) -> El {
    col()
        .key(format!("build-{}", entry.build.number))
        .w_full()
        .padding(size::CARD_PAD)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(size::GAP)
                .center_y()
                .child(
                    text(entry.build.label())
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .grow(1.0),
                )
                .child(faint(t, released(entry.date))),
        )
        .child(whats_new(t, &entry.notes))
}

/// The day of a release as the app writes one everywhere, from the `2026-01-31` in the changelog.
fn released(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_or_else(
        |_| date.to_owned(),
        |date| day(date, chrono::Local::now().date_naive()),
    )
}

/// The row that shows or hides every release before the latest.
fn earlier_toggle(t: &Theme, count: usize, open: bool) -> El {
    row()
        .key("changelog-earlier")
        .role("button")
        .label("Earlier versions")
        .expanded(open)
        .w_full()
        .h(size::CONTROL + 12.0)
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(|s: &mut App| s.ui.changelog_open = !s.ui.changelog_open)
        .child(
            text("Earlier versions")
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .a11y_hidden(),
        )
        .child(faint(t, count.to_string()).a11y_hidden())
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .rotate(if open { FRAC_PI_2 } else { 0.0 })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
}

/// A downloaded update's notes, then the latest release, then a row that opens the rest back
/// to the first build.
pub fn changelog(s: &App, t: &Theme) -> Vec<El> {
    let Some((latest, earlier)) = changelog::entries().split_first() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    // What restarting brings, ahead of what this build already has.
    if let Some(pending) = s
        .updater
        .release
        .as_ref()
        .filter(|pending| matches!(s.updater.phase, Phase::Ready) && !pending.notes.is_empty())
    {
        rows.push(release(
            t,
            &Entry {
                build: pending.build,
                date: "Ready to install",
                notes: (*pending.notes).clone(),
            },
        ));
    }
    rows.push(release(t, latest));
    if !earlier.is_empty() {
        rows.push(earlier_toggle(t, earlier.len(), s.ui.changelog_open));
    }
    if s.ui.changelog_open {
        rows.extend(earlier.iter().map(|entry| release(t, entry)));
    }
    rows
}
