//! What the channel tree shows, line by line.
//!
//! A small server's tree is drawn as the server has it. A large one has a hundred channels with
//! people in a handful of them, parted by spacers, and drawn like that it is mostly noise. There
//! the lines and the empty spacers go, a label ("Support", "Lounges") heads the section under it,
//! a channel nobody is in takes a quiet row, and a run of such channels that differ only in their
//! number ("Desk 1" to "Desk 10") takes one row of numbers. All of them are a click from joined.
//!
//! A section you may join none of the empty channels in starts closed: it leaves those out and
//! says how many. Any other starts open, and each can be set by hand. A channel you see people in
//! always shows, so the tree still says where everyone is.

use std::collections::{HashMap, HashSet};

use crate::client::{Channel, SpacerAlign};

/// From how many channels a server's tree is drawn as a large one. A smaller one is read at a
/// glance as it is.
pub const LARGE: usize = 40;
/// From how many empty channels a numbered run takes one row: two are as short by themselves.
pub(super) const RUN: usize = 3;

/// What a label says of the section under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Head {
    pub open: bool,
    /// How many channels have nobody to see in them: left out while it is closed.
    pub quiet: usize,
    /// One of those can be joined, or may be, for all the server says.
    pub joinable: bool,
    /// Open unless closed by hand.
    pub starts_open: bool,
}

/// How a channel is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    /// A channel in full. On a large server only one with people in it, or yours.
    Room,
    /// Nobody to see in it, on a large server.
    Quiet,
    /// A spacer across the tree, as the server has it.
    Spacer,
    /// A label of a large server's tree, with the section it heads, if any.
    Heading(Option<Head>),
}

/// The room above a line, beside the tree's own gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gap {
    None,
    /// Around a channel whose people show.
    People,
    /// Before a section.
    Section,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Channel {
        /// Its place in the server's list.
        place: usize,
        look: Look,
        /// How many levels it steps in.
        step: usize,
        gap: Gap,
    },
    /// Empty channels that differ in a number alone. In a steady tree the others of them too, whose
    /// people are in the [`Line::People`] after it.
    Run {
        /// What they share.
        name: String,
        /// The place of each, and its number as it is written.
        numbers: Vec<(usize, String)>,
        step: usize,
        gap: Gap,
    },
    /// The people of a channel that has its row elsewhere in a steady tree: its number in a run, or
    /// the label over a section.
    People {
        place: usize,
        /// The number that says which of the run it is, or nothing under a label.
        number: String,
        step: usize,
    },
    /// The server's own line across a steady tree.
    Rule {
        /// What it says of the sections after it, if anything.
        words: String,
    },
}

/// What a line says instead of its channel's name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Shown {
    pub name: String,
    /// A few quiet words beside it.
    pub note: String,
    /// How far into the name it only says what part of the server a section belongs to.
    pub lead: usize,
}

impl From<&str> for Shown {
    fn from(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }
}

impl Shown {
    /// The name with its note, where nothing beside it tells it from another one.
    pub fn in_full(self) -> String {
        if self.note.is_empty() {
            self.name
        } else {
            format!("{} · {}", self.name, self.note)
        }
    }
}

/// How the tree was set by hand, by the channels' ids.
#[derive(Debug, Clone, Copy)]
pub struct Set<'a> {
    /// The channels folded.
    pub folded: &'a HashSet<u64>,
    /// The labels whose sections were opened, and those closed.
    pub open: &'a HashSet<u64>,
    pub closed: &'a HashSet<u64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub lines: Vec<Line>,
    /// The section each label heads, by the label's id.
    pub heads: HashMap<u64, Head>,
    /// Every label, also one with someone in all its channels right now.
    pub labels: Vec<u64>,
    /// The lines that say something else than their channel's name, by its id.
    pub names: HashMap<u64, Shown>,
    /// Every channel keeps a row of its own whoever is in it (`lyl`): people alone make rows come
    /// and go.
    pub steady: bool,
}

