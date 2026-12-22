//! The update notice in the window's top-right corner and the Updates group in Settings.

use std::f32::consts::{FRAC_PI_2, TAU};

use rune::{Color, El, LineCap, Shape, Transition, canvas, col, el, icon, row, text};
use rune_kit::{Kit, Switch};

use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{Variant, button, divider, faint, form_row, group, pulse};
use super::{dispatch, icons};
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
        Shape::new().stroke_with(track, true, stroke, LineCap::Butt, Color::WHITE.alpha(0.10));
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
    let (glyph, tint, title, detail) = match &u.phase {
        Phase::Idle => return None,
        Phase::Available | Phase::Downloading(_) => {
            (&icons::DOWNLOAD, t.accent, "New update available", version)
        }
        Phase::Ready => (
            &icons::ROTATE_CW,
            t.good,
            "Update Ready",
            format!("{version} is verified. Restart to install it and rejoin your servers."),
        ),
        Phase::Installing => (
            &icons::ROTATE_CW,
            t.accent,
            "Installing update…",
            "Flexspeak reopens in a moment.".into(),
        ),
        Phase::Failed { retry, detail } => (
            &icons::TRIANGLE_ALERT,
            t.poor,
            match retry {
                Retry::Download => "Update download failed",
                Retry::Install => "Update could not be installed",
            },
            shorten(detail),
        ),
    };
    let top = super::notices::top(
        t,
        glyph,
        tint,
        title,
        detail,
        "dismiss-update",
        send(Event::Dismiss),
    );
    let later = || {
        button(
            t,
            "later",
            "Later",
            None,
            Variant::Ghost,
            send(Event::Dismiss),
        )
    };
    let open = has_notes && s.ui.update_notes;
    let whats_new_toggle = || has_notes.then(|| notes_toggle(t, open));
    let in_settings = s.settings_page.is_some();
    let actions = |primary: El| {
        row()
            .key("update-actions")
            .w_full()
            .gap(size::GAP)
            .children(whats_new_toggle())
            .child(el().grow(1.0))
            .child(later())
            // Return in one of Settings' fields must not restart the app.
            .child(if in_settings {
                primary
            } else {
                primary.default_button()
            })
    };
    let footer = match &u.phase {
        Phase::Idle => return None,
        Phase::Available => actions(button(
            t,
            "download-update",
            "Download",
            Some(&icons::DOWNLOAD),
            Variant::Primary,
            send(Event::Download),
        )),
        Phase::Downloading(progress) => row()
            .key("update-progress")
            .w_full()
            .gap(12.0)
            .center_y()
            .child(ring(t, "update-ring", progress, 36.0, true))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(amount(progress))
                            .font(ty::NUMERIC)
                            .color(t.text)
                            .truncate(),
                    )
                    .child(text(speed(progress)).font(ty::NUMERIC).color(t.faint)),
            )
            .children(whats_new_toggle().map(|toggle| toggle.mr(-8.0))),
        Phase::Ready => actions(button(
            t,
            "restart-update",
            "Restart",
            Some(&icons::ROTATE_CW),
            Variant::Primary,
            send(Event::Restart),
        )),
        Phase::Installing => row()
            .w_full()
            .gap(10.0)
            .center_y()
            .justify_end()
            .child(pulse(t.accent))
            .child(text("Installing…").font(ty::SMALL).color(t.muted)),
        Phase::Failed { retry, .. } => actions(button(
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
    };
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
        card.children(notes).child(footer)
    } else {
        card.child(footer)
            .children(open.then(|| divider(t)))
            .children(notes)
    })
}

/// The Updates group on the Settings page.
pub fn settings(s: &App, t: &Theme, k: &Kit) -> El {
    let u = &s.updater;
    let version = match &u.running {
        Some(build) => format!("Flexspeak {}", build.label()),
        None => format!("Flexspeak {} · development", env!("CARGO_PKG_VERSION")),
    };
    let next = u
        .release
        .as_ref()
        .map(|release| format!("Flexspeak {}", release.build.label()));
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
                format!("{next} is ready. Restart to install it and rejoin your servers.")
            }
            Phase::Installing => format!("Installing {next}…"),
            Phase::Failed { detail, .. } => shorten(detail),
            Phase::Idle if u.checking => "Checking for updates…".into(),
            Phase::Idle => match &u.check_error {
                Some(error) => format!("Couldn't check for updates. {}", shorten(error)),
                None if u.up_to_date => "Up to date. Flexspeak checks every 6 hours.".into(),
                None => "Flexspeak checks for updates every 6 hours.".into(),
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
        Phase::Downloading(progress) => Some(ring(t, "settings-ring", progress, 24.0, false)),
        Phase::Ready => Some(button(
            t,
            "settings-restart",
            "Restart",
            Some(&icons::ROTATE_CW),
            Variant::Primary,
            send(Event::Restart),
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
    if let Some(action) = action {
        controls = controls.child(action);
    }
    if u.checking {
        controls = controls.child(pulse(t.accent));
    }
    let can_check = u.unsupported().is_none() && !u.checking && u.phase != Phase::Installing;
    controls = controls.child(button(
        t,
        "check-updates",
        "Check Now",
        None,
        Variant::Secondary,
        can_check.then_some(Message::Updater(Event::Check)),
    ));
    let auto = u.auto_download;
    let switch = Switch::new(auto)
        .label("Download updates automatically")
        .hide_label()
        .on_toggle_tx(move |s: &mut App, tx| {
            dispatch(s, tx, Message::Updater(Event::AutoDownload(!auto)))
        })
        .build(k);
    group(
        t,
        [
            form_row(t, version, Some(status.as_str()), controls).key("update-status"),
            form_row(
                t,
                "Download updates automatically",
                Some("New builds download in the background. Installing waits until you choose Restart, and Flexspeak returns to your server and channel."),
                switch,
            )
            .key("auto-download"),
        ],
    )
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
                .child(faint(t, entry.date)),
        )
        .child(whats_new(t, &entry.notes))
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

/// A footnote for the group.
pub fn note(t: &Theme) -> El {
    faint(
        t,
        "Builds come from GitHub Releases and are checked against the release's SHA-256 sums before they're installed. This choice saves immediately.",
    )
    .px(2.0)
}
