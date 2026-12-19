//! The Settings window, and the sections onboarding reuses: audio, permissions and shortcuts.
//!
//! Settings floats over the window as a modal panel: categories and search lead, the chosen
//! category's sections trail. Every section is a list of rows with a title and search terms, so
//! a query lists the rows it finds across all categories in place of the categories, and
//! choosing one opens its category at that row.

use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;

use rune::{Color, Cx, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Switch, TextInput};

use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{
    Range, Variant, button, divider, faint, field, form_row, group, group_note, group_title,
    icon_button, labelled, meter, percent_slider, picker, scroll_page, slider,
};
use super::{dispatch, icons, send, updates};
use crate::settings::{Appearance, ColorScheme, ThemeName};
use crate::{App, Message, SettingsPage, audio_processing, permissions, shortcuts, transmission};

/// A trailing control at the form's control width.
fn trailing(e: El) -> El {
    el().w(size::FORM_CONTROL).child(e)
}

/// Buttons that act on a whole group, aligned to its trailing edge.
fn actions(buttons: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .px(size::CARD_PAD)
        .py(10.0)
        .gap(size::GAP)
        .justify_end()
        .flex_wrap()
        .children(buttons)
}

/// One row of a section, what a search result calls it and the words that find it.
struct Row {
    /// Empty for a row with no name of its own: finding it offers its section.
    title: String,
    terms: String,
    /// `None` for what search finds by its own name without a row of its own: a sound
    /// folded away inside `group`, or a theme, which is a card inside the row at `at`.
    el: Option<El>,
    /// The sound group that has to be open for the row to show.
    group: Option<crate::sounds::Group>,
    /// The key a result opens at, when that isn't this row.
    at: Option<String>,
}

fn item(title: impl Into<String>, terms: impl Into<String>, el: El) -> Row {
    Row {
        title: title.into(),
        terms: terms.into(),
        el: Some(el),
        group: None,
        at: None,
    }
}

/// Something search finds by `title` alone, opening at the key `at`.
fn found_at(title: impl Into<String>, at: impl Into<String>) -> Row {
    Row {
        title: title.into(),
        terms: String::new(),
        el: None,
        group: None,
        at: Some(at.into()),
    }
}

/// `words` as part of a key: lower case, with a dash for whatever isn't a letter or digit.
fn slug(words: &str) -> String {
    words
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// The key of the row called `title` in the section keyed `section`, which a search result
/// scrolls to.
fn row_key(section: &str, title: &str) -> String {
    format!("row-{section}-{}", slug(title))
}

/// The key of a section's title, where a result for the section opens.
fn title_key(section: &str) -> String {
    format!("{section}-title")
}

/// A titled run of rows. Boxed sections sit in one grouped card; open ones (the appearance
/// pickers) stand on the page.
struct Section {
    key: &'static str,
    title: &'static str,
    /// Words that find the whole section, beyond its title.
    terms: &'static str,
    rows: Vec<Row>,
    note: Option<El>,
    boxed: bool,
}

impl Section {
    fn boxed(key: &'static str, title: &'static str, terms: &'static str, rows: Vec<Row>) -> Self {
        Self {
            key,
            title,
            terms,
            rows,
            note: None,
            boxed: true,
        }
    }

    fn open(key: &'static str, title: &'static str, terms: &'static str, rows: Vec<Row>) -> Self {
        Self {
            boxed: false,
            ..Self::boxed(key, title, terms, rows)
        }
    }

    fn note(mut self, note: El) -> Self {
        self.note = Some(note);
        self
    }

    /// What `query` finds here on `page`: the section when it is named or one of its untitled
    /// rows is, and every titled row. The words may be spread over a row, its section and its
    /// category, so "audio output" finds Output.
    fn find(&self, page: SettingsPage, query: &str, hits: &mut Vec<Hit>) {
        let around = format!("{} {} {}", page.title(), self.title, self.terms);
        let mut whole = matches(&around, query);
        let mut rows = Vec::new();
        for row in &self.rows {
            // What has no row of its own is found by its name alone, so naming the section
            // lists its rows and not every sound or theme in them.
            let found = match row.el {
                Some(_) => matches(&format!("{around} {} {}", row.title, row.terms), query),
                None => matches(&row.title, query),
            };
            if !found {
                continue;
            }
            if row.title.is_empty() {
                whole = true;
            } else {
                rows.push(Hit {
                    page,
                    rank: rank(&row.title, &row.terms, query),
                    key: row
                        .at
                        .clone()
                        .unwrap_or_else(|| row_key(self.key, &row.title)),
                    title: row.title.clone(),
                    group: row.group,
                });
            }
        }
        if whole {
            hits.push(Hit {
                page,
                rank: rank(self.title, &around, query),
                key: title_key(self.key),
                title: self.title.to_owned(),
                group: None,
            });
        }
        hits.extend(rows);
    }

    /// The section on its page. `target` is the key of the row or section a search result
    /// opened, which is marked until the mark fades.
    fn render(self, t: &Theme, target: Option<&str>) -> El {
        let mark = |key: &str, e: El| {
            let found = target == Some(key);
            col()
                .key(key.to_owned())
                .w_full()
                .radius(if found { radius::CONTROL } else { 0.0 })
                .fill(if found {
                    t.accent.alpha(if t.dark { 0.16 } else { 0.12 })
                } else {
                    Color::TRANSPARENT
                })
                .motion(motion::READING)
                .child(e)
        };
        let keys: Vec<String> = self
            .rows
            .iter()
            .map(|row| row_key(self.key, &row.title))
            .collect();
        let rows: Vec<El> = self
            .rows
            .into_iter()
            .zip(keys)
            .filter_map(|(row, key)| row.el.map(|e| mark(&key, e)))
            .collect();
        let mut e = col()
            .key(self.key)
            .w_full()
            .gap(8.0)
            .child(mark(&title_key(self.key), group_title(t, self.title)));
        e = if self.boxed {
            e.child(group(t, rows))
        } else {
            e.children(rows)
        };
        if let Some(note) = self.note {
            e = e.child(note);
        }
        e
    }
}

/// One search result: a row or a section, and where it is.
#[derive(Clone)]
struct Hit {
    page: SettingsPage,
    title: String,
    /// The key of what it opens on the page.
    key: String,
    group: Option<crate::sounds::Group>,
    /// How well the title answers the query; higher leads.
    rank: u8,
}

/// Whether every word of `query` appears in `haystack`, ignoring case. An empty query finds all.
fn matches(haystack: &str, query: &str) -> bool {
    let haystack = haystack.to_lowercase();
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// A title that is the query leads, then one that starts with it, holds it, or holds its words;
/// after those come the results found by their other words.
fn rank(title: &str, terms: &str, query: &str) -> u8 {
    let title = title.to_lowercase();
    let query = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if title == query {
        5
    } else if title.starts_with(&query) {
        4
    } else if title.contains(&query) {
        3
    } else if matches(&title, &query) {
        2
    } else {
        u8::from(terms.to_lowercase().contains(&query))
    }
}

/// Everything `query` finds in Settings, best first and otherwise in the categories' order.
fn search(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, query: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    // The sections are built only to be read, so the menus they open go nowhere.
    let mut menus = Vec::new();
    for page in SettingsPage::ALL {
        for section in sections(s, cx, t, k, &mut menus, page) {
            section.find(page, query, &mut hits);
        }
    }
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.rank));
    hits
}

/// Opens a result's category at its row and marks the row for a moment.
fn open_hit(s: &mut App, tx: &mut Tx, hit: &Hit) {
    if let Some(group) = hit.group {
        s.ui.sound_groups.insert(group);
    }
    dispatch(s, tx, Message::OpenSettings(hit.page));
    s.ui.settings_jumps += 1;
    let jump = s.ui.settings_jumps;
    s.ui.settings_target = Some((hit.key.clone(), jump));
    tx.scroll_center_in("settings-scroll", hit.key.clone());
    super::execute(
        s,
        tx,
        super::Task::Perform(Box::new(move || {
            std::thread::sleep(TARGET_MARK);
            Message::SettingsTargetSeen(jump)
        })),
    );
}

/// How long the row a search result opened stays marked.
const TARGET_MARK: std::time::Duration = std::time::Duration::from_millis(1800);

fn page_icon(page: SettingsPage) -> &'static Icon {
    match page {
        SettingsPage::Server => &icons::SERVER,
        SettingsPage::Appearance => &icons::PALETTE,
        SettingsPage::Chat => &icons::MESSAGE,
        SettingsPage::Streaming => &icons::MONITOR_UP,
        SettingsPage::Audio => &icons::AUDIO_LINES,
        SettingsPage::Sounds => &icons::VOLUME_2,
        SettingsPage::Shortcuts => &icons::KEYBOARD,
        SettingsPage::Permissions => &icons::SHIELD,
        SettingsPage::General => &icons::SETTINGS,
        SettingsPage::Updates => &icons::DOWNLOAD,
        SettingsPage::Errors => &icons::TRIANGLE_ALERT,
        SettingsPage::File => &icons::FILE_TEXT,
    }
}

/// The sidebar's headings: which categories follow each one.
const NAV: &[(Option<&str>, &[SettingsPage])] = &[
    (
        None,
        &[
            SettingsPage::Server,
            SettingsPage::Appearance,
            SettingsPage::Chat,
            SettingsPage::Streaming,
        ],
    ),
    (
        Some("Voice"),
        &[
            SettingsPage::Audio,
            SettingsPage::Sounds,
            SettingsPage::Shortcuts,
            SettingsPage::Permissions,
        ],
    ),
    (
        Some("App"),
        &[
            SettingsPage::General,
            SettingsPage::Updates,
            SettingsPage::Errors,
            SettingsPage::File,
        ],
    ),
];

fn sections(
    s: &App,
    cx: &mut Cx<App>,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    page: SettingsPage,
) -> Vec<Section> {
    match page {
        SettingsPage::Server => vec![
            servers_section(s, t, k),
            identity_section(s, t, k),
            channel_tree_section(s, t, k),
        ],
        SettingsPage::Appearance => appearance_sections(s, t, k),
        SettingsPage::Chat => chat_sections(s, t, k),
        SettingsPage::Streaming => vec![watching_section(s, t, k), streaming_section(s, t, k)],
        SettingsPage::Audio => vec![
            Section::boxed(
                "audio",
                "Devices",
                "audio sound",
                audio_rows(s, cx, t, k, layer),
            )
            .note(group_note(
                t,
                "Changes apply straight away, during a call too. Use headphones for the microphone test.",
            )),
            Section::boxed(
                "processing",
                "Microphone Processing",
                "audio voice filter",
                processing_rows(s, t, k, layer),
            ),
            Section::boxed(
                "transmission",
                "Voice Transmission",
                "audio talk send",
                transmission_rows(s, t, k, layer),
            ),
        ],
        SettingsPage::Sounds => vec![sound_section(s, t, k, layer)],
        SettingsPage::Shortcuts => vec![shortcut_section(s, t, k)],
        SettingsPage::Permissions => vec![permission_section(s, t)],
        SettingsPage::Updates => vec![
            Section::open(
                "updates",
                "Updates",
                "update upgrade version release download install restart automatic",
                vec![item("", "", updates::settings(s, t, k))],
            )
            .note(updates::note(t)),
            install_section(s, t),
            Section::boxed(
                "changelog",
                "What's New",
                "changelog changes release notes version build earlier",
                updates::changelog(s, t)
                    .into_iter()
                    .map(|row| item("", "", row))
                    .collect(),
            ),
        ],
        SettingsPage::General => general_sections(s, t, k),
        SettingsPage::Errors => vec![diagnostics_section(s, t, k), error_log_section(s, t)],
        SettingsPage::File => vec![file_section(s, t)],
    }
}

