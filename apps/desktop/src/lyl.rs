//! What Flexspeak knows about one community server, LiveYourLife (ts.lyl.gg): which of the many
//! roles its people carry say who somebody is. `ui::lyl` lays its channel tree out.
//!
//! The server files its roles in parts, highest first, each under a role that is only a title
//! (`- - - - Polizei - - - -`). That is what is read here rather than the roles' numbers, so a
//! new rank finds its place by itself.

use std::collections::HashMap;

use crate::client::{Group, Member, Snapshot};
use crate::icon_downloads::uploaded;

/// The server's own identity, the same whichever address it is reached by.
const UID: &str = "434vwrnukODFTcJmqk7utCDpPdQ";

/// How many roles a person's row shows: more would leave a long name no room.
pub const SHOWN: usize = 3;
/// How many of those can be a name, for want of a picture.
pub const NAMED: usize = 2;

pub fn is(state: &Snapshot) -> bool {
    state.server_uid.trim_end_matches('=') == UID
}

/// What a role says about someone, the most telling first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// The project's team: management, administrators, moderators, developers.
    Staff,
    /// What someone looks after for the community, such as events or a faction.
    Community,
    /// A rank with the police.
    Police,
    /// A rank with the THW, the server's rescue service.
    Rescue,
    Taxi,
    /// What someone does in the channel they are in, such as training recruits.
    Duty,
    /// Streams or makes videos.
    Media,
    Vip,
    Bot,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Role {
    pub kind: Kind,
    pub name: String,
    /// The number of its icon on the server, or 0 for one that is shown by its name.
    pub icon: u32,
}

/// Which parts of the server somebody belongs to, by their roles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    pub staff: bool,
    pub police: bool,
    pub rescue: bool,
    pub taxi: bool,
    pub news: bool,
    /// Looks after the clans, for the community.
    pub clans: bool,
    pub media: bool,
    pub vip: bool,
}

/// The roles that say who somebody is, by their ids on the server.
#[derive(Debug, Default)]
pub struct Roles {
    /// With each one's place in the server's order, and whether there is anything to show it by.
    server: HashMap<u64, (usize, bool, Role)>,
    channel: HashMap<u64, Role>,
}

/// The parts the server files its roles in.
#[derive(Clone, Copy)]
enum Part {
    /// Before the first title.
    First,
    Team,
    Community,
    Vip,
    Various,
    Police,
    Rescue,
    Options,
    /// Rankings, ages, jokes, verification: nothing that says who somebody is.
    Rest,
}

/// What tells a medal, a ban and what somebody once was from the ranks they stand among.
const NO_RANK: [&str; 5] = ["abzeichen", "sperre", "verbot", "veteran", "ehrenmitglied"];

/// The role of everyone in the team, which the server files with the community's.
const IN_TEAM: &str = "Teammitglied";

impl Part {
    fn titled(title: &str) -> Self {
        match title.to_lowercase().as_str() {
            "projekt team" => Self::Team,
            "community" => Self::Community,
            "vip" => Self::Vip,
            "sonstiges" => Self::Various,
            "polizei" => Self::Police,
            "thw" => Self::Rescue,
            "optionen" => Self::Options,
            _ => Self::Rest,
        }
    }

    /// What a role of this part says, if it is one to show.
    fn kind(self, name: &str) -> Option<Kind> {
        let name = name.to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| name.contains(word));
        match self {
            Self::First | Self::Options => (any(&["bot"]) && !any(&NO_RANK)).then_some(Kind::Bot),
            // A friend of the team isn't in it.
            Self::Team => (!any(&["teamfreund"])).then_some(Kind::Staff),
            Self::Community => Some(Kind::Community),
            Self::Vip => Some(Kind::Vip),
            Self::Various if any(&["streamer", "youtuber"]) => Some(Kind::Media),
            Self::Various => any(&["taxi"]).then_some(Kind::Taxi),
            // Medals, bans and what somebody once was stand among the ranks.
            Self::Police => (!any(&NO_RANK)).then_some(Kind::Police),
            Self::Rescue => {
                let beside = ["der woche", "vertrauens", "telefon", "koordinator"];
                (!any(&NO_RANK) && !any(&beside)).then_some(Kind::Rescue)
            }
            Self::Rest => None,
        }
    }
}

/// The words of a role that is only a title, or nothing for any other.
pub fn title(name: &str) -> Option<&str> {
    let words = name.trim().strip_prefix("- - ")?.strip_suffix(" - -")?;
    Some(words.trim_matches(|c: char| c == '-' || c.is_whitespace()))
}

