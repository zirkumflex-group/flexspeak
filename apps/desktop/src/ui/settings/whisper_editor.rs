//! The dialog for one whisper list: who hears it, its shortcut and its name. Everyone who can be
//! on it stands in one list to tick, as somebody's groups do in their dialog, so nothing is added
//! with one control and taken away with another. It opens over Settings, or over the channels
//! when it was asked for there.
//!
//! Only who hears you has to be chosen. A list without a name goes by who is on it, and which
//! server it is for is only asked where there are several.

use rune::{El, Key as Pressed, Tx, col, el, icon, row, text};
use rune_kit::{Checkbox, Kit, TextInput};

use super::super::dispatch::dispatch;
use super::super::places::{self, Row as Place};
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{
    LINE_GAP, LINE_LABEL, Variant, button, choice_of_words, dialog_body, error_text, faint, field,
    keeps_return, line, muted, picker, scroll_group, tick,
};
use super::super::{home, icons, take_buttons};
use super::shortcuts_page::shortcut_field;
use super::{matches, plain};
use crate::whisper::{Entry, Group, GroupKind, Key, MOST_TARGETS, Scope, Whom, find_channel};
use crate::whisper_app::{EDITOR, Editor, Msg, channel_entry, channel_nodes, group_title, person};
use crate::{App, Message, ServerSession, client, lyl, shortcuts};

/// The list that scrolls, by its key.
pub(crate) const ROWS: &str = "whisper-entries";
/// With more rows than this there is a field to search them.
const SEARCHED: usize = 12;
const ROW: f32 = 32.0;
const HEADING: f32 = 30.0;
/// A label among the channels, and the space where the server only draws a line.
const LABEL: f32 = 26.0;
const GAP: f32 = 8.0;
/// The space over the first row and under the last of each part.
const PART: f32 = 4.0;
/// How tall the list gets before it scrolls.
const LIST: f32 = 340.0;
const DIALOG: f32 = 480.0;
/// The line under the shortcut is as tall with a hint as with its tick box, so the dialog stays
/// where it is while a key is recorded.
const TICK: f32 = 24.0;
/// How wide the fields beside their names are.
const FIELD: f32 = DIALOG - 2.0 * 16.0 - LINE_LABEL - LINE_GAP;

fn send(msg: Msg) -> Message {
    Message::Whisper(msg)
}

/// Rows that belong together: people, channels, or one kind of group.
struct Part {
    key: &'static str,
    title: Option<String>,
    rows: Vec<Row>,
}

/// The first two go by their place on the server, which a search doesn't change.
enum Row {
    /// The server's own label over the channels or roles after it.
    Label(usize, String),
    Gap(usize),
    Line(Line),
}

/// Somebody, a channel or a group to tick.
struct Line {
    key: String,
    pick: Pick,
    name: String,
    /// Where they are, or what the channel is in.
    place: Option<String>,
    /// How many levels it steps in.
    step: usize,
    /// Its server has it right now, as far as that is known.
    here: bool,
    /// It has channels under it.
    parent: bool,
}

#[derive(Clone)]
enum Pick {
    Entry(Entry),
    Group {
        server: String,
        kind: GroupKind,
        id: u64,
    },
}

impl Pick {
    fn message(&self) -> Msg {
        match self.clone() {
            Self::Entry(entry) => Msg::Tick(entry),
            Self::Group { server, kind, id } => Msg::Group { server, kind, id },
        }
    }

    fn is_on(&self, to: &Whom) -> bool {
        match (self, to) {
            (Self::Entry(entry), Whom::Listed(all)) => all.iter().any(|known| known.same(entry)),
            (Self::Group { kind, id, .. }, Whom::Group(group)) => {
                !group.unchosen() && group.kind == *kind && (group.id == *id || !kind.has_id())
            }
            _ => false,
        }
    }
}

impl Part {
    fn new(key: &'static str, title: Option<String>, rows: Vec<Row>) -> Self {
        Self { key, title, rows }
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.rows.iter().filter_map(|row| match row {
            Row::Line(line) => Some(line),
            Row::Label(..) | Row::Gap(_) => None,
        })
    }
}

