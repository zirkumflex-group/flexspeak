//! LiveYourLife's channel tree (`crate::lyl`): 250 channels under 50 spacers.
//!
//! Its sections are laid out as any large server's are (`sections`), with what is known of this
//! one on top. The sections of the police, the THW, the factions and the clans stand together
//! under a heading each, which opens and closes them all. The server doesn't say which channels
//! you may join, so what starts open goes by your own roles: the parts everybody uses do, and
//! those of a group you belong to, or are in right now. Whatever is closed says how much it leaves
//! out, and still shows where people are. Names lose their decoration and what their heading says
//! already; the full one is in the tooltip.

use std::borrow::Cow;
use std::ops::Range;

use super::sections::{Gap, Head, Line, Look, Set, Shown, Tree, runs};
use crate::client::{Channel, SpacerAlign};
use crate::lyl::Standing;

/// What the server calls a waiting room.
const WAITING: &str = "Wartebereich";

/// Several sections that belong together, under one heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Police = 1,
    Rescue,
    /// The companies: news and taxis.
    Factions,
    Clans,
}

impl Part {
    /// Its heading's id among the channels', which it is none of. The server's own ids are small
    /// numbers, and this still fits a JSON number exactly.
    pub const fn id(self) -> u64 {
        1 << 52 | self as u64
    }

    fn name(self) -> &'static str {
        match self {
            Self::Police => "Polizei",
            Self::Rescue => "THW",
            Self::Factions => "Fraktionen",
            Self::Clans => "Gruppierungen",
        }
    }

    /// Whose section this is by its label: the police and the THW lead theirs with their name.
    fn of(label: &str) -> Option<Self> {
        [Self::Police, Self::Rescue]
            .into_iter()
            .find(|part| label.starts_with(part.name()))
    }

    /// The part whose sections come after this label, up to the next line across the tree.
    fn after(label: &str) -> Option<Self> {
        [Self::Factions, Self::Clans]
            .into_iter()
            .find(|part| label == part.name())
    }

    /// What its channels' names start with, which its heading says already.
    fn lead(self) -> Option<&'static str> {
        matches!(self, Self::Police | Self::Rescue).then(|| self.name())
    }

    fn yours(self, standing: Standing) -> bool {
        match self {
            Self::Police => standing.police,
            Self::Rescue => standing.rescue,
            Self::Factions => standing.taxi || standing.news,
            Self::Clans => standing.clans,
        }
    }

    /// Whether this section of it is yours. Which clan is, your roles don't tell.
    fn section_yours(self, label: &str, standing: Standing) -> bool {
        match self {
            Self::Police | Self::Rescue => self.yours(standing),
            Self::Factions => {
                (standing.taxi && label.contains("Taxi"))
                    || (standing.news && label.contains("News"))
            }
            Self::Clans => false,
        }
    }
}

/// A spacer with what is under it.
#[derive(Debug, Clone)]
struct Block<'a> {
    /// The spacer's place, unless the tree starts without one.
    spacer: Option<usize>,
    /// What it says, or nothing for a line.
    label: Cow<'a, str>,
    rooms: Range<usize>,
}

/// What stands in the tree at one place: a part of the server, or a section on its own.
#[derive(Debug)]
enum Area<'a> {
    Part(Part, Vec<Block<'a>>),
    Section {
        block: Block<'a>,
        /// The label above it that has nothing under it but this, and says what it is.
        over: Option<Cow<'a, str>>,
    },
}

/// Lays the tree out in the server's order. `current` is the channel you are in, `standing` what
/// your roles say of you, and `everyone` as in [`super::sections::of`].
pub fn tree(
    channels: &[Channel],
    current: Option<u64>,
    set: Set,
    everyone: bool,
    standing: Standing,
) -> Tree {
    let mut layout = Layout {
        channels,
        current,
        set,
        everyone,
        standing,
        tree: Tree::default(),
        above: None,
    };
    for area in areas(channels) {
        match area {
            Area::Part(part, blocks) => layout.part(part, &blocks),
            Area::Section { block, over } => layout.block(&block, None, over.as_deref()),
        }
    }
    let Layout { mut tree, .. } = layout;
    let lines = std::mem::take(&mut tree.lines);
    tree.lines = runs(channels, lines, |place| {
        let channel = &channels[place];
        let name = tree.names.get(&channel.id);
        without_seats(name.map_or(channel.title(), |shown| &shown.name))
    });
    tree
}

