//! The Settings window, and the parts of it setup reuses: audio and permissions.
//!
//! Settings floats over the window as a modal panel: the pages and a search lead, the chosen
//! page's sections trail. Each page is a file under `settings/`. Every section is a list of rows
//! with a title and search terms, so a query lists the rows it finds on all pages in place of
//! the pages, and choosing one opens its page at that row.
//!
//! A page shows what people come for. What few ever change waits folded in one box at its end
//! ([`advanced`]), where search still finds it and opens it.

mod account_page;
mod appearance_page;
mod audio_page;
mod bookmarks;
mod chat_page;
mod contacts;
mod extras_page;
mod general_page;
mod notifications_page;
mod permissions_page;
mod profile_page;
mod servers_page;
mod shortcuts_page;
mod streaming_page;
mod whisper_editor;
mod whisper_page;

use std::rc::Rc;

use rune::{Color, El, Icon, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Switch, TextInput};

use super::icons;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{
    Variant, divider, fold_line, group, group_title, icon_button, labelled, scroll_page,
};
use crate::extras::Extra;
use crate::{App, Message, SettingsPage, permissions};

use super::dispatch::{dispatch, send};
pub use audio_page::{audio, follow_voice};
pub(super) use bookmarks::{import_button, note as servers_note};
pub use permissions_page::permissions;
pub use servers_page::IDENTITY_LIST;
pub(super) use servers_page::{add_button, edit_button, identity_fact, identity_gone};
pub(crate) use whisper_editor::{ROWS as WHISPER_ROWS, whisper_match};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fold {
    /// What few people ever change on a page.
    Advanced(SettingsPage),
    /// Which events make a sound, a switch for each group of them.
    Events,
    /// The single sounds of one group.
    Sounds(crate::sounds::Group),
    /// The friends or blocked people past the first few.
    Contacts(crate::contacts::Standing),
    /// Whether it is open is `Ui::more_themes`, as that depends on the theme in use.
    MoreThemes,
    WhatsNew,
    ErrorLog,
}

fn unfolded(s: &App, fold: Fold) -> bool {
    s.ui.unfolded.contains(&fold)
}

/// The line that opens and folds one of them.
fn fold(
    s: &App,
    t: &Theme,
    fold: Fold,
    key: &str,
    words: &str,
    inside: Option<String>,
    trailing: Option<El>,
) -> El {
    let open = unfolded(s, fold);
    let toggle = move |s: &mut App| {
        if !s.ui.unfolded.remove(&fold) {
            s.ui.unfolded.insert(fold);
        }
    };
    fold_line(t, key, words.to_owned(), inside, trailing, open, toggle)
}

/// The box at the end of `page` for what few people ever change: one line that says what is in
/// it, and the rows under it once it is open.
fn advanced(s: &App, t: &Theme, page: SettingsPage, rows: Vec<Row>) -> Section {
    let inside = Fold::Advanced(page);
    let mut names = String::new();
    for row in &rows {
        if names.is_empty() {
            names.push_str(&row.title);
            continue;
        }
        let mut letters = row.title.chars();
        names.push_str(", ");
        names.extend(letters.next().into_iter().flat_map(char::to_lowercase));
        names.extend(letters);
    }
    let line = fold(s, t, inside, "advanced-open", "Advanced", Some(names), None);
    let open = unfolded(s, inside);
    let mut all = vec![item("Advanced", "expert technical more", line)];
    all.extend(rows.into_iter().map(|row| row.inside(inside, open)));
    Section::boxed("advanced", "Advanced", "", all).untitled()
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
    /// Whether that is folded now, so that the row is only here to be found by search.
    hidden: bool,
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

    /// The row as one that shows while `fold` is open.
    fn inside(self, fold: Fold, open: bool) -> Self {
        Self {
            fold: Some(fold),
            hidden: !open,
            ..self
        }
    }
}