/// Everything the list being edited can have on it, as `query` narrows it. Whoever was on it as
/// the dialog opened stands first, whether they are there now or not.
fn parts(s: &App, editor: &Editor, query: &str) -> Vec<Part> {
    let source = s.whisper_source();
    let mut parts = match &editor.list.to {
        Whom::Listed(_) => people_and_channels(s, editor, source, query),
        Whom::Group(group) => groups(s, editor, source, group, query),
    };
    parts.retain(|part| part.lines().next().is_some());
    parts
}

/// A heading that says of which server, where there are several to have people on.
fn on_server(s: &App, source: &ServerSession, what: &str) -> Option<String> {
    let on = s.rail_sessions().filter(|session| session.connected);
    Some(match on.count() {
        0 | 1 => what.to_owned(),
        _ => format!("{what} on {}", source.title()),
    })
}

fn people_and_channels(
    s: &App,
    editor: &Editor,
    source: Option<&ServerSession>,
    query: &str,
) -> Vec<Part> {
    let before = editor.before.entries();
    let known = |entry: &Entry| before.iter().any(|known| known.same(entry));
    let held = before
        .iter()
        .enumerate()
        // A list from TeamSpeak can have somebody twice.
        .filter(|(at, entry)| !before[..*at].iter().any(|above| above.same(entry)))
        .map(|(at, entry)| held_line(s, source, at, entry))
        .filter(|(line, words)| matches(&format!("{} {words}", line.name), query))
        .map(|(line, _)| Row::Line(line))
        .collect();
    let mut parts = vec![Part::new("held", Some("On this list".into()), held)];
    let Some(server) = source else {
        return parts;
    };
    let mut people: Vec<Line> = Vec::new();
    for channel in &server.state.channels {
        for member in channel.members.iter().filter(|member| !member.is_self) {
            let Some(entry) = person(member) else {
                continue;
            };
            let twice = |line: &Line| matches!(&line.pick, Pick::Entry(one) if one.same(&entry));
            if known(&entry) || !matches(&member.name, query) || people.iter().any(twice) {
                continue;
            }
            people.push(Line {
                key: format!("whisper-person-{}", member.id),
                pick: Pick::Entry(entry),
                name: member.name.clone(),
                place: Some(called(channel)),
                step: 0,
                here: true,
                parent: false,
            });
        }
    }
    people.sort_by_cached_key(|line| line.name.to_lowercase());
    parts.push(Part::new(
        "people",
        on_server(s, server, "People"),
        people.into_iter().map(Row::Line).collect(),
    ));
    parts.push(Part::new(
        "channels",
        on_server(s, server, "Channels"),
        channels(server, &editor.list.to, known, query),
    ));
    parts
}

/// The channel this one is in.
fn over<'a>(all: &'a [client::Channel], channel: &client::Channel) -> Option<&'a client::Channel> {
    all.iter().find(|one| one.id == channel.parent)
}

fn has_below(all: &[client::Channel], channel: &client::Channel) -> bool {
    all.iter().any(|one| one.parent == channel.id)
}

fn called(channel: &client::Channel) -> String {
    home::plain(channel.title()).to_owned()
}