/// Sorts the server's sections into its parts, each where its first section stands. Who is in
/// which channel makes no difference here, or headings would come and go with people.
fn areas(channels: &[Channel]) -> Vec<Area<'_>> {
    let mut areas: Vec<Area> = Vec::new();
    // The part that takes what follows, and a label that may say what the next section is.
    let mut going = None;
    let mut over = None;
    for block in blocks(channels) {
        let above = over.take();
        if block.label.is_empty() {
            // `- - -` parts what belongs together; an unbroken line or an empty row ends it.
            let spacer = block.spacer.and_then(|place| channels[place].spacer());
            going = going.filter(|_| spacer.is_some_and(|line| line.text.trim().contains(' ')));
        }
        let of = Part::of(&block.label);
        if of.is_some() {
            going = None;
        }
        if let Some(part) = Part::after(&block.label) {
            going = Some(part);
        }
        // A line says nothing and stays where it is.
        let part = of.or(going.filter(|_| !block.label.is_empty() || !block.rooms.is_empty()));
        if let Some(part) = part {
            let known = areas.iter_mut().find_map(|area| match area {
                Area::Part(one, blocks) if *one == part => Some(blocks),
                _ => None,
            });
            match known {
                Some(blocks) => blocks.push(block),
                None => areas.push(Area::Part(part, vec![block])),
            }
            continue;
        }
        if block.rooms.is_empty() && block.label.starts_with("Warten auf") {
            over = Some(block.label.clone());
        }
        areas.push(Area::Section { block, over: above });
    }
    areas
}

fn blocks(channels: &[Channel]) -> Vec<Block<'_>> {
    let mut blocks: Vec<Block> = Vec::new();
    for (place, channel) in channels.iter().enumerate() {
        if let Some(spacer) = channel.spacer() {
            let line = spacer.align == SpacerAlign::Repeat;
            let label = heading(spacer.text);
            let words = !line && label.chars().any(char::is_alphanumeric);
            blocks.push(Block {
                spacer: Some(place),
                label: if words { label } else { Cow::Borrowed("") },
                rooms: place + 1..place + 1,
            });
        } else if let Some(block) = blocks.last_mut() {
            block.rooms.end = place + 1;
        } else {
            blocks.push(Block {
                spacer: None,
                label: Cow::Borrowed(""),
                rooms: place..place + 1,
            });
        }
    }
    blocks
}

