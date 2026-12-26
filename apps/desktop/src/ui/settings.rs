//! The Settings window, and the sections onboarding reuses: audio, permissions and shortcuts.
//!
//! Settings floats over the window as a modal panel: categories and search lead, the chosen
//! category's sections trail. Every section is a list of rows with a title and search terms, so
//! a query lists the rows it finds across all categories in place of the categories, and
//! choosing one opens its category at that row.

mod account_page;
mod bookmarks;
mod contacts;
mod extras_page;
mod whisper_page;

use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;

use rune::{Color, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Select, SelectOption, Switch, TextInput};

use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{
    Range, Variant, button, choice, choice_of_words, divider, faint, field, form_row,
    form_row_with, group, group_note, group_title, icon_button, labelled, live_meter,
    percent_slider, picker, scroll_page, slider, threshold_slider, with_figure,
};
use super::{dispatch, icons, send, updates};
use crate::audio::DeviceChoice;
use crate::extras::Extra;
use crate::settings::{Appearance, ColorScheme, ThemeName};
use crate::{
    App, Message, SettingsPage, audio_processing, keyboard, permissions, shortcuts, transmission,
};

/// How wide a row's trailing control is. In a small window it leaves more of the row to the words
/// beside it.
fn control_width(s: &App) -> f32 {
    if s.settings_page.is_some() && narrow(s.window_size.0) {
        260.0
    } else {
        size::FORM_CONTROL
    }
}

/// A trailing control at the form's control width.
fn trailing(s: &App, e: El) -> El {
    el().w(control_width(s)).child(e)
}

/// A part of a page that starts folded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    Sounds(crate::sounds::Group),
    Contacts(crate::contacts::Standing),
    MoreThemes,
}

/// One row of a section, what a search result calls it and the words that find it.
struct Row {
    /// Empty for a row with no name of its own: finding it offers its section.
    title: String,
    terms: String,
    /// `None` for what search finds by its own name without a row of its own: a sound or a person
    /// folded away inside `fold`, or a theme, which is a card inside the row at `at`.
    el: Option<El>,
    /// What has to be open for the row to show.
    fold: Option<Fold>,
    /// The key a result opens at, when that isn't this row.
    at: Option<String>,
    /// What tells the row apart in its section, where its title may be another's too.
    id: Option<String>,
}

impl Row {
    /// Its key in the section keyed `section`.
    fn key(&self, section: &str) -> String {
        row_key(section, self.id.as_ref().unwrap_or(&self.title))
    }
}

fn item(title: impl Into<String>, terms: impl Into<String>, el: El) -> Row {
    Row {
        title: title.into(),
        terms: terms.into(),
        el: Some(el),
        fold: None,
        at: None,
        id: None,
    }
}

/// Something search finds by `title` alone, opening at the key `at`.
fn found_at(title: impl Into<String>, at: impl Into<String>) -> Row {
    Row {
        title: title.into(),
        terms: String::new(),
        el: None,
        fold: None,
        at: Some(at.into()),
        id: None,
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
    /// Whether the title stands over the rows. One that would only repeat its page's name is
    /// left to the header.
    titled: bool,
    /// A control at the end of the title's line, for what goes for the whole section.
    action: Option<El>,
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
            titled: true,
            action: None,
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

    fn untitled(mut self) -> Self {
        self.titled = false;
        self
    }

    fn action(mut self, action: El) -> Self {
        self.action = Some(action);
        self
    }

    /// Whether a result can name the section: its title stands on `page`, over the rows or in the
    /// header. Of one with a row that has no name, the section is all there is to find.
    fn named_on(&self, page: SettingsPage) -> bool {
        self.titled
            || self.title == page.title()
            || self.rows.iter().any(|row| row.title.is_empty())
    }

    /// What `query` finds here on `page`: the section when it is named or one of its untitled
    /// rows is, and every titled row. The words may be spread over a row, its section and its
    /// category, so "sound output" finds Output, but the category's name alone doesn't bring up
    /// everything in it.
    fn find(&self, page: SettingsPage, query: &str, hits: &mut Vec<Hit>) {
        let own = format!("{} {}", self.title, self.terms);
        let around = format!("{} {own}", page.title());
        let mut whole = matches(&around, query) && touches(&own, query);
        let mut rows = Vec::new();
        for row in &self.rows {
            // What has no row of its own is found by its name alone, so naming the section
            // lists its rows and not every sound or theme in them.
            let found = match row.el {
                Some(_) => {
                    let words = format!("{} {}", row.title, row.terms);
                    matches(&format!("{around} {words}"), query)
                        && touches(&format!("{own} {words}"), query)
                }
                None if row.at.is_some() => matches(&format!("{} {}", row.title, row.terms), query),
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
                    key: row.at.clone().unwrap_or_else(|| row.key(self.key)),
                    title: row.title.clone(),
                    fold: row.fold,
                });
            }
        }
        if whole && self.named_on(page) {
            hits.push(Hit {
                page,
                rank: rank(self.title, &around, query),
                key: title_key(self.key),
                title: self.title.to_owned(),
                fold: None,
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
        let keys: Vec<String> = self.rows.iter().map(|row| row.key(self.key)).collect();
        let rows: Vec<El> = self
            .rows
            .into_iter()
            .zip(keys)
            .filter_map(|(row, key)| row.el.map(|e| mark(&key, e)))
            .collect();
        let mut e = col().key(self.key).w_full().gap(8.0);
        let title = title_key(self.key);
        if self.titled {
            let line = group_title(t, self.title);
            e = e.child(mark(
                &title,
                match self.action {
                    Some(action) => row()
                        .w_full()
                        .center_y()
                        .child(line.grow(1.0))
                        // Centred on the title's words, which stand 6 pt down, without making
                        // the line taller, and ending where the controls under it end.
                        .child(action.mt(-1.0).mb(-7.0).mr(size::CARD_PAD)),
                    None => line,
                },
            ));
        }
        e = match (self.boxed, self.titled) {
            (true, true) => e.child(group(t, rows)),
            // With no title of its own, the box is what a result for the section opens at.
            (true, false) => e.child(mark(&title, group(t, rows))),
            (false, _) => e.children(rows),
        };
        if let Some(note) = self.note {
            e = e.child(note);
        }
        e
    }
}

/// One search result: a row, a section or a whole category, and where it is.
#[derive(Clone)]
struct Hit {
    page: SettingsPage,
    title: String,
    /// The key of what it opens on the page; empty for the category itself.
    key: String,
    fold: Option<Fold>,
    /// How well the title answers the query; higher leads.
    rank: u8,
}

/// Whether every word of `query` appears in `haystack`, whatever the case: "push-to-talk" finds
/// "Push to talk", and "notifications" what only says notification. An empty query finds all.
pub(super) fn matches(haystack: &str, query: &str) -> bool {
    let haystack = plain(haystack);
    plain(query)
        .split_whitespace()
        .all(|word| holds(&haystack, word))
}

/// Whether any word of `query` appears in `haystack`, by the same rules.
fn touches(haystack: &str, query: &str) -> bool {
    let haystack = plain(haystack);
    plain(query)
        .split_whitespace()
        .any(|word| holds(&haystack, word))
}

pub(super) fn plain(words: &str) -> String {
    words.to_lowercase().replace('-', " ")
}

fn holds(haystack: &str, word: &str) -> bool {
    let one = word.strip_suffix('s').filter(|one| one.len() > 2);
    haystack.contains(word) || one.is_some_and(|one| haystack.contains(one))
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
fn search(s: &App, t: &Theme, k: &Kit, query: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    // The sections are built only to be read, so the menus they open go nowhere.
    let mut menus = Vec::new();
    for page in SettingsPage::ALL
        .into_iter()
        .filter(|page| offered(s, *page))
    {
        let before = hits.len();
        for section in sections(s, t, k, &mut menus, page) {
            section.find(page, query, &mut hits);
        }
        // The category itself, unless something in it is called the same.
        if matches(page.title(), query)
            && hits[before..].iter().all(|hit| hit.title != page.title())
        {
            hits.push(Hit {
                page,
                rank: rank(page.title(), "", query),
                key: String::new(),
                title: page.title().to_owned(),
                fold: None,
            });
        }
    }
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.rank));
    hits
}

/// Opens the field for what you are called on the server on screen, ready to type in: the
/// server's own, where it has one, or the nickname all the others go by.
pub(super) fn change_nickname(s: &mut App, tx: &mut Tx) {
    let address = s.server().address.trim();
    let own = s
        .servers
        .iter()
        .position(|server| server.address.trim() == address && server.own_nickname().is_some());
    // Selected, so that what is typed takes the old one's place.
    let select = |field: &mut rune::TextEdit| {
        (field.anchor, field.focus) = (0, field.text.len());
        field.focused = true;
    };
    if let Some(index) = own {
        dispatch(s, tx, Message::EditServer(index));
        s.sync_fields();
        select(&mut s.ui.server_nickname);
        return;
    }
    let hit = Hit {
        page: SettingsPage::Servers,
        title: "Nickname".to_owned(),
        key: row_key("identity", "Nickname"),
        fold: None,
        rank: 0,
    };
    open_hit(s, tx, &hit);
    s.sync_fields();
    select(&mut s.ui.nickname);
    // Of two fields that want the cursor, the first on the page would get it.
    s.ui.settings_search.focused = false;
}

/// Opens a result's category at its row and marks the row for a moment.
fn open_hit(s: &mut App, tx: &mut Tx, hit: &Hit) {
    match hit.fold {
        Some(Fold::Sounds(group)) => {
            s.ui.sound_groups.insert(group);
        }
        Some(Fold::Contacts(standing)) => {
            s.ui.all_contacts.insert(standing);
        }
        Some(Fold::MoreThemes) => s.ui.more_themes = Some(true),
        None => {}
    }
    dispatch(s, tx, Message::OpenSettings(hit.page));
    if hit.key.is_empty() {
        return;
    }
    s.ui.settings_jumps += 1;
    let jump = s.ui.settings_jumps;
    s.ui.settings_target = Some((hit.key.clone(), jump));
    tx.scroll_center_in("settings-scroll", hit.key.clone());
    super::execute(
        s,
        tx,
        super::Task::Perform(Box::new(move || {
            std::thread::sleep(super::MARKED);
            Message::SettingsTargetSeen(jump)
        })),
    );
}

fn page_icon(page: SettingsPage) -> &'static Icon {
    match page {
        SettingsPage::Servers => &icons::SERVER,
        SettingsPage::Friends => &icons::USERS,
        SettingsPage::Appearance => &icons::PALETTE,
        SettingsPage::Chat => &icons::MESSAGE,
        SettingsPage::Streaming => &icons::MONITOR_UP,
        SettingsPage::Extras => &icons::BLOCKS,
        SettingsPage::Microphone => &icons::MIC,
        SettingsPage::Sound => &icons::VOLUME_2,
        SettingsPage::Shortcuts => &icons::KEYBOARD,
        SettingsPage::Whisper => &icons::WHISPER,
        SettingsPage::Permissions => &icons::SHIELD,
        SettingsPage::Account => &icons::USER,
        SettingsPage::General => &icons::SETTINGS,
        SettingsPage::Updates => &icons::DOWNLOAD,
        SettingsPage::Diagnostics => &icons::TRIANGLE_ALERT,
    }
}