/// The channels in the order of the tree and under its labels. A label with people in it is
/// somewhere to whisper to as well.
fn channels(
    server: &ServerSession,
    to: &Whom,
    known: impl Fn(&Entry) -> bool,
    query: &str,
) -> Vec<Row> {
    let all = &server.state.channels;
    let searching = !query.trim().is_empty();
    let nodes = channel_nodes(all);
    // Those that are ticked with what is under them.
    let whole = to.entries().iter().filter_map(|entry| match entry {
        Entry::Channel {
            path,
            subchannels: true,
        } => find_channel(&nodes, path),
        _ => None,
    });
    let whole: Vec<u64> = whole.collect();
    let within = |channel: &client::Channel| {
        if whole.is_empty() {
            return None;
        }
        let above = std::iter::successors(over(all, channel), |one| over(all, one));
        above.take(all.len()).find(|one| whole.contains(&one.id))
    };
    let mut rows = Vec::new();
    // What stands over the next channel: only shown with one under it that is.
    let mut above: Vec<Row> = Vec::new();
    let mut label = String::new();
    let mut halls = (0..all.len())
        .filter(|place| all[*place].spacer().is_some() && !all[*place].members.is_empty())
        .peekable();
    let line = |label: &str, place: usize, name: String, step: usize| {
        let channel = &all[place];
        let entry = channel_entry(&nodes, channel.id).filter(|entry| !known(entry))?;
        let inside = over(all, channel).map(called);
        // A word of what it stands under finds it too, as every section may have an AFK.
        let under = inside.as_deref().unwrap_or_default();
        matches(&format!("{label} {under} {name}"), query).then(|| {
            Row::Line(Line {
                key: format!("whisper-channel-{}", channel.id),
                pick: Pick::Entry(entry),
                name,
                place: match within(channel) {
                    Some(whole) => Some(format!("With {}", called(whole))),
                    // The tree says it by its steps, which a search takes apart.
                    None => inside.filter(|inside| searching && inside != label),
                },
                step: if searching { 0 } else { step },
                here: true,
                parent: has_below(all, channel),
            })
        })
    };
    let mut add = |above: &mut Vec<Row>, line: Option<Row>| {
        if let Some(line) = line {
            rows.append(above);
            rows.push(line);
        }
    };
    let places = places::rows(all, &server.whole_tree(), None);
    for (at, row) in places.into_iter().enumerate() {
        match row {
            Place::Label(name) => {
                above.retain(|row| matches!(row, Row::Gap(_)));
                above.push(Row::Label(at, name.clone()));
                label = name;
            }
            Place::Line => {
                above = vec![Row::Gap(at)];
                label.clear();
            }
            Place::Channel { place, name, step } => {
                while let Some(hall) = halls.next_if(|hall| *hall < place) {
                    add(&mut above, line(&label, hall, called(&all[hall]), 0));
                }
                add(&mut above, line(&label, place, name, step));
            }
        }
    }
    for hall in halls {
        add(&mut above, line(&label, hall, called(&all[hall]), 0));
    }
    rows
}

/// Somebody or a channel that was on the list, with other words that find it: a person may go by
/// another name today.
fn held_line(s: &App, source: Option<&ServerSession>, at: usize, entry: &Entry) -> (Line, String) {
    let saved = entry.name();
    let line = |name: String, place: Option<String>, here: bool, parent: bool| Line {
        key: format!("whisper-entry-{at}"),
        pick: Pick::Entry(entry.clone()),
        name,
        place,
        step: 0,
        here,
        parent,
    };
    let shown = match entry {
        Entry::Client { uid, .. } => {
            let find = |server: &ServerSession| {
                server.state.channels.iter().find_map(|channel| {
                    let member = channel.members.iter().find(|member| member.uid == *uid)?;
                    Some((member.name.clone(), called(channel)))
                })
            };
            let elsewhere = || {
                let mut others = s.rail_sessions().filter(|server| server.connected);
                others.find(|server| find(server).is_some())
            };
            match source.and_then(find) {
                Some((name, place)) => line(name, Some(place), true, false),
                None => {
                    let place = match (elsewhere(), source) {
                        (Some(server), _) => Some(format!("On {}", server.title())),
                        (None, Some(_)) => Some("Offline".into()),
                        (None, None) => None,
                    };
                    line(saved.clone(), place, source.is_none(), false)
                }
            }
        }
        Entry::Channel { path, .. } => {
            let Some(server) = source else {
                return (line(saved, entry.inside(), true, false), String::new());
            };
            let all = &server.state.channels;
            let found = find_channel(&channel_nodes(all), path);
            match all.iter().find(|channel| Some(channel.id) == found) {
                Some(channel) => {
                    let inside = over(all, channel).map(called);
                    line(called(channel), inside, true, has_below(all, channel))
                }
                None => {
                    let gone = format!("Not on {}", server.title());
                    line(saved.clone(), Some(gone), false, false)
                }
            }
        }
    };
    (shown, saved)
}