struct Layout<'a> {
    channels: &'a [Channel],
    current: Option<u64>,
    set: Set<'a>,
    everyone: bool,
    standing: Standing,
    tree: Tree,
    /// What the last line is, and whether people show under it.
    above: Option<(Above, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Above {
    Heading { open: bool, step: usize },
    Room,
}

impl Layout<'_> {
    /// Someone is in this channel, or you are.
    fn here(&self, place: usize) -> bool {
        let channel = &self.channels[place];
        !channel.members.is_empty() || self.current == Some(channel.id)
    }

    /// Whether you are in one of its channels.
    fn yours(&self, block: &Block) -> bool {
        let mut places = block.spacer.into_iter().chain(block.rooms.clone());
        places.any(|place| self.current == Some(self.channels[place].id))
    }

    /// The channels under a label but for those in a folded one.
    fn unfolded(&self, block: &Block) -> Vec<usize> {
        let mut hidden_below = None;
        let shown = |place: &usize| {
            let channel = &self.channels[*place];
            if hidden_below.is_some_and(|depth| channel.depth > depth) {
                return false;
            }
            hidden_below = (self.set.folded.contains(&channel.id)).then_some(channel.depth);
            true
        };
        block.rooms.clone().filter(shown).collect()
    }

    /// Whether a channel shows while its section is closed: someone is in it, or in one that is
    /// folded into it.
    fn stays(&self, place: usize) -> bool {
        let channel = &self.channels[place];
        let below = || {
            let after = place + 1..self.channels.len();
            after
                .take_while(|next| self.channels[*next].depth > channel.depth)
                .any(|next| self.here(next))
        };
        // A label can't be folded, though it may have been a channel once that was.
        let folded = channel.spacer().is_none() && self.set.folded.contains(&channel.id);
        self.here(place) || (folded && below())
    }

    /// How many channels closing a section leaves out.
    fn quiet(&self, block: &Block) -> usize {
        let rooms = self.unfolded(block).into_iter();
        rooms.filter(|place| !self.stays(*place)).count()
    }

    /// Notes what a heading says of the channels under it, or of the sections. Nothing where it
    /// leaves none out.
    fn head(&mut self, id: u64, quiet: usize, starts_open: bool, sections: bool) -> Option<Head> {
        self.tree.labels.push(id);
        if !self.everyone || quiet == 0 {
            return None;
        }
        let head = Head {
            open: self.set.open.contains(&id) || (starts_open && !self.set.closed.contains(&id)),
            quiet,
            joinable: true,
            starts_open,
            sections,
        };
        self.tree.heads.insert(id, head);
        Some(head)
    }

    fn part(&mut self, part: Part, blocks: &[Block]) {
        if blocks.iter().all(|block| block.rooms.is_empty()) {
            // Labels alone: nothing to head, unless someone is in one.
            for block in blocks {
                self.block(block, None, None);
            }
            return;
        }
        let id = part.id();
        let quiet = blocks.iter().map(|block| self.quiet(block)).sum();
        let yours = part.yours(self.standing) || blocks.iter().any(|block| self.yours(block));
        let head = self.head(id, quiet, yours, true);
        let open = head.is_none_or(|head| head.open);
        let gap = self.heading_gap(open, 0);
        self.tree.names.insert(id, Shown::from(part.name()));
        self.tree.lines.push(Line::Area { id, head, gap });
        self.above = Some((Above::Heading { open, step: 0 }, false));
        for block in blocks {
            if open {
                self.block(block, Some(part), None);
                continue;
            }
            let label = block.spacer.filter(|_| !block.label.is_empty());
            if let Some(place) = label {
                let id = self.channels[place].id;
                self.tree.labels.push(id);
                self.tree.names.insert(id, Shown::from(&*block.label));
                // Every clan has its `AFK`: theirs say whose room it is.
                let mut rooms = self.unfolded(block).into_iter();
                let used = rooms.any(|room| self.stays(room)) || self.here(place);
                if used && !block.rooms.is_empty() && part.lead().is_none() {
                    self.section_heading(place, Shown::from(&*block.label), None, 1);
                }
            }
            self.name_rooms(block, Some(part), false, false);
            self.occupied(block);
        }
    }

    /// The heading of a section, by the label at `place`.
    fn section_heading(&mut self, place: usize, shown: Shown, head: Option<Head>, step: usize) {
        let channel = &self.channels[place];
        let open = head.is_none_or(|head| head.open);
        let gap = self.heading_gap(open, step);
        self.tree.names.insert(channel.id, shown);
        self.push(place, Look::Heading(head), step, gap);
        let people = !channel.members.is_empty();
        self.above = Some((Above::Heading { open, step }, people));
    }

    /// A label and what is under it. `over` is the label it takes the name of.
    fn block(&mut self, block: &Block, part: Option<Part>, over: Option<&str>) {
        let step = usize::from(part.is_some());
        if block.rooms.is_empty() {
            return self.lone_label(block, step);
        }
        if let Some(place) = block.spacer.filter(|_| !block.label.is_empty()) {
            let lead = part.and_then(Part::lead);
            let label = lead.and_then(|lead| without_lead(&block.label, lead));
            let label = label.unwrap_or(&block.label);
            let shown = match over {
                // Its own words stand beside that, such as the hours of the support.
                Some(over) => Shown {
                    name: over.to_owned(),
                    note: hours(label),
                },
                None => Shown::from(label),
            };
            let waiting = shown.name.starts_with("Warten");
            let starts_open = self.yours(block)
                || part.map_or_else(
                    || for_you(&block.label, self.standing),
                    |part| part.section_yours(&block.label, self.standing),
                );
            let quiet = self.quiet(block);
            let head = self.head(self.channels[place].id, quiet, starts_open, false);
            let open = head.is_none_or(|head| head.open);
            self.section_heading(place, shown, head, step);
            self.name_rooms(block, part, waiting, open);
            if !open {
                return self.occupied(block);
            }
        } else {
            if let Some(place) = block.spacer.filter(|place| self.here(*place)) {
                self.room(place, 0);
            }
            self.name_rooms(block, part, false, true);
        }
        let under = usize::from(block.spacer.is_some());
        for place in self.unfolded(block) {
            self.room(place, self.channels[place].depth.saturating_sub(under));
        }
    }

    /// A label with nothing under it: a room while someone is in it, as in the hall everyone
    /// arrives in, or a word between sections that belong together.
    fn lone_label(&mut self, block: &Block, step: usize) {
        let Some(place) = block.spacer else { return };
        let id = self.channels[place].id;
        if !block.label.is_empty() {
            self.tree.names.insert(id, Shown::from(&*block.label));
        }
        // The part's own label is its heading, which stands there already.
        let heading = block.label.is_empty() || Part::after(&block.label).is_some();
        if self.here(place) {
            self.room(place, 0);
            // On its own it stands apart, as the label would.
            if step == 0
                && let [_, .., Line::Channel { gap, .. }] = &mut self.tree.lines[..]
            {
                *gap = Gap::Section;
            }
        } else if step > 0 && !heading {
            let gap = self.heading_gap(true, step);
            self.push(place, Look::Heading(None), step, gap);
            self.above = Some((Above::Heading { open: true, step }, false));
        }
    }

    /// The channels of a closed section that have people in them, side by side: a heading above
    /// says where they are, and the empty ones between would only be in the way.
    fn occupied(&mut self, block: &Block) {
        for place in block.spacer.into_iter().chain(self.unfolded(block)) {
            // Under its own heading, the people in a label show with that.
            let headed = self.tree.lines.last().is_some_and(
                |line| matches!(line, Line::Channel { place: last, .. } if *last == place),
            );
            if self.stays(place) && !headed {
                self.room(place, 0);
            }
        }
    }

    fn room(&mut self, place: usize, step: usize) {
        let channel = &self.channels[place];
        let people = !channel.members.is_empty() && !self.set.folded.contains(&channel.id);
        let look = if self.stays(place) {
            Look::Room
        } else {
            Look::Quiet
        };
        let gap = match self.above {
            None | Some((Above::Heading { .. }, false)) => Gap::None,
            Some((_, people_above)) if people || people_above => Gap::People,
            Some(_) => Gap::None,
        };
        self.push(place, look, step, gap);
        self.above = Some((Above::Room, people));
    }

    fn push(&mut self, place: usize, look: Look, step: usize, gap: Gap) {
        self.tree.lines.push(Line::Channel {
            place,
            look,
            step,
            gap,
        });
    }

    /// Closed headings stand together, as the lines of a list do. One over sections stands apart
    /// from those of the sections before it.
    fn heading_gap(&self, open: bool, step: usize) -> Gap {
        match self.above {
            None => Gap::None,
            Some((
                Above::Heading {
                    open: above,
                    step: last,
                },
                false,
            )) if step > 0 || !(open || above || last > 0) => Gap::None,
            Some(_) if step > 0 => Gap::People,
            Some(_) => Gap::Section,
        }
    }

    /// Notes how the channels under a label are called there. `waiting` is a section of waiting
    /// rooms, and `open` one that shows each channel under the one it is in.
    fn name_rooms(&mut self, block: &Block, part: Option<Part>, waiting: bool, open: bool) {
        let first = block.label.split_whitespace().next().unwrap_or_default();
        for place in block.rooms.clone() {
            let channel = &self.channels[place];
            let mut name = undecorated(&channel.name);
            if let Some(lead) = part.and_then(Part::lead) {
                name = without_lead(name, lead).unwrap_or(name);
            }
            if waiting {
                name = without_lead(name, WAITING).unwrap_or(name);
            } else if open && channel.depth > 1 && without_lead(name, WAITING).is_some() {
                // Whose waiting room it is, the office above it says.
                name = WAITING;
            } else if first.chars().count() > 3 {
                name = without_lead(name, first).unwrap_or(name);
            }
            if name != channel.name {
                self.tree.names.insert(channel.id, Shown::from(name));
            }
        }
    }
}

