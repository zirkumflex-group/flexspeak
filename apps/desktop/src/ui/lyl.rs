//! LiveYourLife's channel tree (`crate::lyl`): 250 channels under 50 spacers.
//!
//! Every channel has its place, in the server's order, and keeps it whoever is in it: people alone
//! make rows come and go. There is nothing to open or close, so nothing is hidden and nothing
//! jumps. What keeps so many rows readable is what they leave out. Rooms that differ in a number
//! share a line of numbers. A name loses its decoration and what the heading over it says
//! already, and what only describes a room, such as its floor or a date, stands beside it as a
//! note. The full name is in the tooltip.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;

use super::sections::{self, Cut, Gap, Line, Look, RUN, Shown, Tree, cuts};
use crate::client::{Channel, SpacerAlign};

/// Where everyone arrives. The server has it as a label with nothing under it.
const HALL: &str = "Eingangshalle";
/// What the server calls a waiting room.
const WAITING: &str = "Wartebereich";
/// The police and the THW start their sections, and many of the rooms in those, with their name.
const SERVICES: [&str; 2] = ["Polizei", "THW"];
/// The names none of the rules below makes read well.
const BETTER: [(&str, &str); 5] = [
    ("Administator", "Administrator"),
    ("Ausbilder Empfangsbereich", "Ausbilder Empfang"),
    ("Chillout - Lounge", "Chillout-Lounge"),
    ("Community - Management", "Community-Management"),
    ("Eventbereich", "Events"),
];

/// Lays the tree out in the server's order. `current` is the channel you are in, and `folded`
/// has those whose people and channels you put away by hand.
pub fn tree(channels: &[Channel], current: Option<u64>, folded: &HashSet<u64>) -> Tree {
    let mut layout = Layout {
        channels,
        used: sections::used(channels, current),
        current,
        folded,
        ruled: false,
        over: Vec::new(),
        tree: Tree {
            steady: true,
            ..Tree::default()
        },
    };
    let blocks = blocks(channels);
    for (at, block) in blocks.iter().enumerate() {
        let next = blocks.get(at + 1);
        layout.block(block, next.is_some_and(|next| !next.label.is_empty()));
    }
    layout.tree
}

/// A spacer with what is under it.
struct Block<'a> {
    /// The spacer's place, unless the tree starts without one.
    spacer: Option<usize>,
    /// What it says, or nothing for a line or an empty row.
    label: Cow<'a, str>,
    /// It is drawn across the tree.
    line: bool,
    rooms: Range<usize>,
}

fn blocks(channels: &[Channel]) -> Vec<Block<'_>> {
    let mut blocks: Vec<Block> = Vec::new();
    for (place, channel) in channels.iter().enumerate() {
        if let Some(spacer) = channel.spacer() {
            let line = spacer.align == SpacerAlign::Repeat;
            let label = plain_label(spacer.text);
            let words = !line && label.chars().any(char::is_alphanumeric);
            blocks.push(Block {
                spacer: Some(place),
                label: if words { label } else { Cow::Borrowed("") },
                line,
                rooms: place + 1..place + 1,
            });
        } else if let Some(block) = blocks.last_mut() {
            block.rooms.end = place + 1;
        } else {
            blocks.push(Block {
                spacer: None,
                label: Cow::Borrowed(""),
                line: false,
                rooms: place..place + 1,
            });
        }
    }
    blocks
}

struct Layout<'a> {
    channels: &'a [Channel],
    /// Whether someone is in each channel or in one below it.
    used: Vec<bool>,
    current: Option<u64>,
    folded: &'a HashSet<u64>,
    /// One of the server's lines stands before what comes next.
    ruled: bool,
    /// The labels right above the next one, which say what it and those after it are.
    over: Vec<(usize, String)>,
    tree: Tree,
}

