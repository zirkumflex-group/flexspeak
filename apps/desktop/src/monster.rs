//! The Monster can collection: pick the flavour you just drank, and it becomes a card.
//!
//! Each can's rarity is rolled once, when it's added, and saved with it, so nothing can reroll
//! it later. The roll mixes a random key kept in the database with the flavour, the time and
//! the can's number. The collection lives in `monster.sqlite` beside `settings.json`.
//!
//! With a collection server built in ([`built_in_server`]), the server keeps the collection and rolls the
//! cards instead, and the page needs an account; `online` decides what each answer changes.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration as StdDuration,
};

use crate::file_words;
use anyhow::{Context, Result, bail};
use chrono::{Duration, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

pub use flexspeak_api as api;
pub use flexspeak_api::monster::{
    CARDS, FLAVOURS, Flavour, Ranking, Rarity, Standing, draw, flavour_by_id, flavour_or_other,
    from_hash,
};
#[allow(unused_imports)] // The iPhone app has only its own identity.
pub use online::TEAMSPEAK_SOURCE;
pub use online::{Action, Answer, Effect, OWN_SOURCE, Visit, built_in_server};

// Named, so the iOS library, which takes this file in by path, finds them too.
#[path = "monster/clues.rs"]
pub mod clues;
#[path = "monster/facts.rs"]
pub mod facts;
#[path = "monster/online.rs"]
mod online;

/// How many more cards the collection shows at a time. Every card is several shader layers.
pub const PAGE: usize = 48;
/// A standard can, for the board's totals.
const LITRES_PER_CAN: f32 = 0.5;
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

/// The flavours on most shelves, which the Add panel offers before a search or Show All. Ids
/// from `FLAVOURS`; the catch-all is among them so there's always something to tap.
const COMMON: &[&str] = &[
    "original",
    "zero-sugar",
    "the-doctor",
    "ultra-white",
    "ultra-paradise",
    "ultra-fiesta",
    "ultra-watermelon",
    "ultra-rosa",
    "ultra-peachy-keen",
    "ultra-strawberry",
    "mango-loco",
    "pipeline-punch",
    "pacific-punch",
    "aussie-lemonade",
    "khaotic",
    "bad-apple",
    "other",
];

/// About how much sugar (g) and energy (kcal) a can of this flavour holds: what is typical
/// of its line in Europe, and by name where a flavour leaves its line's recipe. Original,
/// The Doctor, LH44, the zero-sugar cans, Ultra, Juice, Reserve and Rehab are from labels;
/// Java, Espresso, Lo-Carb, Import Light and the light Javas are estimates. Recipes differ
/// between countries and years, so it is shown as "about".
pub fn nutrition(flavour: &Flavour) -> (u32, u32) {
    match flavour.id {
        "zero-sugar" | "absolutely-zero" | "lando-norris" | "lewis-hamilton" | "mule" => (0, 10),
        "lo-carb" | "import-light" => (5, 45),
        "lh44" => (21, 95),
        "the-doctor" => (50, 220),
        "java-vanilla-light" | "java-lo-ball" => (15, 100),
        _ => match flavour.line {
            "Ultra" => (0, 10),
            "Juice" => (42, 180),
            "Reserve" => (30, 130),
            "Rehab" => (10, 50),
            "Java" => (35, 220),
            "Espresso" => (22, 150),
            _ => (55, 235),
        },
    }
}

/// Whether the flavour at this place in `FLAVOURS` is one of the common ones.
#[allow(dead_code, reason = "the iPhone app folds the others away by it")]
pub fn common(index: usize) -> bool {
    FLAVOURS
        .get(index)
        .is_some_and(|flavour| COMMON.contains(&flavour.id))
}

/// The half-life for a body of this weight, in hours: `CAFFEINE_HALF_LIFE_HOURS` without one.
pub fn caffeine_half_life_hours(weight_kg: Option<u32>) -> f64 {
    let kg = weight_kg.map_or(CAFFEINE_WEIGHT_KG, |kg| {
        kg.clamp(*CAFFEINE_WEIGHT_RANGE.start(), *CAFFEINE_WEIGHT_RANGE.end())
    });
    f64::from(CAFFEINE_HALF_LIFE_HOURS) * (f64::from(kg) / f64::from(CAFFEINE_WEIGHT_KG)).powf(0.25)
}

/// The caffeine one can leaves in the blood `seconds` after it was opened, in mg, clearing
/// at `leaving` a second. It reaches the gut at a steady rate while the can is drunk, the
/// gut passes it on at `CAFFEINE_ABSORBED_PER_HOUR`, and the body clears it by half-life all
/// the while: the level tops out near an hour after the first sip, at about 85% of the can.
fn caffeine_from_can(seconds: f64, leaving: f64) -> f64 {
    if seconds <= 0.0 {
        return 0.0;
    }
    let absorbing = CAFFEINE_ABSORBED_PER_HOUR / 3600.0;
    let drinking = f64::from(DRINKING_MINUTES) * 60.0;
    let rate = f64::from(CAFFEINE_MG_PER_CAN) / drinking;
    // In the gut and in the blood at the last sip, or now if the can isn't empty yet.
    let drunk_for = seconds.min(drinking);
    let (gone, taken) = ((-leaving * drunk_for).exp(), (-absorbing * drunk_for).exp());
    let gut = rate / absorbing * (1.0 - taken);
    let blood = rate * ((1.0 - gone) / leaving - (taken - gone) / (leaving - absorbing));
    // From there the gut only empties, into blood that only clears.
    let since = seconds - drunk_for;
    let (gone, taken) = ((-leaving * since).exp(), (-absorbing * since).exp());
    blood * gone + gut * absorbing / (absorbing - leaving) * (gone - taken)
}

/// The caffeine in someone's body over time, estimated from when their cans were added.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Caffeine {
    /// When each can that still counts was opened, in Unix seconds.
    opened: Vec<i64>,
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
    /// and stays there. A can still being drunk or taken up is on its way up, so the fall is
    /// looked for on the far side of the top the cans so far lead to.
    pub fn falls_below(&self, mg: f32, from: i64) -> Option<i64> {
        if mg <= 0.0 {
            return None;
        }
        let mg = f64::from(mg);
        let emptied = self
            .opened
            .iter()
            .map(|opened| opened + i64::from(DRINKING_MINUTES) * 60)
            .max()?;
        // Once the last can is empty the level has one top and falls from it for good. The
        // gut is as good as empty four hours on, so the top is within them.
        let (mut low, mut high) = (emptied, emptied + 4 * 3600);
        while high - low > 2 {
            let (a, b) = (low + (high - low) / 3, high - (high - low) / 3);
            if self.level(a) < self.level(b) {
                low = a;
            } else {
                high = b;
            }
        }
        let top = (low..=high).max_by(|a, b| self.level(*a).total_cmp(&self.level(*b)))?;
        let start = from.max(top);
        if self.level(start) < mg {
            return None;
        }
        // The first second under it, between a moment over it and one under it.
        let half_life = (self.half_life_hours() * 3600.0).ceil() as i64;
        let (mut over, mut under) = (start, start + half_life);
        while self.level(under) >= mg {
            (over, under) = (under, under + half_life);
        }
        while under - over > 1 {
            let middle = over + (under - over) / 2;
            if self.level(middle) >= mg {
                over = middle;
            } else {
                under = middle;
            }
        }
        Some(under)
    }

    /// Milligrams in the body at `at`, which may be ahead of now: no further cans are assumed.
    pub fn mg(&self, at: i64) -> f32 {
        self.level(at) as f32
    }

    fn level(&self, at: i64) -> f64 {
        let leaving = std::f64::consts::LN_2 / (self.half_life_hours() * 3600.0);
        self.opened
            .iter()
            .map(|opened| caffeine_from_can((at - opened) as f64, leaving))
            .sum()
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

/// A member row's uid (hex) as the collection server writes it (base64).
pub(crate) fn server_uid(member: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if member.is_empty() || !member.len().is_multiple_of(2) || !member.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..member.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&member[at..at + 2], 16).ok())
        .collect();
    Some(STANDARD.encode(bytes?))
}

/// The other way round.
pub(crate) fn member_uid(server: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD
        .decode(server)
        .ok()
        .map(|bytes| crate::client::uid_key(&bytes))
}

/// How a level reads beside a name and over the chart: whole milligrams.
pub fn caffeine_text(mg: f32) -> String {
    format!("{mg:.0} mg")
}

