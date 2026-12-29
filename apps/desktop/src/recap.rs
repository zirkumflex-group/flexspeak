//! What you did with Flexspeak, counted for a recap of the month or the year.
//!
//! Nothing is counted before you say yes, and then first on this computer ([`store`]). Signed in,
//! each day goes to your account once it is over ([`sending`]): what is in one is decided in
//! `flexspeak_api::usage`.
//!
//! `recap_app` says once a second what is going on ([`Moment`]) and mentions what happens in
//! between ([`Recap::note`]). No sound, no text and no window title comes near this.

mod sending;
mod store;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

use chrono::{Local, Offset, Timelike};
use flexspeak_api::usage::{Day, Metric, TERMS};

pub use sending::{Answer, Effect, Signed};
pub use store::Choice;
use store::{Company, Counted, Room, Slot, Store};

use crate::hub::Talked;

/// How often what was counted is written down, so a crash loses little.
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// The most time one look can count: the computer slept, or the app hung, for the rest.
const LONGEST_LOOK: Duration = Duration::from_secs(5);
/// Someone who said nothing for this long has gone, though they are still in the channel.
/// Checked against a month of logs: twice or half as long changes the total by a hundredth.
const YOU_LEFT: Duration = Duration::from_secs(30 * 60);
const THEY_LEFT: Duration = Duration::from_secs(15 * 60);
/// How soon a share started again after a break is live.
const SHARE_BACK: Duration = Duration::from_secs(60);
/// An evening goes on over a break this long.
const BREAK: Duration = Duration::from_secs(10 * 60);

/// The time on this computer's clock. It only says which day something belongs to; how long
/// things take is measured with [`Instant`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wall {
    pub unix: i64,
    /// How far the clock is ahead of UTC, in seconds.
    pub offset: i64,
}

impl Wall {
    pub fn now() -> Self {
        let now = Local::now();
        Self {
            unix: now.timestamp(),
            offset: i64::from(now.offset().fix().local_minus_utc()),
        }
    }

    fn slot(self) -> Slot {
        let clock = chrono::DateTime::from_timestamp(self.unix + self.offset, 0);
        Slot {
            day: Day::of(self.unix, self.offset),
            hour: clock.map_or(0, |clock| clock.hour() as u8),
        }
    }
}

/// Everything going on right now, on every server you're connected to.
#[derive(Debug, Default)]
pub struct Moment<'a> {
    pub talked: Talked,
    pub places: Vec<Place<'a>>,
}

/// One server, and the channel you are in there.
#[derive(Debug, Default)]
pub struct Place<'a> {
    pub server: u64,
    pub room: Channel<'a>,
    pub deafened: bool,
    pub you_talk: bool,
    /// A music bot plays there.
    pub music: bool,
    /// The people with you: no bots, no server queries.
    pub others: Vec<Other<'a>>,
    /// Your live shares by number, and whether each is a camera.
    pub shares: Vec<(u64, bool)>,
    /// Who watches them, each once.
    pub viewers: Vec<Person<'a>>,
    /// The streams playing here by their id, and whose they are.
    pub watches: Vec<(&'a str, Person<'a>)>,
}

/// The channel, by what tells it apart anywhere, and the names of it and its server.
#[derive(Debug, Clone, Copy, Default)]
pub struct Channel<'a> {
    pub server: &'a str,
    pub server_name: &'a str,
    pub id: u64,
    pub name: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct Person<'a> {
    /// Their identity on that server.
    pub uid: &'a str,
    pub name: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct Other<'a> {
    pub person: Person<'a>,
    pub talking: bool,
}

/// The counting, and what became of it.
#[derive(Default)]
pub struct Recap {
    store: Option<Store>,
    /// The account counted for: the one last signed in here, 0 before the first.
    who: i64,
    choice: Option<Choice>,
    /// Since it was last written down.
    counted: Counted,
    saved: Option<Instant>,
    looked: Option<Instant>,
    /// When you last said something, and when each person around did.
    you_spoke: Option<Instant>,
    they_spoke: HashMap<String, Instant>,
    /// When you were last together, and for how long by then.
    sitting: Option<(Instant, Duration)>,
    /// Your live shares, by server and number.
    shares: HashSet<(u64, u64)>,
    /// When shares were started again after a break, until each is live.
    coming_back: Vec<Instant>,
    /// The streams you opened since launch.
    opened: HashSet<String>,
    sending: sending::Sending,
}