/// The log file: how much goes in it, where it is, and a bundle of it for a bug report.
fn diagnostics_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let forced = crate::diagnostics::env_override();
    let folder = &s.log_folder;
    let location = folder
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let saved = s
        .diagnostics_path
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| format!("Saved {}; its folder is open.", name.to_string_lossy()));
    let rows = vec![
        item(
            "Debug logging",
            "debug logging verbose detail log file experimental developer trace",
            form_row(
                t,
                "Debug logging",
                Some(if forced {
                    "RUST_LOG decides what is written while it is set."
                } else {
                    "Also writes what you click and choose, and every connection and stream detail. Stays on until you turn it off."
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
            "log files folder location path open logs",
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
        item(
            "Diagnostics",
            "diagnostics bug report zip save export share logs",
            form_row(
                t,
                "Diagnostics",
                Some(saved.as_deref().unwrap_or(
                    "Zips recent logs, your settings without passwords and the Error Log into Downloads, for a bug report.",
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
        ),
    ];
    Section::boxed(
        "diagnostics",
        "Diagnostics",
        "diagnostics debug logging log files bug report",
        rows,
    )
    .note(group_note(
        t,
        "Every run is logged on this computer. Logs older than 30 days go, and the oldest go first past 256 MB.",
    ))
}

/// Every problem since launch, newest first, including ones whose notice has gone.
fn error_log_section(s: &App, t: &Theme) -> Section {
    let any = s.alerts.history().next().is_some();
    let controls = row()
        .gap(size::GAP)
        .child(button(
            t,
            "clear-error-log",
            "Clear",
            None,
            Variant::Ghost,
            any.then_some(Message::ClearErrorLog),
        ))
        .child(button(
            t,
            "copy-error-log",
            "Copy All",
            Some(&icons::COPY),
            Variant::Secondary,
            any.then_some(Message::CopyErrorLog),
        ));
    let mut rows = vec![item(
        "Since Flexspeak started",
        "copy clear errors problems",
        form_row(
            t,
            "Since Flexspeak started",
            Some(if any {
                "Newest first. Copy them into a bug report."
            } else {
                "Nothing has gone wrong."
            }),
            controls,
        ),
    )];
    rows.extend(s.alerts.history().enumerate().map(|(index, entry)| {
        item(
            entry.heading.clone(),
            format!("{} {}", entry.heading, entry.detail),
            logged_row(t, index, entry),
        )
    }));
    Section::boxed(
        "error-log",
        "Error Log",
        "errors problems failures warnings crash log",
        rows,
    )
    .note(group_note(
        t,
        "Kept until Flexspeak quits, up to the last 200 problems.",
    ))
}

fn logged_row(t: &Theme, index: usize, entry: &crate::alerts::Logged) -> El {
    let tint = super::notices::tint(t, entry.source.severity());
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
            icon(super::notices::glyph(entry.source), 14.0)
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

/// The floating Settings window, when it is open. Its menus go above it in `layer`.
pub fn window(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(page) = s.settings_page else {
        return;
    };
    let query = s.settings_query.trim();
    let searching = !query.is_empty();
    let mut menus = Vec::new();
    let hits: Rc<[Hit]> = if searching {
        search(s, cx, t, k, query).into()
    } else {
        Rc::from([])
    };
    let target = s.ui.settings_target.as_ref().map(|(key, _)| key.as_str());
    let content = col()
        .key("page")
        .w_full()
        .max_w(700.0)
        .self_center()
        .padding(size::PAGE)
        .gap(18.0)
        .children(
            sections(s, cx, t, k, &mut menus, page)
                .into_iter()
                .map(|section| section.render(t, target)),
        );
    // Below the default width, the panel keeps a smaller margin and a narrower sidebar.
    let narrow = s.window_size.0 < 900.0;
    let corner = 12.0;
    let main = col()
        .key("settings-main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.canvas)
        .child(window_header(s, t, page))
        .child(divider(t))
        .child(
            col()
                .key(format!("settings-body-{}", page.title()))
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .transition(rune::Transition::opacity())
                .motion(motion::QUICK)
                .child(scroll_page(k, "settings-scroll", content)),
        );
    let panel = row()
        .key("settings-window")
        .role("dialog")
        .label("Settings")
        .w_full()
        .h_full()
        .max_w(1040.0)
        .max_h(800.0)
        .radius(corner)
        .fill(t.canvas)
        .border(1.0, t.hairline)
        .clip_rounded(corner)
        .box_shadow(shadow(
            0.0,
            24.0,
            64.0,
            Color::BLACK.alpha(if t.dark { 0.5 } else { 0.22 }),
        ))
        .box_shadow(shadow(
            0.0,
            2.0,
            8.0,
            Color::BLACK.alpha(if t.dark { 0.3 } else { 0.08 }),
        ))
        .token_motion(k.motion.overlay)
        .on_key(|s: &mut App, key: &rune::KeyEvent, _tx: &mut Tx| {
            // `/` jumps to search, as in the browser.
            if key.key == rune::Key::Text("/".into()) && !s.ui.settings_search.focused {
                s.ui.settings_search.focused = true;
                return true;
            }
            false
        })
        .child(sidebar(
            t,
            search_field(s, t, k, hits.clone()),
            if searching {
                results(s, t, k, query, &hits)
            } else {
                nav(t, page)
            },
            narrow,
        ))
        .child(el().w(1.0).h_full().fill(t.hairline).a11y_hidden())
        .child(main)
        .modal(true, |s: &mut App| {
            let _ = s.update(Message::CloseSettings);
            s.sync_fields();
        });
    layer.push(
        // The app stays in view behind Settings, frosted rather than only dimmed.
        el().key("settings-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .backdrop_blur(18.0)
            .fill(Color::BLACK.alpha(if t.dark { 0.38 } else { 0.16 }))
            .token_motion(k.motion.overlay)
            .a11y_hidden(),
    );
    layer.push(
        el().key("settings-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(if narrow { 16.0 } else { 28.0 })
            // Windows draws its window buttons over the top band; keep Save and Close clear.
            .pt(if cfg!(windows) {
                size::HEADER
            } else if narrow {
                16.0
            } else {
                28.0
            })
            .center()
            .child(panel),
    );
    layer.extend(menus);
    server_dialog(s, t, k, layer);
}

fn sidebar(t: &Theme, search: El, list: El, narrow: bool) -> El {
    col()
        .key("settings-sidebar")
        .w(if narrow { 204.0 } else { 232.0 })
        .h_full()
        .fill(t.chrome)
        .padding(10.0)
        .gap(6.0)
        .child(search)
        .child(list)
}

/// The categories under their headings.
fn nav(t: &Theme, page: SettingsPage) -> El {
    let mut nav = col()
        .key("settings-nav")
        .w_full()
        .gap(2.0)
        .role("tablist")
        .label("Categories");
    for (heading, pages) in NAV {
        if let Some(heading) = heading {
            nav = nav.child(
                text(*heading)
                    .font(ty::CAPTION)
                    .color(t.faint)
                    .px(10.0)
                    .pt(14.0)
                    .pb(4.0),
            );
        }
        for &p in *pages {
            nav = nav.child(nav_item(t, p, p == page));
        }
    }
    nav
}

/// What a search found, in the categories' place: each result names a setting and its
/// category, and opens the category at that setting.
fn results(s: &App, t: &Theme, k: &Kit, query: &str, hits: &Rc<[Hit]>) -> El {
    if hits.is_empty() {
        return col()
            .key("no-results")
            .w_full()
            .px(10.0)
            .pt(28.0)
            .gap(6.0)
            .items_center()
            .live_region(rune::LiveRegion::Polite)
            .child(icon(&icons::SEARCH, 18.0).color(t.faint).a11y_hidden())
            .child(
                text(format!("No settings match “{query}”"))
                    .font(ty::BODY_STRONG)
                    .color(t.text)
                    .align(rune::Align::Center)
                    .wrap()
                    .w_full(),
            )
            .child(
                faint(t, "Try a device, a shortcut or a theme name.")
                    .align(rune::Align::Center)
                    .wrap()
                    .w_full(),
            );
    }
    let picked = s.ui.settings_pick.min(hits.len() - 1);
    let list = col()
        .key("settings-results-list")
        .w_full()
        .gap(2.0)
        .role("listbox")
        .label("Search results")
        .children(
            hits.iter()
                .enumerate()
                .map(|(index, hit)| result(t, hits, index, hit, index == picked)),
        );
    el().key("settings-results-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroll_page(k, "settings-results", list))
}

fn result(t: &Theme, hits: &Rc<[Hit]>, index: usize, hit: &Hit, picked: bool) -> El {
    let hits = hits.clone();
    row()
        .key(format!("result-{index}"))
        .role("option")
        .label(format!("{}, {}", hit.title, hit.page.title()))
        .checked(picked)
        .w_full()
        .min_h(40.0)
        .px(10.0)
        .py(5.0)
        .gap(10.0)
        .center_y()
        .radius(radius::CONTROL)
        // The same selection as a category's, moved by the arrow keys and the pointer.
        .fill(match (picked, t.dark) {
            (false, _) => Color::TRANSPARENT,
            (true, true) => t.raised,
            (true, false) => t.wash(0.10),
        })
        .cursor(rune::Cursor::Pointer)
        .press(t.wash(0.09))
        .motion(motion::QUICK)
        .on_hover(move |s: &mut App| s.ui.settings_pick = index)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            if let Some(hit) = hits.get(index) {
                open_hit(s, tx, hit);
            }
        })
        .child(
            icon(page_icon(hit.page), 15.0)
                .color(if picked { t.text } else { t.muted })
                .a11y_hidden(),
        )
        .child(
            col()
                // Named for what it finds, where the row's own key is only its place.
                .key(format!(
                    "found-{}",
                    slug(&format!("{} {}", hit.page.title(), hit.title))
                ))
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(hit.title.clone())
                        .font(ty::BODY)
                        .color(t.text)
                        .truncate()
                        .a11y_hidden(),
                )
                .child(
                    text(hit.page.title())
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate()
                        .a11y_hidden(),
                ),
        )
}

/// The search field, styled like every other text field. The arrow keys move through `hits`
/// and Enter opens the chosen one.
fn search_field(s: &App, t: &Theme, k: &Kit, hits: Rc<[Hit]>) -> El {
    let mut input = TextInput::new(&s.ui.settings_search)
        .placeholder("Search")
        .label("Search settings")
        .leading_icon(&icons::SEARCH)
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.settings_search)
        .on_change(|s: &mut App, tx: &mut Tx| {
            let value = s.ui.settings_search.text.clone();
            dispatch(s, tx, Message::SettingsSearch(value));
        })
        .on_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            // Escape empties a search before it closes the window.
            if key.key == rune::Key::Escape && !s.settings_query.is_empty() {
                dispatch(s, tx, Message::SettingsSearch(String::new()));
                return true;
            }
            if hits.is_empty() {
                return false;
            }
            let picked = s.ui.settings_pick.min(hits.len() - 1);
            let step = match key.key {
                rune::Key::Down => 1,
                rune::Key::Up => hits.len() - 1,
                rune::Key::Enter => {
                    open_hit(s, tx, &hits[picked]);
                    return true;
                }
                _ => return false,
            };
            // Past either end comes round to the other.
            s.ui.settings_pick = (picked + step) % hits.len();
            tx.scroll_into_view_in("settings-results", format!("result-{}", s.ui.settings_pick));
            true
        });
    if s.settings_query.is_empty() {
        input = input.trailing(
            el().key("slash")
                .size(18.0, 18.0)
                .center()
                .radius(4.0)
                .border(1.0, t.hairline)
                .child(text("/").font(ty::CAPTION).color(t.faint))
                .a11y_hidden(),
        );
    }
    el().key("settings-search")
        .w_full()
        .pb(6.0)
        .child(input.build(k))
}

fn nav_item(t: &Theme, page: SettingsPage, active: bool) -> El {
    let ink = if active { t.text } else { t.muted };
    row()
        .key(format!("nav-{}", page.title()))
        .role("tab")
        .label(page.title())
        .checked(active)
        .w_full()
        .h(32.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(radius::CONTROL)
        // On light palettes `raised` is nearly `chrome`, so the selection is a darker wash.
        .fill(match (active, t.dark) {
            (false, _) => Color::TRANSPARENT,
            (true, true) => t.raised,
            (true, false) => t.wash(0.10),
        })
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::OpenSettings(page)))
        .child(icon(page_icon(page), 15.0).color(ink).a11y_hidden())
        .child(
            text(page.title())
                .font(if active { ty::BODY_STRONG } else { ty::BODY })
                .color(ink)
                .truncate()
                .a11y_hidden(),
        )
}

fn window_header(s: &App, t: &Theme, page: SettingsPage) -> El {
    let current = page.title();
    let mut bar = row()
        .key("settings-header")
        .h(size::HEADER)
        .w_full()
        .pl(20.0)
        .pr(12.0)
        .gap(size::GAP)
        .center_y()
        .child(text("Settings").font(ty::BODY).color(t.muted))
        .child(text("/").font(ty::BODY).color(t.faint))
        .child(
            text(current)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate()
                .min_w(0.0),
        )
        .child(el().grow(1.0));
    if let Some(message) = &s.settings_message {
        bar = bar.child(
            labelled(&icons::CHECK, message.clone(), t.good)
                .key("settings-message")
                .transition(rune::Transition::opacity()),
        );
    }
    bar.child(icon_button(
        t,
        "close-settings",
        &icons::CLOSE,
        "Close · Esc",
        Variant::Ghost,
        Some(Message::CloseSettings),
    ))
}

/// The saved servers, one row each, and Add Server. The list saves as it changes.
fn servers_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut rows: Vec<Row> = s
        .servers
        .iter()
        .enumerate()
        .map(|(index, server)| {
            let session = s.session_at(&server.address);
            let mut names = col().grow(1.0).min_w(0.0).gap(2.0).child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(server.title().to_owned())
                            .font(ty::BODY)
                            .color(t.text)
                            .truncate_fade()
                            .min_w(0.0),
                    )
                    .children(session.map(|session| {
                        badge(
                            t,
                            if session.connected {
                                "Connected"
                            } else {
                                "Connecting"
                            },
                        )
                    })),
            );
            if !server.name.trim().is_empty() {
                names = names.child(
                    text(server.address.clone())
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                );
            }
            if let Some(channel) = &server.default_channel {
                names = names.child(
                    text(format!("Joins {} on connect", channel.name))
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                );
            }
            let e = row()
                .key(format!("saved-server-{index}"))
                .w_full()
                .min_h(52.0)
                .px(size::CARD_PAD)
                .py(8.0)
                .gap(12.0)
                .center_y()
                .child(
                    el().size(28.0, 28.0)
                        .radius(radius::CONTROL)
                        .center()
                        .fill(t.raised)
                        .child(icon(&icons::SERVER, 14.0).color(t.accent).a11y_hidden())
                        .a11y_hidden(),
                )
                .child(names)
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .help(if crate::secret::AVAILABLE {
                            "Connect when Flexspeak opens. A server that needs a password \
                             connects this way once its password is remembered."
                        } else {
                            "Connect when Flexspeak opens. Passwords aren't saved, so a server \
                             that needs one can't connect this way."
                        })
                        .child(text("Auto connect").font(ty::SMALL).color(t.muted))
                        .child({
                            let on = server.auto_connect;
                            Switch::new(on)
                                .label(format!("Auto connect to {}", server.title()))
                                .hide_label()
                                .on_toggle_tx(move |s: &mut App, tx| {
                                    super::dispatch(s, tx, Message::ServerAutoConnect(index, !on));
                                })
                                .build(k)
                                .key(format!("auto-connect-{index}"))
                        }),
                )
                .children(session.is_none().then(|| {
                    button(
                        t,
                        &format!("connect-server-{index}"),
                        "Connect",
                        Some(&icons::CONNECT),
                        Variant::Secondary,
                        Some(Message::Connect(index)),
                    )
                    .help(format!("Connect to {}", server.title()))
                }))
                .child(
                    button(
                        t,
                        &format!("edit-server-{index}"),
                        "Edit",
                        Some(&icons::PENCIL),
                        Variant::Secondary,
                        Some(Message::EditServer(index)),
                    )
                    .help(format!("Edit {}", server.title())),
                );
            item(
                server.title(),
                format!(
                    "server {} {} auto connect launch startup password default channel",
                    server.name, server.address
                ),
                e,
            )
        })
        .collect();
    rows.push(item(
        "Add Server",
        "add server new",
        actions([button(
            t,
            "add-server-settings",
            "Add Server",
            Some(&icons::PLUS),
            Variant::Secondary,
            Some(Message::AddServer),
        )]),
    ));
    Section::boxed(
        "servers",
        "Servers",
        "saved servers list bookmarks address hostname",
        rows,
    )
    .note(group_note(
        t,
        "Save as many servers as you like and connect to several at once.",
    ))
}