/// The luck of a can saved by the scanning version, from its barcode and printed codes, so
/// those cards keep the rarity they were opened with.
fn legacy_roll(barcode: &str, code: &str, copy: u32) -> (Rarity, u16) {
    let mut identity = if barcode.is_empty() {
        code.to_owned()
    } else {
        format!("{barcode}-{code}")
    };
    if copy > 0 {
        identity.push_str(&format!("-{}", copy + 1));
    }
    from_hash(&Sha256::digest(format!("flexspeak-monster-v1:{identity}")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Can {
    /// Its number in the collection, from 1, and never reused.
    pub id: i64,
    /// A `Flavour::id`.
    pub flavour: String,
    /// When it was drunk, in Unix seconds.
    pub at: i64,
    pub rarity: Rarity,
    /// Varies the card's art between cans of a flavour.
    pub seed: u16,
}

impl From<api::Can> for Can {
    /// A can as the server keeps it. A legacy can, uploaded from a computer, shows like any other.
    fn from(can: api::Can) -> Self {
        Self {
            id: can.id,
            flavour: can.flavour,
            at: can.at,
            rarity: can.rarity,
            seed: can.seed,
        }
    }
}

impl Can {
    /// What tells this can from every other in the collection.
    pub fn identity(&self) -> String {
        format!("can-{}", self.id)
    }

    /// How the card names the can.
    pub fn number(&self) -> String {
        format!("#{}", self.id)
    }

    pub fn rarity(&self) -> Rarity {
        self.rarity
    }

    pub fn seed(&self) -> u16 {
        self.seed
    }

    pub fn flavour(&self) -> &'static Flavour {
        flavour_or_other(&self.flavour)
    }

    /// The can as its channel hears about it.
    pub fn unboxed(&self) -> Unboxed {
        Unboxed {
            rarity: self.rarity,
            flavour: self.flavour().name.to_owned(),
            number: u32::try_from(self.id).unwrap_or(0),
        }
    }

    /// The flavour's place in `FLAVOURS`, which the shaders read.
    pub fn flavour_index(&self) -> usize {
        flavour_by_id(&self.flavour).map_or(FLAVOURS.len() - 1, |(index, _)| index)
    }
}

pub fn path(settings: &Path) -> PathBuf {
    settings.with_file_name("monster.sqlite")
}

/// 1 was the scanning version, which kept barcodes and printed codes.
const SCHEMA_VERSION: i64 = 2;

/// What went wrong with the collection's file, whichever part of it was being read.
const UNREADABLE: &str = "Can't read monster.sqlite";

fn open_database(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("Can't create the folder for monster.sqlite")?;
    }
    let connection = Connection::open(path).context("Can't open monster.sqlite")?;
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .context(UNREADABLE)?;
    if version > SCHEMA_VERSION {
        bail!("monster.sqlite was made by a newer Flexspeak");
    }
    let transaction = connection.unchecked_transaction().context(UNREADABLE)?;
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS drinks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 flavour TEXT NOT NULL,
                 at INTEGER NOT NULL,
                 rarity INTEGER NOT NULL,
                 seed INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value BLOB NOT NULL
             );",
        )
        .context(UNREADABLE)?;
    if version == 1 {
        migrate_scanned(&transaction).context(UNREADABLE)?;
    }
    (transaction.execute_batch("PRAGMA user_version = 2;")).context(UNREADABLE)?;
    transaction.commit().context(UNREADABLE)?;
    Ok(connection)
}

/// Moves the scanning version's cans across with the rarity they were opened with. Its tables
/// stay behind, renamed, as a backup.
fn migrate_scanned(connection: &Connection) -> Result<()> {
    let old: Vec<(String, String, u32, String, i64)> = connection
        .prepare("SELECT barcode, code, copy, flavour, at FROM cans ORDER BY id")?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (barcode, code, copy, flavour, at) in old {
        let (rarity, seed) = legacy_roll(&barcode, &code, copy);
        connection.execute(
            "INSERT INTO drinks (flavour, at, rarity, seed) VALUES (?1, ?2, ?3, ?4)",
            params![flavour, at, rarity.index() as i64, seed],
        )?;
    }
    connection.execute_batch(
        "ALTER TABLE cans RENAME TO scanned_cans;
         ALTER TABLE barcodes RENAME TO scanned_barcodes;",
    )?;
    Ok(())
}

/// A card someone opened, as their channel hears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unboxed {
    pub rarity: Rarity,
    pub flavour: String,
    pub number: u32,
}

/// What opening a card says in the channel. Plain text, so TeamSpeak's own clients read it
/// too; Flexspeak turns it back into a card with [`Unboxed::parse`].
const ANNOUNCE: &str = "\u{1F96B} opened ";

impl Unboxed {
    /// Mythic and Legendary: the row of the person who opened one glows longer, and pulses.
    pub fn rare(&self) -> bool {
        self.rarity >= Rarity::Mythic
    }

    pub fn announcement(&self) -> String {
        let article = if self.rarity == Rarity::Uncommon {
            "an"
        } else {
            "a"
        };
        format!(
            "{ANNOUNCE}{article} {} {} (#{})",
            self.rarity.name(),
            self.flavour,
            self.number
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(ANNOUNCE)?;
        let rest = rest
            .strip_prefix("an ")
            .or_else(|| rest.strip_prefix("a "))?;
        let (name, rest) = rest.split_once(' ')?;
        let rarity = Rarity::ALL
            .into_iter()
            .find(|rarity| rarity.name() == name)?;
        let (flavour, number) = rest.strip_suffix(')')?.rsplit_once(" (#")?;
        Some(Self {
            rarity,
            flavour: flavour.to_owned(),
            number: number.parse().ok()?,
        })
    }
}

/// Someone's row lit by the card they just opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lit {
    pub card: Unboxed,
    pub at: std::time::Instant,
}

/// How often a lit row's pulse changes.
pub const PULSE: StdDuration = StdDuration::from_millis(600);

impl Lit {
    pub fn new(card: Unboxed) -> Self {
        Self {
            card,
            at: std::time::Instant::now(),
        }
    }

    /// How long the row stays lit; the rarer cards a little longer.
    fn life(&self) -> StdDuration {
        StdDuration::from_secs(if self.card.rare() { 10 } else { 7 })
    }

    /// How strongly the row glows `elapsed` after the card was opened, or `None` once it's
    /// over. Mythic and Legendary pulse; every card fades out over its last second.
    pub fn glow(&self, elapsed: StdDuration) -> Option<f32> {
        let life = self.life();
        if elapsed >= life {
            return None;
        }
        if elapsed + StdDuration::from_secs(1) >= life {
            return Some(0.0);
        }
        let beat = elapsed.as_millis() / PULSE.as_millis();
        Some(if self.card.rare() && beat % 2 == 1 {
            0.45
        } else {
            1.0
        })
    }
}

/// Whether a uid the collection server lists (base64, as TeamSpeak writes it) is the one a
/// member row carries (hex of the same bytes).
pub fn same_uid(linked: &str, member: &str) -> bool {
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD.decode(linked).is_ok_and(|bytes| {
        !member.is_empty() && crate::client::uid_key(&bytes).eq_ignore_ascii_case(member)
    })
}

/// The collection's secret roll key, made the first time it's needed.
fn roll_key(connection: &Connection) -> Result<[u8; 32]> {
    let saved: Option<Vec<u8>> = connection
        .query_row("SELECT value FROM meta WHERE key = 'roll_key'", [], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(key) = saved.and_then(|saved| <[u8; 32]>::try_from(saved).ok()) {
        return Ok(key);
    }
    let key = new_key()?;
    connection.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('roll_key', ?1)",
        params![key.to_vec()],
    )?;
    Ok(key)
}

fn new_key() -> Result<[u8; 32]> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|error| {
        tracing::warn!(%error, "no random numbers");
        anyhow::anyhow!("Can't draw a card")
    })?;
    Ok(key)
}

/// The cans in `monster.sqlite`, or none if there's no such file.
fn read_local(path: &Path) -> Result<Vec<Can>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    read_collection(&open_database(path)?)
}

