//! The Monster page: the collection, adding and opening cans, and caffeine.

use super::account::signed_in;
use super::chat::{chat_talk, say};
use super::connected::connected;
use super::saved;
use crate::{App, Tab, chat, settings};

pub fn monster_empty(s: &mut App) {
    saved(s);
    s.monster.open(None);
    s.tab = Tab::Monster;
}

/// A year of cans on and off: weekends and the odd run of busy weeks, so the board has some
/// shape. Rarities come from a fixed key, so they spread as the odds say.
fn year_of_cans() -> Vec<crate::monster::Can> {
    use crate::monster::{Can, draw, flavours};
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = Vec::new();
    let mut state = 7u32;
    for day in (6..364).rev() {
        state = state.wrapping_mul(2_654_435_769).rotate_left(7) ^ day as u32;
        let cans_today = match (state % 11, day % 7) {
            (0..=3, _) => 0,
            (4..=7, 0 | 1) => 3,
            (4..=7, _) => 1,
            (8, _) => 4,
            _ => 2,
        };
        for n in 0..cans_today {
            let flavour = (state as usize + n) % (flavours().len() - 1);
            let id = cans.len() as i64 + 1;
            let (rarity, seed) = draw(&[7; 32], flavours()[flavour].id, day, id);
            cans.push(Can {
                id,
                flavour: flavours()[flavour].id.into(),
                at: now - day * DAY,
                rarity,
                seed,
            });
        }
    }
    cans
}

/// The flavours of the five newest scene cans, one of each rarity, Legendary newest.
const NEWEST: [&str; 5] = [
    "original",
    "ultra-violet",
    "mango-loco",
    "pacific-punch",
    "ultra-gold",
];

/// The identity of the newest scene can of that rarity.
pub fn can_rolling(rarity: crate::monster::Rarity) -> String {
    format!("can-{}", year_of_cans().len() + 1 + rarity.index())
}

/// A year of cans, ending with five days in a row of one can of each rarity, so the streak is
/// live and the grid varied.
pub fn stocked(s: &mut App) {
    use crate::monster::{Can, Rarity};
    monster_empty(s);
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = year_of_cans();
    for (i, (rarity, flavour)) in Rarity::ALL.into_iter().zip(NEWEST).enumerate() {
        cans.push(Can {
            id: cans.len() as i64 + 1,
            flavour: flavour.into(),
            at: now - (4 - i as i64) * DAY,
            rarity,
            seed: 40_000 + i as u16 * 977,
        });
    }
    s.monster.cans = cans;
}

pub fn monster_board(s: &mut App) {
    stocked(s);
}

/// A flavour picked: the page asks before the can is added, since it can't be taken back.
pub fn monster_add_confirm(s: &mut App) {
    stocked(s);
    let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    s.monster.confirming = Some(khaotic);
}

