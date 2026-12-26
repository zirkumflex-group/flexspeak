//! LiveYourLife's channel tree (`ui::lyl`) with its real channels and roles, but for the clans,
//! whose names are made up as the people are. The roles' pictures are the server's, so plain
//! plates stand in for them here.

use super::{add_session, connected, member};
use crate::client::{Channel, Group, JoinAccess, Snapshot};
use crate::{App, settings};

/// Its channels in order: two spaces for each step in, the id, `*` for a password, the name.
const CHANNELS: &str = include_str!("lyl-channels.txt");
/// Its roles in order: `s` for the server's or `c` for a channel's, the id, the icon, with a `+`
/// where the server shows the role's name beside people's, the name.
const ROLES: &str = include_str!("lyl-roles.txt");

/// People as a channel's id, a name, their server roles and their role in the channel.
type Person = (u64, &'static str, &'static [u64], u64);

const YOU: &str = "Jan";
/// What nearly everyone there has as well: an age, a ranking, a medal, a tick.
const NOISE: [u64; 4] = [220, 285, 328, 461];

const PEOPLE: [Person; 24] = [
    (899, YOU, &[], 0),
    (899, "Mika", &[], 0),
    (868, "Lena", &[240], 0),
    (868, "Theo", &[217], 0),
    (868, "Noor", &[233, 214], 0),
    (871, "Musikbot 2", &[222], 0),
    (877, "Ines", &[210, 233], 0),
    (877, "Paul", &[], 0),
    (887, "Emil", &[], 0),
    (923, "Kofi", &[280], 0),
    (923, "Mara", &[], 0),
    (943, "Greta", &[263], 160),
    (948, "Ole", &[262], 0),
    (948, "Finn", &[255], 0),
    (949, "Ida Sommerfeld-Brandt", &[208, 241, 261], 180),
    (949, "Jonas", &[257], 0),
    (966, "Rike", &[269], 0),
    (997, "Sina", &[249], 171),
    (997, "Tom", &[244], 0),
    (988, "Levi", &[246, 240], 0),
    (3003, "Max", &[], 165),
    (3003, "Olga", &[211], 166),
    (1119, "Nele", &[207], 0),
    (1119, "Zoe", &[], 0),
];

pub fn state(people: &[Person]) -> Snapshot {
    let mut parents: Vec<u64> = Vec::new();
    let mut next = 0;
    let channels: Vec<Channel> = CHANNELS
        .lines()
        .map(|line| {
            let words = line.trim_start();
            let depth = (line.len() - words.len()) / 2;
            let (id, name) = words.split_once(' ').expect("an id and a name");
            let has_password = id.ends_with('*');
            let id = id.trim_end_matches('*').parse().expect("a number");
            parents.truncate(depth);
            let parent = parents.last().copied().unwrap_or(0);
            parents.push(id);
            let members = people.iter().filter(|person| person.0 == id);
            Channel {
                id,
                name: name.into(),
                parent,
                depth,
                has_password,
                members_visible: true,
                // The server doesn't say.
                join_access: JoinAccess::Unknown,
                members: members
                    .map(|(_, name, roles, duty)| {
                        next += 1;
                        let mut person = member(next, name, *name == YOU, next % 5 == 3);
                        person.server_groups = [roles, NOISE.as_slice()].concat();
                        person.server_groups.sort_unstable();
                        person.channel_group = *duty;
                        person
                    })
                    .collect(),
                ..Channel::default()
            }
        })
        .collect();
    let roles = |kind: &str| -> Vec<Group> {
        let mine = ROLES.lines().filter_map(|line| line.strip_prefix(kind));
        mine.map(|line| {
            let mut parts = line.trim_start().splitn(3, ' ');
            let mut part = || parts.next().expect("an id, an icon and a name");
            let (id, icon) = (part(), part());
            Group {
                id: id.parse().expect("a number"),
                icon: icon.trim_end_matches('+').parse().expect("a number"),
                named: icon.ends_with('+'),
                name: part().into(),
                default: false,
            }
        })
        .collect()
    };
    let here = |channel: &&Channel| channel.members.iter().any(|member| member.is_self);
    Snapshot {
        server: "LiveYourLife  ts.LyL.gg".into(),
        server_uid: "434vwrnukODFTcJmqk7utCDpPdQ=".into(),
        server_version: "3.13.7".into(),
        current: channels.iter().find(here).cloned(),
        channels,
        server_groups: roles("s"),
        channel_groups: roles("c"),
        ..Snapshot::default()
    }
}

/// The server beside your own, with `people` on it.
fn on_lyl(s: &mut App, people: &[Person]) {
    connected(s);
    s.server_mut().muted = false;
    let id = add_session(s, "", "ts.lyl.gg");
    let session = s.session_mut(id).expect("just added");
    session.connected = true;
    session.muted = true;
    session.state = state(people);
    for icon in session.role_icons.read(&mut session.state, true) {
        session.role_icons.arrived(icon, plate(icon));
    }
    let _ = s.update(crate::Message::SwitchServer(id));
}