/// The sidebar's headings: which categories follow each one.
const NAV: &[(Option<&str>, &[SettingsPage])] = &[
    (
        None,
        &[
            SettingsPage::Servers,
            SettingsPage::Appearance,
            SettingsPage::Chat,
            SettingsPage::Streaming,
            SettingsPage::Extras,
            SettingsPage::Whisper,
            SettingsPage::Friends,
        ],
    ),
    (
        Some("Voice"),
        &[
            SettingsPage::Microphone,
            SettingsPage::Sound,
            SettingsPage::Shortcuts,
        ],
    ),
    (
        Some("App"),
        &[
            SettingsPage::Account,
            SettingsPage::General,
            SettingsPage::Updates,
            SettingsPage::Permissions,
            SettingsPage::Diagnostics,
        ],
    ),
];

fn sections(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, page: SettingsPage) -> Vec<Section> {
    match page {
        SettingsPage::Servers => vec![servers_section(s, t, k), identity_section(s, t, k)],
        SettingsPage::Friends => contacts::sections(s, t),
        SettingsPage::Appearance => appearance_sections(s, t, k),
        SettingsPage::Chat => chat_sections(s, t, k),
        SettingsPage::Streaming => vec![watching_section(s, t, k), streaming_section(s, t, k)],
        SettingsPage::Microphone => vec![
            Section::boxed(
                "microphone",
                "Device",
                "audio sound capture",
                microphone_rows(s, t, k, layer),
            ),
            transmission_section(s, t, k, layer),
            Section::boxed(
                "processing",
                "Processing",
                "audio voice filter",
                processing_rows(s, t, k, layer),
            ),
            muting_section(s, t, k),
        ],
        SettingsPage::Sound => {
            let mut playback = playback_rows(s, t, k, layer);
            playback.push(even_out_voices_row(s, t, k));
            let mut sections = vec![Section::boxed(
                "playback",
                "Playback",
                "audio sound",
                playback,
            )];
            sections.extend(sound_sections(s, t, k, layer));
            sections.push(whisper_page::to_you(s, t, k));
            sections
        }
        SettingsPage::Shortcuts => {
            let mut section = shortcut_section(s, t, k);
            section.rows.push(extra_modifiers_row(s, t, k));
            vec![section]
        }
        SettingsPage::Extras => extras_page::sections(s, t, k),
        SettingsPage::Whisper => whisper_page::sections(s, t, k),
        SettingsPage::Permissions => vec![permission_section(s, t)],
        SettingsPage::Updates => vec![
            update_section(s, t, k),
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
        SettingsPage::Account => account_page::sections(s, t, k),
        SettingsPage::General => vec![window_section(s, t, k)],
        SettingsPage::Diagnostics => vec![
            diagnostics_section(s, t, k),
            file_section(s, t),
            error_log_section(s, t),
        ],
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
        ),
    ];
    Section::boxed(
        "diagnostics",
        "Diagnostics",
        "diagnostics debug logging log files bug report",
        rows,
    )
    .untitled()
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
            (!any).then_some("Nothing has gone wrong."),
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

/// The Settings window's widest: past it, a row's control would stand too far from its name.
const PANEL: f32 = 936.0;

/// The floating Settings window, when it is open. Its menus go above it in `layer`. It takes
/// every press while it is open, so the `notices` over it belong to it.
pub fn window(s: &App, t: &Theme, k: &Kit, notices: Option<El>, layer: &mut Vec<El>) {
    let Some(page) = s.settings_page else {
        return;
    };
    let query = s.settings_query.trim();
    let searching = !query.is_empty();
    let mut menus = Vec::new();
    let hits: Rc<[Hit]> = if searching {
        search(s, t, k, query).into()
    } else {
        Rc::from([])
    };
    let target = s.ui.settings_target.as_ref().map(|(key, _)| key.as_str());
    let content = col()
        .key("page")
        .w_full()
        .padding(size::PAGE)
        .gap(18.0)
        .children(
            sections(s, t, k, &mut menus, page)
                .into_iter()
                .map(|section| section.render(t, target)),
        );
    let content = if page == SettingsPage::Whisper {
        whisper_page::drop_zone(content)
    } else {
        content
    };
    let margin = panel_margin(s.window_size.0);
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
        .max_w(PANEL)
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
                nav(s, t, k, page)
            },
            sidebar_width(s.window_size.0),
        ))
        .child(el().w(1.0).h_full().fill(t.hairline).a11y_hidden())
        .child(main)
        .modal(true, |s: &mut App| {
            let _ = s.update(Message::CloseSettings);
            s.sync_fields();
        });
    let panel = match notices {
        Some(notices) => panel.portal(super::notices::OVER_SETTINGS, notices),
        None => panel,
    };
    let panel = super::take_buttons(s, panel);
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
            .padding(margin)
            // Windows draws its window buttons over the top band; keep Save and Close clear.
            .pt(if cfg!(windows) { size::HEADER } else { margin })
            .center()
            .child(panel),
    );
    layer.extend(menus);
    server_dialog(s, t, k, layer);
    whisper_page::dialogs(s, t, k, layer);
    contacts::dialog(s, t, k, layer);
    bookmarks::dialog(s, t, k, layer);
}

/// Below the default width, the panel keeps a smaller margin and a narrower sidebar.
fn narrow(window: f32) -> bool {
    window < 900.0
}

/// The room around the panel.
fn panel_margin(window: f32) -> f32 {
    if narrow(window) { 16.0 } else { 28.0 }
}

fn sidebar_width(window: f32) -> f32 {
    if narrow(window) { 204.0 } else { 232.0 }
}

fn sidebar(t: &Theme, search: El, list: El, width: f32) -> El {
    col()
        .key("settings-sidebar")
        .w(width)
        .h_full()
        .fill(t.chrome)
        .padding(10.0)
        .gap(6.0)
        .child(search)
        .child(list)
}

/// Whether there is such a page here: a build that knows no backend has no accounts, where the
/// system asks about nothing but the microphone its answer stands on that page, and an extra has
/// one only while it is on.
fn offered(s: &App, page: SettingsPage) -> bool {
    use permissions::{Kind, Status};
    match page {
        SettingsPage::Account => s.monster.online(),
        SettingsPage::Permissions => [Kind::Screen, Kind::SystemAudio]
            .into_iter()
            .any(|kind| s.permissions.status[kind.index()] != Status::NotRequired),
        _ => Extra::with_page(page).is_none_or(|extra| s.extra_on(extra)),
    }
}