impl Layout<'_> {
    /// Someone is in this channel, or you are.
    fn here(&self, place: usize) -> bool {
        let channel = &self.channels[place];
        !channel.members.is_empty() || self.current == Some(channel.id)
    }

    /// Whether its people and channels were put away. A label can't be folded, though it may
    /// have been a channel once that was.
    fn folded(&self, place: usize) -> bool {
        let channel = &self.channels[place];
        channel.spacer().is_none() && self.folded.contains(&channel.id)
    }

    /// A spacer and what is under it. `labelled` says whether the next one has words.
    fn block(&mut self, block: &Block, labelled: bool) {
        let label = &*block.label;
        let alone = block.rooms.is_empty();
        match block.spacer {
            Some(place) if !label.is_empty() && !alone => self.section(place, block),
            Some(place) if label == HALL => {
                self.rule();
                self.word(place, label);
            }
            Some(place) if !label.is_empty() && labelled => {
                self.over.push((place, label.to_owned()));
            }
            // A line, an empty row, or a word nobody is ever in, such as `Regeln`. It has a row
            // for as long as someone is, before the line that is still to be drawn.
            spacer => {
                if let Some(place) = spacer.filter(|place| self.here(*place)) {
                    self.word(place, if label.is_empty() { "–" } else { label });
                }
                self.ruled |= block.line;
                if !alone {
                    self.rule();
                    self.rooms(block, &Heading::default());
                }
            }
        }
    }

    fn section(&mut self, place: usize, block: &Block) {
        let mut heading = Heading::of(&block.label);
        let mut above = None;
        // When the support is there is a label of its own, under the one with its name.
        if let Some(hours) = hours(&block.label)
            && let Some((place, name)) = self.over.pop()
        {
            heading = Heading::of(&name);
            heading.shown.note = hours;
            above = Some(place);
        }
        let first = self.tree.lines.is_empty();
        let gap = if self.rule() || first {
            Gap::None
        } else {
            Gap::Section
        };
        self.name(place, heading.shown.clone());
        self.push(place, Look::Heading(None), 0, gap);
        for place in above.into_iter().chain([place]) {
            self.people(place, "", 0);
        }
        self.rooms(block, &heading);
    }

    /// A spacer that stands there as a channel does.
    fn word(&mut self, place: usize, label: &str) {
        self.name(place, Shown::from(label));
        self.room(place, 0);
    }

    /// The server's line, with what the labels before the next one say. Says whether there is one.
    fn rule(&mut self) -> bool {
        let over = std::mem::take(&mut self.over);
        let ruled = std::mem::take(&mut self.ruled) && !self.tree.lines.is_empty();
        if over.is_empty() && !ruled {
            return false;
        }
        let words: Vec<_> = over.iter().map(|(_, label)| label.as_str()).collect();
        self.tree.lines.push(Line::Rule {
            words: words.join(" · "),
        });
        for (place, _) in over {
            self.people(place, "", 0);
        }
        true
    }

    fn rooms(&mut self, block: &Block, heading: &Heading) {
        let under = usize::from(block.spacer.is_some());
        let mut places = Vec::new();
        let mut hidden_below = None;
        for place in block.rooms.clone() {
            let depth = self.channels[place].depth;
            self.name(
                place,
                heading.room(&self.channels[place].name, depth > under),
            );
            if hidden_below.is_some_and(|below| depth > below) {
                continue;
            }
            hidden_below = self.folded(place).then_some(depth);
            places.push(place);
        }
        let mut at = 0;
        while let Some(&place) = places.get(at) {
            let step = self.channels[place].depth.saturating_sub(under);
            // Right under a heading, numbers need no name but that.
            let over = Some(heading.topic()).filter(|topic| at == 0 && !topic.is_empty());
            let Some((name, numbers)) = self.run(&places[at..], over) else {
                self.room(place, step);
                at += 1;
                continue;
            };
            at += numbers.len();
            self.tree.lines.push(Line::Run {
                name,
                numbers: numbers.clone(),
                step,
                gap: Gap::None,
            });
            for (place, number) in numbers {
                self.people(place, &number, step);
            }
        }
    }

    /// The rooms from the first of `places` on that differ in a number alone, and what they
    /// share, or nothing where the heading `over` them says that, or their names are no more than
    /// the numbers. Only the last can have rooms of its own, or those would stand between them.
    fn run(&self, places: &[usize], over: Option<&str>) -> Option<(String, Vec<(usize, String)>)> {
        let first = places[0];
        let alike = |cut: Cut| -> Vec<(usize, String)> {
            let number = |&place: &usize| {
                let beside = self.channels[place].parent == self.channels[first].parent;
                let mut cuts = cuts(self.called(place)).into_iter();
                let same = cuts.find(|(before, _, after)| (*before, *after) == (cut.0, cut.2));
                let (_, number, _) = same.filter(|_| beside)?;
                Some((place, number.to_owned()))
            };
            places.iter().map_while(number).collect()
        };
        let runs = cuts(self.called(first)).into_iter().filter_map(|cut| {
            let numbers = alike(cut);
            let name = sections::called(cut);
            let told = over.is_some() && name.as_deref().is_none_or(|name| Some(name) == over);
            let bare = cut.0.is_empty() && cut.2.is_empty();
            let name = if told || bare { String::new() } else { name? };
            (numbers.len() >= RUN).then_some((name, numbers))
        });
        // The first of equals: the last number of the name.
        runs.rev().max_by_key(|(_, numbers)| numbers.len())
    }

    /// What a channel goes by here.
    fn called(&self, place: usize) -> &str {
        let channel = &self.channels[place];
        let shown = self.tree.names.get(&channel.id);
        shown.map_or(&channel.name, |shown| &shown.name)
    }

    fn name(&mut self, place: usize, shown: Shown) {
        let channel = &self.channels[place];
        if shown != Shown::from(channel.name.as_str()) {
            self.tree.names.insert(channel.id, shown);
        }
    }

    fn room(&mut self, place: usize, step: usize) {
        // Folded, it stands for those in it as well.
        let look = if self.here(place) || (self.folded(place) && self.used[place]) {
            Look::Room
        } else {
            Look::Quiet
        };
        self.push(place, look, step, Gap::None);
    }

    /// The people of a channel that has no row of its own, if there are any to see.
    fn people(&mut self, place: usize, number: &str, step: usize) {
        if !self.channels[place].members.is_empty() && !self.folded(place) {
            self.tree.lines.push(Line::People {
                place,
                number: number.to_owned(),
                step,
            });
        }
    }

    fn push(&mut self, place: usize, look: Look, step: usize, gap: Gap) {
        self.tree.lines.push(Line::Channel {
            place,
            look,
            step,
            gap,
        });
    }
}

