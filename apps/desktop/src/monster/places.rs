//! The leaderboard: who is on it, their places in a ranking, who won the months before, and what
//! a can just added did to yours.

use flexspeak_api::monster::{Ranking, Standing, score};
use flexspeak_api::points::{Day, Month, MonthScore, Tally};

use super::{Can, Notice, Tracker, api};

/// Someone on the leaderboard, as the server counts them. Their cans aren't in the list; opening
/// their board fetches them (`Visit`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    /// Their account's id on the server.
    pub user: i64,
    pub name: String,
    /// The person signed in, among the rest.
    pub you: bool,
    /// Counted by the server from the cards it rolled.
    pub standing: Standing,
    /// Their points in each month they have any in, oldest first.
    pub months: Vec<MonthScore>,
}

impl From<api::LeaderboardRow> for Person {
    fn from(row: api::LeaderboardRow) -> Self {
        Self {
            user: row.user,
            name: row.name,
            you: row.you,
            standing: row.standing,
            months: row.months,
        }
    }
}

impl Person {
    /// What they come to in a ranking; `month` is the one that is ranked by month.
    pub fn score(&self, by: Ranking, month: Month) -> usize {
        score(self.standing, &self.months, by, month)
    }

    pub fn month(&self, month: Month) -> Option<&MonthScore> {
        self.months.iter().find(|one| one.month == month)
    }

    /// The months a ranking looks at.
    fn within(&self, by: Ranking, month: Month) -> impl Iterator<Item = &MonthScore> {
        self.months
            .iter()
            .filter(move |one| by != Ranking::Month || one.month == month)
    }

    /// The cans their points in a ranking are from.
    pub fn tally(&self, by: Ranking, month: Month) -> Tally {
        let mut cans = Tally::default();
        for one in self.within(by, month) {
            cans += one.cans;
        }
        cans
    }

    /// The rarest of those cans, and of these the newest.
    pub fn best(&self, by: Ranking, month: Month) -> Option<Can> {
        self.within(by, month)
            .map(|one| &one.best)
            .max_by_key(|can| (can.rarity, can.at, can.id))
            .cloned()
            .map(Can::from)
    }
}

/// Where a collection stands, counted as the server does.
pub fn standing(cans: &[Can]) -> Standing {
    Standing::count(cans.iter().map(|can| (can.flavour.as_str(), can.rarity)))
}

/// The people on the leaderboard, best first. The server sends them in this order already;
/// sorting again keeps a list fetched for another ranking right until the new one arrives. Ties
/// keep the order they come in, so a tie never shuffles. You are left out unless `listed`, so
/// Hide Me takes effect before the server answers. Others are there once they have a card: the
/// server lists every account, also one that only keeps settings.
pub fn ranked(people: &[Person], by: Ranking, month: Month, listed: bool) -> Vec<&Person> {
    let mut rows: Vec<&Person> = people
        .iter()
        .filter(|person| {
            if person.you {
                listed
            } else {
                person.standing.cards > 0
            }
        })
        .collect();
    rows.sort_by_key(|person| std::cmp::Reverse(person.score(by, month)));
    rows
}

/// Someone's place in a ranking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place<'a> {
    /// From 1; ties share one. `None` for someone who has nothing in it yet.
    pub place: Option<usize>,
    pub score: usize,
    pub person: &'a Person,
}

/// Everyone in the leaderboard with their place, best first.
pub fn places(people: &[Person], by: Ranking, month: Month, listed: bool) -> Vec<Place<'_>> {
    let mut places: Vec<Place> = Vec::new();
    for (position, person) in ranked(people, by, month, listed).into_iter().enumerate() {
        let score = person.score(by, month);
        let place = match places.last() {
            _ if score == 0 => None,
            Some(before) if before.score == score => before.place,
            _ => Some(position + 1),
        };
        places.push(Place {
            place,
            score,
            person,
        });
    }
    places
}

/// What lies between someone and the next place up, or the lead the first has. Nothing for
/// someone without a place, or alone on the board.
pub fn distance(places: &[Place], at: usize) -> Option<String> {
    let own = places.get(at)?;
    let place = own.place?;
    let apart = |more: usize, less: usize| super::facts::thousands((more - less) as u32);
    if place == 1 {
        let others = || places.iter().filter(|other| other.person != own.person);
        if others().any(|other| other.place == Some(1)) {
            return Some("Shares the lead".to_owned());
        }
        let second = others().find(|other| other.place.is_some())?;
        return Some(format!("{} ahead", apart(own.score, second.score)));
    }
    let above = places[..at]
        .iter()
        .rev()
        .find(|other| other.score > own.score)?;
    Some(format!(
        "{} behind {}",
        apart(above.score, own.score),
        above.person.name
    ))
}

/// A month that is over, and who had the most points in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Won<'a> {
    pub month: Month,
    /// More than one where they tied.
    pub winners: Vec<&'a Person>,
    pub points: usize,
    /// The best of the winner's cans that month.
    pub best: Can,
}

/// The months before `now` somebody has points in, the latest first.
pub fn won(people: &[Person], now: Month, listed: bool) -> Vec<Won<'_>> {
    let mut months: Vec<Month> = people
        .iter()
        .flat_map(|person| person.months.iter().map(|one| one.month))
        .filter(|month| *month < now)
        .collect();
    months.sort_unstable();
    months.dedup();
    let won = |month: Month| {
        let places = places(people, Ranking::Month, month, listed);
        let first = places.first().filter(|first| first.place.is_some())?;
        Some(Won {
            month,
            winners: places
                .iter()
                .take_while(|one| one.place == Some(1))
                .map(|one| one.person)
                .collect(),
            points: first.score,
            best: first.person.best(Ranking::Month, month)?,
        })
    };
    months.into_iter().rev().filter_map(won).collect()
}

/// What a can just added did for you on the leaderboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gain {
    /// The points it brought.
    pub points: u32,
    pub month: Month,
    /// Your place in its month since, once the server has counted it; none while you are hidden
    /// or alone.
    pub place: Option<usize>,
    /// The first of those it took you past.
    pub passed: Option<String>,
}

impl Tracker {
    /// What this can did for you on the leaderboard, while it is the one just added.
    pub fn gain(&self, can: &Can) -> Option<Gain> {
        let newest = self.cans.iter().map(|one| one.id).max();
        let added = matches!(self.notice, Some(Notice::Added(_))) && newest == Some(can.id);
        if !added || !self.online() {
            return None;
        }
        let (day, points) = (Day::of(can.at), can.rarity.points());
        let that_day = self.cans.iter().filter(|one| Day::of(one.at) == day);
        let with: u32 = that_day.map(|one| one.rarity.points()).sum();
        let mut gain = Gain {
            points,
            month: day.month,
            place: None,
            passed: None,
        };
        let places = places(&self.people, Ranking::Month, day.month, !self.hidden);
        // A list from before the can has another figure for its day.
        let own = places.iter().find(|one| {
            let days = one.person.month(day.month).map(|month| &month.days);
            one.person.you && days.and_then(|days| days.get(day.day as usize - 1)) == Some(&with)
        });
        if let Some(own) = own.filter(|_| places.iter().filter(|one| one.score > 0).count() > 1) {
            gain.place = own.place;
            let before = own.score - points as usize;
            gain.passed = places
                .iter()
                .find(|one| (before.max(1)..own.score).contains(&one.score))
                .map(|one| one.person.name.clone());
        }
        Some(gain)
    }
}

#[cfg(test)]
#[path = "places/tests.rs"]
mod tests;