fn item(title: impl Into<String>, terms: impl Into<String>, el: El) -> Row {
    Row {
        title: title.into(),
        terms: terms.into(),
        el: Some(el),
        fold: None,
        hidden: false,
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
        hidden: false,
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
    /// Controls at the end of the title's line, for what goes for the whole section.
    action: Option<Action>,
}

enum Action {
    /// They have no frame, so they may hang into the gap over the box.
    Icons(El),
    /// Framed ones keep that gap.
    Buttons(El),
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

    fn action(mut self, action: Action) -> Self {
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
    /// page, so "audio volume" finds Volume, but the page's name alone doesn't bring up
    /// everything on it.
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
            .filter(|(row, _)| !row.hidden)
            .filter_map(|(row, key)| row.el.map(|e| mark(&key, e)))
            .collect();
        let mut e = col().key(self.key).w_full().gap(8.0);
        let title = title_key(self.key);
        if self.titled {
            let line = group_title(t, self.title);
            let around = || row().w_full().items_start();
            // Centred on the title's words, which stand 6 pt down, and ending where the controls
            // under it end.
            e = e.child(mark(
                &title,
                match self.action {
                    Some(Action::Icons(icons)) => around()
                        .child(line.grow(1.0))
                        .child(icons.mb(-6.0).mr(size::CARD_PAD)),
                    Some(Action::Buttons(buttons)) => around()
                        .child(line.grow(1.0))
                        .child(buttons.mr(size::CARD_PAD)),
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

/// One search result: a row, a section or a whole page, and where it is.
#[derive(Clone)]
struct Hit {
    page: SettingsPage,
    title: String,
    /// The key of what it opens on the page; empty for the page itself.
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

/// Everything `query` finds in Settings, best first and otherwise in the pages' order.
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
        // The page itself, unless something on it is called the same.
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
        page: SettingsPage::Profile,
        title: "Nickname".to_owned(),
        key: row_key("you", "Nickname"),
        fold: None,
        rank: 0,
    };
    open_hit(s, tx, &hit);
    s.sync_fields();
    select(&mut s.ui.nickname);
    // Of two fields that want the cursor, the first on the page would get it.
    s.ui.settings_search.focused = false;
}

/// Opens Profile at the switches for what is counted and sent.
pub(super) fn show_privacy(s: &mut App, tx: &mut Tx) {
    let hit = Hit {
        page: SettingsPage::Profile,
        title: "Privacy".to_owned(),
        key: title_key("privacy"),
        fold: None,
        rank: 0,
    };
    open_hit(s, tx, &hit);
}

/// Opens a result's page at its row, with what the row is folded into, and marks the row for a
/// moment.
fn open_hit(s: &mut App, tx: &mut Tx, hit: &Hit) {
    if let Some(fold) = hit.fold {
        s.ui.unfolded.insert(fold);
        match fold {
            Fold::Sounds(_) => _ = s.ui.unfolded.insert(Fold::Events),
            Fold::MoreThemes => s.ui.more_themes = Some(true),
            _ => {}
        }
    }
    dispatch(s, tx, Message::OpenSettings(hit.page));
    if hit.key.is_empty() {
        return;
    }
    s.ui.settings_jumps += 1;
    let jump = s.ui.settings_jumps;
    s.ui.settings_target = Some((hit.key.clone(), jump));
    tx.scroll_center_in("settings-scroll", hit.key.clone());
    super::tasks::execute(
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
        SettingsPage::Profile => &icons::USER,
        SettingsPage::Servers => &icons::SERVER,
        SettingsPage::Audio => &icons::MIC,
        SettingsPage::Shortcuts => &icons::KEYBOARD,
        SettingsPage::Notifications => &icons::BELL,
        SettingsPage::Chat => &icons::MESSAGE,
        SettingsPage::Streaming => &icons::MONITOR_UP,
        SettingsPage::Appearance => &icons::PALETTE,
        SettingsPage::Extras => &icons::BLOCKS,
        SettingsPage::Whisper => &icons::EAR,
        SettingsPage::Friends => &icons::USERS,
        SettingsPage::Permissions => &icons::SHIELD,
        SettingsPage::General => &icons::SETTINGS,
    }
}

fn sections(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, page: SettingsPage) -> Vec<Section> {
    match page {
        SettingsPage::Profile => profile_page::sections(s, t, k),
        SettingsPage::Servers => vec![servers_page::section(s, t)],
        SettingsPage::Audio => audio_page::sections(s, t, k, layer),
        SettingsPage::Shortcuts => vec![shortcuts_page::section(s, t, k)],
        SettingsPage::Notifications => notifications_page::sections(s, t, k, layer),
        SettingsPage::Chat => chat_page::sections(s, t, k),
        SettingsPage::Streaming => streaming_page::sections(s, t, k),
        SettingsPage::Appearance => appearance_page::sections(s, t, k),
        SettingsPage::Extras => extras_page::sections(s, t, k),
        SettingsPage::Whisper => whisper_page::sections(s, t, k),
        SettingsPage::Friends => contacts::sections(s, t),
        SettingsPage::Permissions => vec![permissions_page::section(s, t)],
        SettingsPage::General => general_page::sections(s, t, k),
    }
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
    whisper_page::import_dialog(s, t, k, layer);
    contacts::dialog(s, t, k, layer);
}

/// Add or Edit Server, TeamSpeak's servers to pick from, or a whisper list: over Settings, or
/// over the page they were asked for on.
pub fn page_dialogs(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    servers_page::dialog(s, t, k, layer);
    bookmarks::dialog(s, t, k, layer);
    whisper_editor::dialog(s, t, k, layer);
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

/// Whether there is such a page here: where the system asks about nothing but the microphone its
/// answer stands with that, and an extra has one only while it is on.
fn offered(s: &App, page: SettingsPage) -> bool {
    use permissions::{Kind, Status};
    match page {
        SettingsPage::Permissions => [Kind::Screen, Kind::SystemAudio]
            .into_iter()
            .any(|kind| s.permissions.status[kind.index()] != Status::NotRequired),
        _ => Extra::with_page(page).is_none_or(|extra| s.extra_on(extra)),
    }
}

/// The pages, one under the other. In a small window they stand closer, and scroll if they still
/// don't fit.
fn nav(s: &App, t: &Theme, k: &Kit, page: SettingsPage) -> El {
    let height = if narrow(s.window_size.0) { 28.0 } else { 32.0 };
    let mut nav = col()
        .key("settings-nav")
        .w_full()
        .gap(2.0)
        .role("tablist")
        .label("Pages");
    for p in SettingsPage::ALL
        .into_iter()
        .filter(|page| offered(s, *page))
    {
        nav = nav.child(nav_item(t, p, p == page).h(height));
    }
    el().key("settings-nav-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroll_page(k, "settings-nav-scroll", nav))
}

/// What a search found, in the pages' place: each result names a setting and its page, and opens
/// the page at that setting.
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
        "Page"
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
        // The same selection as a page's, moved by the arrow keys and the pointer.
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

/// The width a page's sections have, from the window's.
fn content_width(s: &App) -> f32 {
    let window = s.window_size.0;
    (window - 2.0 * panel_margin(window)).min(PANEL)
        - sidebar_width(window)
        - 1.0
        - 2.0 * size::PAGE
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
            dispatch(s, tx, message);
        })
        .build(k)
        .key(key)
}

/// A switch that sends `message`, for rows made in a loop.
fn switch_to(key: &str, label: &str, on: bool, enabled: bool, k: &Kit, message: Message) -> El {
    Switch::new(on)
        .label(label)
        .hide_label()
        .disabled(!enabled)
        .on_toggle_tx(move |s: &mut App, tx| dispatch(s, tx, message.clone()))
        .build(k)
        .key(key.to_owned())
}