/// A word beside a name in the accent colour: the server in use.
fn badge(t: &Theme, label: &str) -> El {
    text(label.to_owned()).font(ty::CAPTION).color(t.accent)
}

fn identity_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let idle = s.idle();
    let mut control = col().w(size::FORM_CONTROL).gap(4.0).child(field(
        k,
        &s.ui.nickname,
        |s| &mut s.ui.nickname,
        "Nickname",
        idle.then_some(Message::Nickname as fn(String) -> Message),
        Some(Message::CommitNickname),
    ));
    if let Some(error) = &s.nickname_error {
        control = control.child(super::widgets::error_text(t, error.clone()).key("nickname-error"));
    }
    let section = Section::boxed(
        "identity",
        "Identity",
        "you profile",
        vec![item(
            "Nickname",
            "nickname name username identity",
            form_row(t, "Nickname", Some("Your name on every server."), control),
        )],
    );
    if idle {
        section
    } else {
        section.note(group_note(t, "Disconnect to change your nickname."))
    }
}

/// Who the channel tree lists, on every server.
fn channel_tree_section(s: &App, t: &Theme, k: &Kit) -> Section {
    Section::boxed(
        "channel-tree",
        "Channel Tree",
        "channels list members people clients",
        vec![item(
            "Hide system clients",
            "hide system clients serveradmin server query bot admin lobby",
            form_row(
                t,
                "Hide system clients",
                Some(
                    "Leaves serveradmin, the server's own query login, out of the channel tree and the server log.",
                ),
                switch(
                    "hide-system-clients",
                    "Hide system clients",
                    s.hide_system_clients
                        .load(std::sync::atomic::Ordering::Relaxed),
                    true,
                    k,
                    |_, on| Message::HideSystemClients(on),
                ),
            ),
        )],
    )
}

/// The Add or Edit Server dialog, above the Settings window.
fn server_dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.server_editor else {
        return;
    };
    let editing = editor.index;
    let in_use = editing.is_some_and(|index| s.server_in_use(index));
    let labelled_field = |label: &str, detail: Option<&str>, field: El| {
        let mut e = col()
            .w_full()
            .gap(6.0)
            .child(text(label.to_owned()).font(ty::BODY_STRONG).color(t.text));
        e = e.child(field);
        if let Some(detail) = detail {
            e = e.child(super::widgets::faint(t, detail.to_owned()));
        }
        e
    };
    let mut body = col()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(14.0)
        .child(labelled_field(
            "Address",
            Some("A hostname or IP address, with :port when it isn't 9987."),
            field(
                k,
                &s.ui.server_address,
                |s| &mut s.ui.server_address,
                "hostname:9987",
                (!in_use).then_some(Message::ServerAddress as fn(String) -> Message),
                Some(Message::SubmitServer),
            ),
        ))
        .child(labelled_field(
            "Name",
            Some("Optional. Shown instead of the address."),
            field(
                k,
                &s.ui.server_name,
                |s| &mut s.ui.server_name,
                "Friends, Work…",
                (!in_use).then_some(Message::ServerName as fn(String) -> Message),
                Some(Message::SubmitServer),
            ),
        ))
        .child(labelled_field(
            "Password",
            Some(if crate::secret::AVAILABLE {
                "Optional. Kept until you quit Flexspeak, unless you remember it."
            } else {
                "Optional. Kept until you quit Flexspeak; never saved."
            }),
            field(
                k,
                &s.ui.server_password,
                |s| &mut s.ui.server_password,
                "None",
                (!in_use).then_some(Message::ServerPassword as fn(String) -> Message),
                Some(Message::SubmitServer),
            ),
        ));
    if crate::secret::AVAILABLE {
        body = body.child(super::modals::remember_password(
            k,
            editor.remember,
            (!in_use).then_some(Message::ServerRemember as fn(bool) -> Message),
            "server-remember",
        ));
    }
    if let Some(error) = &editor.error {
        body = body.child(super::widgets::error_text(t, error.clone()));
    } else if in_use {
        body = body.child(super::widgets::muted(
            t,
            "Disconnect from this server to edit or remove it.",
        ));
    }
    let mut buttons = row().w_full().gap(size::GAP).center_y().pt(4.0);
    if editing.is_some() {
        let removable = s.servers.len() > 1 && !in_use;
        buttons = buttons.child(
            button(
                t,
                "remove-server",
                if s.server_editor
                    .as_ref()
                    .is_some_and(|editor| editor.remove_armed)
                {
                    "Press Again to Remove"
                } else {
                    "Remove"
                },
                Some(&icons::TRASH),
                Variant::Danger,
                removable.then_some(Message::RemoveServer),
            )
            .help(if s.servers.len() <= 1 {
                "Keep at least one server"
            } else {
                "Remove this server"
            }),
        );
    }
    buttons = buttons
        .child(el().grow(1.0))
        .child(button(
            t,
            "cancel-server",
            "Cancel",
            None,
            Variant::Secondary,
            Some(Message::CancelServer),
        ))
        .child(
            button(
                t,
                "submit-server",
                if editing.is_some() {
                    "Save"
                } else if editor.connect {
                    "Add and Connect"
                } else {
                    "Add Server"
                },
                None,
                Variant::Primary,
                (!in_use).then_some(Message::SubmitServer),
            )
            .default_button(),
        );
    rune_kit::Dialog::new(
        "server-editor",
        if editing.is_some() {
            "Edit Server"
        } else {
            "Add Server"
        },
    )
    .description(if editing.is_some() {
        "Changes save as soon as you choose Save."
    } else {
        "Save a server to connect to it from Home or the rail."
    })
    .open(true)
    .fit()
    .width(440.0)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CancelServer);
        s.sync_fields();
    })
    .child(body.child(buttons))
    .build(k, layer);
}