fn read_collection(connection: &Connection) -> Result<Vec<Can>> {
    let mut statement =
        connection.prepare("SELECT id, flavour, at, rarity, seed FROM drinks ORDER BY id")?;
    let cans = statement
        .query_map([], |row| {
            let rarity: i64 = row.get(3)?;
            Ok(Can {
                id: row.get(0)?,
                flavour: row.get(1)?,
                at: row.get(2)?,
                rarity: usize::try_from(rarity)
                    .ok()
                    .and_then(|rarity| Rarity::ALL.get(rarity).copied())
                    .unwrap_or(Rarity::Common),
                seed: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(cans)
}

/// The flavours to offer, most drunk first, then the latest drunk, then in their usual order,
/// with how often each was drunk. A search keeps only the flavours whose name, or one of their
/// other names, holds it.
pub fn favourites(cans: &[Can], query: &str) -> Vec<(usize, u32)> {
    let mut counts = vec![(0u32, i64::MIN); FLAVOURS.len()];
    for can in cans {
        let entry = &mut counts[can.flavour_index()];
        entry.0 += 1;
        entry.1 = entry.1.max(can.at);
    }
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut order: Vec<usize> = (0..FLAVOURS.len())
        .filter(|&index| FLAVOURS[index].matches(&words))
        .collect();
    // Stable, so flavours never drunk keep the order they're listed in.
    order.sort_by_key(|&index| std::cmp::Reverse(counts[index]));
    order
        .into_iter()
        .map(|index| (index, counts[index].0))
        .collect()
}

/// The part of the page on show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Overview,
    /// Every flavour, found or not.
    Flavours,
    /// One flavour's page, by its place in `FLAVOURS`.
    Flavour(usize),
    /// Everyone who shows on the leaderboard.
    Leaderboard,
    /// Someone's board, by their account's id on the server.
    Person(i64),
}

impl Section {
    /// Where Back goes; `None` leaves the page.
    pub fn parent(self) -> Option<Self> {
        match self {
            Self::Overview => None,
            Self::Flavours => Some(Self::Overview),
            Self::Flavour(_) => Some(Self::Flavours),
            Self::Leaderboard => Some(Self::Overview),
            Self::Person(_) => Some(Self::Leaderboard),
        }
    }
}

/// Someone on the leaderboard, as the server ranks them. Their cans aren't in the list; opening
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
}

impl From<api::LeaderboardRow> for Person {
    fn from(row: api::LeaderboardRow) -> Self {
        Self {
            user: row.user,
            name: row.name,
            you: row.you,
            standing: row.standing,
        }
    }
}

/// Where a collection stands on the leaderboard.
pub fn standing(cans: &[Can]) -> Standing {
    Standing::count(cans.iter().map(|can| (can.flavour.as_str(), can.rarity)))
}

/// The people on the leaderboard, best first. The server sends them in this order already;
/// sorting again keeps a list fetched for another ranking right until the new one arrives. Ties
/// keep the order they come in, so a tie never shuffles. You are left out unless `listed`, so
/// Hide Me takes effect before the server answers. Others are there once they have a card: the
/// server lists every account, also one that only keeps settings.
pub fn ranked(people: &[Person], ranking: Ranking, listed: bool) -> Vec<&Person> {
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
    rows.sort_by_key(|person| std::cmp::Reverse(person.standing.score(ranking)));
    rows
}

/// The rarest of these cans, and of those the newest.
pub fn best(cans: &[Can]) -> Option<&Can> {
    cans.iter().max_by_key(|can| can.rarity())
}

/// One beat of a can being opened. The can walks out of the dark by itself and tells what it is
/// clue by clue (`clues`), opens, and what was in it forms the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Beat {
    /// The can stands in the dark without its print and comes closer, a step at each hoop.
    Clues,
    /// It holds still. The first of its card has a drop fall on its lid.
    Hush,
    /// It opens and shows its print, and its drink rises and gathers into the shape of the card.
    Burst,
    /// The drink runs off the card, which shows what it is, with its rarity in liquid letters.
    Card,
}

/// Everything below is in milliseconds, for a Common to a Legendary. `STILL_MS` is how long
/// after its last hoop a can holds still: before one more would have come, so nobody is kept
/// hoping for it.
const STILL_MS: u32 = 280;
const HUSH_MS: [u32; 5] = [230, 440, 480, 540, 640];
/// How long after the mouth gives the drink starts to gather, and how long it takes to form the
/// card from then on.
const GATHER_MS: [u32; 5] = [250, 520, 580, 660, 760];
const FORM_MS: [u32; 5] = [250, 560, 560, 600, 620];
const CARD_MS: [u32; 5] = [1200, 2500, 2500, 2600, 2850];
/// How long before the card is over its letters let go and run down.
pub const DRIP_MS: u32 = 550;

/// How long after the mouth gives the drink starts to gather.
pub fn gather_ms(rarity: Rarity) -> u32 {
    GATHER_MS[rarity.index()]
}

impl Beat {
    pub const ALL: [Self; 4] = [Self::Clues, Self::Hush, Self::Burst, Self::Card];

    /// Whether the card shows what it is.
    pub fn face_up(self) -> bool {
        self >= Self::Card
    }

    /// The beat after this one; `None` once the card is open.
    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self as usize + 1).copied()
    }

    /// How long this beat of a card of `rarity` lasts, in milliseconds.
    pub fn millis(self, rarity: Rarity) -> u32 {
        let n = rarity.index();
        match self {
            Self::Clues => clues::hoops(rarity)[n] + STILL_MS,
            Self::Hush => HUSH_MS[n],
            Self::Burst => GATHER_MS[n] + FORM_MS[n],
            Self::Card => CARD_MS[n],
        }
    }

    /// How long after the opening began this beat begins, in milliseconds.
    pub fn begins(self, rarity: Rarity) -> u32 {
        Self::ALL
            .into_iter()
            .filter(|beat| *beat < self)
            .map(|beat| beat.millis(rarity))
            .sum()
    }
}

/// A card being opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Reveal {
    pub id: u64,
    pub identity: String,
    pub rarity: Rarity,
    /// It has been opened before and is only shown once more, so there is nothing to give away.
    pub again: bool,
    /// Its flavour's place in `FLAVOURS`, and whether it was the first of its card.
    pub flavour: usize,
    pub first: bool,
    pub beat: Beat,
    /// When the beat ends on the window's clock, in seconds; `None` until that clock has seen
    /// it begin.
    due: Option<f64>,
}

impl Reveal {
    /// One at its start, for a test.
    #[cfg(test)]
    pub fn of(flavour: &str, rarity: Rarity, first: bool) -> Self {
        Self {
            id: 1,
            identity: "can-1".into(),
            rarity,
            again: false,
            flavour: flavour_by_id(flavour).expect("a flavour").0,
            first,
            beat: Beat::Clues,
            due: None,
        }
    }

    /// How far the opening is at `clock` on the window's clock, in seconds from its start as it
    /// runs when nobody skips.
    pub fn at(&self, clock: f64) -> f32 {
        let begins = f64::from(self.beat.begins(self.rarity)) / 1000.0;
        let lasts = f64::from(self.beat.millis(self.rarity)) / 1000.0;
        let into = self.due.map_or(0.0, |due| clock - (due - lasts));
        (begins + into.clamp(0.0, lasts)) as f32
    }
}

/// What the last try at adding a can came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Added(Rarity),
    Failed(String),
}

/// A step of signing in to the collection server, shown in the page's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Email,
    /// The code sent to `email`. `wrong` after one that didn't match, with how many more tries
    /// the server allows it; `resent` once a new code was asked for.
    Code {
        email: String,
        wrong: bool,
        tries_left: Option<u32>,
        resent: bool,
    },
    /// The passkey page for `ticket`, for what `step` says. `waiting` while the page is open in
    /// the browser and the app asks the server whether it's done.
    Passkey {
        ticket: String,
        step: PasskeyStep,
        waiting: bool,
    },
    /// Picking the username others see: while signing in to an account that has none yet, or
    /// `asked` for from the account later.
    Name {
        asked: bool,
    },
    /// The TeamSpeak identities found on this computer, offered for linking.
    Identity(Vec<FoundIdentity>),
}

/// What the passkey page is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasskeyStep {
    /// After the code, for an account without a passkey: make one.
    Create,
    /// After the code, for an account that has one: use it. The page can still make a new one,
    /// for someone who lost theirs.
    Confirm,
    /// From the Email step: sign in with a passkey made before, and no code.
    SignIn,
}

/// A TeamSpeak identity on this computer: Flexspeak's own, or one brought over from TeamSpeak.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundIdentity {
    /// The app it was found in.
    pub source: &'static str,
    /// The nickname it was last used with, if known.
    pub name: String,
    pub uid: String,
    pub linked: bool,
    /// Whether this computer has it. Another one of the account's may have linked it.
    pub here: bool,
}

impl Gate {
    /// Its place among the five steps.
    pub fn step(&self) -> usize {
        match self {
            Self::Email => 0,
            Self::Code { .. } => 1,
            Self::Passkey { .. } => 2,
            Self::Name { .. } => 3,
            Self::Identity(_) => 4,
        }
    }
}

