//! The sections of a large server's channel tree.
//!
//! A server with a hundred channels has people in a handful of them, and the rest push those out
//! of sight. Such servers part their tree with spacers ("Support", "Lounges"), so each of those
//! heads a section here: closed, it leaves out the channels with nobody to see in them and says
//! how many; open, it shows them all. One whose people you aren't allowed to see counts among
//! them. A channel you see people in always shows, so the tree still says where everyone is.

use std::collections::{HashMap, HashSet};

use crate::client::{Channel, SpacerAlign};

/// From how many channels a server's tree has sections. A smaller one is read at a glance as it
/// is.
pub const LARGE: usize = 40;

/// What a spacer says of the section under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Head {
    pub open: bool,
    /// How many channels have nobody to see in them: left out while it is closed.
    pub quiet: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sections {
    /// The heads, by the channel's place in the tree.
    pub heads: HashMap<usize, Head>,
    /// The places of every label, also of those with someone in all their channels right now.
    pub labels: Vec<usize>,
    /// The places of the channels left out.
    pub hidden: HashSet<usize>,
}

/// Reads a tree in its order: `current` is the channel you are in, `folded` the channels folded
/// by hand and `open` the spacers whose sections are open. Nothing for a tree too small.
pub fn of(
    channels: &[Channel],
    current: Option<u64>,
    folded: &HashSet<u64>,
    open: &HashSet<u64>,
) -> Sections {
    let mut found = Sections::default();
    if channels.len() < LARGE {
        return found;
    }
    // Someone is in it or in a channel below it, or you are. From the end, each channel hands
    // that to the ones above it.
    let mut used = vec![false; channels.len()];
    let mut below = Vec::<(usize, bool)>::new();
    for (place, channel) in channels.iter().enumerate().rev() {
        let mut any = !channel.members.is_empty() || current == Some(channel.id);
        while let Some((_, someone)) = below.pop_if(|(depth, _)| *depth > channel.depth) {
            any |= someone;
        }
        below.push((channel.depth, any));
        used[place] = any;
    }
    let mut head = None;
    let mut folded_away: Option<(usize, usize)> = None;
    for (place, channel) in channels.iter().enumerate() {
        if let Some(spacer) = channel.spacer() {
            // A line, or a spacer left empty, ends a section and heads none.
            let words = spacer.text.chars().any(char::is_alphanumeric);
            head = (words && spacer.align != SpacerAlign::Repeat).then_some(place);
            found.labels.extend(head);
            folded_away = None;
            continue;
        }
        // What is folded into a channel comes and goes with it, and isn't counted beside it.
        if let Some((into, _)) = folded_away.filter(|(_, depth)| channel.depth > *depth) {
            if found.hidden.contains(&into) {
                found.hidden.insert(place);
            }
            continue;
        }
        folded_away = folded
            .contains(&channel.id)
            .then_some((place, channel.depth));
        let Some(top) = head.filter(|_| !used[place]) else {
            continue;
        };
        let head = found.heads.entry(top).or_insert_with(|| Head {
            open: open.contains(&channels[top].id),
            quiet: 0,
        });
        head.quiet += 1;
        if !head.open {
            found.hidden.insert(place);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Member;

    /// Names alone, two spaces for each step in; `!` at the end puts someone in it.
    fn tree(lines: &[&str]) -> Vec<Channel> {
        let mut channels: Vec<Channel> = lines
            .iter()
            .enumerate()
            .map(|(place, line)| {
                let name = line.trim_start();
                let depth = (line.len() - name.len()) / 2;
                Channel {
                    id: place as u64 + 1,
                    name: name.trim_end_matches('!').into(),
                    parent: depth as u64,
                    depth,
                    members: name
                        .ends_with('!')
                        .then(Member::default)
                        .into_iter()
                        .collect(),
                    ..Channel::default()
                }
            })
            .collect();
        // Enough more, under a line and so in no section, to make it a large server.
        channels.push(Channel {
            id: 900,
            name: "[*spacer9]_".into(),
            ..Channel::default()
        });
        channels.extend((0..LARGE as u64).map(|n| Channel {
            id: 1000 + n,
            name: format!("Room {n}"),
            ..Channel::default()
        }));
        channels
    }

    fn hidden<'a>(channels: &'a [Channel], sections: &Sections) -> Vec<&'a str> {
        let mut places: Vec<_> = sections.hidden.iter().copied().collect();
        places.sort_unstable();
        let name = |place: usize| channels[place].name.as_str();
        places.into_iter().map(name).collect()
    }

    #[test]
    fn a_closed_section_leaves_out_the_channels_nobody_is_in() {
        let channels = tree(&[
            "Welcome",
            "[cspacer]Lounges",
            "Lounge 1",
            "Lounge 2!",
            "Lounge 3",
            "  Corner!",
            "  Balcony",
            "[cspacer1]Support",
            "[cspacer2]Daily from 12",
            "Desk 1",
            "Desk 2",
        ]);
        let none = HashSet::new();
        let closed = of(&channels, None, &none, &none);
        // Lounge 3 stays for who is in its corner; what stands in no section always shows.
        assert_eq!(
            hidden(&channels, &closed),
            ["Lounge 1", "Balcony", "Desk 1", "Desk 2"]
        );
        let head = |open, quiet| Head { open, quiet };
        assert_eq!(
            closed.heads,
            [(1, head(false, 2)), (8, head(false, 2))].into(),
            "the label right above the channels heads them"
        );
        // Open, it hides nothing and still says it could.
        let open = of(&channels, None, &none, &[2].into());
        assert_eq!(hidden(&channels, &open), ["Desk 1", "Desk 2"]);
        assert_eq!(open.heads[&1], head(true, 2));
        // Yours shows, alone in it or not yet listed there.
        let yours = of(&channels, Some(10), &none, &none);
        assert_eq!(hidden(&channels, &yours), ["Lounge 1", "Balcony", "Desk 2"]);
        // What a folded channel hides isn't counted again.
        let folded = of(&channels, None, &[5].into(), &none);
        assert_eq!(folded.heads[&1], head(false, 1));
        // Every label can be opened, also one with nothing to show just now.
        assert_eq!(closed.labels, [1, 7, 8]);
    }

    #[test]
    fn what_is_folded_into_a_channel_is_left_out_with_it() {
        let channels = tree(&[
            "[cspacer]Lounges",
            "Lounge 1",
            "  Corner",
            "    Window",
            "Lounge 2",
        ]);
        let none = HashSet::new();
        let folded: HashSet<u64> = [2].into();
        let closed = of(&channels, None, &folded, &none);
        assert_eq!(
            hidden(&channels, &closed),
            ["Lounge 1", "Corner", "Window", "Lounge 2"]
        );
        assert_eq!(closed.heads[&0].quiet, 2, "as many as opening it shows");
        let open = of(&channels, None, &folded, &[1].into());
        assert!(open.hidden.is_empty(), "the fold itself hides them then");
    }

    #[test]
    fn a_small_server_has_no_sections() {
        let mut channels = tree(&["[cspacer]Lounges", "Lounge 1"]);
        channels.truncate(LARGE - 1);
        let none = HashSet::new();
        assert_eq!(of(&channels, None, &none, &none), Sections::default());
    }
}
