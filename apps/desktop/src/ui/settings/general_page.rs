//! Settings > General: starting and closing Flexspeak, its updates, and what helps when something
//! is wrong.

use rune::{El, col, icon, row, text};
use rune_kit::Kit;

use super::super::theme::{Theme, size, ty};
use super::super::widgets::{
    Variant, button, choice_of_words, error_text, faint, form_row, form_row_with,
};
use super::super::{icons, notices, updates};
use super::{Fold, Row, Section, advanced, fold, item, switch, unfolded};
use crate::autostart::Autostart;
use crate::settings::{Appearance, CloseButton};
use crate::{App, Message, SettingsPage};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let mut rare = log_rows(s, t, k);
    let mut sections = Vec::new();
    // A settings file that can't be read comes first, with where it is.
    match problem_section(s, t) {
        Some(section) => sections.push(section),
        None => rare.push(file_row(s, t)),
    }
    sections.extend([
        window_section(s, t, k),
        update_section(s, t, k),
        help_section(s, t),
        advanced(s, t, SettingsPage::General, rare),
    ]);
    sections
}

/// Starting with Windows, what the close button does while connected, and the tray icon it can
/// hide to.
fn window_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows = Vec::new();
    if crate::autostart::SUPPORTED {
        let on = s.autostart;
        rows.push(item(
            "Start with Windows",
            "start with windows sign in login startup boot autostart launch",
            form_row(
                t,
                "Start with Windows",
                None,
                switch(
                    "start-with-windows",
                    "Start with Windows",
                    on.enabled,
                    true,
                    k,
                    |s, enabled| {
                        Message::SetAutostart(Autostart {
                            enabled,
                            ..s.autostart
                        })
                    },
                ),
            ),
        ));
        rows.push(item(
            "Start minimized",
            "start minimized tray notification area hidden startup",
            form_row(
                t,
                "Start minimized",
                Some("In the tray, without a window."),
                switch(
                    "start-minimized",
                    "Start minimized",
                    on.minimized,
                    on.enabled && s.tray_available(),
                    k,
                    |s, minimized| {
                        Message::SetAutostart(Autostart {
                            minimized,
                            ..s.autostart
                        })
                    },
                ),
            ),
        ));
    }
    let current = s.close_button();
    let close = "When you close the window";
    rows.push(item(
        close,
        "close button quit hide tray minimize exit x",
        form_row(
            t,
            close,
            Some("While you're connected."),
            choice_of_words(
                t,
                "close-button",
                close,
                CloseButton::ALL
                    .into_iter()
                    .map(|choice| {
                        let title = match choice {
                            // With no tray icon to come back from.
                            CloseButton::HideToTray if !s.tray_available() => "Minimize",
                            choice => choice.title(),
                        };
                        (title.to_owned(), Message::SetCloseButton(choice))
                    })
                    .collect(),
                CloseButton::ALL
                    .iter()
                    .position(|choice| *choice == current),
            ),
        ),
    ));
    if crate::tray::SUPPORTED {
        rows.push(tray_row(s, t, k));
    }
    Section::boxed("window", "Starting and Closing", "window", rows)
}

/// The icon beside the clock (Windows) or in the menu bar (macOS) that shows your mute state.
fn tray_row(s: &App, t: &Theme, k: &Kit) -> Row {
    let label = if cfg!(target_os = "macos") {
        "Show menu bar icon"
    } else {
        "Show tray icon"
    };
    item(
        label,
        "tray icon notification area system tray menu bar taskbar status mute talking",
        form_row(
            t,
            label,
            Some("Lights up while you talk and shows when you're muted."),
            switch(
                "tray-icon",
                label,
                !s.appearance.hide_tray_icon,
                true,
                k,
                |s, on| {
                    Message::Appearance(Appearance {
                        hide_tray_icon: !on,
                        ..s.appearance.clone()
                    })
                },
            ),
        ),
    )
}