fn file_section(s: &App, t: &Theme) -> Section {
    let idle = s.idle();
    let location = s
        .settings_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let rows = vec![
        item(
            "Location",
            "settings file location path copy json portable",
            form_row(
                t,
                "Location",
                Some(location.as_str()),
                button(
                    t,
                    "copy-path",
                    "Copy Path",
                    Some(&icons::COPY),
                    Variant::Secondary,
                    s.settings_path.as_ref().map(|_| Message::CopySettingsPath),
                ),
            ),
        ),
        item(
            "Reload",
            "reload settings file disk",
            form_row(
                t,
                "Reload",
                Some(if idle {
                    "Read the file again after editing it elsewhere."
                } else {
                    "Disconnect to reload the file."
                }),
                button(
                    t,
                    "reload",
                    "Reload",
                    Some(&icons::REFRESH),
                    Variant::Secondary,
                    idle.then_some(Message::ReloadSettings),
                ),
            ),
        ),
    ];
    Section::boxed("settings-file", "Settings File", "storage save", rows).note(group_note(
        t,
        "Every change is written to this portable file as you make it.",
    ))
}

/// How the app sits on the desktop, then setup. The tray-icon section is where rows about the
/// window and starting with the system belong.
fn general_sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let mut sections = Vec::new();
    if crate::tray::SUPPORTED {
        sections.push(tray_section(s, t, k));
    }
    sections.push(window_section(s, t, k));
    sections.push(setup_section(s, t));
    sections
}

/// Running setup again over the saved profile; Cancel in setup keeps everything as it was.
fn setup_section(s: &App, t: &Theme) -> Section {
    let idle = s.idle();
    Section::boxed(
        "setup",
        "Setup",
        "onboarding welcome first run wizard again redo restart",
        vec![item(
            "Run setup again",
            "run setup again onboarding redo",
            form_row(
                t,
                "Run setup again",
                Some(if idle {
                    "Walk through nickname, server, permissions, devices and shortcuts again."
                } else {
                    "Disconnect to run setup again."
                }),
                button(
                    t,
                    "redo-setup",
                    "Run Setup",
                    Some(&icons::SPARKLES),
                    Variant::Secondary,
                    idle.then_some(Message::RedoSetup),
                ),
            ),
        )],
    )
}

/// Where Flexspeak runs from, and installing it when that place is temporary.
fn install_section(s: &App, t: &Theme) -> Section {
    let running = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "Unknown".into());
    let row = match &s.install_offer {
        Some(offer) => form_row(
            t,
            "Not installed",
            Some(&format!(
                "Running from {}. Install to {} so it and its updates stay put.",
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
        None => form_row(
            t,
            "Installed",
            Some(&running),
            el().child(icon(&icons::CHECK, 16.0).color(t.good)),
        ),
    };
    Section::boxed(
        "installation",
        "Installation",
        "install location applications program files folder portable",
        vec![item("", "install installed location", row)],
    )
}

/// The colour scheme, then a theme for light and one for dark. Choices apply and save at once.
fn appearance_sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let current = &s.appearance;
    let schemes = row()
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .role("radiogroup")
        .label("Color scheme")
        .children(
            ColorScheme::ALL
                .into_iter()
                .map(|scheme| scheme_card(t, current, scheme)),
        );
    // An empty sixth cell keeps the last row's cards the width of the others.
    let themes = row()
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .children(
            ThemeName::ALL
                .into_iter()
                .map(|name| theme_card(t, current, name)),
        )
        .child(theme_cell().key("spacer").py(0.0).h(0.0).a11y_hidden());
    let mut sections = vec![
        interface_size_section(s, t, k),
        Section::open(
            "scheme",
            "Color Scheme",
            "appearance light dark system mode",
            vec![item("", "", schemes)],
        ),
        Section::open(
            "themes",
            "Themes",
            "appearance theme accent colour color palette",
            // Each theme is found by name and opens at the section.
            std::iter::once(item("", "", themes))
                .chain(
                    ThemeName::ALL
                        .into_iter()
                        .map(|name| found_at(name.title(), title_key("themes"))),
                )
                .collect(),
        )
        .note(group_note(
            t,
            "Pick one theme for light and one for dark. System switches between them with your computer.",
        )),
        more_themes(s, t),
        Section::boxed(
            "motion",
            "Motion",
            "animation animations motion effects reduce",
            vec![item("Disable animations", 
                "disable animations",
                form_row(
                    t,
                    "Disable animations",
                    Some("Stops movement and pulsing across the app."),
                    switch(
                        "disable-animations",
                        "Disable animations",
                        current.disable_animations,
                        true,
                        k,
                        |s, disable_animations| {
                            Message::Appearance(Appearance {
                                disable_animations,
                                ..s.appearance.clone()
                            })
                        },
                    ),
                ),
            )],
        ),
    ];
    if let Some(current) = &s.omarchy {
        sections.insert(0, omarchy_section(s, t, k, &current.name));
    }
    sections
}

/// How text chat is laid out, and what a message does while the chat column is hidden.
fn chat_sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let options = s.chat_options;
    vec![
        Section::open(
            "chat-layout",
            "Chat Layout",
            "chat messages text tabs feed layout conversation private channel server",
            vec![item("", "tabs one feed", super::chat::layout_choice(s, t, k))],
        )
        .note(group_note(
            t,
            "Both show channel, server and private messages in the column beside the stage.",
        )),
        Section::boxed(
            "chat-tabs",
            "Conversations",
            "chat tabs bar scroll group grouped channels people history conversations",
            vec![item("Conversations in the bar", 
                "conversations in the bar side by side grouped",
                form_row(
                    t,
                    "Conversations in the bar",
                    Some(
                        "Side by side, each gets its own place and the bar scrolls sideways. Grouped, pointing at Channels or People lists them.",
                    ),
                    trailing(super::widgets::choice(
                        t,
                        "chat-tab-bar",
                        "Conversations in the bar",
                        vec![
                            (
                                &icons::MOVE,
                                "Side by Side",
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    tab_bar: crate::chat::TabBar::Scroll,
                                    ..options
                                })),
                            ),
                            (
                                &icons::LAYOUT_GRID,
                                "Grouped",
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    tab_bar: crate::chat::TabBar::Grouped,
                                    ..options
                                })),
                            ),
                        ],
                        Some(match options.tab_bar {
                            crate::chat::TabBar::Scroll => 0,
                            crate::chat::TabBar::Grouped => 1,
                        }),
                    )),
                ),
            )],
        )
        .note(group_note(
            t,
            "In Tabs, a list opens that conversation; in One Feed it narrows the feed to it. Channels you have left stay while they have something to read. All, at the far left, shows everything again.",
        )),
        Section::boxed(
            "chat-history",
            "History",
            "chat history keep save store saved messages restart clear delete forget private database share shared account",
            vec![
                item("Keep chat history", 
                    "keep chat history save messages restart",
                    form_row(
                        t,
                        "Keep chat history",
                        Some("Messages and pokes are saved on this computer and come back after a restart."),
                        switch(
                            "chat-history-keep",
                            "Keep chat history",
                            options.history,
                            true,
                            k,
                            |s, history| {
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    history,
                                    ..s.chat_options
                                }))
                            },
                        ),
                    ),
                ),
                item("Share channel history",
                    "share shared channel history account server joined before earlier",
                    form_row(
                        t,
                        "Share channel history",
                        Some("On your account's TeamSpeak server, a channel shows what was said there in the last 30 days, and what is said while you're there is kept for whoever joins later."),
                        switch(
                            "chat-history-share",
                            "Share channel history",
                            options.shared_history,
                            true,
                            k,
                            |s, shared_history| {
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    shared_history,
                                    ..s.chat_options
                                }))
                            },
                        ),
                    ),
                ),
                item("Saved conversations",
                    "clear chat history delete forget messages",
                    form_row(
                        t,
                        "Saved conversations",
                        Some(if s.ui.chat_clear_armed {
                            "This forgets every server's messages and pokes for good."
                        } else {
                            "Forget every server's messages and pokes."
                        }),
                        button(
                            t,
                            "chat-history-clear",
                            if s.ui.chat_clear_armed {
                                "Press Again to Clear"
                            } else {
                                "Clear History"
                            },
                            Some(&icons::TRASH),
                            Variant::Danger,
                            Some(Message::Chat(crate::chat::Action::ClearHistory)),
                        ),
                    ),
                ),
            ],
        )
        .note(group_note(
            t,
            "Kept in chat.db beside the settings file, as plain text like your settings. Shared channel history is kept by your account's server instead. Private messages and pokes never leave this computer.",
        )),
        Section::boxed(
            "chat-hidden",
            "While Chat Is Hidden",
            "chat messages hide hidden popup pop-up notification toast stream",
            vec![
                item("Show new messages", 
                    "show new messages popup pop-up notification",
                    form_row(
                        t,
                        "Show new messages",
                        Some("One line over the corner of the stream for 5 seconds. Press it to answer."),
                        switch(
                            "chat-popups",
                            "Show new messages",
                            options.popups,
                            true,
                            k,
                            |s, popups| {
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    popups,
                                    ..s.chat_options
                                }))
                            },
                        ),
                    ),
                ),
                item("Only private messages", 
                    "only private messages popup pop-up",
                    form_row(
                        t,
                        "Only private messages",
                        Some("Channel and server messages just light the dot on the chat button."),
                        switch(
                            "chat-popups-private",
                            "Only private messages",
                            options.popups_private_only,
                            options.popups,
                            k,
                            |s, popups_private_only| {
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    popups_private_only,
                                    ..s.chat_options
                                }))
                            },
                        ),
                    ),
                ),
                item("Hide chat while watching a stream", 
                    "hide chat while watching a stream",
                    form_row(
                        t,
                        "Hide chat while watching a stream",
                        Some("The stream gets the room, and the chat opens over its corner."),
                        switch(
                            "chat-hide-watching",
                            "Hide chat while watching a stream",
                            options.hide_while_watching,
                            true,
                            k,
                            |s, hide_while_watching| {
                                Message::Chat(crate::chat::Action::Options(crate::settings::Chat {
                                    hide_while_watching,
                                    ..s.chat_options
                                }))
                            },
                        ),
                    ),
                ),
            ],
        )
        .note(group_note(
            t,
            if cfg!(target_os = "macos") {
                "Hide the chat with the button at its top right or ⇧⌘C. The chat button in the title bar then opens it over the corner of the stream, and docks it again from there."
            } else {
                "Hide the chat with the button at its top right or Ctrl+Shift+C. The chat button in the title bar then opens it over the corner of the stream, and docks it again from there."
            },
        )),
    ]
}

