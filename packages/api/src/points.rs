//! Points: what cans come to on the leaderboard, and the months they are counted in.
//!
//! Every can is worth points by its rarity ([`Rarity::points`]), however many there are in a day
//! and however often its card came before. Each month starts again at zero.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::AddAssign;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Can, monster::Rarity, usage::Day as Date};

impl Rarity {
    /// What a can of this rarity is worth.
    pub const fn points(self) -> u32 {
        match self {
            Self::Common => 100,
            Self::Uncommon => 250,
            Self::Rare => 500,
            Self::Mythic => 1_000,
            Self::Legendary => 2_500,
        }
    }
}

/// A month of the leaderboard. In JSON it is "2026-12".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Month {
    pub year: i32,
    /// From 1 for January.
    pub month: u32,
}

impl Month {
    /// The one a moment (Unix seconds) falls in.
    pub fn of(at: i64) -> Self {
        Day::of(at).month
    }

    pub fn next(self) -> Self {
        match self.month {
            12 => Self {
                year: self.year + 1,
                month: 1,
            },
            month => Self {
                month: month + 1,
                ..self
            },
        }
    }

    /// How many days it has.
    pub fn days(self) -> u32 {
        let next = self.next();
        let first = |month: Self| days_to(month.year, month.month, 1);
        (first(next) - first(self)) as u32
    }
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl FromStr for Month {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        text.split_once('-')
            .and_then(|(year, month)| Some((year.parse().ok()?, month.parse().ok()?)))
            .filter(|(_, month)| (1..=12).contains(month))
            .map(|(year, month)| Self { year, month })
            .ok_or_else(|| format!("{text:?} isn't a month, like 2026-12."))
    }
}

impl From<Month> for String {
    fn from(month: Month) -> Self {
        month.to_string()
    }
}

impl TryFrom<String> for Month {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

/// A day of the leaderboard. It is the same day for everybody, wherever they are: the one it is
/// in Central Europe, so that a month begins and ends at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub month: Month,
    /// From 1.
    pub day: u32,
}

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

impl Day {
    /// The one a moment (Unix seconds) falls on.
    pub fn of(at: i64) -> Self {
        let (year, ..) = date((at + HOUR).div_euclid(DAY));
        // Summer time runs from the last Sunday in March to that in October, 01:00 UTC each.
        let change = |month| last_sunday(year, month) * DAY + HOUR;
        let summer = (change(3)..change(10)).contains(&at);
        let ahead = if summer { 2 * HOUR } else { HOUR };
        let (year, month, day) = date((at + ahead).div_euclid(DAY));
        Self {
            month: Month { year, month },
            day,
        }
    }
}

/// The days from 1 January 1970 to a date, and the other way round: year, month and day.
fn days_to(year: i32, month: u32, day: u32) -> i64 {
    Date::from_date(year.into(), month.into(), day.into()).number()
}

fn date(days: i64) -> (i32, u32, u32) {
    let (year, month, day) = Date::numbered(days).date();
    (year as i32, month as u32, day as u32)
}

/// The last Sunday of a month with 31 days, in days since 1970, which began on a Thursday.
fn last_sunday(year: i32, month: u32) -> i64 {
    let last = days_to(year, month, 31);
    last - (last + 4).rem_euclid(7)
}

/// How many cans there are of each rarity, from Common up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tally(pub [u32; 5]);

impl Tally {
    pub fn points(self) -> u32 {
        self.parts().map(|(_, points)| points).sum()
    }

    /// The points each rarity brought, from Common up.
    pub fn parts(self) -> impl Iterator<Item = (Rarity, u32)> {
        Rarity::ALL
            .into_iter()
            .map(move |rarity| (rarity, self.0[rarity.index()] * rarity.points()))
    }
}

impl AddAssign for Tally {
    fn add_assign(&mut self, other: Self) {
        for (one, more) in self.0.iter_mut().zip(other.0) {
            *one += more;
        }
    }
}

/// Someone's month on the leaderboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthScore {
    pub month: Month,
    pub cans: Tally,
    /// The points of each day, from the 1st to the last day with any.
    pub days: Vec<u32>,
    /// The rarest of those cans, and of these the newest.
    pub best: Can,
}

