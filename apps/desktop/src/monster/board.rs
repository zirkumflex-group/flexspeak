//! The figures of a collection: what the page shows of your cans and of somebody else's.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use flexspeak_api::monster::Flavour;

use super::caffeine::CAFFEINE_MG_PER_CAN;
use super::list::{flavour_or_other, flavours};
#[allow(unused_imports)]
use super::online::TEAMSPEAK_SOURCE;
use super::{Can, LITRES_PER_CAN, nutrition};
use crate::trackers::habit;

/// The flavours to offer, most drunk first, then the latest drunk, then in their usual order,
/// with how often each was drunk. A search keeps only the flavours whose name, or one of their
/// other names, holds it.
pub fn favourites(cans: &[Can], query: &str) -> Vec<(usize, u32)> {
    let mut counts = vec![(0u32, i64::MIN); flavours().len()];
    for can in cans {
        let entry = &mut counts[can.flavour_index()];
        entry.0 += 1;
        entry.1 = entry.1.max(can.at);
    }
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut order: Vec<usize> = (0..counts.len())
        .filter(|&index| flavours()[index].matches(&words))
        .collect();
    // Stable, so flavours never drunk keep the order they're listed in.
    order.sort_by_key(|&index| std::cmp::Reverse(counts[index]));
    order
        .into_iter()
        .map(|index| (index, counts[index].0))
        .collect()
}

/// Everything the profile board shows, worked out from the cans.
#[derive(Debug, PartialEq)]
pub struct Board {
    pub total: u32,
    pub flavours: u32,
    pub current_streak: u32,
    pub longest_streak: u32,
    pub best_day: u32,
    /// Cans in the 365 days up to today.
    pub past_year: u32,
    pub litres: f32,
    pub caffeine_g: f32,
    /// About how much sugar and energy the cans held, by `nutrition`.
    pub sugar_g: u32,
    pub kcal: u32,
    /// The most days in a row without a can, between the first can and today.
    pub longest_break: u32,
    pub days: BTreeMap<NaiveDate, u32>,
    /// Most-drunk first; ties by name.
    pub by_flavour: Vec<(&'static Flavour, u32)>,
    /// Indexed by `Rarity::index`.
    pub by_rarity: [u32; 5],
}

impl Board {
    pub fn new(cans: &[Can], today: NaiveDate, date_of: impl Fn(i64) -> NaiveDate) -> Self {
        let mut days = BTreeMap::new();
        let mut by_rarity = [0; 5];
        let mut flavours: BTreeMap<&str, u32> = BTreeMap::new();
        let mut seen = HashSet::new();
        let (mut sugar_g, mut kcal) = (0, 0);
        for can in cans {
            let (sugar, energy) = nutrition(can.flavour());
            sugar_g += sugar;
            kcal += energy;
            *days.entry(date_of(can.at)).or_insert(0) += 1;
            by_rarity[can.rarity().index()] += 1;
            *flavours.entry(can.flavour().id).or_insert(0) += 1;
            seen.insert(can.flavour().id);
        }
        let mut by_flavour: Vec<(&'static Flavour, u32)> = flavours
            .into_iter()
            .map(|(id, count)| (flavour_or_other(id), count))
            .collect();
        by_flavour.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(b.0.name)));
        let runs = habit::runs(&days);
        let days_of = |run: Option<habit::Run>| run.map_or(0, habit::Run::days);
        let total = cans.len() as u32;
        Self {
            total,
            flavours: seen.len() as u32,
            // As on a GitHub profile, a run that reached yesterday is still alive.
            current_streak: days_of(habit::alive(&runs, today)),
            longest_streak: days_of(habit::longest(&runs)),
            best_day: days.values().copied().max().unwrap_or(0),
            past_year: habit::last_year(&days, today).values().sum(),
            litres: total as f32 * LITRES_PER_CAN,
            caffeine_g: (total * CAFFEINE_MG_PER_CAN) as f32 / 1000.0,
            sugar_g,
            kcal,
            longest_break: days_of(habit::longest_break(&runs, today)),
            days,
            by_flavour,
            by_rarity,
        }
    }
}