/// The page's state. Empty until the page first opens.
#[derive(Debug, Default)]
pub struct Tracker {
    /// The collection server's address, from Settings; `None` keeps the collection in
    /// `monster.sqlite` on this computer, with no account and no leaderboard.
    pub server: Option<String>,
    /// The session while signed in to the server.
    pub session: Option<String>,
    /// Whether the session kept from the last launch was read yet.
    pub session_read: bool,
    /// Whether this computer kept a collection or a session from earlier: the page is then
    /// likely to open, and its card shaders are built before it does.
    pub used_before: bool,
    /// The account signed in, as the server last described it.
    pub me: Option<api::Me>,
    /// The sign-in step in the page's place; `None` once signed in, and without a server.
    pub gate: Option<Gate>,
    /// The Identity step came with this sign-in and nobody has linked anything on it yet: if
    /// every identity found is linked already, it goes by itself.
    identity_untouched: bool,
    /// A sign-in request is out, so its buttons wait for the answer.
    pub busy: bool,
    /// Why the last sign-in request failed, in the server's words.
    pub gate_problem: Option<String>,
    /// Which passkey poll is the current one; Cancel moves it on, so a late answer is dropped.
    poll: u64,
    /// The identities on this computer, offered at the last sign-in step.
    pub found: Vec<FoundIdentity>,
    /// The account is being deleted, so its button waits for the answer.
    pub deleting: bool,
    /// A deletion got no answer, so the account may be gone: a session that has ended says so.
    delete_unanswered: bool,
    /// The account was deleted. `main` takes this, and clears away what this computer kept of
    /// it.
    pub deleted: bool,
    /// Why the account couldn't be deleted, in the server's words.
    pub account_problem: Option<String>,
    /// Link All goes on to the next one when one is linked.
    linking_all: bool,
    /// The uid of the one being linked or unlinked while `busy`, and those the server refused
    /// since Link All was pressed.
    pub linking: String,
    refused: Vec<String>,
    /// The Identity step was opened from the page, not by signing in.
    pub identities_asked: bool,
    /// The cans `monster.sqlite` holds, offered to the server once after signing in.
    pub local: Vec<Can>,
    local_read: bool,
    /// They are on their way to the account.
    importing: bool,
    /// An account has all of them. `main` takes this, and puts the file away.
    pub local_done: bool,
    /// The collection is on its way from the server.
    pub loading: bool,
    /// The server has said what the collection is. Until it has, one without cans isn't known
    /// to be empty.
    cans_known: bool,
    /// A new can is on its way to the server; taps wait for it.
    pub adding: bool,
    /// The cans sent that the server hasn't answered for, one of a flavour at most, the one sent
    /// last at the end.
    unanswered: Vec<online::Unanswered>,
    /// The selected can was just added. The app takes this, and opens its card.
    pub fresh: bool,
    /// The first can added since the collection was last asked for, by its number: an answer
    /// already on its way then doesn't have it.
    added_since: Option<i64>,
    /// Everyone on the leaderboard, the person signed in among them.
    pub people: Vec<Person>,
    /// The leaderboard is on its way.
    pub people_loading: bool,
    /// Why the leaderboard, or hiding from it, failed.
    pub people_problem: Option<String>,
    /// The board of someone opened from the leaderboard.
    pub visit: Option<Visit>,
    pub ranking: Ranking,
    /// Whether the person signed in shows on the leaderboard, and can be opened by others.
    pub hidden: bool,
    /// Oldest first.
    pub cans: Vec<Can>,
    /// What the flavour search holds.
    pub query: String,
    /// The flavour picked to add, waiting for a yes: a can, once added, stays.
    pub confirming: Option<usize>,
    /// The card being opened, while one is.
    pub reveal: Option<Reveal>,
    reveals: u64,
    pub notice: Option<Notice>,
    /// The card shown large; the newest if none was picked.
    pub selected: Option<String>,
    /// How many of the newest cards a grid shows.
    pub shown: usize,
    pub section: Section,
    /// Why the file couldn't be read. Saving is refused, so the file isn't overwritten.
    pub load_error: Option<String>,
    /// `None` until the page opens, and if the database couldn't be read.
    db: Option<Connection>,
    /// The roll key; made in memory when there's no database, as in previews.
    key: Option<[u8; 32]>,
    /// The cans were asked for at launch, not by the page: a failure stays quiet, and the
    /// page asks again when it opens.
    warming: bool,
    /// What the page asked of the server, for tests, which run nothing.
    #[cfg(test)]
    pub sent: Vec<Effect>,
}

impl Tracker {
    /// Reads the collection the first time the page opens. With a server, only reads the cans
    /// kept on this computer, to offer them to it once; the file isn't created or written.
    pub fn open(&mut self, settings: Option<&Path>) {
        self.shown = self.shown.max(PAGE);
        self.section = Section::Overview;
        self.read(settings);
    }

    /// What `open` reads, without showing the page: at launch, so the caffeine from your
    /// cans is known before it is ever opened.
    pub fn read(&mut self, settings: Option<&Path>) {
        if self.server.is_some() {
            if !self.local_read
                && let Some(settings) = settings
            {
                self.local_read = true;
                self.local = read_local(&path(settings)).unwrap_or_else(|error| {
                    tracing::warn!("The cans on this computer can't be offered: {error:#}");
                    Vec::new()
                });
            }
            return;
        }
        if self.db.is_some() {
            return;
        }
        let Some(settings) = settings else {
            return;
        };
        let opened = open_database(&path(settings)).and_then(|connection| {
            let key = roll_key(&connection).context(UNREADABLE)?;
            let cans = read_collection(&connection).context(UNREADABLE)?;
            Ok((connection, key, cans))
        });
        match opened {
            Ok((connection, key, cans)) => {
                self.cans = cans;
                self.key = Some(key);
                self.db = Some(connection);
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(file_words::sentence(&error)),
        }
    }

    /// Records a can of this flavour, drunk at `at` (Unix seconds), and rolls its card.
    pub fn add(&mut self, flavour: usize, at: i64) {
        if self.load_error.is_some() {
            return;
        }
        let Some(flavour) = FLAVOURS.get(flavour) else {
            return;
        };
        let key = match self.key {
            Some(key) => key,
            None => match new_key() {
                Ok(key) => *self.key.insert(key),
                Err(error) => {
                    self.notice = Some(Notice::Failed(file_words::sentence(&error)));
                    return;
                }
            },
        };
        let number = self.cans.last().map_or(1, |can| can.id + 1);
        let (rarity, seed) = draw(&key, flavour.id, at, number);
        let mut can = Can {
            id: number,
            flavour: flavour.id.to_owned(),
            at,
            rarity,
            seed,
        };
        match self.record(&can) {
            Ok(Some(id)) => can.id = id,
            Ok(None) => {}
            Err(error) => {
                self.notice = Some(Notice::Failed(file_words::sentence(&error)));
                return;
            }
        }
        self.selected = Some(can.identity());
        self.cans.push(can);
        self.notice = Some(Notice::Added(rarity));
    }

    /// Saves a can; returns the number the database gave it.
    fn record(&self, can: &Can) -> Result<Option<i64>> {
        let Some(db) = &self.db else {
            return Ok(None);
        };
        db.execute(
            "INSERT INTO drinks (flavour, at, rarity, seed) VALUES (?1, ?2, ?3, ?4)",
            params![can.flavour, can.at, can.rarity.index() as i64, can.seed],
        )
        .context("Can't save monster.sqlite")?;
        Ok(Some(db.last_insert_rowid()))
    }

    /// Whether the signed-in account has this TeamSpeak identity (a member row's uid) linked.
    pub fn linked(&self, member_uid: &str) -> bool {
        self.me.as_ref().is_some_and(|me| {
            me.identities
                .iter()
                .any(|identity| same_uid(&identity.uid, member_uid))
        })
    }

    /// Whether the account has the identity with this public key linked, and `member_uid` is
    /// that identity's row. A TeamSpeak 3 server shows a row by the SHA-1 of the key, as the
    /// account keeps it; a TeamSpeak 6 server by its SHA-256.
    pub fn linked_key(&self, key: &tsproto_types::crypto::EccKeyPubP256, member_uid: &str) -> bool {
        use sha2::Digest;
        let ts3 = key.get_uid();
        let ts6 = crate::client::uid_key(&sha2::Sha256::digest(key.to_ts().as_bytes()));
        let linked = self
            .me
            .as_ref()
            .is_some_and(|me| me.identities.iter().any(|identity| identity.uid == ts3));
        linked && (same_uid(&ts3, member_uid) || ts6.eq_ignore_ascii_case(member_uid))
    }

    /// Whether no can before this one was the same card.
    pub fn first_of_card(&self, can: &Can) -> bool {
        let same = |other: &Can| other.flavour == can.flavour && other.rarity == can.rarity;
        !self
            .cans
            .iter()
            .any(|other| other.id < can.id && same(other))
    }

    /// Starts opening a saved card. `again` is for one you have seen already.
    pub fn start_reveal(&mut self, identity: String, again: bool) -> Option<&Reveal> {
        let can = self.cans.iter().find(|can| can.identity() == identity)?;
        let (rarity, flavour) = (can.rarity(), can.flavour_index());
        let first = self.first_of_card(can);
        self.reveals += 1;
        self.selected = Some(identity.clone());
        Some(self.reveal.insert(Reveal {
            id: self.reveals,
            identity,
            rarity,
            again,
            flavour,
            first,
            beat: Beat::Clues,
            due: None,
        }))
    }

    /// When the card being opened moves on to its next beat, on the window's clock. The first
    /// call after a beat begins starts its time.
    pub fn reveal_due(&mut self, clock: f64) -> Option<f64> {
        let reveal = self.reveal.as_mut()?;
        let lasts = f64::from(reveal.beat.millis(reveal.rarity)) / 1000.0;
        Some(*reveal.due.get_or_insert(clock + lasts))
    }

    /// Has what is being opened stand at its first moment until `clock`, for a preview.
    #[cfg_attr(not(any(test, feature = "tooling")), allow(dead_code))]
    pub fn hold_reveal(&mut self, clock: f64) {
        if let Some(reveal) = &mut self.reveal {
            let lasts = f64::from(reveal.beat.millis(reveal.rarity)) / 1000.0;
            reveal.due = Some(clock + lasts);
        }
    }

    /// Moves the card being opened on by one beat, and returns that beat. `None` once it is
    /// over, and nothing is being opened any more.
    pub fn advance_reveal(&mut self) -> Option<Beat> {
        let reveal = self.reveal.as_ref()?;
        let (next, due) = (reveal.beat.next(), reveal.due);
        let beat = self.reveal_at(next)?;
        // It began when the last one was due, not with the frame that came a little after that,
        // or the opening would stand still for a moment at every beat and fall behind its sound.
        if let Some(reveal) = &mut self.reveal {
            let lasts = f64::from(beat.millis(reveal.rarity)) / 1000.0;
            reveal.due = due.map(|due| due + lasts);
        }
        Some(beat)
    }

    /// Cuts the wait short: straight to the card, and from there to the end. Returns the beat it is at now, as `advance_reveal` does.
    pub fn skip_reveal(&mut self) -> Option<Beat> {
        let face_up = self.reveal.as_ref()?.beat.face_up();
        self.reveal_at((!face_up).then_some(Beat::Card))
    }

    fn reveal_at(&mut self, beat: Option<Beat>) -> Option<Beat> {
        let Some(beat) = beat else {
            self.reveal = None;
            return None;
        };
        let reveal = self.reveal.as_mut()?;
        reveal.beat = beat;
        reveal.due = None;
        Some(beat)
    }

    /// The collection from before there were accounts was `moved` to one, or was part of one that
    /// is `deleted`: the next one to sign in here doesn't get it. The file stays under another
    /// name, with that word in it.
    pub fn put_local_away(&mut self, settings: &Path, why: &str) {
        self.local.clear();
        let file = path(settings);
        if !file.exists() {
            return;
        }
        let now = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let away = file.with_file_name(format!("monster-{why}-{now}.sqlite"));
        // Renaming replaces a file that has the name already.
        let renamed = if away.exists() {
            Err(std::io::ErrorKind::AlreadyExists.into())
        } else {
            fs::rename(&file, &away)
        };
        match renamed {
            Ok(()) => {
                tracing::info!(target: "flexspeak::monster", why, "monster.sqlite was put away");
            }
            Err(error) => {
                tracing::warn!(target: "flexspeak::monster", "monster.sqlite couldn't be renamed: {error}");
            }
        }
    }

    /// Whether the part of the page on show has a stage this card is opened on: the overview,
    /// or its flavour's own page.
    pub fn opens_here(&self, identity: &str) -> bool {
        let can = self.cans.iter().find(|can| can.identity() == identity);
        can.is_some_and(|can| match self.section {
            Section::Overview => true,
            Section::Flavour(index) => can.flavour_index() == index,
            Section::Flavours | Section::Leaderboard | Section::Person(_) => false,
        })
    }

    /// The card of an opening that isn't over, whose rarity nothing around its stage may give
    /// away. The page changes once the cabinet closes in around the card again: its figures
    /// going up are worth a look of their own, and building it anew would take a frame from the
    /// moment the card shows.
    pub fn hidden_can(&self) -> Option<&str> {
        self.reveal
            .as_ref()
            .filter(|reveal| !reveal.again)
            .map(|reveal| reveal.identity.as_str())
    }

    /// The cans the page counts: all but one that is still being opened, which a figure going up
    /// would give away.
    pub fn counted(&self) -> Cow<'_, [Can]> {
        let Some(hidden) = self.hidden_can() else {
            return Cow::Borrowed(&self.cans);
        };
        Cow::Owned(
            self.cans
                .iter()
                .filter(|can| can.identity() != hidden)
                .cloned()
                .collect(),
        )
    }

