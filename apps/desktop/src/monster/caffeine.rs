//! Caffeine: how much of it your cans leave in you over the day, and the levels beside names.

use std::collections::HashSet;
use std::time::Duration as StdDuration;

use anyhow::Result;
use flexspeak_api as api;

#[allow(unused_imports)]
use super::online::TEAMSPEAK_SOURCE;
use super::{Can, member_uid, server_uid};
use crate::trackers::level::Substance;

pub const CAFFEINE_MG_PER_CAN: u32 = 160;

/// How long a can takes to drink, for the caffeine estimate: most take 15 to 30 minutes.
pub const DRINKING_MINUTES: u32 = 20;

/// How long the body takes to clear half its caffeine, at `CAFFEINE_WEIGHT_KG`. Three to
/// seven hours in healthy adults; five is the usual middle.
pub const CAFFEINE_HALF_LIFE_HOURS: u32 = 5;

/// How fast the gut passes caffeine on to the blood, as a rate per hour: studies of caffeine
/// in drinks find about 3, which puts the top of the curve near an hour after the first sip.
const CAFFEINE_ABSORBED_PER_HOUR: f64 = 3.0;

/// The body weight the half-life is for, and the weights the page offers. Caffeine spreads
/// through a volume that grows with weight while the liver clears it only a little faster
/// (weight to the power 0.75, the usual scaling), so a heavier body holds it somewhat longer.
pub const CAFFEINE_WEIGHT_KG: u32 = 70;

pub const CAFFEINE_WEIGHT_RANGE: std::ops::RangeInclusive<u32> = 40..=150;

/// Under this much, sleep comes about as easily as without: a rough mark, since the studies
/// only agree that a few hundred milligrams at bedtime cost sleep and a few dozen don't.
pub const CAFFEINE_SLEEP_MG: u32 = 50;

/// What healthy adults can drink in a day without a safety concern, by the European Food Safety
/// Authority's opinion of 2015.
pub const CAFFEINE_DAY_MG: u32 = 400;

/// Past this a can has under a hundredth of its caffeine left, and is left out of the sum.
const CAFFEINE_REACH: i64 = api::CAFFEINE_REACH;

/// The level the low-caffeine notice starts at unless changed: half a can.
pub const CAFFEINE_LOW_MG: u32 = 80;

/// The levels the notice can be set to, and how far one press moves it.
pub const CAFFEINE_LOW_RANGE: std::ops::RangeInclusive<u32> = 20..=200;

pub const CAFFEINE_LOW_STEP: u32 = 10;

/// Under this a level reads as nothing, beside a name and on the chart.
pub const CAFFEINE_TRACE_MG: f32 = 1.0;

/// The half-life for a body of this weight, in hours: `CAFFEINE_HALF_LIFE_HOURS` without one.
pub fn caffeine_half_life_hours(weight_kg: Option<u32>) -> f64 {
    let kg = weight_kg.map_or(CAFFEINE_WEIGHT_KG, |kg| {
        kg.clamp(*CAFFEINE_WEIGHT_RANGE.start(), *CAFFEINE_WEIGHT_RANGE.end())
    });
    f64::from(CAFFEINE_HALF_LIFE_HOURS) * (f64::from(kg) / f64::from(CAFFEINE_WEIGHT_KG)).powf(0.25)
}

/// The caffeine in someone's body over time, estimated from when their cans were added.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Caffeine {
    /// When each can that still counts was opened, in Unix seconds.
    pub(super) opened: Vec<i64>,
    /// Their weight, where it is known: yours, if you gave it. No one else's ever is.
    weight_kg: Option<u32>,
}

impl Caffeine {
    /// The cans that still matter at `now`. A can dated after `now` (a clock that's off)
    /// counts as opened now.
    pub fn new(cans: &[Can], now: i64) -> Self {
        Self::from_opened(cans.iter().map(|can| can.at), now)
    }

    /// From the times alone, which is all the server tells about someone else.
    pub fn from_opened(opened: impl IntoIterator<Item = i64>, now: i64) -> Self {
        Self {
            opened: opened
                .into_iter()
                .filter(|at| *at > now - CAFFEINE_REACH)
                .map(|at| at.min(now))
                .collect(),
            weight_kg: None,
        }
    }

    /// The same cans in a body of this weight, which changes the half-life a little.
    pub fn weighing(mut self, weight_kg: Option<u32>) -> Self {
        self.weight_kg = weight_kg;
        self
    }

    /// The same cans and one more, opened at `at`: what a can about to be added would make.
    pub fn and_opened(mut self, at: i64) -> Self {
        self.opened.push(at);
        self
    }

    /// When each can that still counts was opened.
    #[allow(dead_code, reason = "the iPhone app draws its own curve from them")]
    pub fn opened(&self) -> &[i64] {
        &self.opened
    }

    /// How long this body takes to clear half its caffeine, in hours.
    pub fn half_life_hours(&self) -> f64 {
        caffeine_half_life_hours(self.weight_kg)
    }