/// A role's name as it is read: without the invisible marks some have, and without the ending
/// of one whose name TeamSpeak leaves out before its holder's.
pub fn plain(name: &str) -> String {
    let seen = |c: &char| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}');
    let name: String = name.chars().filter(seen).collect();
    let name = name.trim();
    let hidden = [" -h", " -civ"];
    let shown = hidden.iter().find_map(|end| name.strip_suffix(end));
    shown.unwrap_or(name).trim_end().to_owned()
}

impl Roles {
    pub fn read(state: &Snapshot) -> Self {
        let mut part = Part::First;
        let mut server = HashMap::new();
        for (place, group) in state.server_groups.iter().enumerate() {
            if let Some(title) = title(&group.name) {
                part = Part::titled(title);
            } else if let Some(kind) = part.kind(&group.name) {
                server.insert(group.id, (place, shows(group), role(kind, group)));
            }
        }
        let clubs = |group: &Group| {
            state.channel_groups.iter().any(|other| {
                let (one, other_one) = (group.name.trim(), other.name.trim());
                other.icon == group.icon
                    && (one.strip_suffix("-L") == Some(other_one)
                        || other_one.strip_suffix("-L") == Some(one))
            })
        };
        // Without a picture there is only the name to go by: `THW`, `THW-Aushilfe`.
        let one_of_several = |group: &Group| {
            let family = |name: &str| name.trim().split('-').next().map(str::to_owned);
            let mut others = state.channel_groups.iter().filter(|one| one.id != group.id);
            others.any(|other| family(&other.name) == family(&group.name))
        };
        let channel = state
            .channel_groups
            .iter()
            // Everyone in a club's channels wears its badge: that says no more than the channel.
            .filter(|group| {
                let theirs = if uploaded(group.icon) {
                    clubs(group)
                } else {
                    one_of_several(group)
                };
                shows(group) && !theirs
            })
            .map(|group| (group.id, role(Kind::Duty, group)))
            .collect();
        Self { server, channel }
    }

    /// The roles that say who somebody is, the most telling first: of each kind the highest that
    /// has a picture, and every one the server shows by its name. A unit such as the SEK is no
    /// rank, so it stands beside one.
    pub fn of(&self, member: &Member) -> Vec<Role> {
        let mut held: Vec<_> = member
            .server_groups
            .iter()
            .filter_map(|id| self.server.get(id))
            .filter(|(_, shows, _)| *shows)
            .collect();
        held.sort_by_key(|(place, _, role)| (role.kind, role.icon == 0, *place));
        let staff = held.iter().any(|(_, _, role)| role.kind == Kind::Staff);
        let mut roles: Vec<Role> = Vec::new();
        let duty = self.channel.get(&member.channel_group);
        for role in held.into_iter().map(|(_, _, role)| role).chain(duty) {
            let told = roles
                .iter()
                .any(|shown| {
                    let pictures = shown.icon != 0 && role.icon != 0;
                    let same = shown.kind == role.kind || shown.icon == role.icon;
                    shown.name == role.name || (pictures && same)
                })
                // Being in the team at all is what any role in it says already.
                || (staff && role.name == IN_TEAM);
            if !told {
                roles.push(role.clone());
            }
        }
        roles.sort_by_key(|role| role.kind);
        roles
    }

    pub fn standing(&self, member: &Member) -> Standing {
        let mut standing = Standing::default();
        for (_, _, role) in member
            .server_groups
            .iter()
            .filter_map(|id| self.server.get(id))
        {
            let looks_after = |word: &str| role.kind == Kind::Community && role.name.contains(word);
            standing.staff |= role.kind == Kind::Staff || role.name == IN_TEAM;
            standing.police |= role.kind == Kind::Police || looks_after("Polizei");
            standing.rescue |= role.kind == Kind::Rescue || looks_after("THW");
            standing.taxi |= role.kind == Kind::Taxi || looks_after("Taxi");
            standing.news |= looks_after("ANN");
            standing.clans |= looks_after("Gang");
            standing.media |= role.kind == Kind::Media;
            standing.vip |= role.kind == Kind::Vip;
        }
        standing
    }
}

/// Whether there is anything to show a role by: its picture, or without one its name, where the
/// server has that stand beside its holders'.
fn shows(group: &Group) -> bool {
    uploaded(group.icon) || group.named
}