/// Asked again with three cans already today: the prompt says how far this one would push
/// sleep-ready back.
pub fn monster_add_confirm_caffeine(s: &mut App) {
    monster_caffeine(s);
    let (khaotic, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    s.monster.confirming = Some(khaotic);
}

pub fn monster_add_confirm_caffeine_light(s: &mut App) {
    monster_add_confirm_caffeine(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// A line of flavours picked in the Add panel, instead of the likely ones.
pub fn monster_add_line(s: &mut App) {
    monster_usual(s);
    s.ui.monster.line = Some("Ultra");
}

/// What a collection comes to in its first weeks: a can or two most days, nearly all of one
/// flavour, the first in the morning and the second after lunch. The last was an hour ago.
fn usual_cans() -> Vec<crate::monster::Can> {
    use crate::monster::{Can, draw};
    use chrono::{Duration, Local, TimeZone};
    const OTHERS: [&str; 7] = [
        "viking-berry",
        "ultra-strawberry",
        "viking-berry",
        "mango-loco",
        "ultra-strawberry",
        "khaotic",
        "ultra-peachy-keen",
    ];
    let now = Local::now();
    let mut cans: Vec<Can> = Vec::new();
    let mut state = 9u32;
    let mut add = |at: i64, flavour: &str| {
        let id = cans.len() as i64 + 1;
        let (rarity, seed) = draw(&[3; 32], flavour, at / 86_400, id);
        cans.push(Can {
            id,
            flavour: flavour.into(),
            at,
            rarity,
            seed,
        });
    };
    for ago in (0..44i64).rev() {
        let day = now.date_naive() - Duration::days(ago);
        state = state.wrapping_mul(2_654_435_769).rotate_left(9) ^ ago as u32;
        let drunk = match state % 10 {
            // A few days off, never in the last eleven.
            0 | 1 if ago > 10 => 0,
            0..=5 => 1,
            6..=8 => 2,
            _ => 3,
        };
        for n in 0..drunk {
            let minutes = [500, 805, 1_080][n] + (state >> (4 + n)) as i64 % 95;
            let at = day.and_hms_opt(0, 0, 0).unwrap() + Duration::minutes(minutes);
            let at = Local
                .from_local_datetime(&at)
                .earliest()
                .unwrap()
                .timestamp();
            let other = (state >> 11) as usize + n;
            let flavour = if other.is_multiple_of(4) {
                OTHERS[other / 4 % OTHERS.len()]
            } else {
                "ultra-white"
            };
            if at < now.timestamp() - 3 * 3600 {
                add(at, flavour);
            }
        }
    }
    add(now.timestamp() - 3_600, "ultra-white");
    cans
}

/// The page as someone who drinks a can or two a day sees it.
pub fn monster_usual(s: &mut App) {
    monster_empty(s);
    s.monster.cans = usual_cans();
}

pub fn monster_usual_light(s: &mut App) {
    monster_usual(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// A can tried out on the caffeine chart, four hours from now.
pub fn monster_caffeine_plan(s: &mut App) {
    monster_usual(s);
    s.ui.monster.plan = Some(chrono::Utc::now().timestamp() / 60 * 60 + 4 * 3600);
}

/// The pointer on a flavour in the Add panel: the chart shows what a can of it now would do.
pub fn monster_caffeine_offered(s: &mut App) {
    monster_usual(s);
    let (white, _) = crate::monster::flavour_by_id("ultra-white").unwrap();
    s.ui.monster.offered = Some(white);
    s.ui.can_hover = Some("monster-flavour-ultra-white".into());
}

/// The year in the colours of what was drunk each day.
pub fn monster_year_flavours(s: &mut App) {
    monster_usual(s);
    s.ui.monster.shading = super::super::monster::year::Shading::Flavours;
}

/// The year by the best card of each day.
pub fn monster_year_cards(s: &mut App) {
    monster_usual(s);
    s.ui.monster.shading = super::super::monster::year::Shading::Cards;
}

/// The pointer on a flavour beside the year: only its days are lit.
pub fn monster_year_lit(s: &mut App) {
    monster_usual(s);
    s.ui.monster.lit = Some("viking-berry");
}

/// Every can a card of its own, the rarest first.
pub fn monster_collection_every(s: &mut App) {
    monster_usual(s);
    s.ui.monster.every = true;
    s.ui.monster.order = super::super::monster::collection::Order::Rarest;
}

/// Only the cards of one rarity.
pub fn monster_collection_rarity(s: &mut App) {
    monster_usual(s);
    s.ui.monster.rarity = Some(crate::monster::Rarity::Rare);
}

/// A card of the collection open in the viewer.
pub fn monster_viewer(s: &mut App) {
    stocked(s);
    let among = s
        .monster
        .cans
        .iter()
        .rev()
        .map(crate::monster::Can::identity)
        .take(40)
        .collect();
    s.ui.monster.viewing = Some(super::super::monster::collection::Viewing {
        whose: None,
        at: 2,
        among,
    });
}

/// A search in the album.
pub fn monster_album_search(s: &mut App) {
    monster_album(s);
    s.ui.monster.album_query = "berry".into();
    s.sync_fields();
}

pub fn monster_viewer_light(s: &mut App) {
    monster_viewer(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The album of someone who has found a few flavours.
pub fn monster_album(s: &mut App) {
    monster_usual(s);
    s.monster.section = crate::monster::Section::Flavours;
}

pub fn monster_album_light(s: &mut App) {
    monster_album(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Only the flavours still to find.
pub fn monster_album_missing(s: &mut App) {
    monster_album(s);
    s.ui.monster.album = super::super::monster::flavours::Album::Missing;
}

/// The page of the flavour they drink most.
pub fn monster_flavour_usual(s: &mut App) {
    monster_usual(s);
    let (white, _) = crate::monster::flavour_by_id("ultra-white").unwrap();
    s.monster.section = crate::monster::Section::Flavour(white);
}

pub fn monster_flavour_usual_light(s: &mut App) {
    monster_flavour_usual(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Three cans today, five hours, two hours and ten minutes ago: the caffeine chart is still
/// climbing from the last one.
pub fn monster_caffeine(s: &mut App) {
    use crate::monster::{Can, Rarity};
    stocked(s);
    let now = chrono::Utc::now().timestamp();
    for (flavour, minutes) in [("ultra-white", 300), ("mango-loco", 120), ("original", 10)] {
        let id = s.monster.cans.len() as i64 + 1;
        s.monster.cans.push(Can {
            id,
            flavour: flavour.into(),
            at: now - minutes * 60,
            rarity: Rarity::Common,
            seed: 0,
        });
    }
}

pub fn monster_caffeine_light(s: &mut App) {
    monster_caffeine(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// The pointer rests on the chart three hours and twenty minutes ahead: a line, a point on
/// the curve and the level it reads there.
pub fn monster_caffeine_reading(s: &mut App) {
    monster_caffeine(s);
    s.ui.caffeine_hover = Some(chrono::Utc::now().timestamp() / 60 * 60 + 200 * 60);
}

pub fn monster_caffeine_reading_light(s: &mut App) {
    monster_caffeine_light(s);
    s.ui.caffeine_hover = Some(chrono::Utc::now().timestamp() / 60 * 60 + 200 * 60);
}

/// The gear on the chart pressed: its rows unfold under it, Use my weight still off.
pub fn monster_caffeine_options(s: &mut App) {
    monster_caffeine(s);
    s.ui.caffeine_options = true;
}

/// Signed in there is one more, about the cards you open. Without a linked identity it says what
/// it is waiting for.
pub fn monster_caffeine_options_signed_in(s: &mut App) {
    monster_caffeine_options(s);
    let cans = std::mem::take(&mut s.monster.cans);
    signed_in(s);
    s.monster.cans = cans;
}

/// The switches under the chart off: no level line on it, and no slider beside a switch.
pub fn monster_caffeine_quiet(s: &mut App) {
    monster_caffeine_options(s);
    s.caffeine.beside_names = false;
    s.caffeine.low_notice = false;
}

/// One can two hours ago and nothing else in the last two days: the chart runs down to
/// sleep-ready within its hours, so the moon stands on them.
pub fn monster_caffeine_sleep(s: &mut App) {
    use crate::monster::{Can, Rarity};
    stocked(s);
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.retain(|can| can.at < now - 48 * 3600);
    let id = s.monster.cans.len() as i64 + 1;
    s.monster.cans.push(Can {
        id,
        flavour: "mango-loco".into(),
        at: now - 2 * 3600,
        rarity: Rarity::Common,
        seed: 0,
    });
}

/// The one can was twelve hours ago: what is left is under the sleep mark already.
pub fn monster_caffeine_sleep_now(s: &mut App) {
    monster_caffeine_sleep(s);
    if let Some(can) = s.monster.cans.last_mut() {
        can.at -= 10 * 3600;
    }
}

pub fn monster_caffeine_sleep_light(s: &mut App) {
    monster_caffeine_sleep(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Use my weight switched on under the chart, at 86 kg: its slider, and the half-life it
/// comes to.
pub fn monster_caffeine_weight(s: &mut App) {
    monster_caffeine_options(s);
    s.caffeine_weight = Some(86);
}

pub fn monster_caffeine_weight_light(s: &mut App) {
    monster_caffeine_light(s);
    s.ui.caffeine_options = true;
    s.caffeine_weight = Some(86);
}

/// Caffeine beside names in the tree: yours from your cans, Mara's and Theo's as the
/// collection server tells them.
pub fn caffeine_names(s: &mut App) {
    use crate::monster::{Can, Rarity};
    connected(s);
    let now = chrono::Utc::now().timestamp();
    s.monster.cans.push(Can {
        id: 1,
        flavour: "ultra-white".into(),
        at: now - 90 * 60,
        rarity: Rarity::Common,
        seed: 0,
    });
    s.levels.set("uid-2", vec![now - 4 * 3600, now - 40 * 60]);
    s.levels.set("uid-3", vec![now - 11 * 3600]);
}

/// Long names in the usual 260 pt sidebar, some sharing or muted: the level sits under the
/// name, so the name keeps the room it has without one.
pub fn caffeine_names_long(s: &mut App) {
    caffeine_names(s);
    let names = [
        "Tristan_Wild1",
        "Low Cortisol | Es eskaliert",
        "Totalverweigerer Florian",
    ];
    let state = &mut s.server_mut().state;
    for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
        for (member, name) in channel.members.iter_mut().zip(names) {
            member.name = name.into();
        }
    }
    s.server_mut().streaming.streamers.insert(3);
}

pub fn caffeine_names_light(s: &mut App) {
    caffeine_names(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Your level has just fallen under the mark: the notice offers to add a can.
pub fn caffeine_low(s: &mut App) {
    use crate::monster::{Can, Rarity};
    connected(s);
    s.monster.cans.push(Can {
        id: 1,
        flavour: "original".into(),
        at: chrono::Utc::now().timestamp() - 5 * 3600 - 40 * 60,
        rarity: Rarity::Common,
        seed: 0,
    });
    s.caffeine_low = true;
}

pub fn caffeine_low_light(s: &mut App) {
    caffeine_low(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Mara opens a Legendary: her row lights up in its colour and the channel gets the card.
pub fn monster_unboxed(s: &mut App) {
    unboxed(s, crate::monster::Rarity::Legendary, "Ultra Gold", 487);
}

pub fn monster_unboxed_rare(s: &mut App) {
    unboxed(s, crate::monster::Rarity::Rare, "Pacific Punch", 212);
}

/// Your own Common, told to the channel once its reveal is over: your row lights up too.
pub fn monster_unboxed_own(s: &mut App) {
    connected(s);
    chat_talk(s);
    let card = crate::monster::Unboxed {
        rarity: crate::monster::Rarity::Common,
        flavour: "Mango Loco".into(),
        number: 488,
    };
    say(
        s,
        chat::Scope::Channel,
        true,
        "Jan",
        "Lobby",
        &card.announcement(),
        "21:10",
    );
    s.server_mut()
        .unboxed
        .insert(1, crate::monster::Lit::new(card));
}

fn unboxed(s: &mut App, rarity: crate::monster::Rarity, flavour: &str, number: u32) {
    connected(s);
    chat_talk(s);
    let card = crate::monster::Unboxed {
        rarity,
        flavour: flavour.into(),
        number,
    };
    say(
        s,
        chat::Scope::Channel,
        false,
        "Mara",
        "Lobby",
        &card.announcement(),
        "21:09",
    );
    s.server_mut()
        .unboxed
        .insert(2, crate::monster::Lit::new(card));
}

/// Connected, the collection takes the stage beside the channels and chat.
pub fn monster_connected(s: &mut App) {
    connected(s);
    stocked(s);
}

/// A search narrowing the flavours down.
pub fn monster_search(s: &mut App) {
    stocked(s);
    s.monster.query = "ultra".into();
    s.sync_fields();
}

/// A search for a drink there is no can of.
pub fn monster_search_none(s: &mut App) {
    stocked(s);
    s.monster.query = "red bull".into();
    s.sync_fields();
}

/// A search by a name the drink used to have: Top Speed, and the older LH44 can.
pub fn monster_search_alias(s: &mut App) {
    stocked(s);
    s.monster.query = "lewis hamilton".into();
    s.sync_fields();
}

pub fn monster_rarities(s: &mut App) {
    use crate::monster::Rarity;
    stocked(s);
    s.monster.selected = Some(can_rolling(Rarity::Mythic));
}

/// A year of someone else's cans: `busy` from 0 (now and then) to 3 (most days), and `seed`
/// so no two people match.
pub fn sample_cans(seed: u32, busy: u32) -> Vec<crate::monster::Can> {
    use crate::monster::{Can, draw, flavours};
    let now = chrono::Utc::now().timestamp();
    const DAY: i64 = 86_400;
    let mut cans = Vec::new();
    let mut state = seed;
    for day in (1..364).rev() {
        state = state.wrapping_mul(2_654_435_769).rotate_left(7) ^ day as u32;
        let cans_today = match state % 8 {
            n if n < 5 - busy => 0,
            7 => 2,
            _ => 1,
        };
        for n in 0..cans_today {
            // Some people stick to a few flavours, others try everything.
            let range = 6 + (seed as usize % 4) * 5;
            let flavour = (state as usize / 7 + n) % range.min(flavours().len() - 1);
            let id = cans.len() as i64 + 1;
            let (rarity, card) = draw(&[seed as u8; 32], flavours()[flavour].id, day, id);
            cans.push(Can {
                id,
                flavour: flavours()[flavour].id.into(),
                at: now - day * DAY,
                rarity,
                seed: card,
            });
        }
    }
    cans
}

fn monster_featuring(s: &mut App, rarity: crate::monster::Rarity) {
    use crate::monster::Notice;
    stocked(s);
    s.monster.selected = Some(can_rolling(rarity));
    s.monster.notice = Some(Notice::Added(rarity));
}

pub fn monster_common(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Common);
}

pub fn monster_uncommon(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Uncommon);
}

pub fn monster_rare(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Rare);
}

pub fn monster_mythic(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Mythic);
}

pub fn monster_legendary(s: &mut App) {
    monster_featuring(s, crate::monster::Rarity::Legendary);
}

/// A can of `flavour` being opened, from its first moment on. The window's clock carries it on
/// from there, so a film shows all of it and `--at` picks a moment. The line the flavour is of
/// decides how its liquid moves, so there is a scene for each of them.
fn opening_of(s: &mut App, rarity: crate::monster::Rarity, flavour: &str) {
    use crate::monster::{Can, Notice};
    stocked(s);
    let mut can: Can = s.monster.cans.last().unwrap().clone();
    can.id += 1;
    (can.flavour, can.rarity) = (flavour.into(), rarity);
    let identity = can.identity();
    s.monster.cans.push(can);
    s.monster.start_reveal(identity, false);
    s.monster.notice = Some(Notice::Added(rarity));
}

/// The same from one of its later beats on.
fn opening_from(s: &mut App, beat: crate::monster::Beat) {
    while s.monster.reveal.as_ref().is_some_and(|r| r.beat < beat) {
        s.monster.advance_reveal();
    }
}

pub fn monster_opening_common(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Common, "original");
}

pub fn monster_opening_uncommon(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Uncommon, "ultra-violet");
}

pub fn monster_opening_rare(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "mango-loco");
}

pub fn monster_opening_mythic(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Mythic, "pacific-punch");
}

pub fn monster_opening_legendary(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Legendary, "ultra-blue-hawaiian");
}

pub fn monster_opening_java(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "java-mean-bean");
}

pub fn monster_opening_rehab(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "rehab-peach");
}

pub fn monster_opening_reserve(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "reserve-watermelon");
}

pub fn monster_opening_espresso(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "espresso-salted-caramel");
}

pub fn monster_opening_other(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "other");
}

/// A flavour that is almost black, whose colour still has to be seen in the dark.
pub fn monster_opening_dark(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Rare, "java-big-black");
}

/// One that is almost white.
pub fn monster_opening_pale(s: &mut App) {
    opening_of(s, crate::monster::Rarity::Mythic, "ultra-white");
}

/// A card you had before: no drop falls on its lid.
pub fn monster_opening_again(s: &mut App) {
    monster_opening_rare(s);
    let can = s.monster.cans.last().unwrap();
    let (identity, mut earlier) = (can.identity(), can.clone());
    earlier.id = s.monster.cans[0].id - 1;
    s.monster.cans.insert(0, earlier);
    s.monster.start_reveal(identity, false);
}

/// The cabinet stays dark in a light theme.
pub fn monster_opening_light_theme(s: &mut App) {
    monster_opening_legendary(s);
    s.appearance.ignore_omarchy = true;
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The mouth has given, and the drink is on its way.
pub fn monster_opening_opened(s: &mut App) {
    monster_opening_legendary(s);
    opening_from(s, crate::monster::Beat::Burst);
}

/// The same openings to watch in a window, which is there two seconds before the can comes.
pub fn monster_opening_live_common(s: &mut App) {
    monster_opening_common(s);
    s.monster.hold_reveal(2.0);
}

pub fn monster_opening_live_rare(s: &mut App) {
    monster_opening_rare(s);
    s.monster.hold_reveal(2.0);
}

pub fn monster_opening_live_legendary(s: &mut App) {
    monster_opening_legendary(s);
    s.monster.hold_reveal(2.0);
}

/// The card is out, still under its drink.
pub fn monster_opening_card(s: &mut App) {
    monster_opening_legendary(s);
    opening_from(s, crate::monster::Beat::Card);
}

/// The pointer resting on the newest card in the grid.
pub fn monster_can_hover(s: &mut App) {
    use crate::monster::Rarity;
    stocked(s);
    s.monster.selected = Some(can_rolling(Rarity::Common));
    s.ui.can_hover = Some(format!("card-{}", can_rolling(Rarity::Legendary)));
}

/// The large can dragged round and tipped forward, to look into its lid.
pub fn monster_can_lid(s: &mut App) {
    stocked(s);
    s.ui.can_spin = super::super::can3d::Spin::posed(-0.5, 0.95);
}

/// And tipped back, to look under it.
pub fn monster_can_base(s: &mut App) {
    stocked(s);
    s.ui.can_spin = super::super::can3d::Spin::posed(2.4, -0.7);
}

pub fn monster_flavours(s: &mut App) {
    stocked(s);
    s.monster.section = crate::monster::Section::Flavours;
}

pub fn monster_flavours_empty(s: &mut App) {
    monster_empty(s);
    s.monster.section = crate::monster::Section::Flavours;
}

pub fn monster_flavour(s: &mut App) {
    use crate::monster::{Section, flavour_by_id};
    stocked(s);
    let (gold, _) = flavour_by_id("ultra-gold").unwrap();
    s.monster.section = Section::Flavour(gold);
}

/// A flavour sold under other names, which its "i" lists.
pub fn monster_flavour_aka(s: &mut App) {
    use crate::monster::{Section, flavour_by_id};
    stocked(s);
    let (top_speed, _) = flavour_by_id("lewis-hamilton").unwrap();
    s.monster.section = Section::Flavour(top_speed);
}

/// A flavour with no cans yet; the scene's cans leave out the catch-all.
pub fn monster_flavour_new(s: &mut App) {
    use crate::monster::{Section, flavours};
    stocked(s);
    s.monster.section = Section::Flavour(flavours().len() - 1);
}