/// This build and the next one, whether updates download by themselves, installing Flexspeak
/// while it runs from somewhere temporary, and folded what each release brought.
fn update_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows = vec![
        item("", "", updates::status_row(s, t)),
        item(
            "Download updates automatically",
            "download updates automatically background",
            form_row(
                t,
                "Download updates automatically",
                Some("They install when you choose Restart."),
                switch(
                    "auto-download",
                    "Download updates automatically",
                    s.updater.auto_download,
                    true,
                    k,
                    |_, on| Message::Updater(crate::updater::Event::AutoDownload(on)),
                ),
            ),
        ),
    ];
    if let Some(offer) = &s.install_offer {
        rows.push(item(
            "Install Flexspeak",
            "install installed installation location applications program files folder portable",
            form_row(
                t,
                "Install Flexspeak",
                Some(&format!(
                    "Runs from {} now. Installs to {}.",
                    offer.from.display(),
                    offer.to.display()
                )),
                button(
                    t,
                    "install-now",
                    if s.installing {
                        "Installing…"
                    } else {
                        "Install"
                    },
                    Some(&icons::DOWNLOAD),
                    Variant::Secondary,
                    (!s.installing).then_some(Message::Install),
                ),
            ),
        ));
    }
    let notes = updates::changelog(s, t);
    if !notes.is_empty() {
        let news = "What's new";
        rows.push(item(
            news,
            "changelog changes release notes version build earlier",
            fold(s, t, Fold::WhatsNew, "whats-new-open", news, None, None),
        ));
        if unfolded(s, Fold::WhatsNew) {
            let notes = notes.into_iter().enumerate();
            rows.extend(notes.map(|(index, note)| Row {
                id: Some(format!("release-{index}")),
                ..item("", "", note)
            }));
        }
    }
    Section::boxed(
        "updates",
        "Updates",
        "update upgrade version release download install restart automatic about",
        rows,
    )
}

/// What there is to do when something doesn't work.
fn help_section(s: &App, t: &Theme) -> Section {
    // Setup runs over the saved profile; Cancel in it keeps everything as it was.
    let idle = s.idle();
    let mut rows = vec![
        item(
            "Run setup again",
            "first-run setup onboarding welcome wizard redo restart reset",
            form_row(
                t,
                "Run setup again",
                Some(if idle {
                    "Nothing changes until you finish it."
                } else {
                    "Disconnect to run it."
                }),
                button(
                    t,
                    "redo-setup",
                    "Run Setup",
                    None,
                    Variant::Secondary,
                    idle.then_some(Message::RedoSetup),
                ),
            ),
        ),
        report_row(s, t),
    ];
    rows.extend(problem_rows(s, t));
    Section::boxed(
        "help",
        "Help",
        "help support trouble problem diagnostics about",
        rows,
    )
}

/// A bundle of the logs for a bug report.
fn report_row(s: &App, t: &Theme) -> Row {
    let saved = s
        .diagnostics_path
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| format!("Saved {}; its folder is open.", name.to_string_lossy()));
    item(
        "Bug report",
        "diagnostics bug report zip save export share logs",
        form_row(
            t,
            "Bug report",
            Some(saved.as_deref().unwrap_or(
                "Zips recent logs and your settings, without passwords, into Downloads.",
            )),
            button(
                t,
                "save-diagnostics",
                if s.diagnostics_saving {
                    "Saving\u{2026}"
                } else {
                    "Save Diagnostics"
                },
                Some(&icons::DOWNLOAD),
                Variant::Secondary,
                (!s.diagnostics_saving).then_some(Message::SaveDiagnostics),
            ),
        ),
    )
}

/// Every problem since launch, newest first, including ones whose notice has gone, folded under
/// one line.
fn problem_rows(s: &App, t: &Theme) -> Vec<Row> {
    let count = s.alerts.history().count();
    let words = "Problems since Flexspeak started";
    let terms = "error log errors problems failures warnings crash copy clear";
    if count == 0 {
        let none = faint(t, "None");
        return vec![item(words, terms, form_row(t, words, None, none))];
    }
    let open = unfolded(s, Fold::ErrorLog);
    let many = faint(t, count.to_string());
    let line = fold(
        s,
        t,
        Fold::ErrorLog,
        "error-log-open",
        words,
        None,
        Some(many),
    );
    let mut rows = vec![item(words, terms, line)];
    rows.extend(s.alerts.history().enumerate().map(|(index, entry)| {
        item(
            entry.heading.clone(),
            format!("{} {}", entry.heading, entry.detail),
            logged_row(t, index, entry),
        )
        .inside(Fold::ErrorLog, open)
    }));
    let controls = row()
        .w_full()
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(size::GAP)
        .justify_end()
        .child(button(
            t,
            "clear-error-log",
            "Clear",
            None,
            Variant::Ghost,
            Some(Message::ClearErrorLog),
        ))
        .child(button(
            t,
            "copy-error-log",
            "Copy All",
            Some(&icons::COPY),
            Variant::Secondary,
            Some(Message::CopyErrorLog),
        ));
    if open {
        rows.push(Row {
            id: Some("error-log-controls".into()),
            ..item("", "", controls)
        });
    }
    rows
}