/// The heading of a section, and what the names of the rooms under it needn't say again.
#[derive(Default)]
struct Heading {
    shown: Shown,
    /// All the server says there.
    label: String,
    service: Option<&'static str>,
}

impl Heading {
    fn of(label: &str) -> Self {
        let words = better(without_map(label));
        let service = SERVICES.into_iter().find(|name| words.starts_with(name));
        // `THW - Leitungsbereich` is `THW Leitung`, and `Polizeileitung` stays one word.
        let (whose, topic) = words.split_at(service.map_or(0, str::len));
        let bare = topic.trim_start_matches([' ', '-']);
        let shown = if bare.is_empty() {
            Shown::from(words)
        } else {
            let space = if bare.len() < topic.len() { " " } else { "" };
            Shown {
                name: format!("{whose}{space}{}", without_area(bare)),
                lead: whose.len() + space.len(),
                ..Shown::default()
            }
        };
        Self {
            shown,
            label: label.to_owned(),
            service,
        }
    }

    /// What it is about, beside whose it is.
    fn topic(&self) -> &str {
        &self.shown.name[self.shown.lead..]
    }

    /// What a room goes by under it. One that is `nested` is in another room.
    fn room(&self, name: &str, nested: bool) -> Shown {
        let mut name = undecorated(name);
        if let Some(service) = self.service {
            name = without_lead(name, service).unwrap_or(name);
        }
        let first = self.label.split_whitespace().next().unwrap_or_default();
        if self.label.starts_with("Warten") {
            name = without_lead(name, WAITING).unwrap_or(name);
        } else if nested && without_lead(name, WAITING).is_some() {
            // Whose waiting room it is, the room above it says.
            name = WAITING;
        } else if first.chars().count() > 3 {
            name = without_lead(name, first).unwrap_or(name);
        }
        if self.service.is_some() {
            // `Wartebereich Polizei Diplo`
            let bare = name.strip_suffix(self.label.as_str()).map(str::trim_end);
            name = bare.filter(|bare| !bare.is_empty()).unwrap_or(name);
        }
        let (name, note) = noted(name);
        let name = better(without_map(name));
        Shown {
            name: without_topic(name, self.topic()).unwrap_or_else(|| name.to_owned()),
            note,
            lead: 0,
        }
    }
}

/// What is drawn around a name to set it off: lines, bullets and pictures.
fn drawn(c: char) -> bool {
    c.is_whitespace()
        || matches!(c,
            // Box drawing, blocks, shapes, symbols and dingbats, then the emoji and the marks
            // that join them.
            '\u{2500}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}'
            | '\u{200d}' | '\u{fe0f}' | '•' | '·')
}

