//! What the days with an entry say about a habit: runs of them and breaks between, the usual
//! weekday and the usual hours. Entries are counted by day; what they are doesn't matter here.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// Days in a row that have something in common: an entry on each of them, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl Run {
    pub fn days(self) -> u32 {
        ((self.to - self.from).num_days() + 1).max(0) as u32
    }
}

/// The first of the 365 days up to today.
pub fn year_start(today: NaiveDate) -> NaiveDate {
    today - Duration::days(364)
}

/// The days with an entry in the year up to today.
pub fn last_year(days: &BTreeMap<NaiveDate, u32>, today: NaiveDate) -> BTreeMap<NaiveDate, u32> {
    days.range(year_start(today)..=today)
        .map(|(day, entries)| (*day, *entries))
        .collect()
}

/// Every run of days with an entry, oldest first.
pub fn runs(days: &BTreeMap<NaiveDate, u32>) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for &day in days.keys() {
        match runs.last_mut() {
            Some(run) if day - run.to == Duration::days(1) => run.to = day,
            _ => runs.push(Run { from: day, to: day }),
        }
    }
    runs
}

/// The longest of these runs, and of equal ones the latest.
pub fn longest(runs: &[Run]) -> Option<Run> {
    runs.iter().copied().max_by_key(|run| run.days())
}

/// The run that is still alive: one that reached yesterday is, since today isn't over.
pub fn alive(runs: &[Run], today: NaiveDate) -> Option<Run> {
    runs.last()
        .copied()
        .filter(|run| today - run.to <= Duration::days(1))
}

/// The most days in a row without an entry, between the first and today, which isn't over.
pub fn longest_break(runs: &[Run], today: NaiveDate) -> Option<Run> {
    let after = runs.iter().skip(1).map(|run| run.from).chain([today]);
    let gaps: Vec<Run> = runs
        .iter()
        .zip(after)
        .map(|(run, next)| Run {
            from: run.to + Duration::days(1),
            to: next - Duration::days(1),
        })
        .filter(|gap| gap.days() > 0)
        .collect();
    longest(&gaps)
}

/// The day with the most entries and how many it had; of equal days the latest.
pub fn busiest(days: &BTreeMap<NaiveDate, u32>) -> Option<(NaiveDate, u32)> {
    days.iter()
        .map(|(day, entries)| (*day, *entries))
        .max_by_key(|(_, entries)| *entries)
}

/// How many entries fell on each day of the week, Monday first.
pub fn by_weekday(days: &BTreeMap<NaiveDate, u32>) -> [u32; 7] {
    let mut counts = [0; 7];
    for (day, entries) in days {
        counts[day.weekday().num_days_from_monday() as usize] += entries;
    }
    counts
}

/// The weekday most entries fall on, once one of them stands out.
pub fn usual_weekday(days: &BTreeMap<NaiveDate, u32>) -> Option<Weekday> {
    let counts = by_weekday(days);
    let most = *counts.iter().max()?;
    let mut ahead = (0..7u8).filter(|day| counts[usize::from(*day)] == most);
    let day = ahead.next().filter(|_| most > 1)?;
    ahead
        .next()
        .is_none()
        .then(|| Weekday::try_from(day).ok())
        .flatten()
}

/// How many hours `usual_hours` looks at together.
pub const USUAL_HOURS: u32 = 3;

/// The hour that starts the `USUAL_HOURS` most entries fall in, from each one's hour of the day.
/// `None` until there are enough of them to call anything usual.
pub fn usual_hours(hours: impl IntoIterator<Item = u32>) -> Option<u32> {
    let mut counts = [0u32; 24];
    for hour in hours {
        counts[hour as usize % 24] += 1;
    }
    if counts.iter().sum::<u32>() < 5 {
        return None;
    }
    let window = |start: u32| {
        (0..USUAL_HOURS)
            .map(|on| counts[((start + on) % 24) as usize])
            .sum::<u32>()
    };
    // Of equal windows, the one with its fullest hour in the middle.
    (0..24).max_by_key(|start| (window(*start), counts[((start + 1) % 24) as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(n: i64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 6, 1).unwrap() + Duration::days(n)
    }

    fn days(entries: &[(i64, u32)]) -> BTreeMap<NaiveDate, u32> {
        entries.iter().map(|(n, count)| (day(*n), *count)).collect()
    }

    #[test]
    fn runs_know_when_they_began_and_ended() {
        let runs = runs(&days(&[(0, 1), (1, 2), (2, 1), (5, 1), (8, 1), (9, 1)]));
        assert_eq!(runs.len(), 3);
        let longest = longest(&runs).unwrap();
        assert_eq!(
            (longest.from, longest.to, longest.days()),
            (day(0), day(2), 3)
        );
        // A run that reached yesterday is alive; one that ended the day before isn't.
        assert_eq!(alive(&runs, day(10)).unwrap().days(), 2);
        assert_eq!(alive(&runs, day(11)), None);
        // Two days off twice: the later of the two.
        let off = longest_break(&runs, day(10)).unwrap();
        assert_eq!((off.from, off.to), (day(6), day(7)));
        // The days since the last can count as well, but not today.
        assert_eq!(longest_break(&runs, day(14)).unwrap().days(), 4);
        assert_eq!(longest_break(&[], day(3)), None);
    }

    #[test]
    fn a_weekday_is_usual_only_when_it_stands_out() {
        // 1 June 2026 is a Monday.
        assert_eq!(
            usual_weekday(&days(&[(0, 2), (1, 1), (7, 1)])),
            Some(Weekday::Mon)
        );
        assert_eq!(usual_weekday(&days(&[(0, 2), (1, 2)])), None);
        assert_eq!(usual_weekday(&days(&[(0, 1)])), None);
        assert_eq!(usual_weekday(&BTreeMap::new()), None);
        assert_eq!(busiest(&days(&[(0, 2), (3, 2), (4, 1)])), Some((day(3), 2)));
    }

    #[test]
    fn the_usual_hours_are_the_three_with_the_most_entries() {
        assert_eq!(usual_hours([8, 9, 9, 10, 14, 15]), Some(8));
        // They run on past midnight.
        assert_eq!(usual_hours([23, 23, 0, 1, 1, 12]), Some(23));
        assert_eq!(usual_hours([9, 9, 9]), None);
    }
}