/// The categories under their headings. In a small window they stand closer, and scroll if they
/// still don't fit.
fn nav(s: &App, t: &Theme, k: &Kit, page: SettingsPage) -> El {
    let height = if narrow(s.window_size.0) { 28.0 } else { 32.0 };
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
                    .pt(height - 18.0)
                    .pb(4.0),
            );
        }
        for &p in pages.iter().filter(|page| offered(s, **page)) {
            nav = nav.child(nav_item(t, p, p == page).h(height));
        }
    }
    el().key("settings-nav-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroll_page(k, "settings-nav-scroll", nav))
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
    let place = if hit.key.is_empty() {
        "Category"
    } else {
        hit.page.title()
    };
    row()
        .key(format!("result-{index}"))
        .role("option")
        .label(format!("{}, {place}", hit.title))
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
                        .w_full()
                        .max_lines(2)
                        .a11y_hidden(),
                )
                .child(
                    text(place)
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
    // The key that leads here, while the keyboard is elsewhere.
    if s.settings_query.is_empty() && !s.ui.settings_search.focused {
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
        // One that is an extra's stands under Extras.
        .pl(if Extra::with_page(page).is_some() {
            26.0
        } else {
            10.0
        })
        .pr(10.0)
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
        // On the line of the sections' titles.
        .pl(size::PAGE + 2.0)
        .pr(6.0)
        .gap(size::GAP)
        .center_y()
        .child(
            text(current)
                .font(ty::HEADING)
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
                            .font(ty::BODY_STRONG)
                            .color(t.text)
                            .truncate_fade()
                            .min_w(0.0),
                    )
                    .children(session.map(|session| {
                        badge(
                            t,
                            if session.connected && !session.stopping {
                                "Connected"
                            } else {
                                session.progress()
                            },
                        )
                    })),
            );
            if let Some(known) = server.subtitle() {
                names = names.child(text(known).font(ty::CAPTION).color(t.faint).truncate_fade());
            }
            if let Some(channel) = &server.default_channel {
                names = names.child(
                    text(format!("Joins {}", channel.name))
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                );
            }
            if let Some(nickname) = server.own_nickname() {
                names = names.child(
                    text(format!("Nickname: {nickname}"))
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade(),
                );
            }
            if !server.identity.is_empty() {
                let gone = || "Its identity isn't on this computer".to_owned();
                let name = s.identities.name(&server.identity);
                let here = name.is_some();
                names = names.child(
                    text(name.map_or_else(gone, |name| format!("Identity: {name}")))
                        .font(ty::CAPTION)
                        .color(if here { t.faint } else { t.fair })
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
                .child(super::home::saved_tile(s, server.title(), &server.address))
                .child(names)
                // First of the controls, so those of a server you are on, which has none,
                // stand under the others' all the same.
                .children(session.is_none().then(|| {
                    button(
                        t,
                        &format!("connect-server-{index}"),
                        "Connect",
                        Some(&icons::CONNECT),
                        Variant::Secondary,
                        Some(Message::Connect(index)),
                    )
                }))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .help(if crate::secret::AVAILABLE {
                            "Connects when Flexspeak opens. One with a password needs it \
                             remembered."
                        } else {
                            "Connects when Flexspeak opens. One with a password can't, as \
                             passwords aren't saved."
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
                .child(icon_button(
                    t,
                    &format!("edit-server-{index}"),
                    &icons::PENCIL,
                    format!("Edit {}", server.title()),
                    Variant::Secondary,
                    Some(Message::EditServer(index)),
                ));
            Row {
                // Two servers can call themselves the same.
                id: Some(server.address.clone()),
                ..item(
                    server.title(),
                    format!(
                        "server {} {} {} auto connect autoconnect launch startup password \
                         default channel icon picture nickname",
                        server.name, server.own_name, server.address
                    ),
                    e,
                )
            }
        })
        .collect();
    rows.push(found_at("Add server", title_key("servers")));
    let import = bookmarks::import_button(s, t);
    if import.is_some() {
        rows.push(found_at(bookmarks::IMPORT, title_key("servers")));
    }
    let section = Section::boxed(
        "servers",
        "Saved Servers",
        "servers list bookmarks address hostname",
        rows,
    )
    // Where the saved servers' card has it while you're disconnected.
    .action(row().gap(2.0).children(import).child(icon_button(
        t,
        "add-server-settings",
        &icons::PLUS,
        "Add server",
        Variant::Ghost,
        Some(Message::AddServer),
    )));
    match bookmarks::note(s, t) {
        Some(note) => section.note(note),
        None => section,
    }
}

/// A word beside a name in the accent colour: the server in use.
fn badge(t: &Theme, label: &str) -> El {
    text(label.to_owned()).font(ty::CAPTION).color(t.accent)
}

fn identity_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let mut control = col().w(control_width(s)).gap(4.0).child(field(
        k,
        &s.ui.nickname,
        |s| &mut s.ui.nickname,
        "Nickname",
        Some(Message::Nickname as fn(String) -> Message),
        Some(Message::CommitNickname),
    ));
    if let Some(error) = &s.nickname_error {
        control = control.child(super::widgets::error_text(t, error.clone()).key("nickname-error"));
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
    let import = row()
        .gap(size::GAP)
        .children((!s.identities.teamspeak.is_empty()).then(|| {
            button(
                t,
                "import-identities",
                if s.identities.importing {
                    "Importing…"
                } else {
                    "Import"
                },
                Some(&icons::DOWNLOAD),
                Variant::Secondary,
                (!s.identities.importing).then_some(Message::ImportIdentities),
            )
            .help("From TeamSpeak on this computer, which keeps its own")
        }))
        .child(
            button(
                t,
                "import-identity-file",
                "From a File…",
                None,
                Variant::Secondary,
                (!s.identities.importing).then_some(Message::PickIdentityFiles),
            )
            .help("A file TeamSpeak 3 exported in Tools, Identities"),
        );
    let mut rows = vec![
        item(
            "Nickname",
            "nickname name username identity",
            form_row(t, "Nickname", elsewhere.as_deref(), control),
        ),
        item(
            "TeamSpeak identities",
            "teamspeak identities identity import export file ini groups permissions uid unique id key",
            col()
                .w_full()
                .child(form_row(
                    t,
                    "TeamSpeak identities",
                    Some("Choose one for each server in Edit Server."),
                    import,
                ))
                .children(
                    identity_note(s, t)
                        .map(|note| note.key("identities-note").px(size::CARD_PAD).pb(12.0)),
                ),
        ),
    ];
    let names = crate::identities::names(&s.identities.kept);
    rows.extend(
        s.identities
            .kept
            .iter()
            .zip(names)
            .map(|(kept, name)| identity_row(s, t, kept, name)),
    );
    Section::boxed("identity", "Identity", "you profile", rows)
}

/// How the last import or removal went.
fn identity_note(s: &App, t: &Theme) -> Option<El> {
    Some(match s.identities.note.as_ref()? {
        Ok(done) => labelled(&icons::CHECK, done.clone(), t.good),
        Err(problem) => super::widgets::error_text(t, problem.clone()),
    })
}

/// One identity brought over from TeamSpeak: its name, level and uid, who it is used for, and
/// the way to remove it.
fn identity_row(s: &App, t: &Theme, kept: &crate::identities::Kept, name: String) -> Row {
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
                    format!("Security level {} · Not used yet", kept.level)
                } else {
                    format!("Security level {} · {}", kept.level, used.join(", "))
                }))
                .child(line(kept.uid.clone()).help("Unique ID on TeamSpeak 3 servers")),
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

/// Said wherever an identity is chosen.
pub(super) const IDENTITY_HELP: &str = "How the server recognizes you, and the groups it gave you.";

/// Which identity to be on a server, for its dialog and for setup. Nothing while Flexspeak's own
/// is the only one there is and no TeamSpeak is here to bring others from. The open list goes on
/// top of `layer`, so a dialog adds its own part first.
pub(super) fn identity_field(
    s: &App,
    t: &Theme,
    k: &Kit,
    chosen: &str,
    enabled: bool,
    width: f32,
    layer: &mut Vec<El>,
) -> Option<El> {
    let kept = &s.identities.kept;
    let control = if kept.is_empty() && chosen.is_empty() {
        if s.identities.teamspeak.is_empty() {
            return None;
        }
        row()
            .w_full()
            .gap(size::GAP)
            .center_y()
            .child(el().grow(1.0).min_w(0.0).children(
                // Beside a label, the button leaves it no room.
                (width > size::FORM_CONTROL).then(|| {
                    text(crate::identities::OWN)
                        .font(ty::BODY)
                        .color(t.muted)
                        .truncate()
                }),
            ))
            .child(button(
                t,
                "dialog-import-identities",
                if s.identities.importing {
                    "Importing…"
                } else {
                    "Import From TeamSpeak"
                },
                Some(&icons::DOWNLOAD),
                Variant::Secondary,
                (enabled && !s.identities.importing).then_some(Message::ImportIdentities),
            ))
    } else {
        let mut names = vec![crate::identities::OWN.to_owned()];
        names.extend(crate::identities::names(kept));
        let ids: Vec<String> = std::iter::once(String::new())
            .chain(kept.iter().map(|kept| kept.id.clone()))
            .collect();
        super::widgets::picker(
            k,
            s,
            "server-identity",
            names,
            s.identities.name(chosen).as_deref(),
            "Not on this computer",
            enabled,
            width,
            move |index| Message::ServerIdentity(ids[index].clone()),
            layer,
        )
    };
    Some(
        col()
            .key("identity-field")
            .w(width)
            .gap(6.0)
            .child(control)
            .children(identity_note(s, t).map(|note| note.key("identities-note"))),
    )
}