/// Somebody's number, by their name.
fn person(s: &App, name: &str) -> u16 {
    let mut here = s.server().state.current_members().iter();
    here.find(|member| member.name == name).expect(name).id
}

/// A picture of 16 by 16 for a role: a plate in a colour of its own with a mark on it.
fn plate(icon: u32) -> rune::Pixels {
    let shade = |shift: u32| 70 + (icon >> shift) as u8 % 150;
    let colour = [shade(3), shade(11), shade(19)];
    let pixel = |x: u32, y: u32| {
        let rim = x == 0 || y == 0 || x == 15 || y == 15;
        let mark = (4..12).contains(&y) && (4..12).contains(&x) && (icon >> (x / 4)) & 1 == 0;
        match (rim, mark) {
            (true, _) => [30, 32, 38, 255],
            (_, true) => [245, 246, 250, 255],
            _ => [colour[0], colour[1], colour[2], 255],
        }
    };
    let rgba = (0..48 * 48)
        .flat_map(|at| pixel(at % 48 / 3, at / 48 / 3))
        .collect();
    rune::Pixels::from_rgba(48, 48, rgba)
}

/// An evening there, for someone without a rank.
pub fn lyl(s: &mut App) {
    on_lyl(s, &PEOPLE);
}

/// The same with nobody else on, as short as it gets.
pub fn lyl_empty(s: &mut App) {
    on_lyl(s, &PEOPLE[..1]);
}

/// The same for someone with the police, on patrol: the police's sections are open.
pub fn lyl_police(s: &mut App) {
    let mut people = PEOPLE;
    people[0] = (949, YOU, &[262], 0);
    on_lyl(s, &people);
}

/// The clans' heading and one clan opened by hand.
pub fn lyl_clans(s: &mut App) {
    on_lyl(s, &PEOPLE);
    for id in [crate::ui::lyl::Part::Clans.id(), 3008] {
        let _ = s.update(crate::Message::ToggleSection(id));
    }
}

pub fn lyl_light(s: &mut App) {
    lyl(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Moving someone there: the list has the tree's headings and names.
pub fn lyl_move(s: &mut App) {
    lyl(s);
    let id = person(s, "Mika");
    s.ui.member_menu = Some((id, rune::PointerPress { x: 150.0, y: 250.0 }));
    s.ui.move_menu = true;
}

/// People whose roles the server has no picture of, so their names stand there.
pub fn lyl_names(s: &mut App) {
    let state = state(&[]);
    let id = |name: &str| {
        let named = |group: &&Group| crate::lyl::plain(&group.name) == name;
        let mut all = state.server_groups.iter().chain(&state.channel_groups);
        all.find(named).expect(name).id
    };
    let roles: [&'static [u64]; 5] = [
        &[],
        vec![id("BKA"), 262].leak(),
        vec![id("SEK"), id("LS"), 255].leak(),
        vec![id("BKA"), id("SEK"), id("LS"), 241].leak(),
        vec![id("Teamleitung"), 208].leak(),
    ];
    on_lyl(
        s,
        &[
            (949, YOU, roles[0], 0),
            (949, "Ole", roles[1], 0),
            (949, "Finn", roles[2], 180),
            (949, "Ida Sommerfeld-Brandt", roles[3], 0),
            (949, "Greta", roles[4], 0),
        ],
    );
}

/// The dialog with the groups of somebody who has a few.
pub fn lyl_groups(s: &mut App) {
    lyl_names(s);
    let id = person(s, "Finn");
    let _ = s.update(crate::Message::OpenGroups(vec![id]));
    s.sync_fields();
}

pub fn lyl_groups_light(s: &mut App) {
    lyl_groups(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

fn searched(s: &mut App, query: &str) {
    lyl_groups(s);
    let _ = s.update(crate::Message::GroupQuery(query.into()));
    s.sync_fields();
}

/// Looking for the ranks of the police: the heading is found as the names are.
pub fn lyl_groups_search(s: &mut App) {
    searched(s, "polizei");
}

pub fn lyl_groups_none(s: &mut App) {
    searched(s, "feuerwache 7");
}

pub fn lyl_channel_group(s: &mut App) {
    lyl_groups(s);
    let _ = s.update(crate::Message::GroupsTab(crate::ui::GroupsTab::Channel));
}

/// The Stats page of somebody with a dozen groups.
pub fn lyl_stats(s: &mut App) {
    lyl_names(s);
    let id = person(s, "Finn");
    s.ui.member_menu = Some((id, rune::PointerPress { x: 150.0, y: 150.0 }));
    s.ui.member_stats = true;
}

/// The same for somebody with far more of them than anyone has.
pub fn lyl_stats_many(s: &mut App) {
    lyl_stats(s);
    let groups: Vec<_> = s
        .server()
        .state
        .server_groups
        .iter()
        .map(|g| g.id)
        .collect();
    let state = &mut s.server_mut().state;
    let here = state.channels.iter_mut().chain(&mut state.current);
    for member in here.flat_map(|channel| &mut channel.members) {
        if member.name == "Finn" {
            member.server_groups = groups[..45].to_vec();
        }
    }
}
