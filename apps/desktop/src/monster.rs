//! The Monster can collection: pick the flavour you just drank, and it becomes a card.
//!
//! Each can's rarity is rolled once, when it's added, and saved with it, so nothing can reroll
//! it later. The roll mixes a random key kept in the database with the flavour, the time and
//! the can's number. The collection lives in `monster.sqlite` beside `settings.json`.
//!
//! With a collection server built in ([`built_in_server`]), the server keeps the collection and rolls the
//! cards instead, and the page needs an account; `online` decides what each answer changes.

use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::time::Duration as StdDuration;

use crate::file_words;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

pub use flexspeak_api as api;
pub use flexspeak_api::monster::{Flavour, OTHER, Ranking, Rarity, Standing, draw, from_hash};
pub use list::{cards, flavour_by_id, flavour_index, flavour_or_other, flavours, offered};
#[allow(unused_imports)] // The iPhone app has only its own identity.
pub use online::TEAMSPEAK_SOURCE;
pub use online::{Action, Answer, Effect, OWN_SOURCE, Visit, built_in_server};

// Named, so the iOS library, which takes this file in by path, finds them too.
#[path = "monster/board.rs"]
mod board;
#[path = "monster/caffeine.rs"]
mod caffeine;
#[path = "monster/clues.rs"]
pub mod clues;
#[path = "monster/facts.rs"]
pub mod facts;
#[path = "monster/list.rs"]
pub mod list;
#[path = "monster/online.rs"]
mod online;
#[path = "monster/reveal.rs"]
mod reveal;
#[path = "monster/storage.rs"]
mod storage;

pub use board::{Board, favourites};
pub use caffeine::{
    CAFFEINE_DAY_MG, CAFFEINE_HALF_LIFE_HOURS, CAFFEINE_LOW_MG, CAFFEINE_LOW_RANGE,
    CAFFEINE_LOW_STEP, CAFFEINE_MG_PER_CAN, CAFFEINE_SLEEP_MG, CAFFEINE_TRACE_MG,
    CAFFEINE_WEIGHT_KG, CAFFEINE_WEIGHT_RANGE, Caffeine, DRINKING_MINUTES, Levels,
    caffeine_half_life_hours, caffeine_text,
};
pub use reveal::{Beat, DRIP_MS, Lit, Reveal, Unboxed, gather_ms};
pub use storage::path;
use storage::{UNREADABLE, open_database, read_collection, read_local};

/// How many more cards the collection shows at a time. Every card is several shader layers.
pub const PAGE: usize = 48;

/// A standard can, for the board's totals.
const LITRES_PER_CAN: f32 = 0.5;

/// The flavours on most shelves, which the Add panel offers before a search or Show All. Ids
/// from `flavours()`; the catch-all is among them so there's always something to tap.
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

/// Whether the flavour at this place in `flavours()` is one of the common ones.
#[allow(dead_code, reason = "the iPhone app folds the others away by it")]
pub fn common(index: usize) -> bool {
    flavours()
        .get(index)
        .is_some_and(|flavour| COMMON.contains(&flavour.id))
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

    /// The flavour's place in `flavours()`, which the shaders read.
    pub fn flavour_index(&self) -> usize {
        flavour_index(&self.flavour)
    }
}

/// How often a lit row's pulse changes.
pub const PULSE: StdDuration = StdDuration::from_millis(600);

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

/// The part of the page on show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Overview,
    /// Every flavour, found or not.
    Flavours,
    /// One flavour's page, by its place in `flavours()`.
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

/// What the last try at adding a can came to, or at fetching the collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Added(Rarity),
    Failed(String),
    /// The collection couldn't be fetched. It is over once that works.
    NotLoaded(String),
}

/// A step of signing in to the collection server, shown in the page's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Email,
    /// The code sent to `email`. `wrong` after one that didn't match, with how many more tries
    /// the server allows it; `resent` once a new code was asked for; `spent` while the one typed
    /// has run out or has no tries left.
    Code {
        email: String,
        wrong: bool,
        tries_left: Option<u32>,
        resent: bool,
        spent: bool,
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

/// The code from the email, once all six digits of it are typed or pasted.
pub fn whole_code(typed: &str) -> Option<String> {
    let code: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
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
    /// likely to open, and its card shaders are built before it does. Until the account has said
    /// more, it also decides whether the page is on (`crate::extras`).
    pub used_before: bool,
    /// What you are called on servers: an account that has no username yet takes it as it is
    /// signed in to. Empty to have it asked for.
    pub nickname: String,
    /// That is on its way, and the Name step isn't asking for anything meanwhile.
    pub naming: bool,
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
    /// The account was deleted. `app` takes this, and clears away what this computer kept of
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
    /// An account has all of them. `app` takes this, and puts the file away.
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
    /// Why hiding from it failed, for the same switch in Settings.
    pub hiding_problem: Option<String>,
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
    /// Monster is switched off: its cans aren't asked for. The account signed in here is used for
    /// other things as well.
    pub off: bool,
    /// The server has said which flavours there are, in this run.
    flavours_known: bool,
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
        // A card added on an earlier visit isn't news any more.
        if matches!(self.notice, Some(Notice::Added(_))) {
            self.notice = None;
        }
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
        let Some(flavour) = flavours().get(flavour) else {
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
        // One seen again gives the cabinet back to the card that was in it.
        if !again {
            self.selected = Some(identity.clone());
        }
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

    /// The card shown large: the one being opened, or else the one picked.
    pub fn featured(&self) -> Option<&Can> {
        let opening = self.reveal.as_ref().map(|reveal| reveal.identity.as_str());
        opening
            .or(self.selected.as_deref())
            .and_then(|identity| self.cans.iter().find(|can| can.identity() == identity))
            .or_else(|| self.cans.last())
    }
}

#[cfg(test)]
#[path = "monster/tests.rs"]
mod tests;