/// The icon beside the clock (Windows) or in the menu bar (macOS) that shows your mute state.
fn tray_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let (title, label, detail) = if cfg!(target_os = "macos") {
        (
            "Menu Bar",
            "Show icon in the menu bar",
            "A ring while your microphone is on that lights up while you talk, and a struck microphone or headphones while muted or deafened.",
        )
    } else {
        (
            "Notification Area",
            "Show icon in the notification area",
            "A ring while your microphone is on that lights up while you talk, and a struck microphone or headphones while muted or deafened. Windows may put it under ^ at first: drag it onto the taskbar to keep it in sight.",
        )
    };
    Section::boxed(
        "tray",
        title,
        "tray icon notification area system tray menu bar taskbar status mute talking",
        vec![item(
            label,
            "tray icon notification area menu bar",
            form_row(
                t,
                label,
                Some(detail),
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
        )],
    )
}

/// How large text and controls are drawn: a zoom over the whole window, for screens where the
/// usual size reads small.
fn interface_size_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::settings::INTERFACE_SIZES;
    let labels = INTERFACE_SIZES.map(|size| format!("{size}%"));
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let control = rune_kit::SegmentedControl::new(
        &labels,
        INTERFACE_SIZES
            .iter()
            .position(|size| *size == s.interface_size),
    )
    .label("Interface size")
    .fit()
    .on_pick(|s: &mut App, index, tx| {
        dispatch(s, tx, Message::InterfaceSize(INTERFACE_SIZES[index]));
    })
    .build(k)
    .key("interface-size");
    Section::boxed(
        "interface-size",
        "Size",
        "interface size zoom scale text font bigger larger smaller read readable",
        vec![item(
            "Interface size",
            "interface size zoom scale text font bigger larger smaller",
            form_row(
                t,
                "Interface size",
                Some("Larger text and controls. Ctrl and + or − change it too."),
                control,
            ),
        )],
    )
}

/// What the close button does while connected, and, on Windows, starting at sign-in.
fn window_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::autostart::Autostart;
    use crate::settings::CloseButton;
    let labels = CloseButton::ALL.map(CloseButton::title);
    let current = s.close_button();
    let close = rune_kit::SegmentedControl::new(
        &labels,
        CloseButton::ALL
            .iter()
            .position(|choice| *choice == current),
    )
    .label("Close button")
    .fit()
    .on_pick(|s: &mut App, index, tx| {
        dispatch(s, tx, Message::SetCloseButton(CloseButton::ALL[index]));
    })
    .build(k)
    .key("close-button");
    let mut rows = vec![item(
        "Close button",
        "close button quit hide tray minimize exit x window",
        form_row(
            t,
            "Close button",
            Some("What the window’s × does while you’re connected."),
            close,
        ),
    )];
    if crate::autostart::SUPPORTED {
        let on = s.autostart;
        rows.push(item(
            "Start with Windows",
            "start with windows sign in login startup boot autostart",
            form_row(
                t,
                "Start with Windows",
                Some("Opens Flexspeak when you sign in."),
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
                Some("Waits in the notification area instead of opening the window."),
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
    Section::boxed(
        "window",
        "Window",
        "window close quit tray start startup",
        rows,
    )
}

/// Only on an Omarchy desktop, where the app follows the desktop's theme unless told not to.
fn omarchy_section(s: &App, t: &Theme, k: &Kit, name: &str) -> Section {
    let following = !s.appearance.ignore_omarchy;
    let detail = if following {
        format!("Using {name}. Turn this off to choose a theme below.")
    } else {
        "Using the theme chosen below.".to_owned()
    };
    Section::boxed(
        "omarchy",
        "Omarchy",
        "omarchy desktop follow match theme",
        vec![item(
            "Match Omarchy theme",
            "match omarchy theme",
            form_row(
                t,
                "Match Omarchy theme",
                Some(&detail),
                switch(
                    "follow-omarchy",
                    "Match Omarchy theme",
                    following,
                    true,
                    k,
                    |s, on| {
                        Message::Appearance(Appearance {
                            ignore_omarchy: !on,
                            ..s.appearance.clone()
                        })
                    },
                ),
            ),
        )],
    )
}

/// The bundled collections and the user's own themes, one group each.
fn more_themes(s: &App, t: &Theme) -> Section {
    let groups = s.theme_library.collections();
    let rows = groups
        .iter()
        .flat_map(|(name, themes)| {
            let grid = row()
                .w_full()
                .gap(10.0)
                .flex_wrap()
                .children(themes.iter().map(|theme| extra_card(s, t, theme)))
                // Empty cells keep a short last row's cards the width of the others.
                .child(
                    theme_cell()
                        .key("spacer-1")
                        .px(10.0)
                        .py(0.0)
                        .h(0.0)
                        .a11y_hidden(),
                )
                .child(
                    theme_cell()
                        .key("spacer-2")
                        .px(10.0)
                        .py(0.0)
                        .h(0.0)
                        .a11y_hidden(),
                );
            let collection = item(
                name.to_string(),
                "",
                col()
                    .key(format!("collection-{name}"))
                    .w_full()
                    .gap(8.0)
                    .child(super::widgets::faint(t, (*name).to_owned()))
                    .child(grid),
            );
            // Each theme is found by name and opens at its collection.
            let at = row_key("more-themes", name);
            let themes: Vec<Row> = themes
                .iter()
                .map(|theme| found_at(format!("{name} {}", theme.label), at.clone()))
                .collect();
            std::iter::once(collection).chain(themes)
        })
        .collect();
    let mut note = col().w_full().gap(4.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col().grow(1.0).min_w(0.0).px(2.0).child(
                    super::widgets::faint(t, "Add your own under custom_themes in settings.json, in T3 Code's theme format, then press Reload on the Settings File page.").wrap().w_full(),
                ),
            )
            .child(button(
                t,
                "open-settings-folder",
                "Open Folder",
                Some(&icons::FOLDER_OPEN),
                Variant::Secondary,
                s.settings_path
                    .as_ref()
                    .map(|_| Message::OpenSettingsFolder),
            )),
    );
    for problem in &s.theme_library.problems {
        note = note.child(super::widgets::error_text(t, format!("Skipped {problem}")));
    }
    Section::open(
        "more-themes",
        "More Themes",
        "appearance theme custom tokyo night catppuccin omarchy",
        rows,
    )
    .note(note)
}

fn extra_card(s: &App, t: &Theme, theme: &crate::themes::Extra) -> El {
    let mut swatches = row().gap(8.0);
    for dark in [false, true] {
        if let Some(colors) = theme.colors(dark) {
            swatches = swatches.child(extra_orb(&s.appearance, t, theme, colors, dark));
        }
    }
    theme_cell()
        .key(format!("extra-{}", theme.id))
        .padding(10.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(
            row().w_full().gap(10.0).center_y().child(swatches).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(
                        text(theme.label.clone())
                            .font(ty::BODY_STRONG)
                            .color(t.text)
                            .truncate_fade(),
                    )
                    .child(super::widgets::faint(
                        t,
                        match (theme.light.is_some(), theme.dark.is_some()) {
                            (true, true) => "Light and dark",
                            (true, false) => "Light",
                            _ => "Dark",
                        },
                    )),
            ),
        )
}

/// Pressing a swatch uses that theme for its mode. On a fixed scheme it also switches to that
/// mode, so the choice shows at once; System keeps following the computer.
fn extra_orb(
    current: &Appearance,
    t: &Theme,
    theme: &crate::themes::Extra,
    colors: &crate::themes::Colors,
    dark: bool,
) -> El {
    const SIZE: f32 = 30.0;
    let palette = Theme::extra(colors, dark);
    let selected = current.extra_theme(dark) == Some(theme.id.as_str());
    let mode = if dark { "dark" } else { "light" };
    let help = format!("Use {} in {mode} mode", theme.label);
    let mut next = current.clone();
    if dark {
        next.dark_theme_id = Some(theme.id.clone());
    } else {
        next.light_theme_id = Some(theme.id.clone());
    }
    if next.scheme != ColorScheme::System {
        next.scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
    }
    let mut orb = el()
        .key(format!("{}-{mode}", theme.id))
        .role("radio")
        .label(help.clone())
        .help(help)
        .checked(selected)
        .size(SIZE, SIZE)
        .radius(SIZE / 2.0)
        .fill(palette.surface)
        .radial_gradient(
            [0.62, 0.32],
            SIZE * 0.78,
            [
                (0.0, palette.accent),
                (0.45, palette.accent.alpha(0.55)),
                (1.0, palette.accent.alpha(0.0)),
            ],
        )
        .border(1.0, palette.hairline)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.08))
        .press(t.wash(0.14))
        .focus_ring(2.0, 3.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(next)));
    if selected {
        orb = orb.outline(2.0, 3.0, t.accent);
    }
    orb
}