/// Lays a tree out in its order: `current` is the channel you are in. Without `everyone` you see
/// only your own channel's people: then nothing says which of the others are empty, and none is
/// left out.
pub fn of(channels: &[Channel], current: Option<u64>, set: Set, everyone: bool) -> Tree {
    if channels.len() < LARGE {
        return Tree {
            lines: as_it_is(channels, set.folded),
            ..Tree::default()
        };
    }
    let used = used(channels, current);
    let mut tree = Tree::default();
    // First what each label heads, since that decides which of it shows.
    walk(channels, set.folded, |place, label, _| {
        let channel = &channels[place];
        if label == Some(place) {
            tree.labels.push(channel.id);
        } else if let Some(label) = label.filter(|_| everyone && !used[place]) {
            let head = tree.heads.entry(channels[label].id).or_insert(Head {
                open: false,
                quiet: 0,
                joinable: false,
                starts_open: false,
            });
            head.quiet += 1;
            head.joinable |= channel.join_access.open_to_you();
        }
    });
    for (id, head) in &mut tree.heads {
        head.starts_open = head.joinable;
        head.open = set.open.contains(id) || (head.starts_open && !set.closed.contains(id));
    }
    let mut lines = Vec::new();
    let mut parted = false;
    let mut above = None;
    walk(channels, set.folded, |place, label, step| {
        let channel = &channels[place];
        // Folded, it stands for the channels in it as well.
        let folded = channel.spacer().is_none() && set.folded.contains(&channel.id);
        let here =
            !channel.members.is_empty() || current == Some(channel.id) || (folded && used[place]);
        let head = label.and_then(|label| tree.heads.get(&channels[label].id));
        let look = if label == Some(place) {
            match head {
                // Nothing to head and people in it, as in a hall everyone arrives in: a room.
                None if here => Look::Room,
                head => Look::Heading(head.copied()),
            }
        } else if here {
            Look::Room
        } else if channel.spacer().is_some() {
            // A line, or a spacer left empty: some air does.
            parted = true;
            return;
        } else if !used[place] && head.is_some_and(|head| !head.open) {
            return;
        } else {
            Look::Quiet
        };
        let people = !channel.members.is_empty() && !set.folded.contains(&channel.id);
        // Labels that head nothing stand together with the next, as the lines of one do, and so
        // do closed sections.
        let closed = |look| matches!(look, Look::Heading(Some(head)) if !head.open);
        let together = above.is_some_and(|(above, _)| {
            (above == Look::Heading(None) && !parted) || (closed(above) && closed(look))
        });
        let section = !together && (parted || label == Some(place));
        let gap = match above {
            None => Gap::None,
            Some(_) if section => Gap::Section,
            Some((Look::Heading(_), false)) => Gap::None,
            Some((_, people_above)) if people || people_above => Gap::People,
            Some(_) => Gap::None,
        };
        (parted, above) = (false, Some((look, people)));
        lines.push(Line::Channel {
            place,
            look,
            step,
            gap,
        });
    });
    tree.lines = runs(channels, lines);
    tree
}

/// Every channel but those folded away, as a small server's tree shows them.
fn as_it_is(channels: &[Channel], folded: &HashSet<u64>) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut hidden_below = None;
    let mut people_above = false;
    for (place, channel) in channels.iter().enumerate() {
        if hidden_below.is_some_and(|depth| channel.depth > depth) {
            continue;
        }
        // A spacer has nothing to unfold it with, so it never hides what is under it.
        let spacer = channel.spacer().is_some();
        let folded = !spacer && folded.contains(&channel.id);
        hidden_below = folded.then_some(channel.depth);
        let people = !folded && !channel.members.is_empty();
        lines.push(Line::Channel {
            place,
            look: if spacer { Look::Spacer } else { Look::Room },
            step: channel.depth,
            gap: if place > 0 && (people || people_above || spacer) {
                Gap::People
            } else {
                Gap::None
            },
        });
        people_above = people;
    }
    lines
}