fn role(kind: Kind, group: &Group) -> Role {
    Role {
        kind,
        name: plain(&group.name),
        icon: if uploaded(group.icon) { group.icon } else { 0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scenes::lyl::state;

    fn member(server_groups: &[u64], channel_group: u64) -> Member {
        Member {
            server_groups: server_groups.to_vec(),
            channel_group,
            ..Member::default()
        }
    }

    #[test]
    fn only_that_server_is_it() {
        let mut state = state(&[]);
        assert!(is(&state));
        state.server_uid = "PdQpDCtu7kqmJcTFDOkunrwv434=".into();
        assert!(!is(&state));
        state.server_uid.clear();
        assert!(!is(&state));
    }

    /// The highest rank of each kind, the most telling first, and nothing of the rest.
    #[test]
    fn a_person_shows_who_they_are() {
        let roles = Roles::read(&state(&[]));
        // An age, a ranking, a medal, a tick: nearly everyone has those.
        let noise = [220, 463, 328, 285];
        for (held, duty, shown) in [
            (&[][..], 0, &[][..]),
            // An administrator with the police, who trains recruits here.
            (
                &[240, 208, 210, 261, 233],
                180,
                &["Administrator", "Polizeikommissar", "Ausbilder", "VIP ♦♦"],
            ),
            // The higher of two ranks, whatever their ids.
            (&[255, 312, 264], 0, &["Erster Polizeihauptkommissar"]),
            (&[268, 246, 271], 153, &["THW-Gruppentruppführer", "THW-L"]),
            // Being in the team is what a role in it says already.
            (&[233, 210], 0, &["Moderator"]),
            (&[233], 0, &["Teammitglied"]),
            (&[214, 233], 0, &["Community Rep."]),
            // A friend of the team, a joke, a veteran, a ban.
            (&[215, 447, 337, 286], 0, &[]),
            // A name the server leaves out before its holder's, and an invisible mark in it.
            (&[464], 0, &["Sicherheitsbeauftragter"]),
            (&[280, 217], 0, &["Taxifahrer", "Streamer"]),
            (&[222], 0, &["MusikBot"]),
            // A clan's badge says no more than its channel, whether it has a picture or not.
            (&[], 165, &[]),
            (&[], 355, &[]),
            (&[], 178, &[]),
            (&[999], 999, &[]),
            // The units have no picture, so they go by their names, each beside the rank.
            (&[242], 0, &["SEK"]),
            (
                &[242, 480, 395, 262],
                0,
                &["Polizeioberkommissar", "LS", "BKA", "SEK"],
            ),
            // What you may do on some website, which the server shows nowhere either.
            (&[473, 444], 0, &[]),
            // Leading this patrol is said once, with a role on the server for it as well.
            (&[], 183, &["Einsatzleitung"]),
            (&[396], 183, &["Einsatzleitung"]),
            // A team lead's own role has no picture and says more than being in the team does.
            (&[421, 233], 0, &["Teamleitung"]),
            (&[298], 0, &[]),
        ] {
            let person = member(&[held, &noise].concat(), duty);
            let names: Vec<_> = roles
                .of(&person)
                .into_iter()
                .map(|role| role.name)
                .collect();
            assert_eq!(names, shown, "{held:?} {duty}");
        }
    }

    /// Roles the server doesn't have yet, of kinds it has already.
    #[test]
    fn a_new_ban_or_medal_is_no_rank() {
        let mut state = state(&[]);
        let mut add = |before: u64, id: u64, name: &str| {
            let groups = &mut state.server_groups;
            let at = groups.iter().position(|group| group.id == before).unwrap();
            let group = Group {
                id,
                name: name.into(),
                icon: 5000,
                ..groups[at].clone()
            };
            groups.insert(at, group);
        };
        add(254, 7001, "THW-Ehrenmitglied");
        add(238, 7002, "Schreibverbot");
        add(263, 7003, "Polizeiinspektor");
        let roles = Roles::read(&state);
        let names = |held: &[u64]| -> Vec<String> {
            let held = roles.of(&member(held, 0)).into_iter();
            held.map(|role| role.name).collect()
        };
        assert_eq!(names(&[7001, 254]), ["THW-Präsident"]);
        assert!(names(&[7002]).is_empty());
        assert_eq!(names(&[7003, 262]), ["Polizeiinspektor"]);
    }

    #[test]
    fn your_roles_say_which_parts_are_yours() {
        let roles = Roles::read(&state(&[]));
        let of = |held: &[u64]| roles.standing(&member(held, 0));
        let nobody = Standing::default();
        assert_eq!(of(&[220, 285, 215, 447]), nobody);
        assert_eq!(
            of(&[261, 240]),
            Standing {
                police: true,
                vip: true,
                ..nobody
            }
        );
        // Who looks after the police for the community belongs there as well.
        assert!(of(&[423]).police && !of(&[423]).staff);
        assert!(of(&[422]).rescue && of(&[244]).rescue);
        assert!(of(&[281]).taxi && of(&[280]).taxi);
        assert!(of(&[208]).staff && of(&[217]).media);
        assert!(of(&[281]).news && !of(&[280]).news && of(&[456]).clans);
        // Also without a picture: a team lead, everyone in the team, an old VIP role.
        assert!(of(&[421]).staff && of(&[233]).staff && of(&[299]).vip);
        // A medal and a ban make nobody an officer.
        assert_eq!(of(&[328, 357, 376]), nobody);
    }
}
