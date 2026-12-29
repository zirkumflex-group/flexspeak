//! What a collection says for the desktop page beyond its days (`trackers::habit`): what the cans
//! add up to in other things, how lucky its cards are, and which flavours are likely to be next.
//! All of it is worked out from the cans; none of it is kept or sent.

use super::caffeine::{CAFFEINE_MG_PER_CAN, DRINKING_MINUTES};
use super::{COMMON, Can, LITRES_PER_CAN, OTHER, Rarity, flavours, offered};

/// The height of a half-litre can, in metres.
const CAN_HEIGHT_M: f32 = 0.168;

/// Things to measure a stack of cans against, in metres, from the ground up.
const LANDMARKS: &[(&str, f32)] = &[
    ("a door", 2.0),
    ("a basketball hoop", 3.05),
    ("a giraffe", 5.5),
    ("the Hollywood Sign", 13.7),
    ("the Brandenburg Gate", 26.0),
    ("Christ the Redeemer", 38.0),
    ("the Leaning Tower of Pisa", 57.0),
    ("the Statue of Liberty", 93.0),
    ("Cologne Cathedral", 157.0),
    ("the Eiffel Tower", 330.0),
    ("the Burj Khalifa", 828.0),
    ("the Zugspitze", 2_962.0),
    ("Mont Blanc", 4_806.0),
    ("Mount Everest", 8_849.0),
];

/// All your cans on top of each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stack {
    pub metres: f32,
    /// The tallest thing it has passed.
    pub over: Option<&'static str>,
    /// The next thing up, and how many more cans reach it.
    pub next: Option<(&'static str, u32)>,
}

pub fn stack(total: u32) -> Stack {
    let metres = total as f32 * CAN_HEIGHT_M;
    let above = LANDMARKS.partition_point(|(_, height)| *height <= metres);
    Stack {
        metres,
        over: above.checked_sub(1).map(|index| LANDMARKS[index].0),
        next: LANDMARKS.get(above).map(|(name, height)| {
            let needed = (height / CAN_HEIGHT_M).ceil() as u32;
            (*name, needed.saturating_sub(total).max(1))
        }),
    }
}

/// A whole number with its thousands parted, as a total reads: 12,480.
pub fn thousands(n: impl Into<u64>) -> String {
    let digits = n.into().to_string();
    let mut out = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// An espresso's caffeine and a bathtub's water, as they are usually given.
const ESPRESSO_MG: u32 = 63;
const BATHTUB_LITRES: f32 = 150.0;
/// Germany's deposit on a can.
const DEPOSIT_CENTS: u32 = 25;

/// What the cans add up to in something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// As it stands under a figure, where there is little room.
    pub line: String,
    /// The same in full.
    pub full: String,
}

impl Comparison {
    fn plain(line: impl Into<String>) -> Self {
        let line = line.into();
        Self {
            full: line.clone(),
            line,
        }
    }

    /// About the cans on top of each other.
    fn stacked(line: String) -> Self {
        Self {
            full: format!("Stacked up, {line}"),
            line,
        }
    }
}