    /// The card shown large.
    pub fn featured(&self) -> Option<&Can> {
        self.selected
            .as_deref()
            .and_then(|identity| self.cans.iter().find(|can| can.identity() == identity))
            .or_else(|| self.cans.last())
    }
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
        let (current_streak, longest_streak) = streaks(&days, today);
        let total = cans.len() as u32;
        Self {
            total,
            flavours: seen.len() as u32,
            current_streak,
            longest_streak,
            best_day: days.values().copied().max().unwrap_or(0),
            past_year: facts::last_year(&days, today).values().sum(),
            litres: total as f32 * LITRES_PER_CAN,
            caffeine_g: (total * CAFFEINE_MG_PER_CAN) as f32 / 1000.0,
            sugar_g,
            kcal,
            longest_break: longest_break(&days, today),
            days,
            by_flavour,
            by_rarity,
        }
    }
}

/// The run still alive and the longest ever, in days. As on a GitHub profile, a run that
/// reached yesterday is still alive: today isn't over.
fn streaks(days: &BTreeMap<NaiveDate, u32>, today: NaiveDate) -> (u32, u32) {
    let mut longest = 0;
    let mut run = 0;
    let mut last: Option<NaiveDate> = None;
    for &day in days.keys() {
        run = if last.is_some_and(|before| day - before == Duration::days(1)) {
            run + 1
        } else {
            1
        };
        longest = longest.max(run);
        last = Some(day);
    }
    let alive = last.is_some_and(|day| day == today || day == today - Duration::days(1));
    (if alive { run } else { 0 }, longest)
}

