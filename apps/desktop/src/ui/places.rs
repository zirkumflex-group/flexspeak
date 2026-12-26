//! The channels someone can be moved to, or join, as the member menu lists them: in the order of
//! the channel tree, by the names it draws and under its labels. Every clan can have an `AFK`,
//! so the label over a channel may be all that tells it from the next one.

use super::home::plain;
use super::sections::{Gap, Line, Tree};
use crate::client::{Channel, SpacerAlign};

/// How many lines of text above a channel are taken for its label: the last ones of a notice
/// that is longer.
const LINES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// What the channels after it belong to.
    Label(String),
    /// Parts channels without a label from what is above them.
    Line,
    Channel {
        /// Its place in the server's list.
        place: usize,
        name: String,
        /// How many levels it steps in.
        step: usize,
    },
}

/// Every channel of a tree with nothing folded or closed in it, but for the one everyone to move
/// is in already, `here`. That one stays where it has channels in it, or they would seem to be
/// in the one above it. A label or line with no channel under it is left out.
pub fn rows(channels: &[Channel], tree: &Tree, here: Option<u64>) -> Vec<Row> {
    let shown = |id: u64| tree.names.get(&id).map(|shown| shown.name.clone());
    let mut rows = Vec::new();
    // What stands before the next channel: a label, or else a line. Labels right above one
    // another are the lines of one.
    let mut labels: Vec<String> = Vec::new();
    let (mut labelled, mut parted) = (false, false);
    let mut area: Option<String> = None;
    for line in &tree.lines {
        let (places, step, gap) = match line {
            Line::Area { id, .. } => {
                area = shown(*id);
                labels = area.clone().into_iter().collect();
                labelled = true;
                continue;
            }
            Line::Channel {
                place, step, gap, ..
            } => (vec![*place], *step, *gap),
            Line::Run {
                numbers, step, gap, ..
            } => (
                numbers.iter().map(|(place, _)| *place).collect(),
                *step,
                *gap,
            ),
        };
        if gap == Gap::Section {
            labels.clear();
            (area, parted) = (None, true);
        }
        for place in places {
            let channel = &channels[place];
            if let Some(spacer) = channel.spacer() {
                let words = spacer.text.chars().any(char::is_alphanumeric);
                if !labelled {
                    labels.clear();
                }
                labelled = words && spacer.align != SpacerAlign::Repeat;
                if !labelled {
                    labels.clear();
                    parted = true;
                    continue;
                }
                let own = plain(channel.title());
                let mut name = shown(channel.id).unwrap_or_else(|| own.to_owned());
                // The tree leaves out of a label what the heading over it says. In a list that
                // heading may have scrolled away, so the label says it itself.
                if let Some(area) = area.as_ref().filter(|area| own.starts_with(area.as_str())) {
                    labels.retain(|above| above != area);
                    if !name.starts_with(area.as_str()) {
                        name = format!("{area} {name}");
                    }
                }
                labels.push(name);
                continue;
            }
            labelled = false;
            let has_more = |next: &Channel| next.depth > channel.depth;
            if here == Some(channel.id) && !channels.get(place + 1).is_some_and(has_more) {
                continue;
            }
            if !labels.is_empty() {
                let from = labels.len().saturating_sub(LINES);
                rows.extend(labels.drain(..).skip(from).map(Row::Label));
            } else if parted && !rows.is_empty() {
                rows.push(Row::Line);
            }
            parted = false;
            // Of channels that differ in a number, the tree has those with people in them first.
            let after =
                |row: &&Row| matches!(row, Row::Channel { place: other, .. } if *other > place);
            let at = rows.len() - rows.iter().rev().take_while(after).count();
            let name = shown(channel.id).unwrap_or_else(|| channel.title().to_owned());
            rows.insert(at, Row::Channel { place, name, step });
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::super::sections::{self, LARGE, Set};
    use super::*;
    use crate::client::Member;
    use std::collections::HashSet;

    /// Names alone, two spaces for each step in; `!` at the end puts someone in it.
    fn channels(lines: &[&str]) -> Vec<Channel> {
        let channel = |(place, line): (usize, &&str)| {
            let name = line.trim_start();
            let depth = (line.len() - name.len()) / 2;
            Channel {
                id: place as u64 + 1,
                name: name.trim_end_matches('!').into(),
                parent: depth as u64,
                depth,
                members: Vec::from_iter(name.ends_with('!').then(Member::default)),
                ..Channel::default()
            }
        };
        lines.iter().enumerate().map(channel).collect()
    }

    /// The same on a server of so many channels that its tree is drawn as a large one.
    fn enlarged(mut channels: Vec<Channel>) -> Vec<Channel> {
        channels.extend((0..LARGE).map(|_| Channel {
            id: 900,
            name: "More".into(),
            ..Channel::default()
        }));
        channels
    }

    /// As they read: `#` before a label, `--` for a line, two spaces for each step in.
    fn read(rows: Vec<Row>) -> Vec<String> {
        let read = |row| match row {
            Row::Label(name) => format!("#{name}"),
            Row::Line => "--".to_owned(),
            Row::Channel { name, step, .. } => "  ".repeat(step) + &name,
        };
        rows.into_iter().map(read).collect()
    }

    fn listed(channels: &[Channel], here: Option<u64>) -> Vec<String> {
        let none = HashSet::new();
        let set = Set {
            folded: &none,
            open: &none,
            closed: &none,
        };
        let mut rows = read(rows(
            channels,
            &sections::of(channels, None, set, false),
            here,
        ));
        rows.retain(|row| row != "More");
        rows
    }

    #[test]
    fn channels_stand_under_the_labels_of_the_tree() {
        let small = channels(&[
            "Welcome",
            "[*spacer1]━",
            "[cspacer2]━━ Red Clan ━━!",
            "  AFK",
            "  Talk 1",
            "  Talk 2!",
            "  Talk 3",
            "  Talk 4",
            "[cspacer3]Empty",
            "[spacer4]",
            "[cspacer5]Blue Clan",
            "[cspacer6]Members only",
            "  AFK",
            "    Corner",
            "[spacer7]",
            "Desk 1",
            "Desk 2",
            "Desk 3",
        ]);
        assert_eq!(
            listed(&small, None),
            [
                "Welcome",
                "#Red Clan",
                "  AFK",
                "  Talk 1",
                "  Talk 2",
                "  Talk 3",
                "  Talk 4",
                "#Blue Clan",
                "#Members only",
                "  AFK",
                "    Corner",
                "--",
                "Desk 1",
                "Desk 2",
                "Desk 3",
            ]
        );
        // The tree of a large server has the empty ones of a run on one row, after those with
        // people in them. Here each has its own place.
        assert_eq!(
            listed(&enlarged(small), None),
            [
                "Welcome",
                "#Red Clan",
                "AFK",
                "Talk 1",
                "Talk 2",
                "Talk 3",
                "Talk 4",
                "#Blue Clan",
                "#Members only",
                "AFK",
                "  Corner",
                "--",
                "Desk 1",
                "Desk 2",
                "Desk 3",
            ]
        );
    }

    #[test]
    fn a_server_without_labels_is_a_plain_list() {
        assert_eq!(
            listed(&channels(&["Lobby!", "Games", "  Chess", "Music"]), None),
            ["Lobby", "Games", "  Chess", "Music"]
        );
    }

    #[test]
    fn the_channel_they_are_in_is_listed_only_over_its_own() {
        let small = channels(&[
            "[cspacer1]Red Clan",
            "  AFK",
            "[cspacer2]Blue Clan",
            "  AFK",
            "    Corner",
            "  Talk",
        ]);
        for channels in [small.clone(), enlarged(small)] {
            let listed = |here| {
                let rows = listed(&channels, Some(here));
                rows.iter()
                    .map(|row| row.trim().to_owned())
                    .collect::<Vec<_>>()
            };
            // Its label goes with it, and is no part of the next one.
            assert_eq!(listed(2), ["#Blue Clan", "AFK", "Corner", "Talk"]);
            let all = ["#Red Clan", "AFK", "#Blue Clan", "AFK", "Corner", "Talk"];
            assert_eq!(listed(4), all);
            assert_eq!(listed(5), [&all[..4], &all[5..]].concat());
        }
    }

    #[test]
    fn a_long_notice_is_cut_to_its_last_lines() {
        let notice = channels(&[
            "[spacer1]Be kind",
            "[spacer2]No music",
            "[spacer3]Questions? Ask Jan",
            "[spacer4]Have fun",
            "Lobby",
        ]);
        assert_eq!(
            listed(&notice, None),
            ["#No music", "#Questions? Ask Jan", "#Have fun", "Lobby"]
        );
    }

    #[test]
    fn every_channel_of_liveyourlife_is_there_once_and_under_its_label() {
        use crate::ui::{lyl, scenes};
        let state = scenes::lyl::state(&[]);
        let none = HashSet::new();
        let set = Set {
            folded: &none,
            open: &none,
            closed: &none,
        };
        let tree = lyl::tree(&state.channels, None, set, false, Default::default());
        let rows = rows(&state.channels, &tree, None);
        let mut places: Vec<usize> = rows
            .iter()
            .filter_map(|row| match row {
                Row::Channel { place, .. } => Some(*place),
                _ => None,
            })
            .collect();
        places.sort_unstable();
        let rooms = (0..state.channels.len())
            .filter(|place| state.channels[*place].spacer().is_none())
            .collect::<Vec<_>>();
        assert_eq!(places, rooms);
        let read = read(rows);
        let labels: Vec<&str> = read
            .iter()
            .filter_map(|row| row.strip_prefix('#'))
            .collect();
        // No two alike: the police and the THW both have such a section.
        assert_eq!(labels.iter().collect::<HashSet<_>>().len(), labels.len());
        for label in ["Polizei Ausbildungsbereich", "THW Ausbildungsbereich"] {
            assert!(labels.contains(&label), "{label}");
        }
    }
}