impl Recap {
    /// Opens the file beside the settings file, once.
    pub fn open(&mut self, settings: &Path, build: &str) {
        if self.store.is_some() {
            return;
        }
        match Store::open(&settings.with_file_name(store::FILE)) {
            Ok(store) => self.start(store, build),
            Err(error) => {
                tracing::warn!(target: "flexspeak::recap", "Nothing is counted for the recap: {error:#}");
            }
        }
    }

    /// One that keeps nothing past this run, for tests and drawn scenes.
    pub fn in_memory() -> Self {
        let mut recap = Self::default();
        if let Ok(store) = Store::in_memory() {
            recap.start(store, "1");
        }
        recap
    }

    fn start(&mut self, store: Store, build: &str) {
        self.store = Some(store);
        self.who = self
            .with_store("read", |store, _| store.fact("who"))
            .flatten()
            .and_then(|who| who.parse().ok())
            .unwrap_or(0);
        self.read_choice();
        if self.counting() {
            let before = self.with_store("read", |store, _| store.fact("build"));
            if before.flatten().is_some_and(|before| before != build) {
                self.note(Metric::Updates, 1, Wall::now());
            }
        }
        self.with_store("written", |store, _| store.set_fact("build", build));
    }

    fn with_store<T>(
        &mut self,
        doing: &str,
        run: impl FnOnce(&mut Store, i64) -> anyhow::Result<T>,
    ) -> Option<T> {
        let who = self.who;
        match run(self.store.as_mut()?, who) {
            Ok(value) => Some(value),
            Err(error) => {
                tracing::warn!(target: "flexspeak::recap", "The recap's file couldn't be {doing}: {error:#}");
                None
            }
        }
    }

    fn read_choice(&mut self) {
        self.choice = self
            .with_store("read", |store, who| store.choice(who))
            .flatten();
    }

    /// Holds at least until Flexspeak quits; false when it couldn't be written down.
    fn choose(&mut self, choice: Choice) -> bool {
        let written = self.with_store("written", |store, who| store.set_choice(who, &choice));
        self.choice = Some(choice);
        written.is_some()
    }

    /// Whether there is anything to count with. Without it nobody is asked.
    pub fn works(&self) -> bool {
        self.store.is_some()
    }

    /// Whether you said yes, to what is counted now.
    pub fn counting(&self) -> bool {
        self.works() && (self.choice.as_ref()).is_some_and(|c| c.agreed && c.terms >= TERMS)
    }

    /// Whether the question is still open: never answered, or a yes to less than it is now.
    pub fn asks(&self) -> bool {
        self.works() && (self.choice.as_ref()).is_none_or(|c| c.agreed && c.terms < TERMS)
    }

    /// Whether there may be something to delete, here or on the server.
    pub fn holds(&self) -> bool {
        self.counting()
            || self.choice.as_ref().is_some_and(|c| c.key.is_some())
            || !self.counted.is_empty()
            || (self.store.as_ref()).is_some_and(|store| store.holds(self.who).unwrap_or(false))
    }

    /// Whether what was deleted here still has to go from the server.
    pub fn erasing(&self) -> bool {
        self.choice.as_ref().is_some_and(|c| c.erase)
    }

    /// Your answer, from the question or the switch. No stops the counting and the sending; what
    /// was counted stays until it is deleted.
    pub fn answer(&mut self, yes: bool) -> bool {
        self.save();
        let before = self.choice.clone().unwrap_or_default();
        let written = self.choose(Choice {
            agreed: yes,
            // An older yes is noted anew; the server keeps the days under the same agreement.
            key: before.key.filter(|_| !yes || before.terms >= TERMS),
            terms: TERMS,
            erase: before.erase,
        });
        self.rest();
        self.sending.restart();
        tracing::info!(target: "flexspeak::recap", counting = yes, written, "usage data");
        written
    }

    /// Deletes all that was counted, here and on the account, and stops counting. True when it
    /// is gone from this computer and stays so.
    pub fn delete(&mut self) -> bool {
        self.drop_counted();
        let wiped = self.with_store("written", Store::wipe).is_some();
        let written = self.choose(Choice {
            agreed: false,
            terms: TERMS,
            key: None,
            // Another computer of the account may have sent some, too.
            erase: self.who != 0,
        });
        self.sending.restart();
        tracing::info!(target: "flexspeak::recap", wiped, written, "usage data deleted");
        wiped && written
    }

    /// Another computer of the account deleted the usage data: this one has none either now.
    fn withdrawn(&mut self) {
        self.delete();
        if let Some(mut choice) = self.choice.clone() {
            choice.erase = false;
            self.choose(choice);
        }
    }