/// The channels in the one at `place`, as deep as they go: what folding it puts away.
pub fn within(channels: &[Channel], place: usize) -> &[Channel] {
    let after = channels.get(place + 1..).unwrap_or_default();
    let depth = channels[place].depth;
    let end = after.iter().position(|channel| channel.depth <= depth);
    &after[..end.unwrap_or(after.len())]
}

/// Whether someone is in each channel or in one below it, or you are.
pub(super) fn used(channels: &[Channel], current: Option<u64>) -> Vec<bool> {
    let mut used = vec![false; channels.len()];
    // From the end, each channel hands that to the ones above it.
    let mut below = Vec::<(usize, bool)>::new();
    for (place, channel) in channels.iter().enumerate().rev() {
        let mut any = !channel.members.is_empty() || current == Some(channel.id);
        while let Some((_, someone)) = below.pop_if(|(depth, _)| *depth > channel.depth) {
            any |= someone;
        }
        below.push((channel.depth, any));
        used[place] = any;
    }
    used
}

/// Visits the channels that aren't folded away, with the place of the label over each (its own
/// for a label) and how many levels it steps in.
fn walk(
    channels: &[Channel],
    folded: &HashSet<u64>,
    mut visit: impl FnMut(usize, Option<usize>, usize),
) {
    let mut label = None;
    let mut hidden_below = None;
    // What is in a spacer stands under it as what follows it does, not a level further in.
    let mut in_spacer = 0;
    for (place, channel) in channels.iter().enumerate() {
        if hidden_below.is_some_and(|depth| channel.depth > depth) {
            continue;
        }
        hidden_below = None;
        if let Some(spacer) = channel.spacer() {
            // A line, or a spacer left empty, ends a section and heads none.
            let words = spacer.text.chars().any(char::is_alphanumeric);
            label = (words && spacer.align != SpacerAlign::Repeat).then_some(place);
            in_spacer = 1;
        } else {
            if channel.depth == 0 {
                in_spacer = 0;
            }
            hidden_below = folded.contains(&channel.id).then_some(channel.depth);
        }
        visit(place, label, channel.depth.saturating_sub(in_spacer));
    }
}

/// A name cut at one of its numbers: what is before it, the number, what is after it.
pub(super) type Cut<'a> = (&'a str, &'a str, &'a str);

/// Every way to cut a name at a number, the last first: that is the one that counts most often.
pub(super) fn cuts(name: &str) -> Vec<Cut<'_>> {
    let mut found = Vec::new();
    let mut end = name.len();
    while let Some(last) = name[..end].rfind(|c: char| c.is_ascii_digit()) {
        let start = name[..last]
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |at| {
                at + name[at..].chars().next().map_or(1, char::len_utf8)
            });
        found.push((&name[..start], &name[start..=last], &name[last + 1..]));
        end = start;
    }
    found
}

/// What a run is called: the name without its number and what only held that in place. Nothing
/// where no word is left.
pub(super) fn called((before, _, after): Cut) -> Option<String> {
    let before = before.trim_end_matches(|c: char| !c.is_alphanumeric() && !")]}".contains(c));
    let after = if after.chars().any(char::is_alphanumeric) {
        after.trim()
    } else {
        ""
    };
    let after = if before.is_empty() {
        after.trim_start_matches(|c: char| !c.is_alphanumeric() && !"([{".contains(c))
    } else {
        after
    };
    let name = format!("{before} {after}").trim().to_owned();
    name.chars().any(char::is_alphabetic).then_some(name)
}