/// The most days in a row without a can, from the first can on. The days since the last one
/// count too, but not today, which isn't over.
fn longest_break(days: &BTreeMap<NaiveDate, u32>, today: NaiveDate) -> u32 {
    let between = |from: NaiveDate, to: NaiveDate| ((to - from).num_days() - 1).max(0) as u32;
    let mut longest = 0;
    let mut last: Option<NaiveDate> = None;
    for &day in days.keys() {
        if let Some(before) = last {
            longest = longest.max(between(before, day));
        }
        last = Some(day);
    }
    last.map_or(0, |day| longest.max(between(day, today)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Cans dated by day number from 2026-01-01, so `at` is the day.
    fn on_days(days: &[i64]) -> Vec<Can> {
        days.iter()
            .enumerate()
            .map(|(n, day)| Can {
                id: n as i64 + 1,
                flavour: "original".into(),
                at: *day,
                rarity: Rarity::Common,
                seed: 0,
            })
            .collect()
    }

    fn board(cans: &[Can], today: NaiveDate) -> Board {
        Board::new(cans, today, |at| date(2026, 1, 1) + Duration::days(at))
    }

    fn tracker(dir: &Path) -> Tracker {
        let mut tracker = Tracker::default();
        tracker.open(Some(&dir.join("settings.json")));
        tracker
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "flexspeak-monster-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_odds_add_up_to_a_thousand() {
        let total: u32 = Rarity::ALL.iter().map(|r| r.permille()).sum();
        assert_eq!(total, 1000);
        assert_eq!(Rarity::from_roll(0), Rarity::Common);
        assert_eq!(Rarity::from_roll(599), Rarity::Common);
        assert_eq!(Rarity::from_roll(600), Rarity::Uncommon);
        assert_eq!(Rarity::from_roll(989), Rarity::Mythic);
        assert_eq!(Rarity::from_roll(990), Rarity::Legendary);
        assert_eq!(Rarity::from_roll(999), Rarity::Legendary);
    }

    #[test]
    fn a_large_batch_of_cans_lands_near_the_odds() {
        let key = [7; 32];
        let mut counts = [0u32; 5];
        for n in 0..50_000 {
            counts[draw(&key, "original", 1_700_000_000, n).0.index()] += 1;
        }
        for rarity in Rarity::ALL {
            let expected = rarity.permille() as f32 * 50.0;
            let got = counts[rarity.index()] as f32;
            assert!(
                (got - expected).abs() < expected * 0.15,
                "{rarity:?}: {got} against {expected}"
            );
        }
    }

    #[test]
    fn a_rarer_card_takes_longer_to_open_and_none_keeps_you_long() {
        for pair in Rarity::ALL.windows(2) {
            for beat in [Beat::Clues, Beat::Hush, Beat::Burst] {
                assert!(beat.millis(pair[0]) < beat.millis(pair[1]), "{pair:?}");
            }
        }
        let shown = |rarity| Beat::Card.begins(rarity);
        assert!(shown(Rarity::Common) < 2000, "most cans are Common");
        assert!(shown(Rarity::Legendary) < 5500);
    }

    #[test]
    fn only_the_first_of_its_card_is_new() {
        let mut t = Tracker::default();
        for n in 0..3 {
            t.add(n % 2, 100 + n as i64);
        }
        for (n, rarity) in [Rarity::Rare, Rarity::Rare, Rarity::Rare]
            .into_iter()
            .enumerate()
        {
            t.cans[n].rarity = rarity;
        }
        let first = |t: &mut Tracker, n: usize| {
            let identity = t.cans[n].identity();
            t.start_reveal(identity, false).unwrap().first
        };
        assert!(first(&mut t, 0));
        assert!(first(&mut t, 1), "another flavour");
        assert!(!first(&mut t, 2), "the same card again");
        t.cans[2].rarity = Rarity::Mythic;
        assert!(first(&mut t, 2), "a rarity it never had");
    }

    #[test]
    fn a_card_shows_its_face_only_once_it_has_formed() {
        let up: Vec<Beat> = Beat::ALL.into_iter().filter(|b| b.face_up()).collect();
        assert_eq!(up, [Beat::Card]);
        assert_eq!(Beat::Card.next(), None);
        assert_eq!(Beat::Clues.begins(Rarity::Common), 0);
        assert_eq!(
            Beat::Burst.begins(Rarity::Common),
            Beat::Clues.millis(Rarity::Common) + Beat::Hush.millis(Rarity::Common)
        );
    }

    #[test]
    fn an_opening_knows_how_far_it_is_and_a_skip_moves_it_on() {
        let mut t = Tracker::default();
        t.add(0, 1);
        let identity = t.cans[0].identity();
        let rarity = t.cans[0].rarity();
        t.start_reveal(identity, false);
        assert_eq!(t.reveal.as_ref().unwrap().at(9.0), 0.0, "not seen yet");
        t.reveal_due(5.0);
        assert!((t.reveal.as_ref().unwrap().at(5.25) - 0.25).abs() < 0.001);
        t.skip_reveal();
        t.reveal_due(5.5);
        let card = Beat::Card.begins(rarity) as f32 / 1000.0;
        assert!((t.reveal.as_ref().unwrap().at(5.6) - card - 0.1).abs() < 0.001);
    }

    #[test]
    fn a_reveal_goes_through_every_beat_once_and_ends() {
        let mut t = Tracker::default();
        t.add(0, 1);
        let identity = t.cans[0].identity();
        assert_eq!(t.reveal_due(5.0), None, "nothing is being opened");
        assert!(t.start_reveal(identity.clone(), false).is_some());
        let (mut clock, mut begun) = (5.0, 5.0);
        let mut seen = vec![t.reveal.as_ref().unwrap().beat];
        loop {
            let beat = *seen.last().unwrap();
            assert_eq!(t.hidden_can(), Some(identity.as_str()), "{beat:?}");
            let due = t.reveal_due(clock).unwrap();
            let rarity = t.cans[0].rarity();
            assert_eq!(due, begun + f64::from(beat.millis(rarity)) / 1000.0);
            assert_eq!(t.reveal_due(clock + 0.1), Some(due), "its time runs once");
            // The frame that moves it on comes a little late, and the next beat doesn't.
            (clock, begun) = (due + 0.004, due);
            match t.advance_reveal() {
                Some(next) => seen.push(next),
                None => break,
            }
        }
        assert_eq!(seen, Beat::ALL, "the card is opened once, not twice");
        assert!(t.reveal.is_none(), "it finishes on its own");
        assert_eq!(t.hidden_can(), None);
    }

    #[test]
    fn a_skip_goes_to_the_card_and_a_second_one_ends_it() {
        let mut t = Tracker::default();
        t.add(0, 1);
        let identity = t.cans[0].identity();
        for beat in [Beat::Clues, Beat::Hush, Beat::Burst] {
            t.start_reveal(identity.clone(), false);
            while t.reveal.as_ref().unwrap().beat < beat {
                t.advance_reveal();
            }
            assert_eq!(t.skip_reveal(), Some(Beat::Card), "from {beat:?}");
            assert_eq!(t.skip_reveal(), None);
            assert!(t.reveal.is_none());
        }
        assert_eq!(t.skip_reveal(), None, "nothing left to skip");
    }

    #[test]
    fn only_a_saved_card_can_be_opened() {
        assert!(
            Tracker::default()
                .start_reveal("nothing".into(), false)
                .is_none()
        );
    }

    #[test]
    fn a_can_is_saved_with_its_roll_and_comes_back_the_same() {
        let dir = temp_dir("saved");
        let mut t = tracker(&dir);
        t.add(2, 100);
        t.add(2, 100);
        assert_eq!(t.cans.len(), 2);
        assert_eq!(t.cans[0].flavour, FLAVOURS[2].id);
        assert_ne!(
            t.cans[0].id, t.cans[1].id,
            "two cans in one second are two cans"
        );
        assert_eq!(t.notice, Some(Notice::Added(t.cans[1].rarity)));
        assert_eq!(t.featured(), t.cans.last());
        assert_eq!(tracker(&dir).cans, t.cans);
    }

    #[test]
    fn the_roll_key_is_made_once_and_kept() {
        let dir = temp_dir("key");
        let first = tracker(&dir).key;
        assert!(first.is_some());
        assert_eq!(tracker(&dir).key, first);
        assert_ne!(
            tracker(&temp_dir("key-other")).key,
            first,
            "each collection has its own"
        );
    }

    #[test]
    fn the_roll_depends_on_the_key_and_the_can() {
        let roll = |key: u8, flavour, at, n| draw(&[key; 32], flavour, at, n);
        let base = roll(1, "original", 100, 1);
        assert_eq!(
            roll(1, "original", 100, 1),
            base,
            "the same inputs, the same card"
        );
        // Of 64 different cans, some must differ from the first; all equal would be no roll.
        assert!((2..66).any(|n| roll(1, "original", 100, n) != base));
        assert!((2..66).any(|key| roll(key, "original", 100, 1) != base));
    }

    #[test]
    fn a_scanned_collection_moves_across_with_its_cards() {
        let dir = temp_dir("migrate");
        let file = path(&dir.join("settings.json"));
        let old = Connection::open(&file).unwrap();
        old.execute_batch(
            "CREATE TABLE cans (id INTEGER PRIMARY KEY, barcode TEXT NOT NULL, code TEXT NOT NULL,
                 copy INTEGER NOT NULL DEFAULT 0, flavour TEXT NOT NULL, at INTEGER NOT NULL,
                 UNIQUE (barcode, code, copy));
             CREATE TABLE barcodes (barcode TEXT PRIMARY KEY, flavour TEXT NOT NULL);
             INSERT INTO cans (barcode, code, copy, flavour, at)
                 VALUES ('5901234123457', 'L24123A', 0, 'mango-loco', 10),
                        ('5901234123457', 'L24123A', 1, 'mango-loco', 20),
                        ('', 'OLDCODE1', 0, 'original', 5);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(old);
        let t = tracker(&dir);
        assert_eq!(t.load_error, None);
        assert_eq!(t.cans.len(), 3);
        assert_eq!(t.cans[1].at, 20);
        assert_eq!(
            (t.cans[0].rarity, t.cans[0].seed),
            legacy_roll("5901234123457", "L24123A", 0),
            "the card it was opened with"
        );
        assert_eq!(
            (t.cans[2].rarity, t.cans[2].seed),
            legacy_roll("", "OLDCODE1", 0)
        );
        // Opening it again moves nothing twice; the old tables stay as a backup.
        assert_eq!(tracker(&dir).cans.len(), 3);
        let db = Connection::open(&file).unwrap();
        let kept: i64 = db
            .query_row("SELECT COUNT(*) FROM scanned_cans", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 3);
    }

    #[test]
    fn a_damaged_file_is_reported_and_never_overwritten() {
        let dir = temp_dir("damaged");
        let file = path(&dir.join("settings.json"));
        fs::write(&file, b"this is not a database at all").unwrap();
        let mut t = tracker(&dir);
        assert!(t.load_error.is_some());
        t.add(0, 100);
        assert!(t.cans.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"this is not a database at all");
    }

    #[test]
    fn a_can_that_cant_be_saved_isnt_counted() {
        let dir = temp_dir("unsaved");
        let mut t = tracker(&dir);
        // A database without its tables, so every write fails.
        t.db = Some(Connection::open_in_memory().unwrap());
        t.add(0, 100);
        assert!(t.cans.is_empty());
        assert!(matches!(t.notice, Some(Notice::Failed(_))));
    }

    #[test]
    fn favourites_come_first_then_the_latest_then_the_usual_order() {
        let mut cans = on_days(&[0, 1, 2, 3]);
        cans[0].flavour = "mango-loco".into();
        cans[1].flavour = "mango-loco".into();
        cans[2].flavour = "ultra-white".into();
        cans[3].flavour = "pacific-punch".into();
        let order: Vec<&str> = favourites(&cans, "")
            .iter()
            .map(|(index, _)| FLAVOURS[*index].id)
            .collect();
        assert_eq!(&order[..3], ["mango-loco", "pacific-punch", "ultra-white"]);
        assert_eq!(order[3], FLAVOURS[0].id, "never drunk: as listed");
        assert_eq!(order.len(), FLAVOURS.len());
        assert_eq!(favourites(&cans, "")[0].1, 2);
    }

    #[test]
    fn a_search_keeps_flavours_whose_name_holds_every_word() {
        let names = |query| -> Vec<&str> {
            favourites(&[], query)
                .iter()
                .map(|(index, _)| FLAVOURS[*index].name)
                .collect()
        };
        assert_eq!(
            names("MANGO"),
            ["Maxx Mango Matic", "Ultra Fiesta Mango", "Mango Loco"]
        );
        assert_eq!(names("ultra mango"), ["Ultra Fiesta Mango"]);
        assert_eq!(names("full throttle"), ["Top Speed"], "by another name");
        assert_eq!(names("m-80"), ["Ripper"]);
        assert!(names("no such drink").is_empty());
        assert_eq!(names("  ").len(), FLAVOURS.len());
    }

    #[test]
    fn every_common_flavour_exists_and_the_catch_all_is_one() {
        for id in COMMON {
            assert!(flavour_by_id(id).is_some(), "{id}");
        }
        assert!(common(0), "Original");
        assert!(common(FLAVOURS.len() - 1), "Another Flavour");
        assert!(!common(FLAVOURS.len()));
        assert!(COMMON.len() < FLAVOURS.len() / 4, "a short list");
    }

    #[test]
    fn caffeine_tops_out_within_the_hour_and_then_halves_every_half_life() {
        let hour = 3600;
        let cans = on_days(&[1000]);
        let caffeine = Caffeine::new(&cans, 1000);
        assert_eq!(caffeine.mg(999), 0.0, "nothing before the can");
        assert_eq!(caffeine.mg(1000), 0.0);
        // The gut is still passing it on when the can is empty: under half is in the blood.
        let emptied = 1000 + i64::from(DRINKING_MINUTES) * 60;
        assert!(caffeine.mg(emptied) > 40.0 && caffeine.mg(emptied) < 80.0);
        let (top_at, top) = (1000..1000 + 4 * hour)
            .step_by(60)
            .map(|at| (at, caffeine.mg(at)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let after = top_at - 1000;
        assert!(after > 45 * 60 && after < 90 * 60, "top after {after} s");
        assert!(top > 128.0 && top < 142.0, "{top}");
        // Nothing is lost on the way: what the body clears adds up to the can.
        let leaving = std::f64::consts::LN_2 / (5.0 * 3600.0);
        let cleared: f64 = (0..60 * hour)
            .map(|second| caffeine_from_can(second as f64, leaving) * leaving)
            .sum();
        assert!((cleared - 160.0).abs() < 1.0, "{cleared}");
        // Well past the top the gut is empty and it is a plain half-life.
        let half_life = i64::from(CAFFEINE_HALF_LIFE_HOURS) * hour;
        let (late, later) = (1000 + 6 * hour, 1000 + 6 * hour + half_life);
        let ratio = caffeine.mg(later) / caffeine.mg(late);
        assert!((ratio - 0.5).abs() < 0.0001, "{ratio}");
    }

    #[test]
    fn a_heavier_body_holds_caffeine_a_little_longer() {
        assert_eq!(caffeine_half_life_hours(None), 5.0);
        assert_eq!(caffeine_half_life_hours(Some(CAFFEINE_WEIGHT_KG)), 5.0);
        let (light, heavy) = (
            caffeine_half_life_hours(Some(50)),
            caffeine_half_life_hours(Some(110)),
        );
        assert!(light > 4.5 && light < 4.7, "{light}");
        assert!(heavy > 5.5 && heavy < 5.7, "{heavy}");
        // A weight from a hand-edited file is kept inside what the page offers.
        assert_eq!(
            caffeine_half_life_hours(Some(900)),
            caffeine_half_life_hours(Some(*CAFFEINE_WEIGHT_RANGE.end()))
        );
        let hour = 3600;
        let now = 100 * hour;
        let cans = on_days(&[now - 8 * hour]);
        let usual = Caffeine::new(&cans, now);
        let heavy = usual.clone().weighing(Some(110));
        assert!(heavy.mg(now) > usual.mg(now));
        assert!(heavy.falls_below(50.0, now) > usual.falls_below(50.0, now));
        assert_ne!(heavy, usual, "the chart is drawn again for it");
    }

    #[test]
    fn sugar_and_energy_follow_the_flavour_and_breaks_are_counted() {
        assert_eq!(nutrition(flavour_or_other("original")), (55, 235));
        assert_eq!(nutrition(flavour_or_other("zero-sugar")), (0, 10));
        assert_eq!(nutrition(flavour_or_other("ultra-white")), (0, 10));
        assert_eq!(nutrition(flavour_or_other("mango-loco")), (42, 180));
        let day = |n: i64| date(2026, 1, 1) + Duration::days(n);
        let mut cans = on_days(&[0, 1, 6, 7]);
        cans[1].flavour = "ultra-white".into();
        let board = Board::new(&cans, day(7), day);
        assert_eq!((board.sugar_g, board.kcal), (165, 715));
        assert_eq!(board.longest_break, 4, "days 2 to 5");
        // The days since the last can count, but not today.
        assert_eq!(Board::new(&cans, day(20), day).longest_break, 12);
        assert_eq!(Board::new(&[], day(20), day).longest_break, 0);
    }

    #[test]
    fn caffeine_adds_up_over_cans_and_forgets_old_ones() {
        let hour = 3600;
        let now = 100 * hour;
        let one = Caffeine::new(&on_days(&[now - 2 * hour]), now);
        let two = Caffeine::new(&on_days(&[now - 2 * hour, now - 2 * hour]), now);
        assert!((two.mg(now) - 2.0 * one.mg(now)).abs() < 0.001);
        // Two days on, a can is gone from the sum; one dated ahead counts from now.
        let old = Caffeine::new(&on_days(&[now - 48 * hour, now + hour]), now);
        assert_eq!(old.opened, [now]);
        assert_eq!(old.mg(now), 0.0);
        assert!(old.mg(now + hour) > 100.0);
    }

    #[test]
    fn the_fall_under_a_level_is_found_to_the_second() {
        let hour = 3600;
        let now = 100 * hour;
        let caffeine = Caffeine::new(&on_days(&[now - hour]), now);
        let at = caffeine.falls_below(80.0, now).unwrap();
        assert!(caffeine.mg(at) < 80.0 && caffeine.mg(at - 1) >= 80.0);
        // The top of a single can is near 138 mg, an hour in: most of a half-life from there.
        assert!((at - now - 4 * hour).abs() < hour, "{}", at - now);
        assert_eq!(caffeine.falls_below(80.0, at + 1), None, "under it already");
        assert_eq!(caffeine.falls_below(0.0, now), None);
        assert_eq!(Caffeine::new(&[], now).falls_below(80.0, now), None);
        // A can only just opened, or just emptied, is under the level but on its way over
        // it: the fall is the one after its top, never a moment while it still rises.
        for ago in [60, 5 * 60, 25 * 60] {
            let fresh = Caffeine::new(&on_days(&[now - ago]), now);
            assert!(fresh.mg(now) < 80.0, "{ago} s in");
            let at = fresh.falls_below(80.0, now).unwrap();
            assert!(at > now + 3 * hour && fresh.mg(at) < 80.0 && fresh.mg(at - 1) >= 80.0);
        }
        let fresh = Caffeine::new(&on_days(&[now - 60]), now);
        assert_eq!(
            fresh.falls_below(200.0, now),
            None,
            "one can never gets there"
        );
    }

    #[test]
    fn a_can_about_to_be_added_pushes_the_fall_back() {
        let hour = 3600;
        let now = 100 * hour;
        let caffeine = Caffeine::new(&on_days(&[now - 2 * hour]), now);
        let before = caffeine.falls_below(50.0, now).unwrap();
        let more = caffeine.clone().and_opened(now);
        assert_eq!(more.opened(), [now - 2 * hour, now]);
        assert!(more.falls_below(50.0, now).unwrap() > before);
        // Nothing in the system yet: the can alone sets when it's under again.
        let fresh = Caffeine::new(&[], now).and_opened(now);
        assert!(fresh.falls_below(50.0, now).unwrap() > now + 3 * hour);
    }

    #[test]
    fn levels_are_asked_for_a_new_face_then_only_now_and_then() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let start = std::time::Instant::now();
        let mut levels = Levels::default();
        assert_eq!(levels.request(&[], start), None);
        assert_eq!(levels.request(&["ab01"], start), None, "a moment for more");
        let asked = levels
            .request(&["ab01", "", "zz"], start + LEVELS_SOON)
            .unwrap();
        assert_eq!(asked.uids, [STANDARD.encode([0xab, 0x01])]);
        assert_eq!(
            levels.request(&["ab01"], start + LEVELS_SOON),
            None,
            "one at a time"
        );
        levels.answer(Ok(api::CaffeineLevels {
            people: vec![api::CaffeinePerson {
                uid: STANDARD.encode([0xab, 0x01]),
                opened: vec![100],
            }],
        }));
        assert!(levels.of("AB01", 100 + 3600).unwrap().mg(100 + 3600) > 100.0);
        assert!(levels.of("ab02", 100).is_none());
        let later = start + LEVELS_SOON + StdDuration::from_secs(60);
        assert_eq!(levels.request(&["ab01"], later), None, "nothing new");
        levels.stale(later);
        assert!(levels.request(&["ab01"], later).is_none());
        assert!(levels.request(&["ab01"], later + LEVELS_SOON).is_some());
        levels.answer(Err(api::Problem {
            error: api::problem::SERVER.into(),
            message: String::new(),
            tries_left: None,
        }));
        assert!(levels.of("ab01", 200).is_some(), "a failure keeps it");
        let much_later = later + LEVELS_SOON + LEVELS_EVERY;
        assert!(levels.request(&["ab01"], much_later).is_some());
        // An older server has no such call yet; once it is updated the next round finds it.
        levels.answer(Err(api::Problem {
            error: api::problem::NOT_FOUND.into(),
            message: String::new(),
            tries_left: None,
        }));
        assert!(
            levels
                .request(&["ab01"], much_later + LEVELS_EVERY)
                .is_some()
        );
        // What is asked for is the uid as linking writes it, and the answer maps back.
        let asked = server_uid("ab01ff10").unwrap();
        assert!(same_uid(&asked, "ab01ff10"));
        assert_eq!(member_uid(&asked).as_deref(), Some("ab01ff10"));
    }

    #[test]
    fn a_saved_can_of_a_dropped_flavour_still_shows() {
        let can = Can {
            id: 1,
            flavour: "discontinued".into(),
            at: 0,
            rarity: Rarity::Common,
            seed: 0,
        };
        assert_eq!(can.flavour().id, "other");
        assert_eq!(can.flavour_index(), FLAVOURS.len() - 1);
    }

    #[test]
    fn every_flavour_has_a_unique_id() {
        let ids: HashSet<_> = FLAVOURS.iter().map(|f| f.id).collect();
        assert_eq!(ids.len(), FLAVOURS.len());
    }

    #[test]
    fn a_streak_stays_alive_until_a_whole_day_is_missed() {
        let cans = on_days(&[0, 1, 2, 5, 6]);
        let last = date(2026, 1, 7);
        assert_eq!(board(&cans, last).current_streak, 2, "drank today");
        assert_eq!(
            board(&cans, last + Duration::days(1)).current_streak,
            2,
            "today isn't over"
        );
        assert_eq!(
            board(&cans, last + Duration::days(2)).current_streak,
            0,
            "yesterday was missed"
        );
        assert_eq!(board(&cans, last).longest_streak, 3);
    }

    #[test]
    fn the_board_totals_cans_days_and_flavours() {
        let mut cans = on_days(&[0, 0, 0, 1]);
        cans[1].flavour = "ultra-white".into();
        let b = board(&cans, date(2026, 1, 2));
        assert_eq!(b.total, 4);
        assert_eq!(b.flavours, 2);
        assert_eq!(b.best_day, 3);
        assert_eq!(b.past_year, 4);
        assert_eq!(b.litres, 2.0);
        assert_eq!(b.caffeine_g, 0.64);
        assert_eq!(b.by_flavour[0].0.id, "original");
        assert_eq!(b.by_flavour[0].1, 3);
        assert_eq!(b.by_rarity.iter().sum::<u32>(), 4);
    }

    #[test]
    fn the_past_year_stops_at_365_days() {
        let cans = on_days(&[0, 365]);
        let today = date(2026, 1, 1) + Duration::days(365);
        assert_eq!(board(&cans, today).past_year, 1);
        assert_eq!(board(&cans, today - Duration::days(1)).past_year, 1);
    }

    #[test]
    fn an_empty_collection_has_an_empty_board() {
        let b = board(&[], date(2026, 1, 1));
        assert_eq!((b.total, b.current_streak, b.longest_streak), (0, 0, 0));
    }

    fn rolling(rarity: Rarity, n: usize, at: i64) -> Can {
        Can {
            id: n as i64 + 10 * rarity.index() as i64,
            flavour: "original".into(),
            at,
            rarity,
            seed: 0,
        }
    }

    #[test]
    fn the_best_card_is_the_rarest_and_then_the_newest() {
        assert!(best(&[]).is_none());
        let rare = rolling(Rarity::Rare, 0, 1);
        let newer_rare = rolling(Rarity::Rare, 1, 2);
        let cans = [rolling(Rarity::Common, 0, 0), rare, newer_rare.clone()];
        assert_eq!(best(&cans), Some(&newer_rare));
        let mythic = rolling(Rarity::Mythic, 0, 0);
        let cans = [mythic.clone(), newer_rare];
        assert_eq!(best(&cans), Some(&mythic), "rarity beats age");
    }

    #[test]
    fn back_climbs_from_a_flavour_to_the_list_to_the_overview() {
        assert_eq!(Section::Flavour(3).parent(), Some(Section::Flavours));
        assert_eq!(Section::Flavours.parent(), Some(Section::Overview));
        assert_eq!(Section::Overview.parent(), None);
    }

    #[test]
    fn rare_cards_pulse_and_glow_longer_while_the_rest_just_glow() {
        let lit = |rarity| {
            Lit::new(Unboxed {
                rarity,
                flavour: "Ultra Gold".into(),
                number: 1,
            })
        };
        let ms = StdDuration::from_millis;
        let common = lit(Rarity::Common);
        assert!(!common.card.rare());
        assert_eq!(common.glow(ms(0)), Some(1.0));
        assert_eq!(common.glow(ms(700)), Some(1.0));
        assert_eq!(common.glow(ms(6_500)), Some(0.0));
        assert_eq!(common.glow(ms(7_000)), None);
        let legendary = lit(Rarity::Legendary);
        assert!(legendary.card.rare() && lit(Rarity::Mythic).card.rare());
        assert!(!lit(Rarity::Rare).card.rare());
        assert_eq!(legendary.glow(ms(0)), Some(1.0));
        assert_eq!(legendary.glow(ms(700)), Some(0.45));
        assert_eq!(legendary.glow(ms(9_500)), Some(0.0));
        assert_eq!(legendary.glow(ms(10_000)), None);
    }

    #[test]
    fn a_linked_uid_matches_the_member_row_it_belongs_to() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let bytes = [0xab_u8, 0x01, 0xff, 0x10];
        let linked = STANDARD.encode(bytes);
        assert!(same_uid(&linked, "ab01ff10"));
        assert!(!same_uid(&linked, "ab01ff11"));
        assert!(!same_uid(&linked, ""));
        assert!(!same_uid("not base64!", "ab01ff10"));
    }

    #[test]
    fn your_linked_key_matches_your_row_on_teamspeak_3_and_6() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use sha2::Digest;
        let key = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
        let ts3 = crate::client::uid_key(&STANDARD.decode(key.get_uid()).unwrap());
        let ts6 = crate::client::uid_key(&sha2::Sha256::digest(key.to_ts().as_bytes()));
        let mut t = Tracker::default();
        assert!(!t.linked_key(&key, &ts6), "signed out");
        t.me = Some(api::Me {
            id: 1,
            name: "me".into(),
            needs_name: false,
            email: "me@example.com".into(),
            hidden: false,
            imported: true,
            identities: vec![api::LinkedIdentity {
                uid: key.get_uid(),
                source: OWN_SOURCE.into(),
                linked_at: 0,
            }],
        });
        assert!(t.linked_key(&key, &ts3));
        assert!(t.linked_key(&key, &ts6.to_ascii_uppercase()));
        assert!(!t.linked(&ts6), "the uid alone can't tell on TeamSpeak 6");
        assert!(!t.linked_key(&key, "ab01ff10"), "someone else's row");
        let other = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
        assert!(!t.linked_key(&other, &ts6), "not linked");
    }

    #[test]
    fn an_opened_card_reads_back_from_its_channel_line() {
        for rarity in Rarity::ALL {
            let unboxed = Unboxed {
                rarity,
                flavour: "Ultra Fiesta Mango".into(),
                number: 487,
            };
            assert_eq!(Unboxed::parse(&unboxed.announcement()), Some(unboxed));
        }
        assert_eq!(Unboxed::parse("opened a Legendary Ultra Gold (#1)"), None);
        assert_eq!(
            Unboxed::parse("\u{1F96B} opened a Shiny Ultra Gold (#1)"),
            None
        );
    }
}