    /// The account signed in. What was counted before the first one came along is that one's;
    /// any other has its own counts and its own answer.
    pub fn account(&mut self, account: i64) {
        if !self.works() || self.who == account {
            return;
        }
        self.save();
        self.drop_counted();
        if self.who == 0 {
            self.with_store("written", |store, _| store.adopt(account));
        }
        self.set_who(account);
        self.read_choice();
    }

    /// The account is gone from the server, and so is what it had here. Nobody is asked again.
    /// True when all of it is gone.
    pub fn account_deleted(&mut self) -> bool {
        self.drop_counted();
        let forgotten = self.with_store("written", Store::forget).is_some();
        self.set_who(0);
        self.choose(Choice {
            terms: TERMS,
            ..Choice::default()
        }) && forgotten
    }

    fn set_who(&mut self, who: i64) {
        self.who = who;
        self.with_store("written", |store, who| {
            store.set_fact("who", &who.to_string())
        });
        self.sending.restart();
    }

    /// Forgets what isn't written down.
    fn drop_counted(&mut self) {
        self.counted = Counted::default();
        self.rest();
    }

    /// Ends whatever was going on, so a pause in the counting isn't counted.
    fn rest(&mut self) {
        self.looked = None;
        self.you_spoke = None;
        self.they_spoke.clear();
        self.sitting = None;
    }

    /// Something happened, this many times.
    pub fn note(&mut self, metric: Metric, count: u64, wall: Wall) {
        if !self.counting() || count == 0 {
            return;
        }
        let value = (self.counted.tally)
            .entry((wall.slot(), metric))
            .or_default();
        *value = metric.join().join(*value, count);
    }

    /// The next share to go live only comes back, after an update or a lost connection.
    pub fn share_comes_back(&mut self, now: Instant) {
        if self.counting() {
            self.coming_back.push(now);
        }
    }