/// The groups a whisper can go to: everyone, and those the server has. One that was chosen as
/// the dialog opened stands first, also while nobody says what it is called.
fn groups(
    s: &App,
    editor: &Editor,
    source: Option<&ServerSession>,
    now: &Group,
    query: &str,
) -> Vec<Part> {
    let server = source.map_or(String::new(), |server| server.address.trim().to_owned());
    let line = |kind: GroupKind, id: u64, name: String| Line {
        key: format!("whisper-group-{}-{id}", kind as u8),
        pick: Pick::Group {
            server: server.clone(),
            kind,
            id,
        },
        name,
        place: None,
        step: 0,
        here: true,
        parent: false,
    };
    // Its number is another group's on another server.
    let saved = (editor.index).and_then(|index| s.whisper.lists.get(index));
    let held = saved.and_then(|saved| match &saved.to {
        Whom::Group(group)
            if group.kind.has_id() && !group.unchosen() && saved.server == editor.list.server =>
        {
            Some((*group, saved.server.clone()))
        }
        _ => None,
    });
    let mut parts = Vec::new();
    if let Some((group, of)) = &held {
        let bare = Group {
            scope: Scope::Everywhere,
            ..*group
        };
        let name = match source {
            Some(server) => group_title(&server.state, &bare),
            None => bare.title(),
        };
        if matches(&name, query) {
            let mut line = line(group.kind, group.id, name);
            if let Pick::Group { server, .. } = &mut line.pick {
                server.clone_from(of);
            }
            let title = Some("On this list".into());
            parts.push(Part::new("held", title, vec![Row::Line(line)]));
        }
    }
    let anywhere = [GroupKind::Everyone, GroupKind::ChannelCommanders];
    let anywhere = anywhere
        .into_iter()
        .filter(|kind| matches(kind.title(), query))
        .map(|kind| {
            // Whichever number a list has here, it is this one.
            let id = if now.kind == kind { now.id } else { 0 };
            Row::Line(line(kind, id, kind.title().to_owned()))
        });
    parts.push(Part::new("anywhere", None, anywhere.collect()));
    let Some(source) = source else {
        return parts;
    };
    let state = &source.state;
    let filed = lyl::is(state);
    for (key, kind, what, all) in [
        (
            "server-groups",
            GroupKind::ServerGroup,
            "Server groups",
            &state.server_groups,
        ),
        (
            "channel-groups",
            GroupKind::ChannelGroup,
            "Channel groups",
            &state.channel_groups,
        ),
    ] {
        let mut rows = Vec::new();
        let mut over: Option<Row> = None;
        let mut label = "";
        for (at, group) in all.iter().enumerate() {
            // Some of its roles are nothing but headings.
            if let Some(title) = lyl::title(&group.name).filter(|_| filed) {
                (over, label) = (Some(Row::Label(at, title.to_owned())), title);
                continue;
            }
            let known = held.as_ref();
            if known.is_some_and(|(one, _)| (one.kind, one.id) == (kind, group.id)) {
                continue;
            }
            let name = if filed {
                lyl::plain(&group.name)
            } else {
                group.name.trim().to_owned()
            };
            if matches(&format!("{label} {name}"), query) {
                rows.extend(over.take());
                rows.push(Row::Line(line(kind, group.id, name)));
            }
        }
        parts.push(Part::new(key, on_server(s, source, what), rows));
    }
    parts
}

/// What Return picks while something is looked for: the only one the search leaves, or the only
/// one called just that. With the key of its row.
pub(crate) fn whisper_match(s: &App) -> Option<(String, Msg)> {
    let editor = s.whisper_editor.as_ref()?;
    let query = plain(editor.query.trim());
    let parts = parts(s, editor, &query);
    let found: Vec<&Line> = parts.iter().flat_map(Part::lines).collect();
    let mut exact = (found.iter()).filter(|line| plain(line.name.trim()) == query);
    let one = match found[..] {
        [one] => one,
        _ => exact.next().filter(|_| exact.next().is_none())?,
    };
    Some((one.key.clone(), one.pick.message()))
}

/// How tall these are together, with the lines between them.
fn tall(parts: &[Part]) -> f32 {
    let row = |row: &Row| match row {
        Row::Line(_) => ROW,
        Row::Label(..) => LABEL,
        Row::Gap(_) => GAP,
    };
    let part = |part: &Part| {
        let over = if part.title.is_some() { HEADING } else { PART };
        over + part.rows.iter().map(row).sum::<f32>() + PART
    };
    parts.iter().map(part).sum::<f32>() + parts.len().saturating_sub(1) as f32
}