/// The months of a collection, oldest first, without those that have no can.
pub fn months(cans: &[Can]) -> Vec<MonthScore> {
    let mut months: BTreeMap<Month, MonthScore> = BTreeMap::new();
    let rank = |can: &Can| (can.rarity, can.at, can.id);
    for can in cans {
        let Day { month, day } = Day::of(can.at);
        let score = months.entry(month).or_insert_with(|| MonthScore {
            month,
            cans: Tally::default(),
            days: Vec::new(),
            best: can.clone(),
        });
        score.cans.0[can.rarity.index()] += 1;
        let day = day as usize;
        if score.days.len() < day {
            score.days.resize(day, 0);
        }
        score.days[day - 1] += can.rarity.points();
        if rank(can) > rank(&score.best) {
            score.best = can.clone();
        }
    }
    months.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        let (month, day) = text.rsplit_once('-').unwrap();
        Day {
            month: month.parse().unwrap(),
            day: day.parse().unwrap(),
        }
    }

    fn can(id: i64, at: i64, rarity: Rarity) -> Can {
        Can {
            id,
            flavour: "original".into(),
            at,
            rarity,
            seed: 0,
            legacy: false,
        }
    }

    #[test]
    fn a_day_is_the_one_it_is_in_central_europe() {
        for (at, on) in [
            (0, "1970-01-01"),
            // 22:59:59 and 23:00 UTC, in winter.
            (1_798_757_999, "2026-12-31"),
            (1_798_758_000, "2027-01-01"),
            // 21:59:59 and 22:00 UTC, in summer.
            (1_782_856_799, "2026-06-30"),
            (1_782_856_800, "2026-07-01"),
            // The nights the clocks change: 23:00 UTC before, 22:00 after, and back.
            (1_774_738_799, "2026-03-28"),
            (1_774_738_800, "2026-03-29"),
            (1_774_821_599, "2026-03-29"),
            (1_774_821_600, "2026-03-30"),
            (1_792_879_200, "2026-10-25"),
            (1_792_969_199, "2026-10-25"),
            (1_792_969_200, "2026-10-26"),
            (1_709_161_200, "2024-02-29"),
        ] {
            assert_eq!(Day::of(at), day(on), "{at}");
        }
    }

    #[test]
    fn a_month_knows_its_length_and_travels_as_text() {
        let month = |text: &str| text.parse::<Month>().unwrap();
        for (text, days) in [
            ("2026-02", 28),
            ("2024-02", 29),
            ("2026-04", 30),
            ("2026-12", 31),
        ] {
            assert_eq!(month(text).days(), days, "{text}");
        }
        assert_eq!(month("2026-12").next(), month("2027-01"));
        assert!(month("2026-12") < month("2027-01"));
        let json = serde_json::to_string(&month("2026-03")).unwrap();
        assert_eq!(json, "\"2026-03\"");
        assert_eq!(
            serde_json::from_str::<Month>(&json).unwrap(),
            month("2026-03")
        );
        assert!("2026-13".parse::<Month>().is_err());
        assert!("march".parse::<Month>().is_err());
    }

    #[test]
    fn a_month_adds_up_every_can_and_starts_at_zero() {
        use Rarity::{Common, Legendary, Mythic, Rare};
        const NOON: i64 = 1_796_122_800; // 1 December 2026, 12:00.
        assert_eq!(Day::of(NOON), day("2026-12-01"));
        let cans = [
            can(1, NOON - DAY, Legendary),
            can(2, NOON, Common),
            can(3, NOON + HOUR, Common),
            can(4, NOON + 2 * HOUR, Rare),
            can(5, NOON + 3 * DAY, Mythic),
            can(6, NOON + 5 * DAY, Mythic),
        ];
        let months = months(&cans);
        assert_eq!(months.len(), 2);
        assert_eq!(months[0].month, "2026-11".parse().unwrap());
        assert_eq!(months[0].cans.points(), 2_500);
        let december = &months[1];
        assert_eq!(december.cans, Tally([2, 0, 1, 2, 0]));
        assert_eq!(december.days, [700, 0, 0, 1_000, 0, 1_000]);
        assert_eq!(
            december.cans.points(),
            december.days.iter().sum::<u32>(),
            "both ways of counting agree"
        );
        assert_eq!(december.best.id, 6, "the newer of two alike");
        assert!(super::months(&[]).is_empty());
    }
}