fn scheme_card(t: &Theme, current: &Appearance, scheme: ColorScheme) -> El {
    let selected = current.scheme == scheme;
    let light = Theme::new(current.light_theme, false);
    let dark = Theme::new(current.dark_theme, true);
    let preview = match scheme {
        ColorScheme::Light => mini_window(&light),
        ColorScheme::Dark => mini_window(&dark),
        ColorScheme::System => row()
            .w_full()
            .h_full()
            .child(mini_window(&light).w_frac(0.5))
            .child(mini_window(&dark).w_frac(0.5)),
    };
    let mut card = col()
        .key(format!("scheme-{}", scheme.title()))
        .role("radio")
        .label(scheme.title())
        .checked(selected)
        .grow(1.0)
        .w(0.0)
        .min_w(150.0)
        .padding(8.0)
        .gap(8.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, if selected { t.accent } else { t.hairline })
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .press(t.wash(0.08))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(Appearance {
            scheme,
            ..current.clone()
        })))
        .child(
            el().w_full()
                .h(76.0)
                .radius(radius::CONTROL)
                .clip_rounded(radius::CONTROL)
                .border(1.0, t.hairline)
                .child(preview)
                .a11y_hidden(),
        )
        .child(
            text(scheme.title())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(if selected { t.text } else { t.muted })
                .self_center(),
        );
    if selected {
        card = card.outline(1.0, 0.0, t.accent);
    }
    card
}

/// A window in miniature, painted with `p`: sidebar, a heading and two lines, and a composer.
fn mini_window(p: &Theme) -> El {
    let line = |w: f32, c: Color| el().w(w).h(5.0).radius(2.5).fill(c);
    let sidebar = col()
        .w_frac(0.26)
        .h_full()
        .padding(7.0)
        .gap(5.0)
        .fill(p.chrome)
        .child(el().w_full().h(7.0).radius(3.5).fill(p.raised))
        .child(el().w_full().h(5.0).radius(2.5).fill(p.accent.alpha(0.35)))
        .child(el().w_full().h(5.0).radius(2.5).fill(p.wash(0.08)))
        .child(el().w_frac(0.7).h(5.0).radius(2.5).fill(p.wash(0.08)));
    let main = col()
        .grow(1.0)
        .h_full()
        .padding(8.0)
        .gap(5.0)
        .fill(p.canvas)
        .child(line(46.0, p.wash(0.16)))
        .child(line(64.0, p.wash(0.08)))
        .child(line(38.0, p.wash(0.08)))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .h(14.0)
                .px(4.0)
                .radius(7.0)
                .fill(p.surface)
                .border(1.0, p.hairline)
                .center_y()
                .child(el().grow(1.0))
                .child(el().size(7.0, 7.0).radius(3.5).fill(p.accent)),
        );
    row()
        .h_full()
        .grow(1.0)
        .w_full()
        .fill(p.canvas)
        .child(sidebar)
        .child(el().w(1.0).h_full().fill(p.hairline))
        .child(main)
}

/// One cell of the theme grid: three to a row, two or one as the window narrows.
fn theme_cell() -> El {
    col()
        .grow(1.0)
        .w(0.0)
        .min_w(170.0)
        .padding(size::CARD_PAD)
        .border(1.0, Color::TRANSPARENT)
}

fn theme_card(t: &Theme, current: &Appearance, name: ThemeName) -> El {
    theme_cell()
        .key(format!("theme-{}", name.title()))
        .gap(12.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(
            row()
                .w_full()
                .gap(18.0)
                .justify_center()
                .py(4.0)
                .child(orb(t, current, name, false))
                .child(orb(t, current, name, true)),
        )
        .child(text(name.title()).font(ty::BODY_STRONG).color(t.text))
}

/// A swatch of `name`'s light or dark palette. Pressing it uses that theme for that mode.
fn orb(t: &Theme, current: &Appearance, name: ThemeName, dark: bool) -> El {
    const SIZE: f32 = 52.0;
    let p = Theme::new(name, dark);
    let selected = current.extra_theme(dark).is_none() && current.theme(dark) == name;
    let mode = if dark { "dark" } else { "light" };
    let help = format!("Use {} in {mode} mode", name.title());
    let next = if dark {
        Appearance {
            dark_theme: name,
            dark_theme_id: None,
            ..current.clone()
        }
    } else {
        Appearance {
            light_theme: name,
            light_theme_id: None,
            ..current.clone()
        }
    };
    let mut e = el()
        .key(format!("{}-{mode}", name.title()))
        .role("radio")
        .label(help.clone())
        .help(help)
        .checked(selected)
        .size(SIZE, SIZE)
        .radius(SIZE / 2.0)
        .fill(p.surface)
        .radial_gradient(
            [0.62, 0.32],
            SIZE * 0.78,
            [
                (0.0, p.accent),
                (0.45, p.accent.alpha(0.55)),
                (1.0, p.accent.alpha(0.0)),
            ],
        )
        .border(1.0, p.hairline)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.08))
        .press(t.wash(0.14))
        .focus_ring(2.0, 3.0, t.accent.alpha(0.7))
        .motion(motion::QUICK)
        .on_press(send(Message::Appearance(next)));
    if selected {
        e = e.outline(2.0, 3.0, t.accent).child(
            el().key("badge")
                .absolute(SIZE - 16.0, SIZE - 16.0)
                .size(20.0, 20.0)
                .radius(10.0)
                .center()
                .fill(t.surface)
                .border(1.0, t.hairline)
                .child(
                    icon(if dark { &icons::MOON } else { &icons::SUN }, 12.0)
                        .color(t.text)
                        .a11y_hidden(),
                )
                .a11y_hidden(),
        );
    }
    e
}

/// Devices and the microphone test, then processing and transmission. Onboarding shows it.
pub fn audio(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let rows = |rows: Vec<Row>| rows.into_iter().filter_map(|row| row.el);
    col()
        .w_full()
        .gap(8.0)
        .child(group(t, rows(audio_rows(s, cx, t, k, layer))).key("devices"))
        .child(group_note(
            t,
            "Changes apply straight away. Use headphones for the microphone test.",
        ))
        .child(group_title(t, "Microphone Processing"))
        .child(group(t, rows(processing_rows(s, t, k, layer))).key("processing"))
        .child(group_title(t, "Voice Transmission"))
        .child(group(t, rows(transmission_rows(s, t, k, layer))).key("transmission"))
}

fn audio_rows(s: &App, _cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let busy = !s.idle();
    let volume = s.playback_volume.percent();
    let inputs: Vec<String> = s.devices.inputs.iter().map(|d| d.name.clone()).collect();
    let outputs: Vec<String> = s.devices.outputs.iter().map(|d| d.name.clone()).collect();
    // A chosen device that's unplugged stays chosen, and says so.
    let shown = |chosen: &Option<crate::audio::DeviceChoice>,
                 devices: &[crate::audio::DeviceChoice]| {
        chosen.as_ref().map(|chosen| {
            if devices.contains(chosen) {
                chosen.name.clone()
            } else {
                format!("{} (not connected)", chosen.name)
            }
        })
    };
    let input = shown(&s.input, &s.devices.inputs);
    let output = shown(&s.output, &s.devices.outputs);
    let testing = busy && s.loopback;
    let input_status: String = if busy {
        s.microphone_status().to_string()
    } else {
        "Start a test to see input".into()
    };
    vec![
        item(
            "Microphone",
            "microphone input device mic",
            form_row(
                t,
                "Microphone",
                None,
                picker(
                    k,
                    s,
                    "input-device",
                    inputs,
                    input.as_deref(),
                    if s.devices.inputs.is_empty() {
                        "No microphone detected"
                    } else {
                        "Choose…"
                    },
                    true,
                    size::FORM_CONTROL,
                    {
                        let devices = s.devices.inputs.clone();
                        move |index| Message::Input(devices[index].clone())
                    },
                    layer,
                ),
            ),
        ),
        item(
            "Input level",
            "input level meter microphone",
            form_row(
                t,
                "Input level",
                Some(input_status.as_str()),
                trailing(meter(t, "input-meter", s.microphone_meter_level(), t.good)),
            ),
        ),
        item(
            "Output",
            "output playback device speakers headphones",
            form_row(
                t,
                "Output",
                None,
                picker(
                    k,
                    s,
                    "output-device",
                    outputs,
                    output.as_deref(),
                    if s.devices.outputs.is_empty() {
                        "No playback device detected"
                    } else {
                        "Choose…"
                    },
                    true,
                    size::FORM_CONTROL,
                    {
                        let devices = s.devices.outputs.clone();
                        move |index| Message::Output(devices[index].clone())
                    },
                    layer,
                ),
            ),
        ),
        item(
            "Output volume",
            "output playback volume loudness",
            form_row(
                t,
                format!("Output volume · {volume}%"),
                None,
                trailing(percent_slider(
                    t,
                    "volume",
                    "Playback volume",
                    volume,
                    |s| s.playback_volume.percent(),
                    Message::PlaybackVolume,
                )),
            ),
        ),
        item(
            "Even out voices",
            "even out voices level loudness quiet loud normalize equalize volume",
            form_row(
                t,
                "Even out voices",
                Some("Turns quiet people up and loud people down. Music bots stay as they are."),
                switch(
                    "even-out-voices",
                    "Even out voices",
                    s.even_out_voices,
                    true,
                    k,
                    |_, on| Message::EvenOutVoices(on),
                ),
            ),
        ),
        item(
            "Refresh and Test Devices",
            "refresh devices test microphone loopback",
            actions([
                button(
                    t,
                    "refresh-devices",
                    "Refresh Devices",
                    None,
                    Variant::Secondary,
                    Some(Message::Refresh),
                ),
                button(
                    t,
                    "mic-test",
                    if testing {
                        "Stop Test"
                    } else {
                        "Test Microphone"
                    },
                    None,
                    if testing {
                        Variant::Danger
                    } else {
                        Variant::Secondary
                    },
                    if s.server().stopping {
                        None
                    } else if testing {
                        Some(Message::Stop)
                    } else if !busy {
                        Some(Message::TestAudio)
                    } else {
                        None
                    },
                ),
            ]),
        ),
    ]
}

/// The OS's current answer as an icon and a word in its colour, so the row reads at a glance.
fn status_pill(t: &Theme, status: permissions::Status) -> El {
    use permissions::Status;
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
        .child(rune::icon(glyph, 12.0).color(color).a11y_hidden())
        .child(
            text(status.label())
                .font(ty::LABEL)
                .color(color)
                .a11y_hidden(),
        )
}

/// A compact switch at a row's trailing edge; the row's label names it.
fn switch(
    key: &'static str,
    label: &str,
    on: bool,
    enabled: bool,
    k: &Kit,
    flip: fn(&App, bool) -> Message,
) -> El {
    Switch::new(on)
        .label(label)
        .hide_label()
        .disabled(!enabled)
        .on_toggle_tx(move |s: &mut App, tx| {
            let message = flip(s, !on);
            super::dispatch(s, tx, message);
        })
        .build(k)
        .key(key)
}

/// A processing change built from the applied options; `update` refuses it during a session.
fn processing_with(s: &App, change: impl FnOnce(&mut audio_processing::Settings)) -> Message {
    let mut next = s.audio_processing;
    change(&mut next);
    Message::AudioProcessing(next)
}