/// How much goes in the log, and where it is.
fn log_rows(s: &App, t: &Theme, k: &Kit) -> Vec<Row> {
    let forced = crate::diagnostics::env_override();
    let folder = &s.log_folder;
    let location = folder
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    vec![
        item(
            "Debug logging",
            "debug logging verbose detail log file experimental developer trace diagnostics",
            form_row(
                t,
                "Debug logging",
                Some(if forced {
                    "RUST_LOG decides what is written while it is set."
                } else {
                    "Adds what you click and every connection and stream detail to the log."
                }),
                switch(
                    "debug-logging",
                    "Debug logging",
                    s.debug_logging,
                    !forced,
                    k,
                    |_, on| Message::DebugLogging(on),
                ),
            ),
        ),
        item(
            "Log files",
            "log files folder location path open logs diagnostics",
            form_row(
                t,
                "Log files",
                Some(location.as_str()),
                button(
                    t,
                    "open-log-folder",
                    "Open Folder",
                    Some(&icons::FOLDER_OPEN),
                    Variant::Secondary,
                    folder.as_ref().map(|_| Message::OpenLogFolder),
                ),
            ),
        ),
    ]
}

/// Where the settings are kept, for editing them by hand.
fn file_row(s: &App, t: &Theme) -> Row {
    let location = s
        .settings_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    item(
        "Settings file",
        "settings file location path folder open json portable disk edit storage save",
        form_row(
            t,
            "Settings file",
            Some(location.as_str()),
            button(
                t,
                "open-file-folder",
                "Open Folder",
                Some(&icons::FOLDER_OPEN),
                Variant::Secondary,
                s.settings_path
                    .as_ref()
                    .map(|_| Message::OpenSettingsFolder),
            ),
        ),
    )
}

/// What is wrong with the settings file, and what can be done about it.
fn problem_section(s: &App, t: &Theme) -> Option<Section> {
    let idle = s.idle();
    let damaged = s.settings_damaged.as_ref().map(|why| {
        let detail = format!(
            "{why} {} Start Over keeps the old file.",
            crate::settings::NOT_KEPT
        );
        let start = button(
            t,
            "start-over",
            "Start Over",
            None,
            Variant::Secondary,
            idle.then_some(Message::StartOver),
        )
        .help(if idle {
            "Starts with setup again and keeps the file as settings.damaged.json"
        } else {
            "Disconnect to start over"
        });
        item(
            "Settings not loaded",
            "damaged broken start over reset",
            form_row_with(
                t,
                "Settings not loaded",
                Some(error_text(t, detail).w_full()),
                start,
            ),
        )
    });
    let edited = s.settings_edit_problem.as_ref();
    if damaged.is_none() && edited.is_none() {
        return None;
    }
    let mut rows: Vec<Row> = damaged.into_iter().collect();
    rows.push(file_row(s, t));
    let section = Section::boxed("settings-file", "Settings File", "storage save", rows);
    Some(match edited {
        Some(why) => {
            let problem = format!("{why} {}", crate::settings::GOES_ON);
            section.note(error_text(t, problem).px(2.0))
        }
        None => section,
    })
}

fn logged_row(t: &Theme, index: usize, entry: &crate::alerts::Logged) -> El {
    let tint = notices::tint(t, entry.source.severity());
    let mut title = row().w_full().gap(8.0).center_y().child(
        text(entry.heading.clone())
            .font(ty::BODY_STRONG)
            .color(t.text)
            .truncate()
            .min_w(0.0),
    );
    if entry.reports > 1 {
        title = title.child(
            text(format!("\u{d7}{}", entry.reports))
                .font(ty::NUMERIC)
                .color(t.faint),
        );
    }
    if entry.resolved {
        title = title.child(
            row()
                .gap(4.0)
                .center_y()
                .child(icon(&icons::CHECK, 12.0).color(t.good).a11y_hidden())
                .child(text("Resolved").font(ty::SMALL).color(t.faint)),
        );
    }
    row()
        .key(format!("error-log-{index}"))
        .w_full()
        .px(size::CARD_PAD)
        .py(10.0)
        .gap(12.0)
        .items_start()
        .child(
            text(entry.at.format("%H:%M:%S").to_string())
                .font(ty::NUMERIC)
                .color(t.faint)
                .w(56.0)
                .pt(1.0),
        )
        .child(
            icon(notices::glyph(entry.source), 14.0)
                .color(tint)
                .mt(1.0)
                .a11y_hidden(),
        )
        .child(
            col().grow(1.0).min_w(0.0).gap(2.0).child(title).child(
                text(entry.detail.clone())
                    .font(ty::SMALL)
                    .color(t.muted)
                    .wrap()
                    .w_full()
                    .selectable(true),
            ),
        )
}