/// A channel's name without what is drawn around it, and without a date nobody has filled in.
fn undecorated(name: &str) -> &str {
    let words = name.trim_start_matches(|c| drawn(c) || c == '-' || c == '|');
    let words = words.trim_end_matches(drawn);
    let words = match words.find("xx.xx") {
        Some(at) => match words[..at].rfind(['[', '(', '|']) {
            Some(from) if from > 0 => words[..from].trim_end(),
            _ => words,
        },
        None => words,
    };
    if words.chars().any(char::is_alphanumeric) {
        words
    } else {
        name
    }
}

/// A label's words: `🌍[GLI]Global Logistic Inc🌍` is `[GLI] Global Logistic Inc`.
fn plain_label(text: &str) -> Cow<'_, str> {
    let words = undecorated(text).trim_end_matches(|c: char| c == '-' || c.is_whitespace());
    let tagged = words
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'));
    match tagged {
        Some((tag, name)) if !name.is_empty() && !name.starts_with(' ') => {
            Cow::Owned(format!("[{tag}] {name}"))
        }
        _ => Cow::Borrowed(words),
    }
}

fn better(name: &str) -> &str {
    let known = BETTER.iter().find(|(theirs, _)| *theirs == name);
    known.map_or(name, |(_, better)| better)
}

/// Without the map, which everything here is on: `Leitstelle - Altis` is `Leitstelle`.
fn without_map(name: &str) -> &str {
    let bare = name
        .strip_suffix("- Altis")
        .or_else(|| name.strip_suffix("- ALTIS"));
    bare.map_or(name, str::trim_end)
}

/// `Support Bereich` is `Support`, and `Ausbildungsbereich` is `Ausbildung`.
fn without_area(label: &str) -> &str {
    let bare = label
        .strip_suffix("Bereich")
        .or_else(|| label.strip_suffix("bereich"));
    let Some(bare) = bare.map(str::trim_end).filter(|bare| !bare.is_empty()) else {
        return label;
    };
    // The `s` only joined the two words.
    let word = bare.strip_suffix('s').filter(|word| word.ends_with("ung"));
    word.unwrap_or(bare)
}

/// `THW - Sandkasten` is `Sandkasten` under a heading that says THW. Nothing for a name that
/// doesn't start with that word, or has only a number after it.
fn without_lead<'a>(name: &'a str, lead: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(lead)?;
    let words = rest.trim_start_matches(|c: char| c.is_whitespace() || "-–|".contains(c));
    (words.len() < rest.len() && words.starts_with(char::is_alphabetic)).then_some(words)
}