/// The Add or Edit Server dialog, while it is open: over the Settings window, or over whatever
/// else it was opened from.
pub fn server_dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.server_editor else {
        return;
    };
    let editing = editor.index;
    let in_use = editing.is_some_and(|index| s.server_in_use(index));
    let labelled_field = |label: &str, optional: bool, field: El| {
        col()
            .w_full()
            .gap(6.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(
                        text(label.to_owned())
                            .font(ty::BODY)
                            .color(t.text)
                            .grow(1.0),
                    )
                    .children(optional.then(|| faint(t, "Optional"))),
            )
            .child(field)
    };
    // What the server calls itself, as long as the address is still that server's.
    let key = crate::onboarding::address_key;
    let own = editing
        .and_then(|index| s.servers.get(index))
        .filter(|server| key(&server.address) == key(&editor.address))
        .map_or("", |server| server.own_name.as_str());
    let picture = editor.picture.as_ref().map(|tile| tile.pixels.clone());
    let picture = picture.or_else(|| s.server_icons.of(&editor.icon, &editor.address));
    let chosen = editor.picture.is_some() || !editor.icon.is_empty();
    let called = [&editor.name, own, &editor.address];
    let called = called.into_iter().find(|name| !name.trim().is_empty());
    let face = match (picture, called) {
        // Nothing is known of it yet, so it has no initials and no color of its own.
        (None, None) => el()
            .size(size::CONTROL, size::CONTROL)
            .center()
            .fill(t.recess)
            .child(icon(&icons::SERVER, 14.0).color(t.muted)),
        (picture, called) => super::rail::face_of(
            s,
            picture,
            called.unwrap_or_default(),
            &editor.address,
            size::CONTROL,
            ty::SMALL_STRONG,
        ),
    };
    // Its picture leads its name, as in every list: the two are how the server looks here, and
    // what you are called on it is the field after them.
    let mut looks = row()
        .w_full()
        .gap(size::GAP)
        .center_y()
        .child(
            face.key("server-icon")
                .radius(radius::CONTROL)
                .a11y_hidden(),
        )
        .child(
            field(
                k,
                &s.ui.server_name,
                |s| &mut s.ui.server_name,
                if own.is_empty() {
                    "The server's own name"
                } else {
                    own
                },
                Some(Message::ServerName as fn(String) -> Message),
                Some(Message::SubmitServer),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(button(
            t,
            "pick-server-icon",
            if editor.reading {
                "Opening…"
            } else {
                "Choose Icon…"
            },
            None,
            Variant::Secondary,
            (!editor.reading).then_some(Message::PickServerIcon),
        ));
    if chosen || editor.reading {
        looks = looks.child(icon_button(
            t,
            "clear-server-icon",
            &icons::CLOSE,
            "Back to the usual icon",
            Variant::Ghost,
            Some(Message::ClearServerIcon),
        ));
    }
    const DIALOG: f32 = 440.0;
    const DIALOG_PAD: f32 = 16.0;
    let mut body = col()
        .w_full()
        .px(DIALOG_PAD)
        .pb(16.0)
        .gap(14.0)
        .child(labelled_field(
            "Address",
            false,
            field(
                k,
                &s.ui.server_address,
                |s| &mut s.ui.server_address,
                "Hostname or IP, with :port unless it's 9987",
                (!in_use).then_some(Message::ServerAddress as fn(String) -> Message),
                Some(Message::SubmitServer),
            ),
        ))
        .child(
            labelled_field("Server name", true, looks).children(
                crate::settings::also_called(&editor.name, own)
                    .map(|own| faint(t, format!("Leave it empty to show “{own}”"))),
            ),
        )
        .child(labelled_field(
            "Your nickname",
            true,
            field(
                k,
                &s.ui.server_nickname,
                |s| &mut s.ui.server_nickname,
                // The one you have there while this is empty.
                s.nickname.trim(),
                Some(Message::ServerNickname as fn(String) -> Message),
                Some(Message::SubmitServer),
            ),
        ))
        .child(labelled_field(
            "Password",
            true,
            field(
                k,
                &s.ui.server_password,
                |s| &mut s.ui.server_password,
                "Kept until you quit Flexspeak",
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
    let mut list = Vec::new();
    if let Some(field) = identity_field(
        s,
        t,
        k,
        &editor.identity,
        !in_use,
        DIALOG - 2.0 * DIALOG_PAD,
        &mut list,
    ) {
        body = body.child(labelled_field("Identity", false, field).child(faint(t, IDENTITY_HELP)));
    }
    if let Some(error) = &editor.error {
        body = body.child(super::widgets::error_text(t, error.clone()));
    } else if in_use {
        body = body.child(super::widgets::muted(
            t,
            "Disconnect from this server to change the rest or remove it.",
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
                (!editor.reading).then_some(Message::SubmitServer),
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
    .open(true)
    .fit()
    .width(DIALOG)
    .on_close(|s: &mut App| {
        let _ = s.update(Message::CancelServer);
        s.sync_fields();
    })
    .child(body.child(buttons))
    .build(k, layer);
    layer.append(&mut list);
}

/// Where the settings are kept, for editing them by hand.
fn file_section(s: &App, t: &Theme) -> Section {
    let idle = s.idle();
    let location = s
        .settings_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let damaged = s.settings_damaged.as_ref().map(|why| {
        let detail = format!("{why} {}", crate::settings::NOT_KEPT);
        let detail = super::widgets::error_text(t, detail).w_full();
        let start = button(
            t,
            "start-over",
            "Start Over",
            None,
            Variant::Secondary,
            idle.then_some(Message::StartOver),
        );
        item(
            "Settings not loaded",
            "damaged broken start over reset",
            form_row_with(
                t,
                "Settings not loaded",
                Some(detail),
                start.help(if idle {
                    "Starts with setup again and keeps the file as settings.damaged.json"
                } else {
                    "Disconnect to start over"
                }),
            ),
        )
    });
    let section = Section::boxed(
        "settings-file",
        "Settings File",
        "storage save",
        damaged
            .into_iter()
            .chain([item(
                "Location",
                "settings file location path copy json portable disk edit",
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
            )])
            .collect(),
    );
    match &s.settings_edit_problem {
        Some(why) => {
            let problem = format!("{why} {}", crate::settings::GOES_ON);
            section.note(super::widgets::error_text(t, problem).px(2.0))
        }
        None => section,
    }
}

/// The width a page's sections have, from the window's.
fn content_width(s: &App) -> f32 {
    let window = s.window_size.0;
    (window - 2.0 * panel_margin(window)).min(PANEL)
        - sidebar_width(window)
        - 1.0
        - 2.0 * size::PAGE
}

/// Cards in as many equal columns as `width` holds at `least` points each, but no more than
/// `most`. A short last row keeps the columns' width.
fn grid(width: f32, least: f32, most: usize, cards: Vec<El>) -> El {
    const GAP: f32 = 12.0;
    let columns = (((width + GAP) / (least + GAP)) as usize).clamp(1, most);
    let mut rows = col().w_full().gap(GAP);
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut line = row().w_full().gap(GAP);
        for _ in 0..columns {
            let cell = el().grow(1.0).w(0.0).min_w(0.0);
            line = line.child(match cards.next() {
                Some(card) => cell.child(card),
                None => cell.a11y_hidden(),
            });
        }
        rows = rows.child(line);
    }
    rows
}

/// This build and the next one, whether updates download by themselves, and installing Flexspeak while it runs from somewhere temporary.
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
    Section::boxed(
        "updates",
        "Updates",
        "update upgrade version release download install restart automatic about",
        rows,
    )
    .untitled()
}

/// The colour scheme, then a theme for light and one for dark. Choices apply and save at once.
fn appearance_sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let current = &s.appearance;
    let width = content_width(s);
    let schemes = grid(
        width,
        150.0,
        ColorScheme::ALL.len(),
        ColorScheme::ALL
            .into_iter()
            .map(|scheme| scheme_card(t, current, scheme))
            .collect(),
    )
    .role("radiogroup")
    .label("Colour scheme");
    let themes = grid(
        width,
        112.0,
        ThemeName::ALL.len(),
        ThemeName::ALL
            .into_iter()
            .map(|name| theme_card(t, current, name))
            .collect(),
    );
    let mut sections = vec![
        interface_section(s, t, k),
        Section::open(
            "scheme",
            "Colour Scheme",
            "appearance color light dark system mode",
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
        ),
        more_themes(s, t),
    ];
    if let Some(current) = &s.omarchy {
        sections.insert(0, omarchy_section(s, t, k, &current.name));
    }
    sections
}

/// How text chat is laid out, and what a message does while the chat is folded.
fn chat_sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    let options = s.chat_options;
    vec![
        Section::open(
            "chat-layout",
            "Chat Layout",
            "chat messages text tabs feed layout conversation private channel server",
            vec![item("", "tabs one feed", super::chat::layout_choice(s, t, k)),
            item("Conversations in the bar", 
                "conversations in the bar side by side grouped tabs scroll group channels people history",
                group(t, [form_row(
                    t,
                    "Conversations in the bar",
                    Some("Grouped, channels and people each have one place with a list."),
                    choice(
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
                    ),
                )])
                // As far from the cards as they are from each other.
                .mt(4.0),
            )],
        ),
        Section::boxed(
            "chat-new",
            "New Messages",
            "chat notification",
            vec![
                item(
                    "Show while chat is folded",
                    "show new messages popup pop-up toast hide hidden fold stream full screen",
                    form_row(
                        t,
                        "Show while chat is folded",
                        Some("For 5 seconds in the chat's corner, in full screen too."),
                        switch(
                            "chat-popups",
                            "Show while chat is folded",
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
                item(
                    "Only private messages",
                    "popup pop-up while chat is folded",
                    form_row(
                        t,
                        "Only private messages",
                        Some("Others only put a dot on the chat's button."),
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
                item(
                    "Notify me in the background",
                    "tell me who wrote to me private messages mentions system windows mac notify \
                     banner toast minimized tray away",
                    form_row(
                        t,
                        "Notify me in the background",
                        Some("Of private messages and mentions: who wrote, never what."),
                        switch(
                            "message-notices",
                            "Notify me in the background",
                            s.message_notices,
                            true,
                            k,
                            |_, on| Message::TellOfMessages(on),
                        ),
                    ),
                ),
            ],
        )
        .note(group_note(
            t,
            if cfg!(target_os = "macos") {
                "⇧⌘C opens and folds the chat."
            } else {
                "Ctrl+Shift+C opens and folds the chat."
            },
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
                        Some("Messages and pokes come back after a restart."),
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
                        Some("Your account's server keeps what is said in a channel for 30 days, for everyone who joins it."),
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
                        Some(
                            match (s.ui.chat_clear_armed, s.ui.chat_clear_failed) {
                                (true, _) if options.shared_history && s.monster.session.is_some() => {
                                    "Everything on this computer goes for good. Shared channels stay on the server."
                                }
                                (true, _) => "Everything on this computer goes for good.",
                                (_, true) => "Couldn't clear the history. Try again in a moment.",
                                _ => "From every server, on this computer.",
                            },
                        ),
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
            "Private messages and pokes stay on this computer, as plain text in chat.db.",
        )),
    ]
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

/// How large text and controls are drawn, a zoom over the whole window for screens where the
/// usual size reads small, whether anything moves, and who the channel tree lists.
fn interface_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::settings::INTERFACE_SIZES;
    let sizes = choice_of_words(
        t,
        "interface-size",
        "Interface size",
        INTERFACE_SIZES
            .into_iter()
            .map(|size| (format!("{size}%"), Message::InterfaceSize(size)))
            .collect(),
        INTERFACE_SIZES
            .iter()
            .position(|size| *size == s.interface_size),
    );
    // The window may be too small to show what is chosen; see `super::interface_zoom`.
    let held_back = super::interface_zoom(s) + 0.005 < f32::from(s.interface_size) / 100.0;
    Section::boxed(
        "interface",
        "Interface",
        "",
        vec![
            item(
                "Interface size",
                "interface size zoom scale text font bigger larger smaller read readable",
                form_row(
                    t,
                    "Interface size",
                    Some(if held_back {
                        "Make the window larger to see this size."
                    } else if cfg!(target_os = "macos") {
                        "Also \u{2318}+ and \u{2318}\u{2212}."
                    } else {
                        "Also Ctrl+Plus and Ctrl+Minus."
                    }),
                    sizes,
                ),
            ),
            item(
                "Disable animations",
                "disable animations animation motion effects reduce",
                form_row(
                    t,
                    "Disable animations",
                    None,
                    switch(
                        "disable-animations",
                        "Disable animations",
                        s.appearance.disable_animations,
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
            ),
            item(
                "Hide system clients",
                "serveradmin server query bot admin lobby channel tree list members people clients",
                form_row(
                    t,
                    "Hide system clients",
                    Some("Such as serveradmin, the server's own query login."),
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
            ),
        ],
    )
    .untitled()
}

/// What the close button does while connected, the tray icon it can hide to, and, on Windows,
/// starting at sign-in.
fn window_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::autostart::Autostart;
    use crate::settings::CloseButton;
    let current = s.close_button();
    let close = choice_of_words(
        t,
        "close-button",
        "Close button",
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
    );
    let mut rows = vec![item(
        "Close button",
        "close button quit hide tray minimize exit x window",
        form_row(t, "Close button", Some("While you're connected."), close),
    )];
    if crate::tray::SUPPORTED {
        rows.push(tray_row(s, t, k));
    }
    if crate::autostart::SUPPORTED {
        let on = s.autostart;
        rows.push(item(
            "Start with Windows",
            "start with windows sign in login startup boot autostart",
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
    // Setup runs over the saved profile; Cancel in it keeps everything as it was.
    let idle = s.idle();
    rows.push(item(
        "First-run setup",
        "run setup again onboarding welcome wizard redo restart reset",
        form_row(
            t,
            "First-run setup",
            (!idle).then_some("Disconnect to run it."),
            button(
                t,
                "redo-setup",
                "Run Again",
                None,
                Variant::Secondary,
                idle.then_some(Message::RedoSetup),
            ),
        ),
    ));
    Section::boxed("window", "Window", "", rows).untitled()
}

/// Only on an Omarchy desktop, where the app follows the desktop's theme unless told not to.
fn omarchy_section(s: &App, t: &Theme, k: &Kit, name: &str) -> Section {
    let following = !s.appearance.ignore_omarchy;
    let detail = if following {
        format!("Using {name}.")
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

/// The bundled collections and the user's own themes, one group each. They are folded away
/// until you open them or use one.
fn more_themes(s: &App, t: &Theme) -> Section {
    let groups = s.theme_library.collections();
    let used = [false, true]
        .into_iter()
        .any(|dark| s.appearance.extra_theme(dark).is_some());
    let open = s.ui.more_themes.unwrap_or(used);
    let width = content_width(s);
    let names: Vec<&str> = groups.iter().map(|(name, _)| *name).collect();
    let count: usize = groups.iter().map(|(_, themes)| themes.len()).sum();
    let line = super::widgets::fold_row(
        t,
        "more-themes-open",
        names.join(", "),
        format!("{count} themes"),
        open,
        move |s| s.ui.more_themes = Some(!open),
    );
    let mut rows = vec![item("", "", line)];
    let collections = groups
        .iter()
        .enumerate()
        .flat_map(|(index, (name, themes))| {
            let cards = || {
                let cards = themes.iter().map(|theme| extra_card(s, t, theme));
                col()
                    .key(format!("collection-{name}"))
                    .w_full()
                    // Apart from the cards above, so each caption goes with its own.
                    .pt(if index == 0 { 0.0 } else { 8.0 })
                    .gap(6.0)
                    .child(faint(t, (*name).to_owned()).px(2.0))
                    .child(grid(width, 140.0, usize::MAX, cards.collect()))
            };
            let collection = Row {
                el: open.then(cards),
                fold: Some(Fold::MoreThemes),
                ..item(name.to_string(), "", el())
            };
            // Each theme is found by name and opens at its collection.
            let at = row_key("more-themes", name);
            let themes: Vec<Row> = themes
                .iter()
                .map(|theme| Row {
                    fold: Some(Fold::MoreThemes),
                    ..found_at(format!("{name} {}", theme.label), at.clone())
                })
                .collect();
            std::iter::once(collection).chain(themes)
        });
    rows.extend(collections);
    let section = Section::open(
        "more-themes",
        "More Themes",
        "appearance theme custom tokyo night catppuccin omarchy",
        rows,
    );
    let problems = &s.theme_library.problems;
    let unread = &s.settings_edit_problem;
    if !open && problems.is_empty() && unread.is_none() {
        return section;
    }
    let mut note = col().w_full().gap(4.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col().grow(1.0).min_w(0.0).px(2.0).child(
                    faint(
                        t,
                        "Add your own as custom_themes in settings.json. They show up here \
                             when you save it.",
                    )
                    .w_full(),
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
    for problem in problems {
        note = note.child(super::widgets::error_text(t, format!("Skipped {problem}")));
    }
    if let Some(problem) = unread {
        note = note.child(super::widgets::error_text(t, problem.clone()));
    }
    section.note(note)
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
        .w_full()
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
    let line = |share: f32, c: Color| el().w_frac(share).h(5.0).radius(2.5).fill(c);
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
        .min_w(0.0)
        .h_full()
        .padding(8.0)
        .gap(5.0)
        .fill(p.canvas)
        .child(line(0.4, p.wash(0.16)))
        .child(line(0.6, p.wash(0.08)))
        .child(line(0.3, p.wash(0.08)))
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

/// One cell of the grid of bundled collections: three to a row, two or one as the window
/// narrows.
fn theme_cell() -> El {
    col()
        .w_full()
        .padding(size::CARD_PAD)
        .border(1.0, Color::TRANSPARENT)
}

/// One of the five built-in themes: all in one row while there is room.
fn swatch_cell() -> El {
    col()
        .w_full()
        .px(8.0)
        .py(12.0)
        .border(1.0, Color::TRANSPARENT)
}

fn theme_card(t: &Theme, current: &Appearance, name: ThemeName) -> El {
    swatch_cell()
        .key(format!("theme-{}", name.title()))
        .gap(10.0)
        .items_center()
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .child(
            row()
                .gap(14.0)
                .py(3.0)
                .child(orb(t, current, name, false))
                .child(orb(t, current, name, true)),
        )
        .child(text(name.title()).font(ty::BODY).color(t.text))
}

/// A swatch of `name`'s light or dark palette. Pressing it uses that theme for that mode.
fn orb(t: &Theme, current: &Appearance, name: ThemeName, dark: bool) -> El {
    const SIZE: f32 = 36.0;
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
                .absolute(SIZE - 12.0, SIZE - 12.0)
                .size(16.0, 16.0)
                .radius(8.0)
                .center()
                .fill(t.surface)
                .border(1.0, t.hairline)
                .child(
                    icon(if dark { &icons::MOON } else { &icons::SUN }, 10.0)
                        .color(t.text)
                        .a11y_hidden(),
                )
                .a11y_hidden(),
        );
    }
    e
}

/// What setup asks about sound: the devices, how loud, and when your voice is sent. The rest of
/// the Microphone and Sound pages can wait until somebody misses it.
pub fn audio(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut devices = microphone_rows(s, t, k, layer);
    devices.extend(playback_rows(s, t, k, layer));
    let sections = [
        Section::boxed("devices", "Devices", "", devices),
        transmission_section(s, t, k, layer),
    ];
    col()
        .w_full()
        .gap(18.0)
        .children(sections.map(|section| section.render(t, None)))
}

/// The microphone's row or the output's: what it is called, and what there is of its kind.
struct DeviceRow<'a> {
    key: &'static str,
    label: &'static str,
    /// What to say with none connected.
    none: &'static str,
    devices: &'a [DeviceChoice],
    /// The system's default, which stands for a device that is gone, too.
    default: Option<&'a DeviceChoice>,
    chosen: Option<&'a DeviceChoice>,
    choose: fn(Option<DeviceChoice>) -> Message,
}

impl DeviceRow<'_> {
    /// Offers the system's default and then every device, and names the one in use in the small
    /// line where the picker doesn't. A device that's unplugged stays chosen, and says so. The
    /// list goes by the devices' ids, so one that comes or goes while it is open moves no other.
    fn render(self, s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
        /// Devices' own ids begin with the name of the system's audio, so none is this.
        const SYSTEM_DEFAULT: &str = "default";
        let gone = self.chosen.filter(|chosen| !self.devices.contains(chosen));
        let in_use = match (self.chosen, self.default) {
            (None, Some(device)) => Some(device.name.clone()),
            (None, None) => Some(self.none.to_owned()),
            (Some(_), Some(device)) if gone.is_some() => {
                Some(format!("Using {} until it's back.", device.name))
            }
            (Some(_), _) => None,
        };
        // The small line says so as well, and a narrow field has no room for both.
        let brief = self.default.is_some() && control_width(s) < size::FORM_CONTROL;
        let gone = gone.map(|device| match brief {
            true => device.name.clone(),
            false => format!("{} (not connected)", device.name),
        });
        let options = std::iter::once(SelectOption::new(SYSTEM_DEFAULT, "System default")).chain(
            self.devices
                .iter()
                .map(|device| SelectOption::new(device.id.as_str(), device.name.as_str())),
        );
        let (devices, choose) = (self.devices.to_vec(), self.choose);
        let select = Select::options(self.key, options)
            .current(Some(
                self.chosen.map_or(SYSTEM_DEFAULT, |device| &device.id),
            ))
            .current_label(gone)
            .label(self.label)
            .on_choose(move |s: &mut App, id: &str, tx: &mut Tx| {
                s.ui.open = None;
                let device = devices.iter().find(|device| device.id == id);
                if device.is_some() || id == SYSTEM_DEFAULT {
                    dispatch(s, tx, choose(device.cloned()));
                }
            });
        form_row(
            t,
            self.label,
            in_use.as_deref(),
            super::widgets::select_field(k, s, self.key, select, control_width(s), layer),
        )
    }
}

/// Which microphone, whether the system lets Flexspeak use it, and how loud it hears you.
fn microphone_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let busy = !s.idle();
    let testing = busy && s.loopback;
    let input_status: String = if busy {
        s.microphone_status().to_string()
    } else {
        "Test with headphones.".into()
    };
    let test = button(
        t,
        "mic-test",
        if testing { "Stop Test" } else { "Test" },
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
    )
    .help(if busy && !testing {
        "Disconnect to test your microphone"
    } else {
        "Hear your own microphone"
    });
    let mut rows = vec![
        item(
            "Microphone",
            "microphone input device mic headset capture permission access privacy allow system \
             default",
            DeviceRow {
                key: "input-device",
                label: "Microphone",
                none: "No microphone is connected.",
                devices: &s.devices.inputs,
                default: s.devices.input.as_ref(),
                chosen: s.input.as_ref(),
                choose: Message::Input,
            }
            .render(s, t, k, layer),
        ),
        item(
            "Input level",
            "input level meter test microphone loopback",
            form_row(
                t,
                "Input level",
                Some(input_status.as_str()),
                trailing(
                    s,
                    row()
                        .w_full()
                        .gap(12.0)
                        .center_y()
                        .child(el().grow(1.0).min_w(0.0).child(live_meter(
                            t,
                            "input-meter",
                            s.input_meter(),
                            t.good,
                        )))
                        .child(test),
                ),
            ),
        ),
    ];
    rows.splice(1..1, access_row(s, t));
    rows
}

/// What the system says about the microphone, where it refuses it and there is no Permissions
/// page to say so.
fn access_row(s: &App, t: &Theme) -> Option<Row> {
    use permissions::Status;
    let kind = permissions::Kind::Microphone;
    let refused = matches!(
        s.permissions.status[kind.index()],
        Status::Denied | Status::NotDetermined
    );
    (refused && !offered(s, SettingsPage::Permissions)).then(|| {
        permission_row(
            s,
            t,
            kind,
            "Microphone access",
            "Nobody hears you until Flexspeak may use it.",
        )
    })
}

/// What you hear people through, and how loud.
fn playback_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let volume = s.playback_volume.percent();
    vec![
        item(
            "Output",
            "output playback device speakers headphones headset system default",
            DeviceRow {
                key: "output-device",
                label: "Output",
                none: "No headphones or speakers are connected.",
                devices: &s.devices.outputs,
                default: s.devices.output.as_ref(),
                chosen: s.output.as_ref(),
                choose: Message::Output,
            }
            .render(s, t, k, layer),
        ),
        item(
            "Output volume",
            "output playback volume loudness",
            form_row(
                t,
                "Output volume",
                None,
                trailing(
                    s,
                    with_figure(
                        t,
                        percent_slider(
                            t,
                            "volume",
                            "Playback volume",
                            volume,
                            |s| s.playback_volume.percent(),
                            Message::PlaybackVolume,
                        ),
                        format!("{volume}%"),
                    ),
                ),
            ),
        ),
    ]
}

fn even_out_voices_row(s: &App, t: &Theme, k: &Kit) -> Row {
    item(
        "Even out voices",
        "even out voices level loudness quiet loud normalize equalize volume",
        form_row(
            t,
            "Even out voices",
            Some("Turns quiet people up and loud people down."),
            switch(
                "even-out-voices",
                "Even out voices",
                s.even_out_voices,
                true,
                k,
                |_, on| Message::EvenOutVoices(on),
            ),
        ),
    )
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
                "Hide streams you don't watch",
                "hide streams not watched unwatched joined unjoined others previews also live stage",
                form_row(
                    t,
                    "Hide streams you don't watch",
                    Some("They wait as buttons under the stage."),
                    switch(
                        "hide-unjoined",
                        "Hide streams you don't watch",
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
                    Some("Turns quiet streams up and loud ones down, a little under voices."),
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
            item(
                "Lower streams while someone talks",
                "lower streams while someone talks voice speech speaking duck ducking quieter turn down stream sound audio volume attenuate",
                form_row(
                    t,
                    "Lower streams while someone talks",
                    Some(
                        "They come back once nobody has spoken for a moment. Music bots don't count.",
                    ),
                    switch(
                        "lower-streams",
                        "Lower streams while someone talks",
                        s.home.streaming.surfaces.lower(),
                        true,
                        k,
                        |_, on| Message::LowerStreams(on),
                    ),
                ),
            ),
        ],
    )
}

/// How your screen shares are encoded and captured, both Windows only, and whether one that was
/// cut off goes live again.
fn streaming_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let options = s.stream_options;
    let available = cfg!(windows);
    let mut rows = vec![
        item(
            "Hardware AV1 encoding",
            "hardware av1 encoding nvidia nvenc gpu graphics card codec vp8 cpu",
            form_row(
                t,
                "Hardware AV1 encoding",
                Some("Takes the work off the CPU on NVIDIA RTX 40 series cards and newer."),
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
                    "Captures on the graphics card. Turn it off if your picture stays black or freezes.",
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
        item(
            "Share again by itself",
            "share again by itself after an update resume continue stream streaming screen window \
             camera restart connection lost dropped reconnect",
            form_row(
                t,
                "Share again by itself",
                Some(
                    "After an update or a lost connection, what you were sharing goes live again \
                     as it was.",
                ),
                switch(
                    "share-after-update",
                    "Share again by itself",
                    s.share_after_update,
                    true,
                    k,
                    |_, on| Message::ShareAfterUpdate(on),
                ),
            ),
        ),
    ];
    rows.push(Row {
        terms: "frame rate fps resolution bitrate bandwidth 4k 1080p 60".into(),
        ..found_at("Stream quality", title_key("streaming"))
    });
    let note = if available {
        "You choose quality and frame rate when you go live. Hardware encoding and fast capture \
         apply from your next share on."
    } else {
        "Hardware encoding and fast capture are available on Windows."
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
            None,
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
    let silent = s.sounds.volume == 0;
    let preview = icon_button(
        t,
        &format!("preview-{}", sound.key()),
        &icons::PLAY,
        if silent {
            "Sound volume is at 0%".to_owned()
        } else {
            format!("Play \u{201c}{}\u{201d}", sound.title())
        },
        Variant::Ghost,
        (!silent).then_some(Message::PreviewSound(sound)),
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
fn sound_sections(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Section> {
    use crate::sounds::{Group, Pack};
    const TERMS: &str = "audio sound cues notification notify soundpack";
    let volume = s.sounds.volume;
    // Two packs may go by the same name, so a choice is told by its place.
    let (packs, names): (Vec<Pack>, Vec<&str>) = s.sound_bank.packs().into_iter().unzip();
    let plays = s.sound_bank.shown(&s.sounds.pack);
    let chosen = packs.iter().position(|pack| *pack == plays);
    let options = names.iter().enumerate();
    let pack_picker = Select::options(
        "sound-pack",
        options.map(|(place, name)| SelectOption::new(place.to_string(), *name)),
    )
    .current(chosen.map(|place| place.to_string()).as_deref())
    .label("Sound pack")
    .disabled(!s.sound_cues)
    .on_choose(move |s: &mut App, place: &str, tx: &mut Tx| {
        s.ui.open = None;
        if let Some(pack) = place.parse().ok().and_then(|place: usize| packs.get(place)) {
            dispatch(s, tx, Message::SoundPack(pack.clone()));
        }
    });
    let rows = vec![
        sound_cues_row(s, t, k),
        item(
            "Sound volume",
            "sound cues volume loudness",
            form_row(
                t,
                "Sound volume",
                None,
                trailing(
                    s,
                    with_figure(
                        t,
                        percent_slider(
                            t,
                            "sound-volume",
                            "Sound volume",
                            volume,
                            |s| s.sounds.volume,
                            Message::SoundVolume,
                        ),
                        format!("{volume}%"),
                    ),
                ),
            ),
        ),
        item(
            "Sound pack",
            "sound pack cues soft flexspeak teamspeak",
            form_row(
                t,
                "Sound pack",
                s.sound_bank
                    .is_empty()
                    .then_some("Install TeamSpeak to use its sounds too."),
                super::widgets::select_field(
                    k,
                    s,
                    "sound-pack",
                    pack_picker,
                    control_width(s),
                    layer,
                ),
            ),
        ),
    ];
    let mut events = Vec::new();
    for group in Group::ALL {
        // Nobody is marked, so nothing would ever play these.
        if group == Group::Contacts && !s.contacts.on {
            continue;
        }
        let open = s.ui.sound_groups.contains(&group);
        let titles: Vec<&str> = group.sounds().map(|sound| sound.title()).collect();
        events.push(item(
            group.title(),
            format!("sound cues {} {}", group.title(), titles.join(" ")).to_lowercase(),
            sound_group_row(s, t, k, group, open),
        ));
        // A sound in a closed group is still found by search, which opens the group for it.
        for sound in group.sounds() {
            events.push(Row {
                el: open.then(|| sound_row(s, t, k, sound)),
                fold: Some(Fold::Sounds(group)),
                ..item(sound.title(), "sound cues", el())
            });
        }
    }
    vec![
        Section::boxed("sounds", "Notification Sounds", TERMS, rows),
        Section::boxed("sound-events", "Events", TERMS, events),
    ]
}

/// The one choice of what takes noise out of the microphone, of those this computer can run.
fn suppression_row(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Row {
    use audio_processing::Suppression;
    let options = s.audio_processing;
    let choices: Vec<Suppression> = Suppression::ALL
        .into_iter()
        .filter(|choice| choice.available())
        .collect();
    // Standard, chosen on another computer, does nothing on one that can't run it.
    let chosen = options.for_session(false).suppression();
    let detail = match chosen {
        Suppression::Off => "Fans, hum and keyboard clicks are sent along.",
        Suppression::Standard => "Takes out fans, hum and other steady noise.",
        Suppression::Strong => "Takes out fans, hum, keyboard clicks and other clatter.",
    };
    item(
        "Noise suppression",
        "background fans hum noise strength level typing keyboard clicks clatter rnnoise webrtc off standard strong",
        form_row(
            t,
            "Noise suppression",
            Some(detail),
            picker(
                k,
                s,
                "noise-suppression",
                choices.iter().map(ToString::to_string).collect(),
                Some(chosen.to_string().as_str()),
                "Choose…",
                true,
                control_width(s),
                move |index| Message::AudioProcessing(options.with_suppression(choices[index])),
                layer,
            ),
        )
        .key("noise-suppression"),
    )
}

fn processing_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let mut rows = vec![suppression_row(s, t, k, layer)];
    if !audio_processing::AVAILABLE {
        rows.push(item(
            "Automatic gain and echo cancellation",
            "automatic gain echo cancellation volume loudness playback feedback",
            form_row(
                t,
                "Automatic gain and echo cancellation",
                Some("Available on Mac and Windows."),
                el(),
            ),
        ));
        return rows;
    }
    let options = s.audio_processing;
    if options.suppression() == audio_processing::Suppression::Standard {
        let levels: Vec<String> = audio_processing::SuppressionLevel::ALL
            .iter()
            .map(ToString::to_string)
            .collect();
        rows.push(item(
            "Suppression level",
            "noise strength",
            form_row(
                t,
                "Suppression level",
                Some("Higher levels take some voice with them."),
                picker(
                    k,
                    s,
                    "suppression-level",
                    levels,
                    Some(options.suppression_level.to_string().as_str()),
                    "Choose…",
                    true,
                    control_width(s),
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
        ));
    }
    let switches = [
        form_row(
            t,
            "Automatic gain",
            Some("Keeps your voice at one level."),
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
            Some("Experimental. For loudspeakers only: with headphones it can swallow words."),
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
        (
            "Automatic gain",
            "control volume loudness agc boost level my voice",
        ),
        ("Echo cancellation", "playback feedback"),
    ];
    rows.extend(
        switches
            .into_iter()
            .zip(names)
            .map(|(e, (title, terms))| item(title, terms, e)),
    );
    rows
}

/// When your voice is sent, and what that mode needs: its key or its threshold.
fn transmission_section(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Section {
    Section::boxed(
        "transmission",
        "Voice Transmission",
        "audio talk send",
        transmission_rows(s, t, k, layer),
    )
}

fn transmission_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let settings = s.transmission;
    let modes: Vec<String> = transmission::Mode::ALL
        .iter()
        .map(ToString::to_string)
        .collect();
    // As its row shows it. In setup a key just chosen counts, though it isn't saved yet.
    let ptt_key = s.keybind_draft.push_to_talk.trim();
    let detail: String = match settings.mode {
        transmission::Mode::Continuous => "Sends whenever you're unmuted.".into(),
        transmission::Mode::PushToTalk if !shortcuts::supported() => {
            "Global shortcuts are unavailable here. Choose another mode.".into()
        }
        transmission::Mode::PushToTalk if ptt_key.is_empty() => "Set a key below to talk.".into(),
        transmission::Mode::PushToTalk => format!("Hold {} to talk.", keyboard::in_words(ptt_key)),
        transmission::Mode::VoiceActivation if !audio_processing::AVAILABLE => {
            "Speech detection needs Mac or Windows. Choose another mode.".into()
        }
        transmission::Mode::VoiceActivation => "Sends while you speak.".into(),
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
                control_width(s),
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
            "Push to talk key",
            shortcut_row(
                s,
                t,
                k,
                shortcuts::Binding::PushToTalk,
                "Push to talk key",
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
                "Release delay",
                Some("Keeps sending briefly after you let go."),
                trailing(
                    s,
                    with_figure(
                        t,
                        slider(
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
                        ),
                        format!("{} ms", settings.ptt_release_ms),
                    ),
                ),
            )
            .key("ptt-release"),
        )),
        transmission::Mode::VoiceActivation => rows.push((
            "Voice threshold",
            form_row(
                t,
                "Voice threshold",
                Some("Further right needs a louder voice."),
                trailing(
                    s,
                    with_figure(
                        t,
                        threshold_slider(
                            t,
                            "voice-threshold",
                            "Voice activation threshold",
                            i32::from(settings.voice_threshold_db),
                            format!("{} decibels", settings.voice_threshold_db),
                            THRESHOLD,
                            voice_meter(s),
                            |s| i32::from(s.transmission.voice_threshold_db),
                            move |value| {
                                Message::Transmission(transmission::Settings {
                                    voice_threshold_db: value.clamp(-60, 0) as i16,
                                    ..settings
                                })
                            },
                        ),
                        format!("{} dB", settings.voice_threshold_db),
                    ),
                ),
            )
            .key("voice-threshold"),
        )),
    }
    rows.into_iter()
        .map(|(title, e)| {
            item(
                title,
                "transmission mode push to talk ptt voice activation activity vad sensitivity continuous",
                e,
            )
        })
        .collect()
}

/// The voice threshold's scale in dBFS, on which your voice shows as well.
const THRESHOLD: Range = Range {
    min: -60,
    max: 0,
    step: 1,
    key_step: 2,
};

/// Your voice in the threshold's slider, moved to how loud it is now against where the handle is
/// now. It draws itself, so a new reading needs no new view.
fn voice_meter(s: &App) -> &[rune::Live<f32>; 2] {
    let handle = THRESHOLD.fraction(s.transmission.voice_threshold_db.into());
    // To a decibel, as the handle goes: a smaller move can't be told apart.
    let level =
        s.ui.voice_db
            .map_or(0.0, |db| THRESHOLD.fraction(db.round() as i32));
    let share = |of: f32, whole: f32| if whole > 0.0 { of / whole } else { 1.0 };
    let [under, over] = &s.ui.voice_meter;
    under.set(if level == 0.0 {
        0.0
    } else {
        share(level.min(handle), handle)
    });
    over.set(if level <= handle {
        0.0
    } else {
        share(level - handle, 1.0 - handle)
    });
    &s.ui.voice_meter
}

/// Reads how loud your voice is while the voice threshold is on screen, whether anybody hears it
/// or not, and moves it in the slider. False while there is nothing to read.
pub fn follow_voice(s: &mut App) -> bool {
    let shown = s.transmission.mode == transmission::Mode::VoiceActivation
        && (s.settings_page == Some(SettingsPage::Microphone)
            || s.onboarding == Some(crate::onboarding::Step::Devices))
        && !s.ui.unseen;
    s.hub.measure_voice(shown);
    let running = shown && !s.idle();
    if !running {
        s.ui.voice_db = None;
    } else if let Some(db) = s.hub.voice_level() {
        s.ui.voice_db = Some(db);
    }
    voice_meter(s);
    running
}

/// How the microphone starts on a server, and the notices that it is on or that you talk while
/// it is muted.
fn muting_section(s: &App, t: &Theme, k: &Kit) -> Section {
    use crate::settings::MicStart;
    let mut rows = vec![item(
        "When connecting",
        "when connecting start muted unmuted open microphone as i left it last remember join afk",
        form_row(
            t,
            "When connecting",
            Some(match s.mic_start {
                MicStart::Muted => "You unmute yourself on every server.",
                MicStart::AsLeft => {
                    "Each server's microphone and sound go back to how you left them."
                }
            }),
            choice_of_words(
                t,
                "mic-start",
                "When connecting",
                MicStart::ALL
                    .into_iter()
                    .map(|start| (start.title().to_owned(), Message::MicStart(start)))
                    .collect(),
                MicStart::ALL.iter().position(|start| *start == s.mic_start),
            ),
        ),
    )];
    rows.push(item(
        "Tell me when my microphone is on",
        "microphone is on open live connect notice hint reminder warning",
        form_row(
            t,
            "Tell me when my microphone is on",
            Some("As you connect to a server where people hear you straight away."),
            switch(
                "mic-on-notice",
                "Tell me when my microphone is on",
                s.mic_on_notice,
                true,
                k,
                |_, on| Message::MicOnNotice(on),
            ),
        ),
    ));
    // Without speech detection every noise would count as talking.
    if audio_processing::AVAILABLE {
        rows.push(item(
            "Tell me when I talk while muted",
            "talking while muted notice sound hint reminder warning",
            form_row(
                t,
                "Tell me when I talk while muted",
                Some(
                    "With a notice, once a minute at most. Sound has a sound for while the \
                     window is out of sight.",
                ),
                switch(
                    "muted-notice",
                    "Tell me when I talk while muted",
                    s.muted_notice,
                    true,
                    k,
                    |_, on| Message::MutedNotice(on),
                ),
            ),
        ));
    }
    Section::boxed("muting", "Muting", "audio microphone mute", rows)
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
    let rows = permissions::Kind::ALL
        .map(|kind| permission_row(s, t, kind, kind.title(), kind.detail()))
        .into();
    let section = Section::boxed("permissions", "Permissions", "privacy access", rows).untitled();
    // Only what stands in the way, or comes as a surprise, needs a note.
    if !s.idle() {
        section.note(group_note(
            t,
            "Disconnect or stop the microphone test to change these.",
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
fn permission_row(s: &App, t: &Theme, kind: permissions::Kind, title: &str, detail: &str) -> Row {
    use permissions::Status;
    let free = s.permissions.pending.is_none();
    let status = s.permissions.status[kind.index()];
    let detail = match &s.permissions.messages[kind.index()] {
        Some(message) => format!("{detail} {message}"),
        None => detail.to_owned(),
    };
    let mut controls = row().gap(size::GAP).center_y();
    if s.permissions.pending == Some(kind) {
        controls = controls.child(super::widgets::pulse(t.accent));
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

/// A shortcut as the rows show it, set or not.
fn key_well(t: &Theme, shortcut: &str) -> El {
    let shortcut = shortcut.trim();
    let (words, ink) = if shortcut.is_empty() {
        ("Not set".to_owned(), t.faint)
    } else {
        (keyboard::label(shortcut), t.text)
    };
    row()
        .h(size::CONTROL)
        .px(10.0)
        .center_y()
        .radius(radius::CONTROL)
        .fill(t.recess)
        .border(1.0, t.hairline)
        .child(text(words).font(ty::NUMERIC).color(ink).truncate_fade())
}

/// The width of a shortcut's Change button and of the Cancel that takes its place, so the field
/// beside them keeps its own.
const CHANGE_WIDTH: f32 = 74.0;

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
        let current = s.whisper_key(binding);
        let current = current.trim();
        // Another app holding the key says so on its row, in place of the explanation.
        let detail = if s.shortcut_taken(binding) {
            Some(faint(t, "In use by another app").color(t.fair))
        } else {
            detail.map(|detail| faint(t, detail))
        };
        let shown = key_well(t, current)
            .key("shortcut-value")
            .grow(1.0)
            .min_w(0.0);
        let change = button(
            t,
            &format!("change-{binding:?}"),
            "Change",
            None,
            Variant::Secondary,
            Some(Message::RecordShortcut(binding)),
        )
        .w(CHANGE_WIDTH);
        return form_row_with(
            t,
            label,
            detail,
            trailing(
                s,
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(shown)
                    .child(change),
            ),
        );
    };
    let waiting = match cfg!(windows) {
        true if control_width(s) < size::FORM_CONTROL => "Press a key or button…",
        true => "Press a key or mouse button…",
        false => "Press a shortcut…",
    };
    // Without the focus nothing says when a held one is let go.
    let held = capture
        .held
        .shown()
        .filter(|_| s.ui.key_capture.focused)
        .unwrap_or_else(|| waiting.to_owned());
    let recorder = TextInput::new(&s.ui.key_capture)
        .placeholder(held)
        .label(format!("Press the new shortcut for {label}"))
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.key_capture)
        // Taking Return here keeps it from pressing the window's default button.
        .on_submit(|_: &mut App, _: &mut Tx| {})
        .on_physical_input(|s: &mut App, input: &rune::PhysicalInput, tx: &mut Tx| {
            let alt_gr = super::alt_gr(tx);
            let recorded = shortcuts::record_physical(input, alt_gr);
            if recorded.is_some() {
                keyboard::forget_accent();
            }
            let held = || s.key_capture.as_mut()?.follow(input, alt_gr);
            let Some(recorded) = recorded.or_else(held) else {
                return false;
            };
            dispatch(s, tx, Message::Recorded(recorded));
            true
        })
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let recorded = shortcuts::record(key, tx.physical_key(), super::alt_gr(tx));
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
            .child(
                button(
                    t,
                    "cancel-recording",
                    "Cancel",
                    None,
                    Variant::Secondary,
                    Some(Message::CancelRecording),
                )
                .w(CHANGE_WIDTH),
            ),
    );
    if let Some(error) = &capture.error {
        control = control.child(super::widgets::error_text(t, error.clone()));
    }
    form_row(
        t,
        label,
        Some("Esc cancels · Backspace clears"),
        trailing(s, control),
    )
}

/// The mute and deafen shortcuts, for setup. The key for push to talk is set on its Audio step,
/// where that is chosen.
pub fn shortcut_settings(s: &App, t: &Theme, k: &Kit) -> El {
    let mut section = shortcut_section(s, t, k);
    section.rows.retain(|row| row.title != PUSH_TO_TALK);
    section.render(t, None)
}

const PUSH_TO_TALK: &str = "Push to talk";

/// Whether shortcuts work while Shift, Ctrl or Alt is held for something else.
fn extra_modifiers_row(s: &App, t: &Theme, k: &Kit) -> Row {
    let label = if cfg!(target_os = "macos") {
        "Allow extra Shift, Control or Option"
    } else {
        "Allow extra Shift, Ctrl or Alt"
    };
    let on = s.keybind_draft.extra_modifiers;
    let detail = if on && s.keybind_draft.shift_renames_one(&s.whisper_in_use()) {
        "With number pad digits only Ctrl and Alt work. Shift makes them other keys."
    } else {
        "Shortcuts also work while you hold one, such as Shift to run in a game."
    };
    item(
        label,
        "extra modifiers modifier shift ctrl control alt option held hotkey game",
        form_row(
            t,
            label,
            Some(detail),
            switch(
                "extra-modifiers",
                label,
                on,
                shortcuts::supported(),
                k,
                |_, on| Message::ExtraModifiers(on),
            ),
        ),
    )
}

fn shortcut_section(s: &App, t: &Theme, k: &Kit) -> Section {
    let section = Section::boxed(
        "shortcuts",
        "Keyboard Shortcuts",
        if cfg!(windows) {
            "hotkeys keybinds keybindings keys mouse button"
        } else {
            "hotkeys keybinds keybindings keys"
        },
        vec![
            item(
                "Mute microphone",
                "toggle microphone mute unmute",
                shortcut_row(s, t, k, shortcuts::Binding::Mute, "Mute microphone", None),
            ),
            item(
                "Deafen",
                "toggle deafen undeafen sound output mute",
                shortcut_row(s, t, k, shortcuts::Binding::Deafen, "Deafen", None),
            ),
            item(
                PUSH_TO_TALK,
                "push to talk ptt hold transmit",
                shortcut_row(
                    s,
                    t,
                    k,
                    shortcuts::Binding::PushToTalk,
                    PUSH_TO_TALK,
                    // In that mode it goes without saying.
                    (s.transmission.mode != transmission::Mode::PushToTalk)
                        .then_some("In push-to-talk mode."),
                ),
            ),
        ],
    )
    .untitled();
    // Only trouble needs a note: the rows already say which keys do what.
    match &s.shortcut_error {
        Some(error) => section.note(super::widgets::error_text(t, error.clone()).px(2.0)),
        None => section,
    }
}