/// Gives each run of empty channels one line, after those of the run that have people in them.
fn runs(channels: &[Channel], lines: Vec<Line>) -> Vec<Line> {
    let name = |place: usize| channels[place].name.as_str();
    // Alike but for the name: what a line of numbers says of one, it says of all.
    let kind = |place: usize| {
        let channel = &channels[place];
        (
            channel.join_access.open_to_you(),
            channel.has_password,
            channel.members_visible,
        )
    };
    let leaf = |place: usize| {
        let next = channels.get(place + 1);
        next.is_none_or(|next| next.depth <= channels[place].depth)
    };
    let mut done = Vec::with_capacity(lines.len());
    let mut at = 0;
    while at < lines.len() {
        // How far a run goes on from here, and the places of its empty channels.
        let run = |cut: Cut| {
            let mut empty = Vec::<(usize, String)>::new();
            let mut end = at;
            let Line::Channel {
                place: first, step, ..
            } = lines[at]
            else {
                return (empty, end);
            };
            for line in &lines[at..] {
                let &Line::Channel {
                    place,
                    look,
                    step: level,
                    gap,
                } = line
                else {
                    break;
                };
                let channel = &channels[place];
                let same = cuts(name(place))
                    .into_iter()
                    .find(|(before, _, after)| (*before, *after) == (cut.0, cut.2));
                let Some((_, number, _)) = same.filter(|_| {
                    level == step
                        && channel.parent == channels[first].parent
                        && (end == at || gap != Gap::Section)
                }) else {
                    break;
                };
                match look {
                    Look::Room if channel.spacer().is_none() => {}
                    Look::Quiet
                        if leaf(place)
                            && empty
                                .first()
                                .is_none_or(|(one, _)| kind(*one) == kind(place)) =>
                    {
                        empty.push((place, number.to_owned()));
                    }
                    _ => break,
                }
                end += 1;
            }
            (empty, end)
        };
        let found = match lines[at] {
            Line::Channel {
                place,
                look: Look::Room | Look::Quiet,
                ..
            } => cuts(name(place))
                .into_iter()
                .filter_map(|cut| {
                    let (empty, end) = run(cut);
                    (empty.len() >= RUN).then_some((called(cut)?, empty, end))
                })
                // The first of equals: the last number of the name.
                .rev()
                .max_by_key(|(_, empty, _)| empty.len()),
            _ => None,
        };
        let Some((name, numbers, end)) = found else {
            done.push(lines[at].clone());
            at += 1;
            continue;
        };
        let Line::Channel { step, mut gap, .. } = lines[at] else {
            break;
        };
        for line in &lines[at..end] {
            if let &Line::Channel {
                place,
                look: Look::Room,
                step,
                ..
            } = line
            {
                done.push(Line::Channel {
                    place,
                    look: Look::Room,
                    step,
                    gap,
                });
                gap = Gap::People;
            }
        }
        done.push(Line::Run {
            name,
            numbers,
            step,
            gap,
        });
        at = end;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{JoinAccess, Member};

    /// Names alone, two spaces for each step in. At the end, `!` puts someone in it and `x`
    /// after a space keeps you out.
    fn tree(lines: &[&str]) -> Vec<Channel> {
        let mut channels: Vec<Channel> = lines
            .iter()
            .enumerate()
            .map(|(place, line)| {
                let name = line.trim_start();
                let depth = (line.len() - name.len()) / 2;
                let (name, join_access) = match name.strip_suffix(" x") {
                    Some(name) => (name, JoinAccess::Denied),
                    None => (name, JoinAccess::Allowed),
                };
                Channel {
                    id: place as u64 + 1,
                    name: name.trim_end_matches('!').into(),
                    parent: depth as u64,
                    depth,
                    join_access,
                    members: name
                        .ends_with('!')
                        .then(Member::default)
                        .into_iter()
                        .collect(),
                    ..Channel::default()
                }
            })
            .collect();
        // Enough more to make it a large server, left out of what `shown` reads.
        channels.push(Channel {
            id: 900,
            name: "[*spacer9]_".into(),
            ..Channel::default()
        });
        channels.extend((0..LARGE as u64).map(|n| Channel {
            id: 1000 + n,
            name: format!("More {}", char::from_u32(0x41 + n as u32).unwrap()),
            ..Channel::default()
        }));
        channels
    }

    fn laid_out(channels: &[Channel], folded: &[u64], open: &[u64], closed: &[u64]) -> Tree {
        let ids = |ids: &[u64]| ids.iter().copied().collect::<HashSet<_>>();
        let (folded, open, closed) = (ids(folded), ids(open), ids(closed));
        let set = Set {
            folded: &folded,
            open: &open,
            closed: &closed,
        };
        of(channels, None, set, true)
    }

    /// The lines as they read: two spaces for each step in, `#` before a heading with `+` and
    /// what it leaves out while closed, and a blank line for the space before a section.
    fn shown(channels: &[Channel], tree: &Tree) -> Vec<String> {
        let mut read = Vec::new();
        for line in &tree.lines {
            let (step, gap, words) = match line {
                Line::Channel {
                    place,
                    look,
                    step,
                    gap,
                } => {
                    let channel = &channels[*place];
                    if channel.id >= 900 {
                        break;
                    }
                    let title = channel.title();
                    let words = match look {
                        Look::Room => format!("{title}!"),
                        Look::Quiet => title.to_owned(),
                        Look::Spacer => format!("--{title}"),
                        Look::Heading(Some(head)) if !head.open => {
                            format!("#{title} +{}", head.quiet)
                        }
                        Look::Heading(_) => format!("#{title}"),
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
                Line::People { .. } | Line::Rule { .. } => {
                    unreachable!("only a steady tree has those")
                }
            };
            if gap == Gap::Section {
                read.push(String::new());
            }
            read.push("  ".repeat(step) + &words);
        }
        read
    }

    #[test]
    fn a_large_tree_loses_its_lines_and_shows_what_can_be_joined() {
        let channels = tree(&[
            "Welcome",
            "[*spacer1]_",
            "[cspacer2]Offices",
            "  Management x",
            "  Artists x",
            "[cspacer3]Command",
            "  Radio x",
            "[cspacer4]Lounges",
            "  Sofa",
            "  Garden!",
            "    Pond",
            "[spacer5]",
            "[cspacer6]Waiting",
            "[cspacer7]Daily from 12",
            "  Bans",
            "[*spacer8]- ",
            "[cspacer9]Hall!",
        ]);
        let tree = laid_out(&channels, &[], &[], &[]);
        assert_eq!(
            shown(&channels, &tree),
            [
                "Welcome",
                "",
                // Nothing in these is yours to join, so they stay closed, one under the other.
                "#Offices +2",
                "#Command +1",
                "",
                "#Lounges",
                "Sofa",
                "Garden!",
                "  Pond",
                "",
                // Two lines of one label.
                "#Waiting",
                "#Daily from 12",
                "Bans",
                "",
                "Hall!",
            ]
        );
        assert_eq!(tree.labels, [3, 6, 8, 13, 14, 17]);
    }

    #[test]
    fn a_section_is_opened_and_closed_by_hand() {
        let channels = tree(&[
            "[cspacer1]Offices",
            "  Management x",
            "  Artists! x",
            "[cspacer2]Lounges",
            "  Sofa",
            "  Garden!",
            "  Attic",
            "    Corner!",
            "    Window",
        ]);
        let tree = laid_out(&channels, &[], &[1], &[4]);
        assert_eq!(
            shown(&channels, &tree),
            // Closed, it keeps those with people and what they are in.
            [
                "#Offices",
                "Management",
                "Artists!",
                "",
                "#Lounges +2",
                "Garden!",
                "Attic",
                "  Corner!"
            ]
        );
        assert_eq!(
            tree.heads[&4],
            Head {
                open: false,
                quiet: 2,
                joinable: true,
                starts_open: true
            }
        );
    }

    #[test]
    fn a_run_of_numbered_channels_takes_one_line_after_those_with_people() {
        let channels = tree(&[
            "[cspacer1]Lounges",
            "  Lounge 1",
            "  Lounge 2!",
            "  Lounge 3",
            "  Lounge 4",
            "  Lounge 5!",
            "  Lounge 6",
            "[cspacer2]Talks",
            "  Talk 1 - [2 seats]",
            "  Talk 2 - [2 seats]",
            "  Talk 3 - [2 seats]",
            "  Talk 4 - [4 seats]",
            "  Pair 1",
            "  Pair 2",
            "  #1 | Patrol",
            "  #2 | Patrol",
            "  #3 | Patrol",
            "  Room (01)",
            "  Room (02)",
            "  Room (03)",
            "  Room (04) x",
        ]);
        let tree = laid_out(&channels, &[], &[], &[]);
        assert_eq!(
            shown(&channels, &tree),
            [
                "#Lounges",
                "Lounge 2!",
                "Lounge 5!",
                "Lounge: 1 3 4 6",
                "",
                "#Talks",
                "Talk - [2 seats]: 1 2 3",
                "Talk 4 - [4 seats]",
                "Pair 1",
                "Pair 2",
                "Patrol: 1 2 3",
                "Room: 01 02 03",
                // You can't join it, so it isn't one of them.
                "Room (04)",
            ]
        );
        // A channel with others in it is no number among them, and yours isn't empty.
        let channels = tree_of_desks();
        let own = HashSet::new();
        let set = Set {
            folded: &own,
            open: &own,
            closed: &own,
        };
        let tree = of(&channels, Some(2), set, true);
        assert_eq!(
            shown(&channels, &tree),
            ["Desk 1", "Desk 2!", "Desk 3", "Desk 4", "  Back"]
        );
    }

    fn tree_of_desks() -> Vec<Channel> {
        tree(&["Desk 1", "Desk 2", "Desk 3", "Desk 4", "  Back"])
    }

    #[test]
    fn what_is_folded_into_a_channel_stays_out_of_the_tree_and_the_count() {
        let channels = tree(&[
            "[cspacer]Lounges",
            "  Sofa",
            "    Corner",
            "      Window",
            "  Garden",
        ]);
        let tree = laid_out(&channels, &[2], &[], &[]);
        assert_eq!(shown(&channels, &tree), ["#Lounges", "Sofa", "Garden"]);
        assert_eq!(tree.heads[&1].quiet, 2, "as many as opening it shows");
    }

    #[test]
    fn a_folded_channel_shows_in_full_while_someone_is_in_one_below_it() {
        let channels = tree(&[
            "[cspacer]Lounges",
            "  Sofa",
            "    Corner",
            "      Window!",
            "  Garden",
            "    Pond",
        ]);
        let tree = laid_out(&channels, &[2, 5], &[], &[]);
        assert_eq!(
            shown(&channels, &tree),
            ["#Lounges", "Sofa!", "Garden"],
            "nobody is under the garden"
        );
        let ids = |place| -> Vec<u64> { within(&channels, place).iter().map(|c| c.id).collect() };
        assert_eq!(
            ids(1),
            [3, 4],
            "as deep as they go, and no further than its own"
        );
        assert!(ids(3).is_empty());
        assert_eq!(ids(4), [6]);
    }

    #[test]
    fn seeing_only_your_own_people_leaves_nothing_out() {
        let channels = tree(&[
            "[cspacer1]Offices",
            "  Management x",
            "[cspacer2]Lounges",
            "  Sofa",
        ]);
        let none = HashSet::new();
        let closed = HashSet::from([1, 3]);
        let set = Set {
            folded: &none,
            open: &none,
            closed: &closed,
        };
        let tree = of(&channels, None, set, false);
        assert_eq!(
            shown(&channels, &tree),
            ["#Offices", "Management", "", "#Lounges", "Sofa"]
        );
        assert!(tree.heads.is_empty());
    }

    #[test]
    fn a_small_server_is_drawn_as_it_is() {
        let mut channels = tree(&[
            "[*spacer1]_",
            "[cspacer]Lounges",
            "  Lounge 1",
            "  Lounge 2",
            "  Lounge 3",
            "    Corner",
        ]);
        channels.truncate(6);
        let tree = laid_out(&channels, &[5], &[], &[]);
        assert_eq!(
            shown(&channels, &tree),
            [
                "--_",
                "--Lounges",
                "  Lounge 1!",
                "  Lounge 2!",
                "  Lounge 3!"
            ]
        );
        assert!(tree.heads.is_empty() && tree.labels.is_empty());
    }
}