    /// Counts what is going on, for as long as it has been since the last look.
    pub fn look(&mut self, now: Instant, wall: Wall, moment: &Moment) {
        if !self.counting() {
            return;
        }
        let since = self
            .looked
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last))
            .min(LONGEST_LOOK);
        let ms = since.as_millis() as u64;
        let day = wall.slot().day;
        let places = &moment.places;
        let hears = |place: &&Place| !place.deafened;

        self.note(Metric::Talk, moment.talked.ms, wall);
        self.note(Metric::Phrases, moment.talked.phrases, wall);
        self.note(Metric::Monologue, moment.talked.longest_ms, wall);
        if moment.talked.ms > 0 {
            self.you_spoke = Some(now);
        }
        for other in places.iter().filter(hears).flat_map(|p| &p.others) {
            if other.talking {
                self.they_spoke.insert(other.person.key().to_owned(), now);
            }
        }
        if !places.is_empty() {
            self.note(Metric::Connected, ms, wall);
            if places.iter().all(|place| place.others.is_empty()) {
                self.note(Metric::Alone, ms, wall);
            }
            if places.iter().all(|place| place.deafened) {
                self.note(Metric::Deafened, ms, wall);
            }
        }
        let over = |p: &Place| p.you_talk && p.others.iter().any(|other| other.talking);
        if places.iter().filter(hears).any(over) {
            self.note(Metric::TalkOver, ms, wall);
        }
        if places.iter().filter(hears).any(|place| place.music) {
            self.note(Metric::Music, ms, wall);
        }

        let within = |at: &Instant, limit| now.saturating_duration_since(*at) < limit;
        let you = self
            .you_spoke
            .as_ref()
            .is_some_and(|at| within(at, YOU_LEFT));
        let around: Vec<Person> = places
            .iter()
            .filter(hears)
            .flat_map(|place| &place.others)
            .map(|other| other.person)
            .collect();
        let spoke = |person: &Person, limit| {
            (self.they_spoke.get(person.key())).is_some_and(|at| within(at, limit))
        };
        if you && around.iter().any(|person| spoke(person, THEY_LEFT)) {
            // Somebody quieter than that is there as long as you would be.
            let mut company: Vec<Person> = around;
            company.retain(|person| spoke(person, YOU_LEFT));
            let there =
                |place: &Place| (place.others.iter()).any(|other| spoke(&other.person, YOU_LEFT));
            let rooms: Vec<Channel> = (places.iter().filter(hears))
                .filter(|place| there(place))
                .map(|place| place.room)
                .collect();
            company.sort_by_key(|person| person.key());
            company.dedup_by_key(|person| person.key());
            for person in company {
                self.with(day, person).together += ms;
            }
            for room in rooms {
                self.inside(day, room).together += ms;
            }
            self.note(Metric::Together, ms, wall);
            let so_far = (self.sitting.take())
                .filter(|(last, _)| within(last, BREAK))
                .map_or(Duration::ZERO, |(_, so_far)| so_far)
                + since;
            self.sitting = Some((now, so_far));
            self.note(Metric::Sitting, so_far.as_millis() as u64, wall);
            let crowd = places.iter().filter(hears).map(|p| p.others.len() + 1);
            self.note(Metric::Crowd, crowd.max().unwrap_or(0) as u64, wall);
        }

        self.coming_back.retain(|at| within(at, SHARE_BACK));
        self.look_at_streams(day, ms, wall, places);
        let last = *self.saved.get_or_insert(now);
        if now.saturating_duration_since(last) >= SAVE_EVERY {
            self.saved = Some(now);
            self.they_spoke.retain(|_, at| within(at, YOU_LEFT));
            self.save();
        }
    }

    fn look_at_streams(&mut self, day: Day, ms: u64, wall: Wall, places: &[Place]) {
        let live: HashSet<(u64, u64)> = (places.iter())
            .flat_map(|place| place.shares.iter().map(|(key, _)| (place.server, *key)))
            .collect();
        for _ in live.difference(&self.shares.clone()) {
            if self.coming_back.pop().is_none() {
                self.note(Metric::Shares, 1, wall);
            }
        }
        if !live.is_empty() {
            self.note(Metric::Share, ms, wall);
            if places
                .iter()
                .flat_map(|p| &p.shares)
                .any(|(_, camera)| *camera)
            {
                self.note(Metric::Camera, ms, wall);
            }
            let viewers: Vec<Person> = places.iter().flat_map(|p| p.viewers.clone()).collect();
            if !viewers.is_empty() {
                let count = viewers.len() as u64;
                self.note(Metric::ShareWatched, ms, wall);
                self.note(Metric::Viewers, count, wall);
                self.note(Metric::Audience, ms * count, wall);
                for viewer in viewers {
                    self.with(day, viewer).viewed += ms;
                }
            }
        }
        self.shares = live;

        let mut streamers: Vec<Person> = Vec::new();
        for (stream, streamer) in places.iter().flat_map(|place| &place.watches) {
            if !self.opened.contains(*stream) {
                self.opened.insert((*stream).to_owned());
                self.note(Metric::Watches, 1, wall);
            }
            streamers.push(*streamer);
        }
        if !streamers.is_empty() {
            self.note(Metric::Watch, ms, wall);
            // Someone with a screen and a camera is one person.
            streamers.sort_by_key(|person| person.key());
            streamers.dedup_by_key(|person| person.key());
            for streamer in streamers {
                self.with(day, streamer).watched += ms;
            }
        }
    }

    fn with(&mut self, day: Day, person: Person) -> &mut Company {
        let company = (self.counted.people)
            .entry((day, person.key().to_owned()))
            .or_default();
        if company.name != person.name {
            company.name = person.name.to_owned();
        }
        company
    }

    fn inside(&mut self, day: Day, channel: Channel) -> &mut Room {
        let room = (self.counted.rooms)
            .entry((day, channel.server.to_owned(), channel.id))
            .or_default();
        if room.name != channel.name {
            room.name = channel.name.to_owned();
        }
        if room.server_name != channel.server_name {
            room.server_name = channel.server_name.to_owned();
        }
        room
    }

    /// Writes down what was counted. True when all of it is.
    pub fn save(&mut self) -> bool {
        if self.counted.is_empty() {
            return true;
        }
        let counted = std::mem::take(&mut self.counted);
        let added = self.with_store("written", |store, who| store.add(who, &counted));
        if added.is_none() {
            // Tried again with the next minute's.
            self.counted = counted;
        }
        added.is_some()
    }
}

#[cfg(test)]
impl Recap {
    /// Everything counted for whoever is signed in, saved first.
    pub fn counted(&mut self) -> std::collections::BTreeMap<String, u64> {
        self.save();
        (self.store.as_ref()).map_or_else(Default::default, |store| store.counted(self.who))
    }

    pub fn company(&mut self) -> Vec<(String, Company)> {
        self.save();
        (self.store.as_ref()).map_or_else(Vec::new, |store| store.company(self.who))
    }

    pub fn rooms(&mut self) -> Vec<(String, u64, Room)> {
        self.save();
        (self.store.as_ref()).map_or_else(Vec::new, |store| store.rooms(self.who))
    }
}

impl<'a> Person<'a> {
    /// Who they are: their identity, or their name where the server doesn't say.
    fn key(&self) -> &'a str {
        if self.uid.is_empty() {
            self.name
        } else {
            self.uid
        }
    }
}

#[cfg(test)]
mod tests;