/// `Ausbildungswartebereich` is `Wartebereich` under `Ausbildung`.
fn without_topic(name: &str, topic: &str) -> Option<String> {
    let rest = name.strip_prefix(topic).filter(|_| !topic.is_empty())?;
    let mut letters = rest.strip_prefix('s')?.chars();
    let first = letters.next().filter(|c| c.is_lowercase())?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// A room's name without what only describes it, and that: its floor, a date, how many it holds.
fn noted(name: &str) -> (&str, String) {
    let bracket = || {
        name.rfind(['(', '['])
            .filter(|_| name.ends_with([')', ']']))
    };
    let floor = || {
        let at = name.rfind(' ')?;
        let word = &name[at + 1..];
        let ends = ["OG", "EG", "UG"].iter().any(|end| word.ends_with(end));
        (ends && word.len() <= 5).then_some(at)
    };
    let day = || {
        let days = [" Mo.", " Di.", " Mi.", " Do.", " Fr.", " Sa.", " So."];
        days.iter().find_map(|day| name.find(day))
    };
    let at = name.find('|').or_else(|| name.find(" / "));
    let Some(at) = at.or_else(bracket).or_else(floor).or_else(day) else {
        return (name, String::new());
    };
    let words = name[..at].trim_end_matches(|c: char| c.is_whitespace() || c == '-');
    let note = name[at..].trim_matches(|c: char| c.is_whitespace() || "|/()[]".contains(c));
    // `Ausbildung | 1` is the first of several.
    if words.is_empty() || note.chars().all(|c| c.is_ascii_digit()) {
        return (name, String::new());
    }
    (words, tidy(note))
}

/// `27.12.2026 20 Uhr` is `27.12. 20:00`, `So. - 15:00 Uhr` is `So. 15:00`, and `Status: Offen`
/// is `Offen`.
fn tidy(note: &str) -> String {
    let words = note.trim_start_matches("Status:").split_whitespace();
    let words = words.filter(|word| *word != "xx:xx");
    let words: Vec<_> = words
        .map(|word| match word.rsplit_once('.') {
            Some((day, year)) if day.contains('.') && year.len() == 4 => &word[..=day.len()],
            _ => word,
        })
        .collect();
    let note = words.join(" ").replace(". - ", ". ");
    let Some(time) = note.strip_suffix(" Uhr") else {
        return note;
    };
    let hour = time.rsplit(' ').next().unwrap_or(time);
    if hour.chars().all(|c| c.is_ascii_digit()) {
        return format!("{time}:00");
    }
    time.to_owned()
}

/// `Täglich von 12 - 24  Uhr` says `12–24 Uhr` beside a heading.
fn hours(label: &str) -> Option<String> {
    let words = label.strip_prefix("Täglich von")?.split_whitespace();
    let words: Vec<_> = words.collect();
    Some(words.join(" ").replace(" - ", "–"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Member, Snapshot};
    use crate::ui::scenes::lyl::state;
    use std::collections::BTreeMap;

    /// Someone in each of these channels, and you in the first.
    fn with(places: &[u64]) -> Snapshot {
        let mut state = state(&[]);
        for (at, id) in places.iter().enumerate() {
            let channel = state.channels.iter_mut().find(|channel| channel.id == *id);
            channel.expect("a channel").members.push(Member {
                is_self: at == 0,
                ..Member::default()
            });
        }
        state
    }

    fn laid_out(state: &Snapshot, folded: &[u64]) -> Tree {
        let folded = folded.iter().copied().collect();
        let me = |channel: &&Channel| channel.members.iter().any(|member| member.is_self);
        let current = state.channels.iter().find(me).map(|channel| channel.id);
        tree(&state.channels, current, &folded)
    }

    /// The lines as they read: `#` before a heading, with a `|` after whose it is, `!` after
    /// what has people in it, `>` before those that stand apart from it, and what is beside a
    /// name in brackets. A blank line is the space before a section, `--` the server's line, and
    /// two spaces are a step in.
    fn read(state: &Snapshot, tree: &Tree) -> Vec<String> {
        let beside = |shown: &Shown| match shown.note.as_str() {
            "" => String::new(),
            note => format!(" ({note})"),
        };
        let mut lines = Vec::new();
        for line in &tree.lines {
            let (step, words) = match line {
                Line::Channel {
                    place,
                    look,
                    step,
                    gap,
                } => {
                    let channel = &state.channels[*place];
                    let own = || Shown::from(channel.name.as_str());
                    let shown = tree.names.get(&channel.id).cloned().unwrap_or_else(own);
                    if *gap == Gap::Section {
                        lines.push(String::new());
                    }
                    let (lead, topic) = shown.name.split_at(shown.lead);
                    let words = match look {
                        Look::Heading(_) if lead.is_empty() => format!("#{topic}"),
                        Look::Heading(_) => format!("#{lead}|{topic}"),
                        Look::Room => format!("{topic}!"),
                        _ => topic.to_owned(),
                    };
                    (*step, words + &beside(&shown))
                }
                Line::Run {
                    name,
                    numbers,
                    step,
                    ..
                } => {
                    let numbers = numbers.iter().map(|(place, number)| {
                        let busy = !state.channels[*place].members.is_empty();
                        format!("{number}{}", if busy { "!" } else { "" })
                    });
                    let numbers: Vec<_> = numbers.collect();
                    (*step, format!("{name}: {}", numbers.join(" ")))
                }
                Line::People { number, step, .. } => (*step, format!("> {number}")),
                Line::Rule { words } => (0, format!("-- {words}")),
            };
            lines.push(format!("{}{}", "  ".repeat(step), words.trim_end()));
        }
        lines
    }

    fn lines(places: &[u64]) -> Vec<String> {
        let state = with(places);
        read(&state, &laid_out(&state, &[]))
    }

    /// The lines from this one up to the next section.
    fn section<'a>(lines: &'a [String], first: &str) -> &'a [String] {
        let from = lines.iter().position(|line| line == first);
        let from = from.unwrap_or_else(|| panic!("no {first} in {lines:#?}"));
        let rest = &lines[from..];
        let next = |line: &String| line.is_empty() || line.starts_with("--");
        &rest[..rest.iter().position(next).unwrap_or(rest.len())]
    }

    #[test]
    fn the_whole_server_reads_like_this() {
        let list = include_str!("scenes/lyl-list.txt");
        let lines = lines(&[899]);
        let expected: Vec<_> = list.lines().collect();
        assert_eq!(lines, expected, "\n{}", lines.join("\n"));
    }

    /// Whoever is where: every channel is there once, with all its people, and nothing else has
    /// moved, come or gone.
    #[test]
    fn people_alone_make_rows_come_and_go() {
        let alone = with(&[899]);
        let base = laid_out(&alone, &[]);
        let place = |line: &Line| match line {
            Line::Channel { place, .. } | Line::People { place, .. } => Some(*place),
            _ => None,
        };
        // With somebody in it, a row is the same row.
        let still = |line: &Line| match line.clone() {
            Line::Channel {
                place,
                look: Look::Room | Look::Quiet,
                step,
                gap,
            } => Line::Channel {
                place,
                look: Look::Quiet,
                step,
                gap,
            },
            line => line,
        };
        let rows = |tree: &Tree| tree.lines.iter().map(still).collect::<Vec<_>>();
        for (at, channel) in alone.channels.iter().enumerate() {
            let state = with(&[899, channel.id]);
            let tree = laid_out(&state, &[]);
            assert_eq!(tree.names.len(), base.names.len().max(tree.names.len()));
            let more = tree.lines.len() - base.lines.len();
            let own = |line: &&Line| place(line) == Some(at);
            // A row of its own holds its people. A number and a label have them after it, and a
            // spacer that has no row gets one.
            let people = tree.lines.iter().filter(own).count();
            assert!(more <= 1 && people > 0, "{}: {more}", channel.name);
            let mut left = rows(&tree);
            if more == 1 {
                let new = left.iter().rposition(|line| place(line) == Some(at));
                left.remove(new.expect("a row"));
            }
            assert_eq!(left, rows(&base), "{}", channel.name);
        }
        let mut seen = BTreeMap::<usize, usize>::new();
        for line in &base.lines {
            let places: Vec<usize> = match line {
                Line::Channel { place, .. } => vec![*place],
                Line::Run { numbers, .. } => numbers.iter().map(|(at, _)| *at).collect(),
                _ => Vec::new(),
            };
            for place in places {
                *seen.entry(place).or_default() += 1;
            }
        }
        for (at, channel) in alone.channels.iter().enumerate() {
            let rows = seen.get(&at).copied().unwrap_or(0);
            assert!(rows <= 1, "{} twice", channel.name);
            assert!(rows == 1 || channel.spacer().is_some(), "{}", channel.name);
        }
    }

    /// What was left out of a name must not have been what told it from the next one.
    #[test]
    fn no_two_rooms_beside_each_other_read_the_same() {
        let state = with(&[]);
        let tree = laid_out(&state, &[]);
        let mut seen = HashSet::new();
        for channel in state.channels.iter().filter(|one| one.spacer().is_none()) {
            let own = || Shown::from(channel.name.as_str());
            let shown = tree.names.get(&channel.id).cloned().unwrap_or_else(own);
            let name = shown.in_full();
            assert!(seen.insert((channel.parent, name.clone())), "{name}");
        }
    }

    #[test]
    fn people_in_numbered_rooms_come_after_all_the_numbers() {
        let state = with(&[871, 868, 868, 1712, 1714, 938]);
        let read = read(&state, &laid_out(&state, &[]));
        assert_eq!(
            section(&read, "#Gesellschaftsräume")[1..5],
            [
                "Aufenthaltsraum: 1 2! 3 4 5! 6 7",
                "> 2",
                "> 5",
                "Bereitschaft",
            ]
        );
        // The last of them can have a room of its own.
        let police = section(&read, "#Polizei|leitung");
        let from = police.iter().position(|line| line.contains(':')).unwrap();
        assert_eq!(
            police[from..from + 4],
            ["Ausbilderbüro: 1 2! 3!", "> 2", "> 3", "  Wartebereich!"]
        );
        // One that is opened to everyone stays among them.
        let mut open = with(&[899]);
        let room = open.channels.iter_mut().find(|channel| channel.id == 908);
        room.unwrap().has_password = false;
        let all = section(&self::read(&open, &laid_out(&open, &[])), "#Events").to_vec();
        assert_eq!(all, section(&lines(&[899]), "#Events"));
    }

    #[test]
    fn people_in_a_label_stand_under_it() {
        let lines = lines(&[899, 1131, 883, 884, 897, 1008, 854]);
        assert_eq!(lines[..3], ["#Team Büros", ">", "Projektleitung"]);
        for (label, next) in [
            ("-- Fraktionen", &[">", "#Altis News Network"][..]),
            ("-- Gruppierungen · Legale", &[">"]),
            ("#Warten auf Support (12–24 Uhr)", &[">", ">"]),
            // Nobody is ever there, so it is left out until someone is.
            ("Regeln!", &["--", "Eingangshalle!"]),
        ] {
            let at = lines.iter().position(|line| line == label).expect(label);
            assert_eq!(lines[at + 1..][..next.len()], *next, "{label}");
        }
    }

    /// Folded is folded: neither its people nor its channels show, but all others stay.
    #[test]
    fn what_you_folded_stays_away() {
        let state = with(&[899, 948, 943, 868]);
        let read = read(&state, &laid_out(&state, &[943, 868]));
        assert_eq!(
            section(&read, "#Polizei|streifen"),
            ["#Polizei|streifen", "Leitstelle!"]
        );
        assert_eq!(
            section(&read, "#Gesellschaftsräume")[1..3],
            ["Aufenthaltsraum: 1 2! 3 4 5 6 7", "Bereitschaft"]
        );
        // A room whose people were folded away once, and that nobody is in now, reads as any.
        let state = with(&[899]);
        let folded = laid_out(&state, &[868, 893]);
        assert_eq!(self::read(&state, &folded), lines(&[899]));
        // Neither would a label be, that was a channel once.
        let clan = with(&[899, 3006, 3001]);
        assert_eq!(laid_out(&clan, &[3001]), laid_out(&clan, &[]));
    }

    /// What the server may well change some day.
    #[test]
    fn a_line_or_a_room_more_or_less_changes_no_other_section() {
        let read_all = |state: &Snapshot| read(state, &laid_out(state, &[]));
        let before = with(&[899]);
        // The empty row after the support's waiting rooms is gone.
        let mut state = before.clone();
        state.channels.retain(|channel| channel.id != 891);
        assert_eq!(read_all(&state), read_all(&before));
        // The entrance hall gets a room.
        let hall = state.channels.iter().position(|channel| channel.id == 899);
        state.channels.insert(
            hall.unwrap() + 1,
            Channel {
                id: 7000,
                name: "Garderobe".into(),
                parent: 899,
                depth: 1,
                ..Channel::default()
            },
        );
        assert_eq!(
            section(&read_all(&state), "#Eingangshalle"),
            ["#Eingangshalle", ">", "Garderobe"]
        );
        // The line before the factions is gone, and so is the support's word above its hours.
        let gone = [1006, 883];
        state.channels.retain(|channel| !gone.contains(&channel.id));
        let read = read_all(&state);
        assert!(read.contains(&"-- Fraktionen".to_owned()));
        assert!(read.contains(&"#Täglich von 12 - 24  Uhr".to_owned()));
    }

    /// The server is theirs to change: a tree without the parts known here is still one.
    #[test]
    fn it_holds_for_another_tree() {
        let none = tree(&[], None, &HashSet::new());
        assert!(none.lines.is_empty());
        let mut state = state(&[]);
        state.channels.retain(|channel| channel.spacer().is_none());
        for channel in &mut state.channels {
            channel.depth -= 1;
        }
        let rooms = laid_out(&state, &[]);
        assert!(!rooms.lines.is_empty());
        state.channels.truncate(1);
        assert_eq!(read(&state, &laid_out(&state, &[])), ["Projektleitung"]);
    }

    #[test]
    fn names_lose_their_decoration_and_nothing_else() {
        for (name, plain) in [
            ("╔ Rezeption 🚖", "Rezeption"),
            ("╠-● 🚚 Fahrzeugbau 🚚", "Fahrzeugbau"),
            ("══Besprechungen══", "Besprechungen"),
            ("🎳🎯 AFK 🎯 🦄", "AFK"),
            ("💠Kraftlos [AFK]", "Kraftlos [AFK]"),
            (
                "Support-Besprechung | xx.xx.2026 xx:xx",
                "Support-Besprechung",
            ),
            (
                "THW - Gamenight  [xx.xx.26 um xx:xx Uhr]",
                "THW - Gamenight",
            ),
            ("Taxifunk 24/7", "Taxifunk 24/7"),
            // Nothing else in it: better that than an empty row.
            ("🚖🚖", "🚖🚖"),
            ("[xx.xx]", "[xx.xx]"),
        ] {
            assert_eq!(undecorated(name), plain);
        }
        assert_eq!(plain_label("🌍[GLI]Global Inc🌍"), "[GLI] Global Inc");
        assert_eq!(plain_label("- Legale -"), "Legale");
        assert_eq!(without_lead("THW - Sandkasten", "THW"), Some("Sandkasten"));
        assert_eq!(without_lead("Einwohner 1 [2 User]", "Einwohner"), None);
        assert_eq!(without_lead("Polizeilounge", "Polizei"), None);
    }

    #[test]
    fn what_describes_a_room_stands_beside_its_name() {
        for (name, words, note) in [
            (
                "Eingangshalle | bitte [Tag] vorm Namen",
                "Eingangshalle",
                "bitte [Tag] vorm Namen",
            ),
            ("Support (mit Video)", "Support", "mit Video"),
            ("Diplo 3 - [4 User]", "Diplo 3", "4 User"),
            ("Methalle / Status: Geschlossen", "Methalle", "Geschlossen"),
            ("Präsidenten Suite 3.OG", "Präsidenten Suite", "3.OG"),
            (
                "Teambesprechung |27.12.2026 20 Uhr",
                "Teambesprechung",
                "27.12. 20:00",
            ),
            ("Besprechung So. - 15:00 Uhr", "Besprechung", "So. 15:00"),
            // The day is known, if not the hour.
            (
                "Support-Besprechung | 28.12.2026 xx:xx",
                "Support-Besprechung",
                "28.12.",
            ),
            // One of several, and names that only look as if there were more to them.
            ("Ausbildung | 1", "Ausbildung | 1", ""),
            ("Coffee corner 24/7", "Coffee corner 24/7", ""),
            ("[NLC] Lounge", "[NLC] Lounge", ""),
            ("(privat)", "(privat)", ""),
        ] {
            assert_eq!(noted(name), (words, note.to_owned()));
        }
        assert_eq!(hours("Täglich von 12 - 24  Uhr").unwrap(), "12–24 Uhr");
        assert_eq!(hours("Täglich"), None);
    }

    #[test]
    fn a_heading_says_whose_it_is_and_what() {
        for (label, lead, topic) in [
            ("Polizeileitung", "Polizei", "leitung"),
            ("Polizeistreifen - ALTIS", "Polizei", "streifen"),
            ("Polizeibereich", "Polizei", "bereich"),
            ("THW - Ausbildungsbereich", "THW ", "Ausbildung"),
            ("THW", "", "THW"),
            ("Support Bereich", "", "Support"),
            ("Diplomatiebereich", "", "Diplomatie"),
            ("Bereich", "", "Bereich"),
            ("Altis News Network", "", "Altis News Network"),
        ] {
            let heading = Heading::of(label);
            let (whose, what) = heading.shown.name.split_at(heading.shown.lead);
            assert_eq!((whose, what), (lead, topic));
        }
        let room = |label: &str, name: &str, nested| Heading::of(label).room(name, nested).name;
        for (label, name, nested, shown) in [
            (
                "THW - Bewerbungsbereich",
                "THW - Bewerbungsgesprächsraum | U1",
                false,
                "Gesprächsraum",
            ),
            (
                "Polizei Diplo",
                "Wartebereich Polizei Diplo",
                false,
                "Wartebereich",
            ),
            (
                "Polizeileitung",
                "Wartebereich - Ausbilder",
                true,
                "Wartebereich",
            ),
            (
                "Warten auf Support",
                "Wartebereich - Ausbilder",
                false,
                "Ausbilder",
            ),
            (
                "Community - Management",
                "Community Besprechung",
                false,
                "Besprechung",
            ),
            // Not the name of that section, and no compound of it either.
            ("Support Bereich", "Supportbüro", false, "Supportbüro"),
            ("Team Büros", "Teamspeak", false, "Teamspeak"),
        ] {
            assert_eq!(room(label, name, nested), shown);
        }
    }
}