/// What this many cans add up to in other things.
pub fn adds_up_to(total: u32) -> Vec<Comparison> {
    if total == 0 {
        return Vec::new();
    }
    let stack = stack(total);
    let mut lines = Vec::new();
    let height = if stack.metres < 1.0 {
        format!("{:.0} cm", stack.metres * 100.0)
    } else if stack.metres < 100.0 {
        format!("{:.1} m", stack.metres)
    } else {
        format!("{:.0} m", stack.metres)
    };
    lines.push(match stack.over {
        Some(over) => Comparison::stacked(format!("{height}, taller than {over}")),
        None => Comparison::plain(format!("{height} stacked up")),
    });
    if let Some((next, more)) = stack.next {
        lines.push(Comparison::stacked(match more {
            1 => format!("one more reaches {next}"),
            more => format!("{} more reach {next}", thousands(more)),
        }));
    }
    let espressos = total * CAFFEINE_MG_PER_CAN / ESPRESSO_MG;
    lines.push(Comparison::plain(format!(
        "The caffeine of {} espressos",
        thousands(espressos)
    )));
    let bathtubs = total as f32 * LITRES_PER_CAN / BATHTUB_LITRES;
    lines.push(Comparison::plain(if bathtubs < 1.0 {
        format!("Fills {:.0}% of a bathtub", (bathtubs * 100.0).max(1.0))
    } else {
        format!("Fills {bathtubs:.1} bathtubs")
    }));
    let minutes = total * DRINKING_MINUTES;
    lines.push(Comparison::plain(match minutes / 60 {
        0 => format!("{minutes} minutes of drinking"),
        1 => "About an hour of drinking".to_owned(),
        hours => format!("About {} hours of drinking", thousands(hours)),
    }));
    let cents = total * DEPOSIT_CENTS;
    lines.push(Comparison::plain(format!(
        "{}.{:02} € of German can deposit",
        thousands(cents / 100),
        cents % 100
    )));
    lines
}

/// How lucky a collection has been with its cards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Luck {
    /// How many of its cards are Rare or better, and how many would be by chance.
    pub hits: u32,
    pub expected: f32,
    /// How many of a hundred collections this size it did better than, those that did just as
    /// well counting half.
    pub ahead_of: u32,
}

/// The luck of a collection with this many cards of each rarity. `None` until there are enough
/// of them for it to mean something.
pub fn luck(by_rarity: &[u32; 5]) -> Option<Luck> {
    let cans: u32 = by_rarity.iter().sum();
    if cans < 10 {
        return None;
    }
    let good = Rarity::ALL
        .into_iter()
        .filter(|rarity| *rarity >= Rarity::Rare);
    let hits: u32 = good.clone().map(|rarity| by_rarity[rarity.index()]).sum();
    let chance = good.map(|rarity| f64::from(rarity.permille())).sum::<f64>() / 1000.0;
    // The binomial distribution, in logarithms so that a large collection's stay in range.
    let mut log = f64::from(cans) * (1.0 - chance).ln();
    let mut fewer = 0.0;
    for n in 0..hits {
        fewer += log.exp();
        log += (f64::from(cans - n) / f64::from(n + 1)).ln() + (chance / (1.0 - chance)).ln();
    }
    let ahead = (fewer + log.exp() / 2.0) * 100.0;
    Some(Luck {
        hits,
        expected: cans as f32 * chance as f32,
        ahead_of: ahead.round().clamp(1.0, 99.0) as u32,
    })
}

/// Why a flavour is offered for the next can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The one drunk most, lately.
    Usual,
    /// The can before this one.
    Last,
    /// One you come back to.
    Yours,
    /// On most shelves, for want of enough of your own.
    Popular,
}

/// A flavour offered for the next can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    /// Its place in `flavours()`.
    pub flavour: usize,
    /// How many cans of it there are already.
    pub count: u32,
    pub why: Why,
}

/// How long a can takes to count half as much toward what is likely next.
const FADES_DAYS: f64 = 30.0;

/// The flavours most likely to be the next can, likeliest first: those drunk most often and most
/// lately, always the last one, and then flavours on most shelves until there are `wanted`.
pub fn picks(cans: &[Can], now: i64, wanted: usize) -> Vec<Pick> {
    let mut seen = vec![(0u32, 0.0f64); flavours().len()];
    for can in cans {
        let days = (now - can.at).max(0) as f64 / 86_400.0;
        let entry = &mut seen[can.flavour_index()];
        entry.0 += 1;
        entry.1 += 0.5f64.powf(days / FADES_DAYS);
    }
    let mut own: Vec<usize> = (0..seen.len())
        .filter(|n| seen[*n].0 > 0 && offered(*n))
        .collect();
    own.sort_by(|a, b| seen[*b].1.total_cmp(&seen[*a].1));
    let last = cans.last().map(Can::flavour_index);
    if let Some(last) = last
        && own.iter().position(|n| *n == last) >= Some(wanted)
    {
        own.truncate(wanted.saturating_sub(1));
        own.push(last);
    }
    let popular = COMMON
        .iter()
        // The catch-all is offered by its own name, not as a guess.
        .filter(|id| **id != OTHER)
        .filter_map(|id| super::flavour_by_id(id).map(|(index, _)| index))
        .filter(|index| seen[*index].0 == 0 && offered(*index));
    own.iter()
        .copied()
        .chain(popular)
        .take(wanted)
        .enumerate()
        .map(|(place, flavour)| {
            let count = seen[flavour].0;
            let why = match count {
                0 => Why::Popular,
                3.. if place == 0 => Why::Usual,
                _ if last == Some(flavour) => Why::Last,
                _ => Why::Yours,
            };
            Pick {
                flavour,
                count,
                why,
            }
        })
        .collect()
}