/// Whether a section of its own starts open for you: most are for everyone. The offices and the
/// lounges of the few are for those.
fn for_you(label: &str, standing: Standing) -> bool {
    let label = label.to_lowercase();
    if label.starts_with("team") || label.starts_with("support") {
        standing.staff
    } else if label.starts_with("vip") {
        standing.vip || standing.staff
    } else if label.starts_with("streamer") {
        standing.media || standing.staff
    } else {
        true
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
fn heading(text: &str) -> Cow<'_, str> {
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

/// `THW - Sandkasten` is `Sandkasten` under a heading that says THW. Nothing for a name that
/// doesn't start with that word, or has only a number after it.
fn without_lead<'a>(name: &'a str, lead: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(lead)?;
    let words = rest.trim_start_matches(|c: char| c.is_whitespace() || "-–|".contains(c));
    (words.len() < rest.len() && words.starts_with(char::is_alphabetic)).then_some(words)
}

/// `Diplo 3 - [4 User]` and `Diplo 1 | max 2. Personen` without how many it holds, which would
/// keep them out of one row of numbers. The tooltip says it.
fn without_seats(name: &str) -> &str {
    let from = if name.ends_with("User]") || name.ends_with("User)") {
        name.rfind(['[', '('])
    } else {
        name.find("| max")
    };
    let words = from.map_or(name, |from| &name[..from]);
    let words = words.trim_end_matches(|c: char| c.is_whitespace() || c == '-');
    if words.is_empty() { name } else { words }
}

/// `Täglich von 12 - 24  Uhr` says `12–24 Uhr` beside a heading.
fn hours(label: &str) -> String {
    let words = label.strip_prefix("Täglich von").unwrap_or(label);
    let words: Vec<_> = words.split_whitespace().collect();
    words.join(" ").replace(" - ", "–")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Member, Snapshot};
    use crate::ui::scenes::lyl::state;
    use std::collections::HashSet;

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

    fn laid_out(places: &[u64], open: &[u64], closed: &[u64], standing: Standing) -> Vec<String> {
        let state = with(places);
        let ids = |ids: &[u64]| ids.iter().copied().collect::<HashSet<_>>();
        let (folded, open, closed) = (HashSet::new(), ids(open), ids(closed));
        let set = Set {
            folded: &folded,
            open: &open,
            closed: &closed,
        };
        let current = places.first().copied();
        read(&state, &tree(&state.channels, current, set, true, standing))
    }

    /// The lines as they read: two spaces for each step in, `#` before a heading with `+` and
    /// what it leaves out while closed, `!` after a room with people, and a blank line for the
    /// space before a section.
    fn read(state: &Snapshot, tree: &Tree) -> Vec<String> {
        let mut lines = Vec::new();
        let heading = |shown: &Shown, head: &Option<Head>| {
            let more = head.filter(|head| !head.open);
            let more = more.map_or(String::new(), |head| format!(" +{}", head.quiet));
            let note = Some(&shown.note).filter(|note| !note.is_empty());
            let note = note.map_or(String::new(), |note| format!(" ({note})"));
            format!("#{}{note}{more}", shown.name)
        };
        for line in &tree.lines {
            let (step, gap, words) = match line {
                Line::Channel {
                    place,
                    look,
                    step,
                    gap,
                } => {
                    let channel = &state.channels[*place];
                    let plain = || Shown::from(channel.title());
                    let shown = tree.names.get(&channel.id).cloned().unwrap_or_else(plain);
                    let words = match look {
                        Look::Heading(head) => heading(&shown, head),
                        Look::Room => format!("{}!", shown.name),
                        _ => shown.name,
                    };
                    (*step, *gap, words)
                }
                Line::Run {
                    name,
                    numbers,
                    step,
                    gap,
                } => {
                    let numbers: Vec<_> = numbers.iter().map(|(_, n)| n.as_str()).collect();
                    (*step, *gap, format!("{name}: {}", numbers.join(" ")))
                }
                Line::Area { id, head, gap } => (0, *gap, heading(&tree.names[id], head)),
            };
            if gap == Gap::Section {
                lines.push(String::new());
            }
            lines.push("  ".repeat(step) + &words);
        }
        lines
    }

    /// The lines from this one up to the next section.
    fn section<'a>(lines: &'a [String], first: &str) -> &'a [String] {
        let from = lines.iter().position(|line| line == first);
        let from = from.unwrap_or_else(|| panic!("no {first} in {lines:#?}"));
        let rest = &lines[from..];
        let end = rest.iter().position(String::is_empty);
        &rest[..end.unwrap_or(rest.len())]
    }

    #[test]
    fn two_hundred_channels_fit_a_screen_for_someone_without_a_rank() {
        assert_eq!(
            laid_out(&[899], &[], &[], Standing::default()),
            [
                "#Team Büros +8",
                "",
                "#Gesellschaftsräume",
                "Aufenthaltsraum: 1 2 3 4 5 6 7",
                "Bereitschaft",
                "Chillout - Lounge",
                "",
                "#Support Bereich +10",
                "",
                "#Warten auf Support (12–24 Uhr)",
                "Projektleitung",
                "Administrator",
                "Teammitglied",
                "Bewerbung",
                "Support (mit Video)",
                "Verifizierung",
                "Nicht Erreicht",
                "Abgeschlossen",
                "",
                "#Diplomatiebereich",
                "Diplo: 1 2 3 4",
                "",
                "Eingangshalle!",
                "",
                "#Community - Management",
                "Repräsentanten",
                "Eingangshalle | bitte [Tag] vorm Namen",
                "Besprechung",
                "",
                "#Eventbereich",
                "Eventplaner",
                "Eventraum Eingangshalle",
                "Eventraum: 1 2 3 4 5 6",
                "",
                "#VIP Bereich +4",
                "#Streamer Bereich +3",
                "",
                "#Einwohner Bereich",
                "Entspannung",
                "Einwohner: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15",
                "",
                "#Polizei +46",
                "#THW +33",
                "#Fraktionen +9",
                "#Gruppierungen +21",
                "",
                "#AFK Bereich",
                "Anderer TS",
                "Kurz weg",
                "Lange weg",
            ]
        );
    }

    #[test]
    fn a_closed_part_shows_where_its_people_are_under_its_one_heading() {
        // At the police's control room and on patrol, in a waiting room, with the THW.
        let lines = laid_out(&[899, 943, 948, 1873, 997], &[], &[], Standing::default());
        let police = [
            "#Polizei +43",
            // No office above it says whose it is.
            "Wartebereich - Polizeipräsident!",
            "Leitstelle - Altis!",
            "Alpha!",
        ];
        assert_eq!(section(&lines, police[0]), police);
        assert_eq!(
            section(&lines, "#THW +32")[..2],
            ["#THW +32", "Bereitschaftsraum!"]
        );
    }

    #[test]
    fn what_is_yours_starts_open() {
        let starts_open = |standing, heading: &str| {
            let lines = laid_out(&[899], &[], &[], standing);
            lines.iter().any(|line| line == heading)
        };
        let nobody = Standing::default();
        let of = |change: fn(&mut Standing)| {
            let mut standing = nobody;
            change(&mut standing);
            standing
        };
        for (standing, heading) in [
            (of(|you| you.police = true), "#Polizei"),
            (of(|you| you.rescue = true), "#THW"),
            (of(|you| you.taxi = true), "  #Taxigesellschaft Altis"),
            (of(|you| you.news = true), "  #Altis News Network"),
            (of(|you| you.clans = true), "#Gruppierungen"),
            (of(|you| you.vip = true), "#VIP Bereich"),
            (of(|you| you.media = true), "#Streamer Bereich"),
            (of(|you| you.staff = true), "#Team Büros"),
            (of(|you| you.staff = true), "#Support Bereich"),
        ] {
            assert!(starts_open(standing, heading), "{heading} is yours");
            assert!(!starts_open(nobody, heading), "{heading} isn't");
        }
        // The news network stays shut beside the taxis.
        let taxi = laid_out(&[899], &[], &[], of(|you| you.taxi = true));
        assert_eq!(
            section(&taxi, "#Fraktionen")[..3],
            [
                "#Fraktionen",
                "  #Altis News Network +4",
                "  #Taxigesellschaft Altis"
            ]
        );
        // A clan has no role that tells: being in one of its channels does.
        let clan = laid_out(&[3010], &[], &[], nobody);
        assert_eq!(
            section(&clan, "#Gruppierungen"),
            [
                "#Gruppierungen",
                "  #Legale",
                "  #[NLC] Northern Logistics +6",
                "  #[ACW] Altis Crafting Works",
                "Eingangsbereich",
                "Farming!",
                "Kraftlos [AFK]",
                "  #[SDP] Sunday Drivers +5",
                "  #Illegale",
                "  #[BLK] Black Lake Crew +3",
                "  #[RRB] RedRiverBoys +4",
            ]
        );
    }

    #[test]
    fn a_part_opened_reads_without_what_its_heading_says() {
        let police = Part::Police.id();
        let lines = laid_out(&[899], &[police], &[], Standing::default());
        // Its sections are closed until opened, too: 46 channels at once help nobody.
        assert_eq!(
            section(&lines, "#Polizei"),
            [
                "#Polizei",
                "  #Polizeileitung +13",
                "  #Diplo +5",
                "  #Polizeistreifen - ALTIS +21",
                "  #Polizeibereich +4",
                "  #Ausbildungsbereich +3",
            ]
        );
        let lines = laid_out(&[899], &[police, 933], &[], Standing::default());
        assert_eq!(
            section(&lines, "#Polizei")[1..6],
            [
                "  #Polizeileitung",
                "Präsidentenbüro",
                "  Wartebereich",
                "Direktionsbüro",
                "  Wartebereich",
            ]
        );
    }

    #[test]
    fn what_was_set_by_hand_wins_over_what_is_yours() {
        let police = Standing {
            police: true,
            ..Standing::default()
        };
        let lines = laid_out(&[949], &[], &[Part::Police.id()], police);
        assert_eq!(section(&lines, "#Polizei +45"), ["#Polizei +45", "Bravo!"]);
    }

    /// Whatever is open or closed: nobody is left out, nothing shows twice, and the headings say
    /// how much isn't there.
    #[test]
    fn everyone_shows_once_and_the_rest_is_counted() {
        let empty = state(&[]);
        let everywhere: Vec<u64> = empty.channels.iter().map(|channel| channel.id).collect();
        let parts = [Part::Police, Part::Rescue, Part::Factions, Part::Clans].map(Part::id);
        let all: HashSet<u64> = everywhere.iter().copied().chain(parts).collect();
        let none = HashSet::new();
        for people in everywhere.chunks(7) {
            for (open, closed) in [(&none, &none), (&all, &none), (&none, &all)] {
                let shown = with(people);
                let set = Set {
                    folded: &none,
                    open,
                    closed,
                };
                let current = people.first().copied();
                let tree = tree(&shown.channels, current, set, true, Standing::default());
                let mut seen = HashSet::new();
                let mut rooms = 0;
                for line in &tree.lines {
                    let places: Vec<usize> = match line {
                        Line::Channel { place, .. } => vec![*place],
                        Line::Run { numbers, .. } => numbers.iter().map(|(at, _)| *at).collect(),
                        Line::Area { id, .. } => {
                            assert!(seen.insert(*id), "{id} twice");
                            continue;
                        }
                    };
                    for place in places {
                        let channel = &shown.channels[place];
                        assert!(seen.insert(channel.id), "{} twice", channel.id);
                        rooms += usize::from(channel.spacer().is_none());
                    }
                }
                for id in people {
                    assert!(seen.contains(id), "{id} is missing");
                }
                let closed = tree.heads.values().filter(|head| !head.open);
                let left_out: usize = closed.map(|head| head.quiet).sum();
                let every = shown.channels.iter().filter(|one| one.spacer().is_none());
                assert_eq!(rooms + left_out, every.count(), "{people:?}");
            }
        }
    }

    /// A label is a place people can stand in, and the headings stay as they are when one does.
    #[test]
    fn someone_in_a_label_moves_no_section() {
        let headings = |places: &[u64]| {
            let state = with(places);
            let none = HashSet::new();
            let set = Set {
                folded: &none,
                open: &none,
                closed: &none,
            };
            let tree = tree(&state.channels, None, set, true, Standing::default());
            let mut heads: Vec<_> = tree.heads.into_iter().collect();
            heads.sort_unstable_by_key(|(id, _)| *id);
            let named = |(id, head): (u64, Head)| (tree.names[&id].clone(), head.open, head.quiet);
            heads.into_iter().map(named).collect::<Vec<_>>()
        };
        let before = headings(&[]);
        let spacers = state(&[]);
        for channel in spacers.channels.iter().filter(|one| one.spacer().is_some()) {
            assert_eq!(headings(&[channel.id]), before, "{}", channel.name);
        }
        let lines = laid_out(&[899, 1105, 883], &[], &[], Standing::default());
        assert_eq!(
            section(&lines, "#Gruppierungen +21"),
            ["#Gruppierungen +21", "Gruppierungen!"]
        );
        // In a clan's own label, they are under it, as those in its rooms are.
        let clans = laid_out(&[899, 3006, 3008, 1008], &[], &[], Standing::default());
        assert_eq!(
            section(&clans, "#Gruppierungen +20"),
            [
                "#Gruppierungen +20",
                "Legale!",
                "  #[NLC] Northern Logistics",
                "Farming!",
                "  #[ACW] Altis Crafting Works",
            ]
        );
        assert!(lines.contains(&"Warten auf Support!".to_owned()));
        assert!(lines.contains(&"#Warten auf Support (12–24 Uhr)".to_owned()));
    }

    /// Every clan has its farm and its `AFK`, and both companies an office.
    #[test]
    fn a_room_in_a_closed_part_says_whose_it_is() {
        let lines = laid_out(
            &[899, 3006, 3010, 3021, 1026, 1491],
            &[],
            &[],
            Standing::default(),
        );
        assert_eq!(
            section(&lines, "#Gruppierungen +18"),
            [
                "#Gruppierungen +18",
                "  #[NLC] Northern Logistics",
                "Farming!",
                "  #[ACW] Altis Crafting Works",
                "Farming!",
                "  #[BLK] Black Lake Crew",
                "AFK!",
            ]
        );
        assert_eq!(
            section(&lines, "#Fraktionen +7"),
            [
                "#Fraktionen +7",
                "  #Altis News Network",
                "Leitungs-Büro!",
                "  #Taxigesellschaft Altis",
                "Leitungs-Büro!",
            ]
        );
    }

    /// Counted as what opening shows.
    #[test]
    fn what_is_folded_away_isnt_counted() {
        let state = with(&[899]);
        let folded = HashSet::from([956]);
        let none = HashSet::new();
        let set = Set {
            folded: &folded,
            open: &none,
            closed: &none,
        };
        let tree = tree(&state.channels, Some(899), set, true, Standing::default());
        assert_eq!(tree.heads[&Part::Police.id()].quiet, 43);
    }

    /// Folded is folded, whether the section is open or not. The channel they are in shows.
    #[test]
    fn people_in_a_folded_channel_show_as_that_channel() {
        let state = with(&[899, 948, 966]);
        let folded = HashSet::from([943, 942]);
        let none = HashSet::new();
        let police = Standing {
            police: true,
            ..Standing::default()
        };
        for (standing, first) in [(Standing::default(), "#Polizei +24"), (police, "#Polizei")] {
            let set = Set {
                folded: &folded,
                open: &none,
                closed: &none,
            };
            let tree = tree(&state.channels, Some(899), set, true, standing);
            let lines = read(&state, &tree);
            let police = section(&lines, first);
            assert!(police.contains(&"Leitstelle - Altis!".to_owned()));
            assert!(police.contains(&"Ausbildung I!".to_owned()));
            assert!(!lines.contains(&"Alpha!".to_owned()));
        }
    }

    /// What the server may well change some day.
    #[test]
    fn a_line_or_a_room_more_or_less_changes_no_other_section() {
        let read_all = |state: &Snapshot| {
            let none = HashSet::new();
            let set = Set {
                folded: &none,
                open: &none,
                closed: &none,
            };
            read(
                state,
                &tree(&state.channels, Some(899), set, true, Standing::default()),
            )
        };
        let before = with(&[899]);
        // The empty row after the support's waiting rooms is gone.
        let mut state = before.clone();
        state.channels.retain(|channel| channel.id != 891);
        assert_eq!(read_all(&state), read_all(&before));
        // The entrance hall gets a room, and isn't one of the rules above it.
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
            ["#Eingangshalle", "Garderobe"]
        );
    }

    /// Seeing only your own channel's people, nothing says which channels are empty.
    #[test]
    fn nothing_is_left_out_while_only_your_own_channels_people_show() {
        let state = with(&[899]);
        let folded = HashSet::new();
        let set = Set {
            folded: &folded,
            open: &folded,
            closed: &folded,
        };
        let tree = tree(&state.channels, Some(899), set, false, Standing::default());
        assert!(tree.heads.is_empty());
        let rooms = state
            .channels
            .iter()
            .filter(|channel| channel.spacer().is_none());
        let shown: usize = tree
            .lines
            .iter()
            .map(|line| match line {
                Line::Channel { place, .. } => state.channels[*place].spacer().is_none().into(),
                Line::Run { numbers, .. } => numbers.len(),
                Line::Area { .. } => 0,
            })
            .sum();
        assert_eq!(shown, rooms.count());
    }

    /// The server is theirs to change: a tree without the parts known here is still one.
    #[test]
    fn it_holds_for_another_tree() {
        let set = HashSet::new();
        let set = Set {
            folded: &set,
            open: &set,
            closed: &set,
        };
        let none = tree(&[], None, set, true, Standing::default());
        assert!(none.lines.is_empty() && none.labels.is_empty());
        let mut state = state(&[]);
        state.channels.retain(|channel| channel.spacer().is_none());
        for channel in &mut state.channels {
            channel.depth -= 1;
        }
        let rooms = tree(&state.channels, None, set, true, Standing::default());
        assert!(rooms.heads.is_empty() && !rooms.lines.is_empty());
        state.channels.truncate(1);
        let one = tree(&state.channels, None, set, true, Standing::default());
        assert_eq!(read(&state, &one), ["Projektleitung"]);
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
            // The day is known, if not the hour.
            (
                "Support-Besprechung | 28.12.2026 xx:xx",
                "Support-Besprechung | 28.12.2026 xx:xx",
            ),
            // Nothing else in it: better that than an empty row.
            ("🚖🚖", "🚖🚖"),
            ("[xx.xx]", "[xx.xx]"),
        ] {
            assert_eq!(undecorated(name), plain);
        }
        assert_eq!(heading("🌍[GLI]Global Inc🌍"), "[GLI] Global Inc");
        assert_eq!(heading("- Legale -"), "Legale");
        assert_eq!(without_lead("THW - Sandkasten", "THW"), Some("Sandkasten"));
        assert_eq!(without_lead("Einwohner 1 [2 User]", "Einwohner"), None);
        assert_eq!(without_lead("Polizeilounge", "Polizei"), None);
        assert_eq!(without_seats("Diplo 3 - [4 User]"), "Diplo 3");
        assert_eq!(without_seats("Diplo 1 | max 2. Personen"), "Diplo 1");
        assert_eq!(without_seats("[4 User]"), "[4 User]");
    }
}