    /// When the level next falls under `mg`, looking on from `from`; `None` if it is under it
    /// and stays there. A can still on its way up counts from its top.
    pub fn falls_below(&self, mg: f32, from: i64) -> Option<i64> {
        self.substance().falls_below(&self.opened, mg.into(), from)
    }

    /// Milligrams in the body at `at`, which may be ahead of now: no further cans are assumed.
    pub fn mg(&self, at: i64) -> f32 {
        self.substance().level(&self.opened, at) as f32
    }

    /// Caffeine as it comes in a can and as this body handles it: the level tops out near an
    /// hour after the first sip, at about 85% of the can.
    fn substance(&self) -> Substance {
        Substance {
            mg: f64::from(CAFFEINE_MG_PER_CAN),
            taken_over_minutes: DRINKING_MINUTES,
            absorbed_per_hour: CAFFEINE_ABSORBED_PER_HOUR,
            half_life_hours: self.half_life_hours(),
        }
    }
}

/// How often other people's cans are asked for again while they show.
pub const LEVELS_EVERY: StdDuration = StdDuration::from_secs(5 * 60);

/// How soon after a reason to (a new face, a card opened in the channel) they are asked for,
/// so a channel filling up is one request and the server has the new can by then.
pub const LEVELS_SOON: StdDuration = StdDuration::from_secs(4);

/// When the people around you on TeamSpeak drank their recent cans, as the collection server
/// tells it, for the caffeine beside their names. Kept by uid as a member row carries it.
#[derive(Debug, Default)]
pub struct Levels {
    opened: std::collections::HashMap<String, Vec<i64>>,
    /// Everyone asked about last time, so only a new face is a reason to ask early.
    asked: HashSet<String>,
    /// When to ask next, if something is waiting.
    due: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
    waiting: bool,
}

impl Levels {
    /// The request to send now, if one is due, for the uids of `members` (as member rows
    /// carry them). Call it with everyone in view: it asks soon after a new face or
    /// [`Levels::stale`], and every [`LEVELS_EVERY`] otherwise.
    pub fn request(
        &mut self,
        members: &[&str],
        now: std::time::Instant,
    ) -> Option<api::CaffeineQuery> {
        if self.waiting || members.is_empty() {
            return None;
        }
        if members.iter().any(|uid| !self.asked.contains(*uid)) {
            let soon = now + LEVELS_SOON;
            self.due = Some(self.due.map_or(soon, |due| due.min(soon)));
            self.asked
                .extend(members.iter().map(|uid| (*uid).to_owned()));
        }
        let every = self.last.map(|last| last + LEVELS_EVERY);
        let due = match (self.due, every) {
            (Some(due), Some(every)) => due.min(every),
            (Some(due), None) | (None, Some(due)) => due,
            (None, None) => now,
        };
        if now < due {
            return None;
        }
        let uids: Vec<String> = members
            .iter()
            .filter_map(|uid| server_uid(uid))
            .take(api::CAFFEINE_UIDS)
            .collect();
        if uids.is_empty() {
            return None;
        }
        self.asked = members.iter().map(|uid| (*uid).to_owned()).collect();
        self.due = None;
        self.last = Some(now);
        self.waiting = true;
        Some(api::CaffeineQuery { uids })
    }

    /// Someone may have just drunk a can: ask again soon.
    pub fn stale(&mut self, now: std::time::Instant) {
        self.due = Some(now + LEVELS_SOON);
    }

    /// The server's answer. A failure keeps what was known, and the next round asks again:
    /// a server from before this call answers 404 until it is updated, with the app running.
    pub fn answer(&mut self, result: Result<api::CaffeineLevels, api::Problem>) {
        self.waiting = false;
        match result {
            Ok(levels) => {
                self.opened = levels
                    .people
                    .into_iter()
                    .filter_map(|person| Some((member_uid(&person.uid)?, person.opened)))
                    .collect();
            }
            Err(problem) => tracing::debug!(
                target: "flexspeak::monster",
                error = %problem.error,
                "caffeine levels not fetched"
            ),
        }
    }

    /// Signed out, or the setting turned off: nothing is known and nothing shows.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The caffeine in the member with this uid, if the server told of their cans.
    pub fn of(&self, member_uid: &str, now: i64) -> Option<Caffeine> {
        let opened = self.opened.get(&member_uid.to_ascii_lowercase())?;
        Some(Caffeine::from_opened(opened.iter().copied(), now))
    }

    /// For previews: this member drank cans at these times.
    #[cfg_attr(not(any(test, feature = "tooling")), allow(dead_code))]
    pub fn set(&mut self, member_uid: &str, opened: Vec<i64>) {
        self.opened.insert(member_uid.to_ascii_lowercase(), opened);
    }
}

/// How a level reads beside a name and over the chart: whole milligrams.
pub fn caffeine_text(mg: f32) -> String {
    format!("{mg:.0} mg")
}