/// How the streams of others show on the stage, and how they sound.
fn watching_section(s: &App, t: &Theme, k: &Kit) -> Section {
    Section::boxed(
        "watching",
        "Watching",
        "watch streams stage view sound",
        vec![
            item(
                "Hide streams you haven't joined",
                "hide streams not joined unjoined unwatched others previews also live stage",
                form_row(
                    t,
                    "Hide streams you haven't joined",
                    Some(
                        "Only the streams you watch take room on the stage. The others wait in a row of buttons, one click from joining.",
                    ),
                    switch(
                        "hide-unjoined",
                        "Hide streams you haven't joined",
                        s.stream_view.hide_unjoined,
                        true,
                        k,
                        |_, on| Message::HideUnjoinedStreams(on),
                    ),
                ),
            ),
            item(
                "Even out streams",
                "even out streams stream sound audio level loudness quiet loud normalize normalise equalize volume",
                form_row(
                    t,
                    "Even out streams",
                    Some(
                        "Turns quiet streams up and loud ones down, to sit a little under voices. The button beside a stream's volume switches it for that stream.",
                    ),
                    switch(
                        "even-out-streams",
                        "Even out streams",
                        s.even_out_streams,
                        true,
                        k,
                        |_, on| Message::EvenOutStreams(on),
                    ),
                ),
            ),
        ],
    )
}

/// How your screen shares are encoded and captured. Both are Windows only.
fn streaming_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let options = s.stream_options;
    let available = cfg!(windows);
    let rows = vec![
        item(
            "Hardware AV1 encoding",
            "hardware av1 encoding nvidia nvenc gpu graphics card codec vp8 cpu",
            form_row(
                t,
                "Hardware AV1 encoding",
                Some(
                    "Encodes your stream on NVIDIA RTX 40 series and newer graphics cards instead of the CPU. Other cards, and viewers who can't play AV1, get VP8.",
                ),
                switch(
                    "hardware-av1",
                    "Hardware AV1 encoding",
                    options.hardware_av1,
                    available,
                    k,
                    |_, on| Message::StreamingHardwareAv1(on),
                ),
            ),
        ),
        item(
            "Fast capture",
            "fast capture gpu game stall screen window standard",
            form_row(
                t,
                "Fast capture",
                Some(
                    "Captures and resizes on the graphics card, so a busy game doesn't stall your stream or load the CPU. If it stops working, your share carries on with standard capture. Turn it off if the picture stays black or freezes.",
                ),
                switch(
                    "fast-capture",
                    "Fast capture",
                    options.fast_capture,
                    available,
                    k,
                    |_, on| Message::StreamingFastCapture(on),
                ),
            ),
        ),
    ];
    let note = if available {
        "Applies to your next share. The sharing window says whether each one is in use."
    } else {
        "Available on Windows."
    };
    Section::boxed(
        "streaming",
        "Screen Sharing",
        "stream share screen video encode capture",
        rows,
    )
    .note(group_note(t, note))
}

fn sound_cues_row(s: &App, t: &Theme, k: &Kit) -> Row {
    item(
        "Play sounds",
        "sound cues beep notification enable",
        form_row(
            t,
            "Play sounds",
            Some("Short sounds for mute, pokes, channels and your stream."),
            switch(
                "sound-cues",
                "Play sounds",
                s.sound_cues,
                true,
                k,
                |_, on| Message::SoundCues(on),
            ),
        ),
    )
}

/// A switch that sends `message`, for rows made in a loop.
fn switch_to(key: &str, label: &str, on: bool, enabled: bool, k: &Kit, message: Message) -> El {
    Switch::new(on)
        .label(label)
        .hide_label()
        .disabled(!enabled)
        .on_toggle_tx(move |s: &mut App, tx| super::dispatch(s, tx, message.clone()))
        .build(k)
        .key(key.to_owned())
}

/// One group of sounds: pressing its name opens it to the single sounds, and its switch turns
/// them all off at once.
fn sound_group_row(s: &App, t: &Theme, k: &Kit, group: crate::sounds::Group, open: bool) -> El {
    let total = group.sounds().count();
    let on = group
        .sounds()
        .filter(|sound| s.sounds.sound_on(*sound))
        .count();
    let group_on = s.sounds.group_on(group);
    let summary = if !group_on {
        "Off".to_owned()
    } else if on == total {
        format!("{total} sounds")
    } else {
        format!("{on} of {total} on")
    };
    let name = row()
        .key(format!("{}-open", group.key()))
        .role("button")
        .label(group.title())
        .expanded(open)
        .grow(1.0)
        .min_w(0.0)
        .min_h(44.0)
        .pl(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App| {
            if !s.ui.sound_groups.remove(&group) {
                s.ui.sound_groups.insert(group);
            }
        })
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .rotate(if open { FRAC_PI_2 } else { 0.0 })
                .motion(motion::QUICK)
                .a11y_hidden(),
        )
        .child(
            text(group.title())
                .font(ty::BODY)
                .color(t.text)
                .grow(1.0)
                .a11y_hidden(),
        )
        .child(faint(t, summary).a11y_hidden());
    row()
        .w_full()
        .gap(16.0)
        .pr(size::CARD_PAD)
        .center_y()
        .child(name)
        .child(switch_to(
            group.key(),
            group.title(),
            group_on,
            s.sound_cues,
            k,
            Message::SoundGroup(group, !group_on),
        ))
}

/// One sound inside an opened group, set in from the group's name.
fn sound_row(s: &App, t: &Theme, k: &Kit, sound: crate::sounds::Sound) -> El {
    let on = s.sounds.sound_on(sound);
    let preview = icon_button(
        t,
        &format!("preview-{}", sound.key()),
        &icons::PLAY,
        "Play this sound",
        Variant::Ghost,
        Some(Message::PreviewSound(sound)),
    );
    row()
        .w_full()
        .min_h(40.0)
        .pl(size::CARD_PAD + 24.0)
        .pr(size::CARD_PAD)
        .gap(12.0)
        .center_y()
        .child(
            text(sound.title())
                .font(ty::BODY)
                .color(if s.sounds.plays(sound) {
                    t.text
                } else {
                    t.muted
                })
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(preview)
        .child(switch_to(
            sound.key(),
            sound.title(),
            on,
            s.sound_cues && s.sounds.group_on(sound.group()),
            k,
            Message::SoundOn(sound, !on),
        ))
}

/// Whether sounds play and how loud, the one pack they all come from, and which events have
/// one: a switch for each group, opening to a switch for each sound.
fn sound_section(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Section {
    use crate::sounds::{Group, Pack};
    const TITLE: &str = "Sound Cues";
    const TERMS: &str = "audio sound cues";
    let volume = s.sounds.volume;
    let packs: Vec<Pack> = Pack::ALL
        .into_iter()
        .filter(|&pack| pack != Pack::TeamSpeak || !s.sound_bank.is_empty())
        .collect();
    let pack_names = packs.iter().map(|p| p.title().to_owned()).collect();
    let pack_picker = picker(
        k,
        s,
        "sound-pack",
        pack_names,
        Some(s.sound_bank.shown(s.sounds.pack).title()),
        "Choose…",
        s.sound_cues,
        size::FORM_CONTROL,
        move |index| Message::SoundPack(packs[index]),
        layer,
    );
    let mut rows = vec![
        sound_cues_row(s, t, k),
        item(
            "Sound volume",
            "sound cues volume loudness",
            form_row(
                t,
                format!("Sound volume · {volume}%"),
                None,
                trailing(percent_slider(
                    t,
                    "sound-volume",
                    "Sound volume",
                    volume,
                    |s| s.sounds.volume,
                    Message::SoundVolume,
                )),
            ),
        ),
        item(
            "Sound pack",
            "sound pack cues soft flexspeak teamspeak",
            form_row(
                t,
                "Sound pack",
                Some("One set of sounds for everything below."),
                trailing(pack_picker),
            ),
        ),
    ];
    for group in Group::ALL {
        let open = s.ui.sound_groups.contains(&group);
        let titles: Vec<&str> = group.sounds().map(|sound| sound.title()).collect();
        rows.push(item(
            group.title(),
            format!("sound cues {} {}", group.title(), titles.join(" ")).to_lowercase(),
            sound_group_row(s, t, k, group, open),
        ));
        // A sound in a closed group is still found by search, which opens the group for it.
        for sound in group.sounds() {
            rows.push(Row {
                el: open.then(|| sound_row(s, t, k, sound)),
                group: Some(group),
                ..item(sound.title(), "sound cues", el())
            });
        }
    }
    let note = if s.sound_bank.is_empty() {
        "TeamSpeak's sounds appear as a pack if TeamSpeak is installed on this computer."
    } else {
        "TeamSpeak's sounds are read from TeamSpeak on this computer and played equally loud. \
         It has none for stream viewers, so they get its stream sounds, a little higher-pitched."
    };
    Section::boxed("sounds", TITLE, TERMS, rows).note(group_note(t, note))
}

fn typing_row(s: &App, t: &Theme, k: &Kit) -> Row {
    item(
        "Typing suppression",
        "typing suppression keyboard clicks clatter rnnoise noise",
        form_row(
            t,
            "Typing suppression",
            Some("Removes keyboard clicks and other clatter."),
            switch(
                "typing-suppression-switch",
                "Typing suppression",
                s.audio_processing.typing_suppression,
                true,
                k,
                |s, on| processing_with(s, |o| o.typing_suppression = on),
            ),
        )
        .key("typing-suppression"),
    )
}

fn processing_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    if !audio_processing::AVAILABLE {
        return vec![
            item(
                "Noise suppression and echo cancellation",
                "noise suppression echo cancellation gain",
                form_row(
                    t,
                    "Noise suppression and echo cancellation",
                    Some("Available on Mac and Windows. Saved effects are not applied here."),
                    el(),
                ),
            ),
            typing_row(s, t, k),
        ];
    }
    let options = s.audio_processing;
    let levels: Vec<String> = audio_processing::SuppressionLevel::ALL
        .iter()
        .map(ToString::to_string)
        .collect();
    let rows = [
        form_row(
            t,
            "Noise suppression",
            Some("Reduces steady background noise such as fans and hum."),
            switch(
                "noise-suppression-switch",
                "Noise suppression",
                options.noise_suppression,
                true,
                k,
                |s, on| processing_with(s, |o| o.noise_suppression = on),
            ),
        )
        .key("noise-suppression"),
        form_row(
            t,
            "Suppression level",
            Some("Higher levels remove more noise and some voice."),
            picker(
                k,
                s,
                "suppression-level",
                levels,
                Some(options.suppression_level.to_string().as_str()),
                "Choose…",
                options.noise_suppression,
                size::FORM_CONTROL,
                move |index| {
                    Message::AudioProcessing(audio_processing::Settings {
                        suppression_level: audio_processing::SuppressionLevel::ALL[index],
                        ..options
                    })
                },
                layer,
            ),
        )
        .key("suppression-level"),
        form_row(
            t,
            "Automatic gain",
            Some("Evens out your microphone level."),
            switch(
                "automatic-gain-switch",
                "Automatic gain",
                options.automatic_gain,
                true,
                k,
                |s, on| processing_with(s, |o| o.automatic_gain = on),
            ),
        )
        .key("automatic-gain"),
        form_row(
            t,
            "Echo cancellation",
            Some("Experimental. Removes Flexspeak’s playback from your microphone in calls."),
            switch(
                "echo-cancellation-switch",
                "Echo cancellation",
                options.echo_cancellation,
                true,
                k,
                |s, on| processing_with(s, |o| o.echo_cancellation = on),
            ),
        )
        .key("echo-cancellation"),
    ];
    let names = [
        ("Noise suppression", "background fans hum"),
        ("Suppression level", "noise strength"),
        ("Automatic gain", "control volume loudness"),
        ("Echo cancellation", "playback feedback"),
    ];
    let mut rows: Vec<Row> = rows
        .into_iter()
        .zip(names)
        .map(|(e, (title, terms))| item(title, terms, e))
        .collect();
    // After noise suppression: it is the second, stronger pass.
    rows.insert(2, typing_row(s, t, k));
    rows
}

fn transmission_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let settings = s.transmission;
    let modes: Vec<String> = transmission::Mode::ALL
        .iter()
        .map(ToString::to_string)
        .collect();
    let ptt_key = s.keybinds.push_to_talk.trim();
    let detail: String = match settings.mode {
        transmission::Mode::Continuous => "Sends whenever you are unmuted.".into(),
        transmission::Mode::PushToTalk if !shortcuts::supported() => {
            "Global shortcuts are unavailable here. Choose another mode.".into()
        }
        transmission::Mode::PushToTalk if ptt_key.is_empty() => "Set a key below to talk.".into(),
        transmission::Mode::PushToTalk => format!("Hold {ptt_key} to talk while unmuted."),
        transmission::Mode::VoiceActivation if !audio_processing::AVAILABLE => {
            "Speech detection needs Mac or Windows. Choose another mode.".into()
        }
        transmission::Mode::VoiceActivation => {
            "Sends when speech is detected above the threshold.".into()
        }
    };
    let mut rows = vec![(
        "Transmission",
        form_row(
            t,
            "Transmission",
            Some(detail.as_str()),
            picker(
                k,
                s,
                "transmission-mode",
                modes,
                Some(settings.mode.to_string().as_str()),
                "Choose…",
                true,
                size::FORM_CONTROL,
                move |index| {
                    Message::Transmission(transmission::Settings {
                        mode: transmission::Mode::ALL[index],
                        ..settings
                    })
                },
                layer,
            ),
        )
        .key("transmission-mode"),
    )];
    // The key itself, so push-to-talk is set up in one place.
    if settings.mode == transmission::Mode::PushToTalk && shortcuts::supported() {
        rows.push((
            "Push-to-talk key",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::PushToTalk,
                "Push-to-talk key",
                None,
            )
            .key("transmission-ptt-key"),
        ));
    }
    match settings.mode {
        transmission::Mode::Continuous => {}
        transmission::Mode::PushToTalk => rows.push((
            "Release delay",
            form_row(
                t,
                format!("Release delay · {} ms", settings.ptt_release_ms),
                Some("Keeps sending briefly after you let go."),
                trailing(slider(
                    t,
                    "ptt-release",
                    "Push-to-talk release delay",
                    i32::from(settings.ptt_release_ms),
                    format!("{} milliseconds", settings.ptt_release_ms),
                    Range {
                        min: 0,
                        max: 500,
                        step: 25,
                        key_step: 25,
                    },
                    |s| i32::from(s.transmission.ptt_release_ms),
                    move |value| {
                        Message::Transmission(transmission::Settings {
                            ptt_release_ms: value.clamp(0, 500) as u16,
                            ..settings
                        })
                    },
                )),
            )
            .key("ptt-release"),
        )),
        transmission::Mode::VoiceActivation => rows.push((
            "Voice threshold",
            form_row(
                t,
                format!("Voice threshold · {} dBFS", settings.voice_threshold_db),
                Some("Move right to require a louder voice."),
                trailing(slider(
                    t,
                    "voice-threshold",
                    "Voice activation threshold",
                    i32::from(settings.voice_threshold_db),
                    format!("{} decibels", settings.voice_threshold_db),
                    Range {
                        min: -60,
                        max: 0,
                        step: 1,
                        key_step: 2,
                    },
                    |s| i32::from(s.transmission.voice_threshold_db),
                    move |value| {
                        Message::Transmission(transmission::Settings {
                            voice_threshold_db: value.clamp(-60, 0) as i16,
                            ..settings
                        })
                    },
                )),
            )
            .key("voice-threshold"),
        )),
    }
    rows.into_iter()
        .map(|(title, e)| {
            item(
                title,
                "transmission mode push to talk voice activation continuous",
                e,
            )
        })
        .collect()
}