fn line_row(t: &Theme, k: &Kit, editor: &Editor, line: &Line, first: bool) -> El {
    let one = matches!(line.pick, Pick::Group { .. });
    let on = line.pick.is_on(&editor.list.to);
    let glyph = match &line.pick {
        Pick::Entry(Entry::Client { .. }) => Some(&icons::USER),
        Pick::Entry(Entry::Channel { .. }) => Some(&icons::HASH),
        Pick::Group { .. } => None,
    };
    let mut press = row()
        .key(line.key.clone())
        .role(if one { "radio" } else { "checkbox" })
        .label(line.name.clone())
        .checked(on)
        .grow(1.0)
        .min_w(0.0)
        .h(ROW)
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(super::super::send(send(line.pick.message())))
        .child(tick(t, Some(on), one))
        .children(glyph.map(|glyph| {
            icon(glyph, 14.0)
                .color(t.faint)
                .ml(home::indent(line.step))
                .a11y_hidden()
        }))
        .child(
            text(line.name.clone())
                .font(ty::BODY)
                .color(if line.here { t.text } else { t.muted })
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .children(line.place.clone().map(|place| {
            text(place)
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate_fade()
                .max_w(150.0)
                .a11y_hidden()
        }));
    // Return is for Save, whichever of them was ticked last.
    press = press.no_press_on_return();
    if first {
        press = press.autofocus();
    }
    let covers = editor.list.to.entries().iter().find_map(|known| {
        let Pick::Entry(entry) = &line.pick else {
            return None;
        };
        match known {
            Entry::Channel { path, subchannels } if known.same(entry) => {
                Some((path.clone(), *subchannels))
            }
            _ => None,
        }
    });
    let under = covers.filter(|(_, under)| line.parent || *under);
    row()
        .key(format!("{}-row", line.key))
        .w_full()
        .child(press)
        .children(under.map(|(path, under)| {
            el().pr(size::CARD_PAD).h(ROW).center().child(
                Checkbox::new(under)
                    .label("Subchannels")
                    .on_toggle_tx(move |s: &mut App, tx| {
                        dispatch(s, tx, send(Msg::Subchannels(path.clone(), !under)));
                    })
                    .build(k)
                    .key(format!("{}-under", line.key))
                    .no_press_on_return(),
            )
        }))
}

/// The list to tick, or why there is nothing in it.
fn rows(s: &App, t: &Theme, k: &Kit, editor: &Editor, searched: bool, all: &[Part]) -> El {
    let found = if editor.query.trim().is_empty() {
        None
    } else {
        Some(parts(s, editor, &editor.query))
    };
    // As tall as the whole list would be, so the dialog keeps its size while you type.
    let height = tall(all).clamp(ROW * 2.0, LIST);
    let shown = found.as_deref().unwrap_or(all);
    if shown.is_empty() {
        return row()
            .key("whisper-none")
            .w_full()
            .h(height)
            .shrink()
            .center()
            .child(
                text("Nobody and nothing by that name")
                    .font(ty::BODY)
                    .color(t.muted),
            );
    }
    // Without a search, it is where the keys start.
    let mut first = !searched && s.key_capture.is_none();
    let parts = shown.iter().map(|part| {
        let title = part.title.as_ref().map(|title| {
            row()
                .h(HEADING)
                .px(size::CARD_PAD)
                .pt(6.0)
                .center_y()
                .child(
                    text(title.clone())
                        .font(ty::SMALL_STRONG)
                        .color(t.muted)
                        .truncate(),
                )
        });
        let over = if title.is_some() { 0.0 } else { PART };
        let rows = part.rows.iter().map(|row| match row {
            Row::Label(at, name) => rune::row()
                .key(format!("label-{at}"))
                .h(LABEL)
                .px(size::CARD_PAD)
                .pt(4.0)
                .center_y()
                .child(
                    text(name.clone())
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate(),
                ),
            Row::Gap(at) => el().key(format!("gap-{at}")).h(GAP),
            Row::Line(line) => line_row(t, k, editor, line, std::mem::take(&mut first)),
        });
        col()
            .key(part.key)
            .w_full()
            .pt(over)
            .pb(PART)
            .children(title)
            .children(rows.collect::<Vec<_>>())
    });
    scroll_group(t, k, ROWS, parts.collect::<Vec<_>>()).h(height)
}

/// What a picker calls these servers. It goes by the names, so no two are the same.
fn server_names(s: &App, servers: &[String]) -> Vec<String> {
    let names: Vec<String> = servers
        .iter()
        .map(|address| s.whisper_server_name(address))
        .collect();
    let same = |name: &String| names.iter().filter(|other| *other == name).count();
    let called = |(name, address): (&String, &String)| match same(name) {
        1 => name.clone(),
        _ => format!("{name} ({address})"),
    };
    names.iter().zip(servers).map(called).collect()
}

/// Which server the list is for, where there are several to choose from.
fn server_line(s: &App, t: &Theme, k: &Kit, editor: &Editor, menus: &mut Vec<El>) -> Option<El> {
    if !s.whisper_asks_server(editor) {
        return None;
    }
    let list = &editor.list;
    let servers = s.whisper_servers(list);
    let names = server_names(s, &servers);
    let own = match &list.to {
        // It is for the one whose groups these are as soon as one is picked.
        Whom::Group(group) if group.unchosen() && list.server.trim().is_empty() => {
            s.whisper_source().map_or("", |server| &server.address)
        }
        _ => &list.server,
    };
    let own = own.trim();
    let chosen = servers.iter().position(|at| at.eq_ignore_ascii_case(own));
    let chosen = chosen.map(|at| names[at].clone());
    let server = picker(
        k,
        s,
        "whisper-server",
        names,
        chosen.as_deref(),
        "Choose a server…",
        true,
        FIELD,
        move |index| send(Msg::Server(servers[index].clone())),
        menus,
    );
    Some(line(t, "Server", server))
}

fn scope_line(s: &App, t: &Theme, k: &Kit, group: &Group, menus: &mut Vec<El>) -> El {
    let scopes = Scope::ALL.iter().map(|scope| scope.title().to_owned());
    let scope = picker(
        k,
        s,
        "whisper-scope",
        scopes.collect(),
        Some(group.scope.title()),
        "Everywhere",
        true,
        FIELD,
        |index| send(Msg::Scope(index)),
        menus,
    );
    line(t, "Where", scope)
}

fn shortcut_line(s: &App, t: &Theme, k: &Kit, editor: &Editor) -> El {
    let binding = shortcuts::Binding::Whisper(Key::List(EDITOR));
    let toggle = editor.list.toggle;
    let recording = s.key_capture.as_ref().filter(|c| c.binding == binding);
    let under = match recording {
        Some(capture) => match &capture.error {
            Some(error) => error_text(t, error.clone()),
            None => faint(t, "Esc cancels · Backspace clears"),
        },

        None if editor.list.key.trim().is_empty() && !toggle => {
            faint(t, "Hold it to talk only to them.")
        }
        None => Checkbox::new(toggle)
            .label("Press once to start, again to stop")
            .on_toggle_tx(move |s: &mut App, tx| {
                dispatch(s, tx, send(Msg::Toggle(!toggle)));
            })
            .build(k)
            .key("whisper-toggle")
            .no_press_on_return(),
    };
    let taken = (recording.is_none() && s.shortcut_taken(binding))
        .then(|| faint(t, "In use by another app").color(t.fair));
    line(
        t,
        "Shortcut",
        col()
            .w_full()
            .gap(6.0)
            // It has the keyboard once a key was pressed, and Return then saves the list.
            .child(shortcut_field(s, t, k, binding, "this list", true).no_press_on_return())
            .children(taken)
            .child(row().w_full().min_h(TICK).center_y().child(under)),
    )
}

/// The dialog's last line: what deletes the list, then the way out and the answer, where
/// the keyboard is as the dialog `opens_here`.
fn buttons(t: &Theme, editor: &Editor, opens_here: bool) -> El {
    let delete = editor.index.map(|_| {
        button(
            t,
            "delete-whisper",
            if editor.remove_armed.on() {
                "Press Again to Delete"
            } else {
                "Delete"
            },
            Some(&icons::TRASH),
            if editor.remove_armed.on() {
                Variant::Danger
            } else {
                Variant::Ghost
            },
            Some(send(Msg::Delete)),
        )
        .help("Delete this list")
        .on_key(keeps_return(editor.remove_armed.on()))
    });
    let save = button(
        t,
        "save-whisper",
        "Save",
        None,
        Variant::Primary,
        Some(send(Msg::Save)),
    )
    .default_button();
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(size::GAP)
        .center_y()
        .pt(4.0)
        .children(delete)
        .child(el().grow(1.0))
        .child(button(
            t,
            "cancel-whisper",
            "Cancel",
            None,
            Variant::Secondary,
            Some(send(Msg::Cancel)),
        ))
        .child(if opens_here { save.autofocus() } else { save })
}

pub(super) fn dialog(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(editor) = &s.whisper_editor else {
        return;
    };
    let list = &editor.list;
    let mut menus = Vec::new();
    let tabs = [("People and Channels", false), ("A Group", true)];
    let shown = usize::from(matches!(list.to, Whom::Group(_)));
    let tabs = tabs.map(|(name, group)| (name.to_owned(), send(Msg::ToGroup(group))));
    let mut body = dialog_body().child(
        choice_of_words(t, "whisper-tab", "Whisper to", tabs.into(), Some(shown))
            .w_full()
            .shrink_by(0.0),
    );
    body = body.children(server_line(s, t, k, editor, &mut menus));
    let all = parts(s, editor, "");
    let searched = all.iter().flat_map(Part::lines).count() > SEARCHED;
    if searched {
        let search = search(s);
        // The cursor is in it as the dialog opens, unless that waits for the shortcut.
        let search = if s.key_capture.is_none() {
            search.autofocus()
        } else {
            search
        };
        body = body.child(search.build(k).shrink_by(0.0));
    }
    if !all.is_empty() {
        body = body.child(rows(s, t, k, editor, searched, &all));
    }
    if s.whisper_source().is_none() {
        // Its server has to say whom and what it has.
        let server = match list.server.trim() {
            "" => "a server".to_owned(),
            address => s.whisper_server_name(address),
        };
        let what = match &list.to {
            Whom::Listed(_) => "add its people and channels",
            Whom::Group(_) => "choose one of its groups",
        };
        body = body.child(muted(t, format!("Connect to {server} to {what}.")).shrink_by(0.0));
    }
    if list.to.entries().len() > MOST_TARGETS {
        let most = format!(
            "A whisper reaches {MOST_TARGETS} people and channels at most, so the last ones here are left out."
        );
        body = body.child(faint(t, most).color(t.fair).shrink_by(0.0));
    }
    if let Whom::Group(group) = &list.to {
        body = body.child(scope_line(s, t, k, group, &mut menus));
    }
    if shortcuts::supported() {
        body = body.child(shortcut_line(s, t, k, editor));
    }
    body = body.child(line(
        t,
        "Name",
        field(
            k,
            &s.ui.whisper_name,
            |s| &mut s.ui.whisper_name,
            // What it goes by while this is empty.
            &s.whisper_called(list),
            Some(|value| Message::Whisper(Msg::Name(value))),
            Some(send(Msg::Save)),
        ),
    ));
    if let Some(error) = &editor.error {
        body = body.child(error_text(t, error.clone()).shrink_by(0.0));
    }
    // Otherwise it starts in the search or on the first that can be ticked.
    let opens_here = all.is_empty() && s.key_capture.is_none();
    let title = if editor.index.is_some() {
        "Edit Whisper List"
    } else {
        "New Whisper List"
    };
    rune_kit::Dialog::new("whisper-editor", title)
        .open(true)
        .fit()
        .layer_margin(size::HEADER)
        .width(DIALOG)
        .on_close(|s: &mut App| {
            let _ = s.update(send(Msg::Cancel));
            s.sync_fields();
        })
        .child(take_buttons(s, body.child(buttons(t, editor, opens_here))))
        .build(k, layer);
    layer.extend(menus);
}

/// Escape takes back what was typed before it closes the dialog with all that was ticked.
fn search(s: &App) -> TextInput {
    TextInput::new(&s.ui.whisper_search)
        .placeholder("Search")
        .label("Search people, channels and groups")
        .width(None)
        .height(size::CONTROL)
        .leading_icon(&icons::SEARCH)
        .on_edit(|s: &mut App| &mut s.ui.whisper_search)
        .on_change(|s: &mut App, tx: &mut Tx| {
            let query = s.ui.whisper_search.text.clone();
            dispatch(s, tx, send(Msg::Query(query)));
        })
        .on_submit(super::super::send(send(Msg::QueryEntered)))
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let typed = !s.ui.whisper_search.text.is_empty();
            if key.key != Pressed::Escape || !typed {
                return false;
            }
            dispatch(s, tx, send(Msg::Query(String::new())));
            true
        })
}