/// The lines flavours come in, in the list's order, with how many each has.
pub fn lines() -> Vec<(&'static str, usize)> {
    let mut lines: Vec<(&'static str, usize)> = Vec::new();
    for flavour in flavours() {
        match lines.iter_mut().find(|(line, _)| *line == flavour.line) {
            Some((_, count)) => *count += 1,
            None => lines.push((flavour.line, 1)),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, NaiveDate};

    use super::*;
    use crate::trackers::habit::{by_weekday, last_year};

    fn day(n: i64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 6, 1).unwrap() + Duration::days(n)
    }

    fn drunk(cans: &[(&str, i64)]) -> Vec<Can> {
        cans.iter()
            .enumerate()
            .map(|(n, (flavour, day))| Can {
                id: n as i64 + 1,
                flavour: (*flavour).into(),
                at: day * 86_400,
                rarity: Rarity::Common,
                seed: 0,
            })
            .collect()
    }

    fn ids(picks: &[Pick]) -> Vec<&'static str> {
        picks
            .iter()
            .map(|pick| flavours()[pick.flavour].id)
            .collect()
    }

    #[test]
    fn the_last_year_is_the_one_the_board_counts() {
        let cans = drunk(&[
            ("original", 0),
            ("original", 1),
            ("khaotic", 1),
            ("original", 365),
        ]);
        let date = |at: i64| day(at / 86_400);
        let board = super::super::Board::new(&cans, day(365), date);
        let year = last_year(&board.days, day(365));
        assert_eq!(year.keys().copied().collect::<Vec<_>>(), [day(1), day(365)]);
        assert_eq!(year.values().sum::<u32>(), board.past_year);
        assert_eq!(by_weekday(&year).iter().sum::<u32>(), board.past_year);
    }

    #[test]
    fn a_stack_is_measured_against_what_it_passed_and_what_is_next() {
        let short = stack(3);
        assert_eq!(short.over, None);
        // A door is two metres, so twelve cans reach it.
        assert_eq!(short.next, Some(("a door", 9)));
        assert_eq!(stack(11).next, Some(("a door", 1)));
        assert_eq!(stack(12).over, Some("a door"));
        let tall = stack(64);
        assert_eq!(tall.over, Some("a giraffe"));
        assert_eq!(tall.next, Some(("the Hollywood Sign", 18)));
        assert_eq!(stack(82).over, Some("the Hollywood Sign"));
        // Past the last of them there is nothing left to reach.
        assert_eq!(stack(60_000).next, None);
        assert!(LANDMARKS.is_sorted_by(|a, b| a.1 < b.1));
    }

    #[test]
    fn what_cans_add_up_to_reads_right_from_the_first_one_on() {
        assert!(adds_up_to(0).is_empty());
        let lines = |total| -> Vec<String> {
            let all = adds_up_to(total).into_iter();
            all.map(|comparison| comparison.line).collect()
        };
        assert_eq!(
            lines(1),
            [
                "17 cm stacked up",
                "11 more reach a door",
                "The caffeine of 2 espressos",
                "Fills 1% of a bathtub",
                "20 minutes of drinking",
                "0.25 € of German can deposit",
            ]
        );
        assert_eq!(
            lines(487),
            [
                "81.8 m, taller than the Leaning Tower of Pisa",
                "67 more reach the Statue of Liberty",
                "The caffeine of 1,236 espressos",
                "Fills 1.6 bathtubs",
                "About 162 hours of drinking",
                "121.75 € of German can deposit",
            ]
        );
        // What the figure is of is only said in full.
        let full = &adds_up_to(487)[1].full;
        assert_eq!(full, "Stacked up, 67 more reach the Statue of Liberty");
    }

    #[test]
    fn the_picks_are_what_you_drink_lately_then_what_shelves_have() {
        let now = 100 * 86_400;
        // Without a can of your own there is only what is popular, and never the catch-all.
        let popular = picks(&[], now, 40);
        assert!(popular.iter().all(|pick| pick.why == Why::Popular));
        assert_eq!(popular.len(), COMMON.len() - 1);
        assert_eq!(ids(&popular)[0], "original");

        // Many cans long ago count for less than a few of late.
        let mut cans = vec![("khaotic", 0); 6];
        cans.extend([
            ("ultra-white", 90),
            ("ultra-white", 95),
            ("ultra-white", 98),
        ]);
        cans.push(("bad-apple", 99));
        let picks_of = |cans: &[Can], wanted| picks(cans, now, wanted);
        let cans = drunk(&cans);
        let three = picks_of(&cans, 4);
        assert_eq!(
            ids(&three),
            ["ultra-white", "bad-apple", "khaotic", "original"]
        );
        assert_eq!(
            three.iter().map(|pick| pick.why).collect::<Vec<_>>(),
            [Why::Usual, Why::Last, Why::Yours, Why::Popular]
        );
        assert_eq!(three[2].count, 6);
    }

    #[test]
    fn the_last_can_is_always_among_the_picks() {
        let now = 100 * 86_400;
        let mut cans = Vec::new();
        for flavour in ["original", "ultra-white", "mango-loco", "khaotic"] {
            cans.extend([(flavour, 97), (flavour, 98), (flavour, 98)]);
        }
        cans.push(("the-doctor", 99));
        let offered = picks(&drunk(&cans), now, 3);
        assert_eq!(offered.len(), 3);
        assert_eq!(flavours()[offered[2].flavour].id, "the-doctor");
        assert_eq!(offered[2].why, Why::Last);
        assert_eq!(offered[0].why, Why::Usual);
    }

    #[test]
    fn totals_part_their_thousands() {
        assert_eq!(
            [0u32, 999, 1_000, 63_125, 1_234_567].map(thousands),
            ["0", "999", "1,000", "63,125", "1,234,567"]
        );
    }

    #[test]
    fn every_flavour_is_in_one_line() {
        let lines = lines();
        assert_eq!(lines[0].0, "Classic");
        assert_eq!(
            lines.iter().map(|(_, count)| count).sum::<usize>(),
            flavours().len()
        );
    }

    #[test]
    fn luck_is_measured_against_collections_of_the_same_size() {
        // Fifteen in a hundred cans are Rare or better.
        let even = luck(&[60, 25, 10, 4, 1]).unwrap();
        assert_eq!((even.hits, even.expected.round()), (15, 15.0));
        assert!((45..=55).contains(&even.ahead_of), "{even:?}");
        let lucky = luck(&[50, 25, 15, 8, 2]).unwrap();
        assert!(lucky.ahead_of >= 98, "{lucky:?}");
        let unlucky = luck(&[70, 25, 5, 0, 0]).unwrap();
        assert!(unlucky.ahead_of <= 2, "{unlucky:?}");
        // Ten cans without one: one in five collections does that, and it counts half.
        assert_eq!(luck(&[8, 2, 0, 0, 0]).unwrap().ahead_of, 10);
        // Too few to say, and so many that a plain power would come to nothing.
        assert_eq!(luck(&[9, 0, 0, 0, 0]), None);
        let many = luck(&[60_000, 25_000, 10_000, 4_000, 1_000]).unwrap();
        assert!((48..=52).contains(&many.ahead_of), "{many:?}");
    }
}