/// Operating-system access, with its note. Onboarding shows it too.
/// The permission rows for setup, whose step title already says Permissions.
pub fn permissions(s: &App, t: &Theme) -> El {
    let section = permission_section(s, t);
    col()
        .key(section.key)
        .w_full()
        .gap(8.0)
        .child(group(t, section.rows.into_iter().filter_map(|row| row.el)))
        .children(section.note)
}

fn permission_section(s: &App, t: &Theme) -> Section {
    use permissions::Status;
    let enabled = s.permissions.pending.is_none() && s.idle();
    let mut rows = Vec::new();
    for kind in permissions::Kind::ALL {
        let status = s.permissions.status[kind.index()];
        let pending = s.permissions.pending == Some(kind);
        let detail = match &s.permissions.messages[kind.index()] {
            Some(message) => format!("{} {message}", kind.detail()),
            None => kind.detail().to_owned(),
        };
        let mut controls = row().gap(size::GAP).center_y();
        if pending {
            controls = controls.child(super::widgets::pulse(t.accent));
        }
        controls = controls.child(status_pill(t, status));
        // Once denied, the OS won't ask again: the switch lives in its privacy settings.
        let give = match status {
            Status::NotDetermined | Status::Unknown => Some(Message::RequestPermission(kind)),
            Status::Denied => Some(Message::OpenPermissionSettings(kind)),
            Status::Granted | Status::NotRequired => None,
        };
        if let Some(give) = give {
            controls = controls.child(button(
                t,
                "request",
                "Give Access",
                None,
                Variant::Primary,
                enabled.then_some(give),
            ));
        }
        if cfg!(any(target_os = "macos", windows)) && status != Status::NotRequired {
            controls = controls.child(icon_button(
                t,
                "os-settings",
                &icons::SETTINGS,
                "Open system settings",
                Variant::Ghost,
                enabled.then_some(Message::OpenPermissionSettings(kind)),
            ));
        }
        rows.push(item(
            kind.title(),
            format!(
                "{} {detail} {} access privacy",
                kind.title(),
                status.label()
            ),
            form_row(t, kind.title(), Some(detail.as_str()), controls)
                .key(format!("permission-{}", kind.index())),
        ));
    }
    let mut note = String::from("Your operating system controls access; you can change it later.");
    if cfg!(target_os = "macos") {
        note.push_str(" This build appears as Flexspeak in Privacy & Security. macOS may ask you to reopen the app after allowing screen recording.");
    }
    if !s.idle() {
        note.push_str(" Disconnect or stop the local test before requesting access.");
    }
    Section::boxed("permissions", "Permissions", "privacy access", rows).note(group_note(t, note))
}

/// A shortcut and its Change button; pressed, the row listens for the new key combination.
fn shortcut_row(
    s: &App,
    t: &Theme,
    k: &Kit,
    binding: shortcuts::Binding,
    label: &str,
    detail: Option<&str>,
) -> El {
    let Some(capture) = s.key_capture.as_ref().filter(|c| c.binding == binding) else {
        let current = s.keybind_draft.get(binding).trim();
        // Another app holding the key says so on its row, in place of the explanation.
        let detail = if s.taken_shortcuts.contains(&binding) && !current.is_empty() {
            Some("In use by another app")
        } else {
            detail
        };
        let shown = row()
            .key("shortcut-value")
            .grow(1.0)
            .min_w(0.0)
            .h(size::CONTROL)
            .px(10.0)
            .center_y()
            .radius(radius::CONTROL)
            .fill(t.wash(0.05))
            .border(1.0, t.hairline)
            .child(
                text(if current.is_empty() {
                    "Not set"
                } else {
                    current
                })
                .font(ty::NUMERIC)
                .color(if current.is_empty() { t.faint } else { t.text })
                .truncate_fade(),
            );
        let change = button(
            t,
            &format!("change-{binding:?}"),
            "Change",
            None,
            Variant::Secondary,
            Some(Message::RecordShortcut(binding)),
        );
        return form_row(
            t,
            label,
            detail,
            trailing(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(shown)
                    .child(change),
            ),
        );
    };
    let recorder = TextInput::new(&s.ui.key_capture)
        .placeholder("Press a shortcut…")
        .label(format!("Press the new shortcut for {label}"))
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.key_capture)
        // Taking Return here keeps it from pressing the window's default button.
        .on_submit(|_: &mut App, _: &mut Tx| {})
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let recorded = shortcuts::record(key, tx.physical_key());
            dispatch(s, tx, Message::Recorded(recorded));
            true
        })
        .build(k);
    let mut control = col().w_full().gap(4.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).child(recorder))
            .child(button(
                t,
                "cancel-recording",
                "Cancel",
                None,
                Variant::Secondary,
                Some(Message::CancelRecording),
            )),
    );
    if let Some(error) = &capture.error {
        control = control.child(super::widgets::error_text(t, error.clone()));
    }
    form_row(
        t,
        label,
        Some("Esc to cancel · Backspace to clear"),
        trailing(control),
    )
}

/// The mute, deafen and push-to-talk shortcuts. Onboarding shows it too.
pub fn shortcut_settings(s: &App, t: &Theme, k: &Kit) -> El {
    shortcut_section(s, t, k).render(t, None)
}

fn shortcut_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let section = Section::boxed(
        "shortcuts",
        "Keyboard Shortcuts",
        "hotkeys keybinds keys",
        vec![
            item(
                "Toggle microphone",
                "toggle microphone mute unmute",
                shortcut_row(s, t, k, shortcuts::Binding::Mute, "Toggle microphone", None),
            ),
            item(
                "Toggle deafen",
                "toggle deafen undeafen",
                shortcut_row(s, t, k, shortcuts::Binding::Deafen, "Toggle deafen", None),
            ),
            item(
                "Push to talk",
                "push to talk ptt hold transmit",
                shortcut_row(
                    s,
                    t,
                    k,
                    shortcuts::Binding::PushToTalk,
                    "Push to talk",
                    Some("Held, not toggled. Used in push-to-talk mode."),
                ),
            ),
        ],
    );
    // Only trouble needs a note: the rows already say which keys do what.
    match &s.shortcut_error {
        Some(error) => section.note(
            super::widgets::error_text(t, format!("Global shortcuts unavailable: {error}")).px(2.0),
        ),
        None => section,
    }
}
