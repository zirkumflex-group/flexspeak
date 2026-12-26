//! Keeps the settings in [`settings::Synced`] the same on every computer signed in to one
//! collection server account. The server keeps one copy and a version that counts saves;
//! the `flexspeak_api` crate describes the rules.
//!
//! When two computers each changed something since they last had the same settings, both
//! changes stay: this one knows what both had ([`SettingsSync::common`]), joins the account's
//! newer copy with what was changed here since, and saves the result. Only where both changed
//! the same thing does the copy that was saved first win.
//!
//! As in `monster::online`, nothing here touches the network, the disk or the clock: each call
//! takes the time and the settings as they are, and returns [`Effect`]s for `main` to run.
//! Tests feed in made-up answers.

use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::backend_api::{OFFLINE, Problem, SettingsSaved, SyncedSettings, problem};
use crate::onboarding::address_key;
use crate::settings::{self, Synced};

/// How long after a change it is sent, so a burst of changes goes as one save.
pub const SAVE_DELAY: Duration = Duration::from_secs(2);
/// How often the server's copy is checked while signed in.
pub const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// How soon a request that didn't reach the server is tried again. Each failure in a row
/// doubles the wait, up to [`FETCH_EVERY`], so a server that is down for hours isn't asked twice
/// a minute by everyone.
pub const RETRY: Duration = Duration::from_secs(30);

/// Something for `main` to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Ask the server for its copy.
    Fetch,
    /// Send this computer's settings, based on the version it last saw.
    Save { base: i64, data: Value },
    /// Take these settings, as if they had been changed here by hand, and save them.
    Apply(Box<Synced>),
    /// Keep this version in settings.json; 0 forgets it.
    Remember(i64),
    /// The server said the session has ended: the Monster page asks to sign in again.
    SessionEnded,
}

/// What the server answered. Each carries the [`SettingsSync::generation`] the request was
/// sent in, so an answer to a request from before signing out is dropped.
#[derive(Debug, Clone)]
pub enum Answer {
    /// The account's copy; `None` if nothing was saved yet.
    Fetched(u64, Result<Option<SyncedSettings>, Problem>),
    Saved(u64, Result<SettingsSaved, Problem>),
}

/// Which copy to keep when this computer and the account first meet and differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Use My Account's.
    Account,
    /// Keep This Computer's.
    ThisComputer,
}

/// Where it stands, for the Monster page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    SignedOut,
    Syncing,
    /// With when this computer last agreed with the server, if it has since launch.
    UpToDate(Option<Instant>),
    Offline,
    /// The account's copy differs from this computer's, and nothing changes until a choice.
    Choose,
}

/// What the deciding needs from the app each time.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// A collection server session exists.
    pub signed_in: bool,
    /// Setup is open, on a step before the one for the account: what it collected isn't saved
    /// yet.
    pub onboarding: bool,
    /// The saved settings; `None` before setup has saved any.
    pub local: Option<&'a settings::Settings>,
}

impl Context<'_> {
    fn active(&self) -> bool {
        self.signed_in && !self.onboarding && self.local.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Fetch,
    Save,
}

#[derive(Debug, Default)]
pub struct SettingsSync {
    /// The version this computer last saw, as saved; 0 for none.
    pub seen: i64,
    /// Moves on whenever answers on their way should be dropped.
    generation: u64,
    busy: Option<Request>,
    /// The server answered since launch or signing in; nothing is saved
    /// before, since this computer doesn't know yet what the server has.
    fetched: bool,
    /// When the next check is due; `None` checks at once.
    next_fetch: Option<Instant>,
    /// A change waits to be sent until then.
    save_due: Option<Instant>,
    /// What travelled when last looked at, to notice a change; `None` takes the next look as
    /// the starting point, which is how taking a fetched copy avoids sending it back.
    observed: Option<Synced>,
    /// What travelled when this computer and the account last had the same settings, so a
    /// change made here can be told from one made elsewhere. Until the server first answers,
    /// what was here when the app started: anything not sent before then isn't known any more.
    common: Option<Synced>,
    /// The server's copy as last seen, so a save keeps the fields only newer versions know.
    server_data: Option<Map<String, Value>>,
    /// The copy sent in the save that is out, which becomes `server_data` once taken.
    sending: Option<Map<String, Value>>,
    /// The copies sent in saves that got no answer, since the server last said what it has: it
    /// may have any of them all the same.
    lost: Vec<Map<String, Value>>,
    /// The account's copy, while waiting for [`Choice`].
    pub choice: Option<SyncedSettings>,
    pub offline: bool,
    /// Requests that failed in a row since the server last answered.
    failures: u32,
    pub last_synced: Option<Instant>,
}

impl SettingsSync {
    pub fn new(seen: i64) -> Self {
        Self {
            seen,
            ..Self::default()
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn status(&self, signed_in: bool) -> Status {
        if !signed_in {
            Status::SignedOut
        } else if self.choice.is_some() {
            Status::Choose
        } else if self.offline {
            Status::Offline
        } else if self.busy == Some(Request::Save) || !self.fetched {
            Status::Syncing
        } else {
            Status::UpToDate(self.last_synced)
        }
    }

    /// Forgets everything about the current exchange with the server, but not the version.
    fn restart(&mut self) {
        self.generation += 1;
        self.busy = None;
        self.fetched = false;
        self.next_fetch = None;
        self.save_due = None;
        self.observed = None;
        self.common = None;
        self.server_data = None;
        self.sending = None;
        self.lost.clear();
        self.choice = None;
        self.offline = false;
        self.failures = 0;
    }

    /// The server answered: whatever fails next starts from the short wait again.
    fn reached(&mut self) {
        if std::mem::take(&mut self.offline) {
            tracing::info!(target: "flexspeak::settings", "settings sync: the server answers again");
        }
        self.failures = 0;
    }

    /// How long to wait after the latest failure in a row.
    fn retry_in(&self) -> Duration {
        let doubled = self.failures.saturating_sub(1).min(8);
        (RETRY * 2u32.pow(doubled)).min(FETCH_EVERY)
    }

    /// Runs every second or so: notices changes, and sends or checks when one is due.
    pub fn tick(&mut self, now: Instant, ctx: Context) -> Vec<Effect> {
        if !ctx.active() {
            return Vec::new();
        }
        let Some(local) = ctx.local else {
            return Vec::new();
        };
        let current = Synced::from_settings(local);
        match &self.observed {
            None => {
                self.common.get_or_insert_with(|| current.clone());
                self.observed = Some(current);
            }
            Some(observed) if *observed != current => {
                self.observed = Some(current);
                self.save_due = Some(now + SAVE_DELAY);
            }
            Some(_) => {}
        }
        if self.busy.is_some() {
            return Vec::new();
        }
        if self.fetched && self.choice.is_none() && self.save_due.is_some_and(|due| now >= due) {
            self.save_due = None;
            return vec![self.save(self.seen, local)];
        }
        if self.next_fetch.is_none_or(|due| now >= due) {
            return vec![self.fetch(now)];
        }
        Vec::new()
    }

    fn fetch(&mut self, now: Instant) -> Effect {
        self.busy = Some(Request::Fetch);
        self.next_fetch = Some(now + FETCH_EVERY);
        Effect::Fetch
    }

    /// Sends `local`'s travelling settings over the server's copy, so fields from newer
    /// versions of the app survive a save from this one.
    fn save(&mut self, base: i64, local: &settings::Settings) -> Effect {
        let mut data = self.server_data.clone().unwrap_or_default();
        data.extend(fields(&Synced::from_settings(local)));
        self.busy = Some(Request::Save);
        self.sending = Some(data.clone());
        Effect::Save {
            base,
            data: Value::Object(data),
        }
    }

    /// A session began: check the server's copy straight away.
    pub fn signed_in(&mut self, now: Instant, ctx: Context) -> Vec<Effect> {
        self.restart();
        self.tick(now, ctx)
    }

    /// Whether the account has just these settings, so nothing in them is only this computer's.
    pub fn in_step_with(&self, settings: &settings::Settings) -> bool {
        self.common.as_ref() == Some(&Synced::from_settings(settings))
    }

    /// The session ended: stop, and forget the version so the next account starts by
    /// comparing.
    pub fn signed_out(&mut self) -> Vec<Effect> {
        self.restart();
        if self.seen == 0 {
            return Vec::new();
        }
        self.seen = 0;
        vec![Effect::Remember(0)]
    }

    /// Whether this answer brings a copy saved by another computer, which is joined with the
    /// settings here. `main` saves what is still being changed first, so that counts too.
    pub fn brings_news(&self, answer: &Answer) -> bool {
        matches!(answer, Answer::Fetched(generation, Ok(Some(copy)))
            if *generation == self.generation && self.seen != 0 && copy.version != self.seen)
    }

    /// What the server answered.
    pub fn answer(&mut self, now: Instant, answer: Answer, ctx: Context) -> Vec<Effect> {
        let generation = match &answer {
            Answer::Fetched(generation, _) | Answer::Saved(generation, _) => *generation,
        };
        if generation != self.generation {
            return Vec::new();
        }
        self.busy = None;
        // Setup was opened again meanwhile. A save the server took is one all the same; about
        // the rest it is asked again afterwards.
        let taken = matches!(answer, Answer::Saved(_, Ok(_)));
        let Some(local) = ctx.local.filter(|_| ctx.active() || taken) else {
            self.lose();
            self.next_fetch = None;
            return Vec::new();
        };
        match answer {
            Answer::Fetched(_, Ok(copy)) => {
                self.fetched = true;
                self.reached();
                self.compare(now, copy, local)
            }
            Answer::Saved(_, Ok(saved)) => {
                self.reached();
                tracing::info!(target: "flexspeak::settings", version = saved.version, "settings sync: saved");
                self.server_data = self.sending.take();
                if let Some(sent) = self.server_data.clone() {
                    self.common = Some(Synced::read(&Value::Object(sent)));
                }
                self.lost.clear();
                self.seen = saved.version;
                self.last_synced = Some(now);
                vec![Effect::Remember(saved.version)]
            }
            Answer::Fetched(_, Err(problem)) | Answer::Saved(_, Err(problem))
                if problem.error == problem::SIGNED_OUT =>
            {
                let mut effects = self.signed_out();
                effects.push(Effect::SessionEnded);
                effects
            }
            // Another computer saved first: its copy is fetched, to join this one's change with.
            Answer::Saved(_, Err(problem)) if problem.error == problem::CONFLICT => {
                tracing::info!(target: "flexspeak::settings", "settings sync: another computer saved first");
                self.sending = None;
                self.save_due = None;
                vec![self.fetch(now)]
            }
            Answer::Saved(_, Err(problem)) => {
                self.trouble(&problem);
                self.lose();
                self.save_due = Some(now + self.retry_in());
                Vec::new()
            }
            Answer::Fetched(_, Err(problem)) => {
                self.trouble(&problem);
                self.next_fetch = Some(now + self.retry_in());
                Vec::new()
            }
        }
    }

    /// The save that was out got no answer.
    fn lose(&mut self) {
        let sent = self.sending.take();
        self.lost
            .extend(sent.filter(|sent| !self.lost.contains(sent)));
    }

    /// A request that failed for any other reason: say so and try again soon. Nothing local
    /// changes.
    fn trouble(&mut self, problem: &Problem) {
        if problem.error != OFFLINE {
            tracing::warn!(target: "flexspeak::settings", "Settings sync: {}", problem.message);
        } else if !self.offline {
            tracing::info!(target: "flexspeak::settings", "settings sync: the server doesn't answer");
        }
        self.offline = true;
        self.failures = self.failures.saturating_add(1);
    }

    fn compare(
        &mut self,
        now: Instant,
        copy: Option<SyncedSettings>,
        local: &settings::Settings,
    ) -> Vec<Effect> {
        let Some(copy) = copy else {
            // Nothing on the server, or it lost what it had: this computer's settings start it.
            self.server_data = None;
            self.choice = None;
            return vec![self.save(0, local)];
        };
        self.server_data = match &copy.data {
            Value::Object(map) => Some(map.clone()),
            _ => None,
        };
        let synced = Synced::read(&copy.data);
        // A save that got no answer had arrived: the account has what was sent then, and only
        // what was changed since is new.
        let lost = std::mem::take(&mut self.lost);
        let arrived = matches!(&copy.data, Value::Object(data) if lost.contains(data));
        if self.seen == 0 && !arrived {
            // First contact: take a copy that changes nothing, otherwise wait for a choice.
            if synced.matches(local) {
                self.choice = None;
                self.common = Some(Synced::from_settings(local));
                return self.agree(now, copy.version);
            }
            tracing::info!(target: "flexspeak::settings", version = copy.version, "settings sync: the account's copy differs, waiting for a choice");
            self.choice = Some(copy);
            return Vec::new();
        }
        if arrived || copy.version == self.seen {
            let mut effects = Vec::new();
            if arrived {
                effects = self.agree(now, copy.version);
            }
            // The server has what this computer last saw. If the settings here differ, a
            // change made while offline, or just before the app last closed, never went out.
            self.common = Some(taken(&synced, local));
            if synced.matches(local) {
                self.last_synced = Some(now);
            } else {
                self.save_due = None;
                effects.push(self.save(copy.version, local));
            }
            return effects;
        }
        // Newer, or a server that went back: either way its copy is the account's now, with
        // what was changed here since both had the same.
        self.join(now, &synced, copy.version, local)
    }

    fn agree(&mut self, now: Instant, version: i64) -> Vec<Effect> {
        self.seen = version;
        self.last_synced = Some(now);
        vec![Effect::Remember(version)]
    }

    fn take(&mut self, now: Instant, synced: Synced, version: i64) -> Vec<Effect> {
        self.save_due = None;
        self.observed = None;
        let mut effects = vec![Effect::Apply(Box::new(synced))];
        effects.extend(self.agree(now, version));
        effects
    }

    /// Takes a copy another computer saved, except for what only this one changed since both
    /// had the same settings: that stays, and goes to the account at once.
    fn join(
        &mut self,
        now: Instant,
        copy: &Synced,
        version: i64,
        local: &settings::Settings,
    ) -> Vec<Effect> {
        let here = Synced::from_settings(local);
        let was = self.common.take().unwrap_or_else(|| here.clone());
        // A setting the copy lacks, or that this version can't read, is as it was.
        let mut before = local.clone();
        was.clone().apply(&mut before);
        let there = taken(copy, &before);
        let joined = Joined::new(&was, &here, &there);
        tracing::info!(
            target: "flexspeak::settings",
            version,
            seen = self.seen,
            kept = ?joined.kept,
            given_up = ?joined.given_up,
            "settings sync: took the account's copy"
        );
        self.common = Some(there);
        let next = settled(&joined.settings, local);
        let mut effects = self.take(now, joined.settings, version);
        if !joined.kept.is_empty() {
            effects.push(self.save(version, &next));
        }
        effects
    }

    /// One of the two buttons shown while waiting for a choice.
    pub fn choose(&mut self, choice: Choice, now: Instant, ctx: Context) -> Vec<Effect> {
        if !ctx.active() {
            return Vec::new();
        }
        let (Some(copy), Some(local)) = (self.choice.take(), ctx.local) else {
            return Vec::new();
        };
        // The answer of a check that is out would ask the same again, so that is made anew.
        if self.busy.take().is_some() {
            self.generation += 1;
            self.next_fetch = None;
        }
        tracing::info!(target: "flexspeak::settings", version = copy.version, ?choice, "settings sync: chosen");
        let synced = Synced::read(&copy.data);
        self.common = Some(taken(&synced, local));
        match choice {
            Choice::Account => self.take(now, synced, copy.version),
            // Everything that differs here is a change to their copy from now on: a save that
            // fails is tried again on that version, and nothing is asked twice.
            Choice::ThisComputer => {
                self.seen = copy.version;
                self.save_due = None;
                vec![self.save(copy.version, local)]
            }
        }
    }
}

/// These settings once a copy from the account was taken over them.
fn settled(copy: &Synced, settings: &settings::Settings) -> settings::Settings {
    let mut next = settings.clone();
    copy.clone().apply(&mut next);
    next
}

/// What travels from these settings once a copy from the account was taken over them.
fn taken(copy: &Synced, settings: &settings::Settings) -> Synced {
    Synced::from_settings(&settled(copy, settings))
}

fn fields(settings: &impl serde::Serialize) -> Map<String, Value> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// The travelling settings made of parts that mean something on their own: a saved server, one
/// person's volume, a switch. Two computers can each change another part of one. The rest are
/// one value each, since half of one stream quality and half of another is nobody's choice.
const IN_PARTS: [&str; 10] = [
    "servers",
    "appearance",
    "chat",
    "sounds",
    "user_audio",
    "contacts",
    "extras",
    "stream_volumes",
    "stream_muted",
    "caffeine",
];

/// The settings that stay on this computer and are made of parts too.
const IN_PARTS_HERE: [&str; 7] = [
    "auto_watch",
    "whisper",
    "mic_left",
    "collapsed_channels",
    "open_sections",
    "closed_sections",
    "own_channel_only",
];

/// These settings with what somebody changed on the way from `was` to `now`, part by part as two
/// computers' settings are joined: that counts where both have a change. `None` if the two don't
/// go together, as when both give the same key to something else.
pub fn with_changes(
    settings: &settings::Settings,
    was: &settings::Settings,
    now: &settings::Settings,
) -> Option<settings::Settings> {
    let in_parts = |name: &str| IN_PARTS.contains(&name) || IN_PARTS_HERE.contains(&name);
    // The file leaves a group out as long as it is as at first. Its parts have values all the
    // same, which one that is written down is compared with.
    let whole = |settings: &settings::Settings| {
        let mut all = fields(settings);
        for (name, value) in fields(&Synced::from_settings(settings)) {
            if IN_PARTS.contains(&name.as_str()) {
                all.entry(name).or_insert(value);
            }
        }
        all
    };
    let all = join_groups(&whole(was), &whole(settings), &whole(now), in_parts);
    let joined: settings::Settings = serde_json::from_value(Value::Object(all)).ok()?;
    joined.validate().is_ok().then_some(joined)
}

/// The settings of two computers that each changed some since they last had the same.
struct Joined {
    settings: Synced,
    /// The settings that keep something only this computer changed, so the account lacks it.
    kept: Vec<String>,
    /// Those in which something changed here gives way, because it was changed there too.
    given_up: Vec<String>,
}

impl Joined {
    /// `was` is what both had, `here` this computer's and `there` the account's newer copy.
    fn new(was: &Synced, here: &Synced, there: &Synced) -> Self {
        let (was, here) = (fields(was), fields(here));
        let (mut all, mut kept, mut given_up) = (Map::new(), Vec::new(), Vec::new());
        for (name, there) in fields(there) {
            let (was, here) = (was.get(&name), here.get(&name));
            let value = join(was, here, Some(&there), IN_PARTS.contains(&name.as_str()));
            if here != was && value.as_ref() != here {
                given_up.push(name.clone());
            }
            if value.as_ref() != Some(&there) {
                kept.push(name.clone());
            }
            if let Some(value) = value {
                all.insert(name, value);
            }
        }
        Self {
            settings: Synced::read(&Value::Object(all)),
            kept,
            given_up,
        }
    }
}

/// One value: as it is here unless it was changed there. Changed in both places it is as it is
/// there, or, `in_parts`, joined part by part. `None` is a part that isn't in the settings.
fn join(
    was: Option<&Value>,
    here: Option<&Value>,
    there: Option<&Value>,
    in_parts: bool,
) -> Option<Value> {
    if there == was {
        return here.cloned();
    }
    if here == was || !in_parts {
        return there.cloned();
    }
    match (here, there) {
        (Some(Value::Object(here)), Some(Value::Object(there))) => {
            let none = Map::new();
            let was = was.and_then(Value::as_object).unwrap_or(&none);
            Some(Value::Object(join_groups(was, here, there, |_| true)))
        }
        (Some(Value::Array(here)), Some(Value::Array(theirs))) => {
            let was = was.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            join_lists(was, here, theirs)
                .map(Value::Array)
                .or_else(|| there.cloned())
        }
        _ => there.cloned(),
    }
}

/// A group of settings, or a map of people, part by part, and those `in_parts` further down.
fn join_groups(
    was: &Map<String, Value>,
    here: &Map<String, Value>,
    there: &Map<String, Value>,
    in_parts: impl Fn(&str) -> bool,
) -> Map<String, Value> {
    let added = here.keys().filter(|name| !there.contains_key(*name));
    let names = there.keys().chain(added);
    names
        .filter_map(|name| {
            let (was, here, there) = (was.get(name), here.get(name), there.get(name));
            Some((name.clone(), join(was, here, there, in_parts(name))?))
        })
        .collect()
}

/// A list entry by entry, in the order it has there, with what was added here after it. `None`
/// if its entries can't be told apart.
fn join_lists(was: &[Value], here: &[Value], there: &[Value]) -> Option<Vec<Value>> {
    let (was, mine, theirs) = (by_name(was)?, by_name(here)?, by_name(there)?);
    let mut all = join_groups(&was, &mine, &theirs, |_| true);
    let names = there.iter().chain(here).filter_map(entry_name);
    Some(names.filter_map(|name| all.remove(&name)).collect())
}

fn by_name(list: &[Value]) -> Option<Map<String, Value>> {
    let mut entries = Map::new();
    for entry in list {
        if entries.insert(entry_name(entry)?, entry.clone()).is_some() {
            return None;
        }
    }
    Some(entries)
}

/// What tells an entry from the others in its list: a server's address, a whisper list's own id,
/// or the entry itself in a list of names.
fn entry_name(entry: &Value) -> Option<String> {
    if let Value::String(name) = entry {
        return Some(name.clone());
    }
    let says = |name| entry.get(name).and_then(Value::as_str);
    let address = says("address").map(address_key);
    address.or_else(|| says("id").map(str::to_owned))
}

/// How long ago, as the status line says it: "just now", "2 minutes ago", "1 hour ago".
pub fn ago(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    match minutes {
        0 => "just now".into(),
        1 => "1 minute ago".into(),
        2..=59 => format!("{minutes} minutes ago"),
        60..=119 => "1 hour ago".into(),
        _ => format!("{} hours ago", minutes / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn problem(error: &str) -> Problem {
        Problem {
            error: error.into(),
            message: format!("{error} happened"),
            tries_left: None,
        }
    }

    fn ctx(local: &Settings) -> Context<'_> {
        Context {
            signed_in: true,
            onboarding: false,
            local: Some(local),
        }
    }

    fn copy(version: i64, settings: &Settings) -> SyncedSettings {
        SyncedSettings {
            version,
            updated_at: 1_700_000_000,
            data: serde_json::to_value(Synced::from_settings(settings)).unwrap(),
        }
    }

    fn renamed(nickname: &str) -> Settings {
        Settings {
            nickname: nickname.into(),
            ..Settings::default()
        }
    }

    /// Signed in, and the first check sent.
    fn started(seen: i64, now: Instant, local: &Settings) -> SettingsSync {
        let mut sync = SettingsSync::new(seen);
        assert_eq!(sync.signed_in(now, ctx(local)), [Effect::Fetch]);
        sync
    }

    fn fetched(
        sync: &mut SettingsSync,
        now: Instant,
        copy: Option<SyncedSettings>,
        local: &Settings,
    ) -> Vec<Effect> {
        let generation = sync.generation();
        sync.answer(now, Answer::Fetched(generation, Ok(copy)), ctx(local))
    }

    fn saved(sync: &mut SettingsSync, now: Instant, version: i64, local: &Settings) -> Vec<Effect> {
        let generation = sync.generation();
        let answer = Answer::Saved(
            generation,
            Ok(SettingsSaved {
                version,
                updated_at: 1_700_000_000,
            }),
        );
        sync.answer(now, answer, ctx(local))
    }

    fn save_base(effects: &[Effect]) -> Option<i64> {
        match effects {
            [Effect::Save { base, .. }] => Some(*base),
            _ => None,
        }
    }

    /// Up to date at version 3, as after a first fetch.
    fn in_step(now: Instant, local: &Settings) -> SettingsSync {
        let mut sync = started(3, now, local);
        assert!(fetched(&mut sync, now, Some(copy(3, local)), local).is_empty());
        assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
        sync
    }

    #[test]
    fn first_contact_with_no_copy_uploads_this_computers() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(0, now, &local);
        let effects = fetched(&mut sync, now, None, &local);
        let [Effect::Save { base: 0, data }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(Synced::read(data), Synced::from_settings(&local));
        assert_eq!(sync.status(true), Status::Syncing);
        assert_eq!(saved(&mut sync, now, 1, &local), [Effect::Remember(1)]);
        assert_eq!(sync.seen, 1);
        assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
    }

    #[test]
    fn first_contact_with_the_same_copy_just_remembers_its_version() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(0, now, &local);
        assert_eq!(
            fetched(&mut sync, now, Some(copy(4, &local)), &local),
            [Effect::Remember(4)]
        );
        assert_eq!(sync.seen, 4);
        assert_eq!(sync.choice, None);
    }

    /// Builds that asked before closing saved that to the account for everyone.
    #[test]
    fn the_old_default_for_closing_is_no_difference_to_ask_about() {
        let now = Instant::now();
        let local = renamed("Mara");
        let mut old = copy(4, &local);
        let data = old.data.as_object_mut().unwrap();
        data.insert("close_button".into(), "ask".into());
        data.remove("close_button_chosen");
        // Neither at the first sign-in here, nor after an update.
        for seen in [0, 4] {
            let mut sync = started(seen, now, &local);
            let effects = fetched(&mut sync, now, Some(old.clone()), &local);
            assert!(sync.choice.is_none());
            assert!(!effects.iter().any(|e| matches!(e, Effect::Save { .. })));
        }
    }

    /// Another computer of the account may still have a build that asks unless told otherwise. It
    /// puts what it has over the account's copy, and leaves what it doesn't know as it is.
    #[test]
    fn a_choice_about_closing_survives_a_computer_with_an_older_build() {
        use crate::settings::CloseButton::{Ask, HideToTray, Quit};
        let now = Instant::now();
        for (here, there) in [
            (Ask, "ask"),
            (Quit, "ask"),
            (Ask, "quit"),
            (HideToTray, "quit"),
        ] {
            let mut local = renamed("Sam");
            local.close_button = here;
            let mut sync = in_step(now, &local);
            let mut theirs = copy(4, &local);
            theirs.data["nickname"] = "Robin".into();
            theirs.data["close_button"] = there.into();
            let effects = fetched(&mut sync, now, Some(theirs), &local);
            let [Effect::Apply(synced), Effect::Remember(4)] = &effects[..] else {
                panic!("{effects:?}")
            };
            synced.as_ref().clone().apply(&mut local);
            assert_eq!(local.nickname, "Robin");
            let wanted = if there == "ask" { Ask } else { Quit };
            assert_eq!(local.close_button, wanted, "{here:?} here, {there} there");
        }
    }

    #[test]
    fn first_contact_with_a_differing_copy_waits_and_uses_the_accounts_when_chosen() {
        let now = Instant::now();
        let local = renamed("Sam");
        let theirs = renamed("Robin");
        let mut sync = started(0, now, &local);
        assert!(fetched(&mut sync, now, Some(copy(6, &theirs)), &local).is_empty());
        assert_eq!(sync.status(true), Status::Choose);
        // Nothing changes in either place until the choice, whatever happens meanwhile.
        let later = now + FETCH_EVERY / 2;
        let changed = renamed("Sam B");
        assert!(sync.tick(later, ctx(&changed)).is_empty());
        assert!(sync.tick(later + SAVE_DELAY, ctx(&changed)).is_empty());
        assert_eq!(sync.seen, 0);

        let effects = sync.choose(Choice::Account, later, ctx(&changed));
        let [Effect::Apply(synced), Effect::Remember(6)] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(synced.nickname.as_deref(), Some("Robin"));
        assert_eq!(sync.seen, 6);
        assert_eq!(sync.status(true), Status::UpToDate(Some(later)));
    }

    #[test]
    fn keeping_this_computers_replaces_the_accounts_copy() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(0, now, &local);
        fetched(&mut sync, now, Some(copy(6, &renamed("Robin"))), &local);
        let effects = sync.choose(Choice::ThisComputer, now, ctx(&local));
        let [Effect::Save { base: 6, data }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam"));
        assert_eq!(saved(&mut sync, now, 7, &local), [Effect::Remember(7)]);
        assert_eq!(sync.choice, None);
    }

    #[test]
    fn a_newer_version_is_applied_and_applying_it_sends_nothing_back() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let later = now + FETCH_EVERY;
        assert_eq!(sync.tick(later, ctx(&local)), [Effect::Fetch]);
        let effects = fetched(&mut sync, later, Some(copy(5, &renamed("Robin"))), &local);
        let [Effect::Apply(synced), Effect::Remember(5)] = &effects[..] else {
            panic!("{effects:?}")
        };
        // `main` takes it, which changes what travels here.
        let mut taken = local.clone();
        synced.as_ref().clone().apply(&mut taken);
        assert_eq!(taken.nickname, "Robin");
        for second in 1..10 {
            let at = later + Duration::from_secs(second);
            assert!(sync.tick(at, ctx(&taken)).is_empty(), "no save back");
        }
        assert_eq!(sync.seen, 5);
    }

    #[test]
    fn a_change_is_saved_after_the_delay_and_a_burst_goes_as_one() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let one = renamed("Sa");
        let two = renamed("Sam B");
        let second = Duration::from_secs(1);
        assert!(sync.tick(now + second, ctx(&one)).is_empty());
        assert!(sync.tick(now + 2 * second, ctx(&two)).is_empty());
        assert!(
            sync.tick(now + 3 * second, ctx(&two)).is_empty(),
            "too soon"
        );
        let effects = sync.tick(now + 4 * second, ctx(&two));
        let [Effect::Save { base: 3, data }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam B"));
        assert!(
            sync.tick(now + 5 * second, ctx(&two)).is_empty(),
            "one at a time"
        );
        assert_eq!(
            saved(&mut sync, now + 5 * second, 4, &two),
            [Effect::Remember(4)]
        );
        assert!(sync.tick(now + 9 * second, ctx(&two)).is_empty());
    }

    #[test]
    fn a_local_only_change_is_not_sent() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let moved = Settings {
            playback_volume_percent: 40,
            input_device_id: Some("input-id".into()),
            sidebar_width: Some(300),
            ..local.clone()
        };
        for second in 1..10 {
            let at = now + Duration::from_secs(second);
            assert!(sync.tick(at, ctx(&moved)).is_empty());
        }
    }

    #[test]
    fn a_save_another_computer_beat_takes_its_copy() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let mine = renamed("Sam B");
        sync.tick(now, ctx(&mine));
        assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))), Some(3));
        let generation = sync.generation();
        assert_eq!(
            sync.answer(
                now,
                Answer::Saved(generation, Err(problem(problem::CONFLICT))),
                ctx(&mine)
            ),
            [Effect::Fetch]
        );
        let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &mine);
        assert!(matches!(
            &effects[..],
            [Effect::Apply(synced), Effect::Remember(4)] if synced.nickname.as_deref() == Some("Robin")
        ));
    }

    /// What `main` has after running these, and what it was asked to send.
    fn done(effects: &[Effect], local: &Settings) -> (Settings, Option<(i64, Synced)>) {
        let mut next = local.clone();
        let mut sent = None;
        for effect in effects {
            match effect {
                Effect::Apply(synced) => synced.as_ref().clone().apply(&mut next),
                Effect::Save { base, data } => sent = Some((*base, Synced::read(data))),
                _ => {}
            }
        }
        (next, sent)
    }

    /// In step at version 3 with `was`, then this computer has `here` when another one's
    /// `there` comes as version 4. What both make of it is here, and is sent if it is news to
    /// the account.
    fn joined(was: &Settings, here: &Settings, there: &Settings) -> Settings {
        let now = Instant::now();
        let mut sync = in_step(now, was);
        sync.tick(now, ctx(here));
        let later = now + SAVE_DELAY / 2;
        let effects = fetched(&mut sync, later, Some(copy(4, there)), here);
        let (next, sent) = done(&effects, here);
        assert!(effects.contains(&Effect::Remember(4)));
        let all = Synced::from_settings(&next);
        match sent {
            Some((base, data)) => {
                assert_eq!((base, &data), (4, &all));
                assert_ne!(all, Synced::from_settings(there), "nothing new to send");
                assert_eq!(saved(&mut sync, later, 5, &next), [Effect::Remember(5)]);
            }
            None => assert_eq!(all, Synced::from_settings(there)),
        }
        // That was all of it.
        for second in 0..5 {
            let at = later + Duration::from_secs(second);
            assert!(sync.tick(at, ctx(&next)).is_empty());
        }
        next
    }

    #[test]
    fn a_change_here_and_another_there_both_stay() {
        let was = renamed("Sam");
        let mut here = was.clone();
        here.sound_cues = false;
        here.chat.popups = false;
        let mut there = renamed("Robin");
        there.chat.popups_private_only = true;
        there.even_out_voices = true;
        let next = joined(&was, &here, &there);
        assert_eq!(next.nickname, "Robin");
        assert!(next.even_out_voices && !next.sound_cues);
        assert!(!next.chat.popups, "a switch of the same group");
        assert!(next.chat.popups_private_only);
        // What both changed is as the first to save it left it, and the rest still stays.
        here.nickname = "Kim".into();
        let next = joined(&was, &here, &there);
        assert_eq!(next.nickname, "Robin");
        assert!(!next.sound_cues);
        // Only one of them changed anything.
        assert_eq!(joined(&was, &was, &there).nickname, "Robin");
        assert_eq!(joined(&was, &here, &was).nickname, "Kim");
    }

    #[test]
    fn a_save_another_computer_beat_goes_out_again_with_both_changes() {
        let now = Instant::now();
        let was = renamed("Sam");
        let mut sync = in_step(now, &was);
        let mut here = was.clone();
        here.sound_cues = false;
        sync.tick(now, ctx(&here));
        assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&here))), Some(3));
        // Beaten twice in a row, by a nickname and then by a switch.
        let mut there = renamed("Robin");
        for version in [4, 5] {
            let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
            assert_eq!(sync.answer(now, conflict, ctx(&here)), [Effect::Fetch]);
            let effects = fetched(&mut sync, now, Some(copy(version, &there)), &here);
            let (next, sent) = done(&effects, &here);
            let (base, data) = sent.expect("the change goes out again");
            assert_eq!(base, version);
            assert_eq!(data.nickname.as_deref(), Some("Robin"));
            assert_eq!(data.sound_cues, Some(false));
            assert_eq!(data.even_out_voices, Some(version == 5));
            assert_eq!(Synced::from_settings(&next), data);
            here = next;
            there.even_out_voices = true;
        }
        assert_eq!(saved(&mut sync, now, 6, &here), [Effect::Remember(6)]);
        assert!(sync.tick(now + SAVE_DELAY, ctx(&here)).is_empty());
    }

    #[test]
    fn servers_changed_on_two_computers_are_joined_one_by_one() {
        let servers = |all: &[(&str, &str)]| Settings {
            servers: all
                .iter()
                .map(|(address, name)| settings::Server {
                    name: (*name).into(),
                    ..settings::Server::new(*address)
                })
                .collect(),
            ..Settings::default()
        };
        let listed = |settings: &Settings| -> Vec<(String, String)> {
            let servers = settings.servers.iter();
            servers
                .map(|server| (server.address.clone(), server.name.clone()))
                .collect()
        };
        let was = servers(&[("a.example", "A"), ("b.example", "B"), ("c.example", "C")]);
        // Here one was renamed, one removed and one added.
        let here = servers(&[("b.example", "Bee"), ("c.example", "C"), ("d.example", "D")]);
        // There the order changed, one was removed and another added.
        let there = servers(&[("e.example", "E"), ("b.example", "B"), ("a.example", "A")]);
        let next = joined(&was, &here, &there);
        assert_eq!(
            listed(&next),
            listed(&servers(&[
                ("e.example", "E"),
                ("b.example", "Bee"),
                ("d.example", "D"),
            ]))
        );
        // Added in both places it is there once, as the other computer has it.
        let here = servers(&[("a.example", "A"), ("NEW.example", "Mine")]);
        let there = servers(&[("a.example", "A"), ("new.example", "Theirs")]);
        let was = servers(&[("a.example", "A")]);
        assert_eq!(listed(&joined(&was, &here, &there)), listed(&there));
        // Removed here and renamed there: it stays, since someone still cares about it.
        let here = servers(&[("a.example", "A")]);
        let was = servers(&[("a.example", "A"), ("b.example", "B")]);
        let there = servers(&[("a.example", "A"), ("b.example", "Bee")]);
        assert_eq!(listed(&joined(&was, &here, &there)), listed(&there));
        // Twice the same address: its entries can't be told apart, so the list is taken whole.
        let twice = servers(&[("a.example", "A"), ("a.example", "Again")]);
        let here = servers(&[("a.example", "A"), ("b.example", "B")]);
        let was = servers(&[("a.example", "A")]);
        assert_eq!(listed(&joined(&was, &here, &twice)), listed(&twice));
    }

    #[test]
    fn a_server_added_there_leaves_the_password_kept_here() {
        let here = Settings {
            servers: vec![settings::Server {
                password: "sealed".into(),
                ..settings::Server::new("a.example")
            }],
            ..Settings::default()
        };
        let mut changed = here.clone();
        changed.servers[0].name = "Mine".into();
        let mut there = here.clone();
        there.servers.push(settings::Server::new("b.example"));
        let next = joined(&here, &changed, &there);
        assert_eq!(next.servers.len(), 2);
        assert_eq!(next.servers[0].name, "Mine");
        assert_eq!(next.servers[0].password, "sealed");
    }

    #[test]
    fn what_is_set_for_people_is_joined_person_by_person() {
        let audio = |volume_percent| settings::UserAudio {
            volume_percent,
            ..settings::UserAudio::default()
        };
        let mut was = Settings::default();
        was.user_audio.insert("mara".into(), audio(80));
        was.user_audio.insert("theo".into(), audio(80));
        was.stream_muted.insert("mara".into());
        let mut here = was.clone();
        here.user_audio.insert("mara".into(), audio(120));
        here.user_audio.remove("theo");
        here.stream_muted.clear();
        here.stream_muted.insert("kai".into());
        let mut there = was.clone();
        there.user_audio.insert("kai".into(), audio(50));
        there.stream_muted.insert("noor".into());
        let next = joined(&was, &here, &there);
        assert_eq!(
            next.user_audio,
            [("mara".into(), audio(120)), ("kai".into(), audio(50))].into()
        );
        assert_eq!(next.stream_muted, ["kai".into(), "noor".into()].into());
    }

    #[test]
    fn a_stream_quality_is_never_mixed() {
        let was = Settings::default();
        let mut here = was.clone();
        here.share.quality.frame_rate = 15;
        let mut there = was.clone();
        there.share.quality.video_kbps += 1000;
        assert_eq!(joined(&was, &here, &there).share, there.share);
    }

    #[test]
    fn a_change_made_before_the_account_answered_stays() {
        let now = Instant::now();
        let was = renamed("Sam");
        let mut sync = started(3, now, &was);
        let mut here = was.clone();
        here.sound_cues = false;
        sync.tick(now, ctx(&here));
        let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &here);
        let (next, sent) = done(&effects, &here);
        assert_eq!(next.nickname, "Robin");
        assert!(!next.sound_cues);
        assert_eq!(sent.map(|(base, _)| base), Some(4));
        // Of one from before the app was last closed nothing is known any more: with a newer
        // copy there is no telling who changed what, and the account's is taken whole.
        let mut sync = started(3, now, &here);
        let effects = fetched(&mut sync, now, Some(copy(4, &renamed("Robin"))), &here);
        let (next, sent) = done(&effects, &here);
        assert!(next.sound_cues);
        assert_eq!(sent, None);
    }

    #[test]
    fn a_setting_the_newer_copy_lacks_or_garbles_stays_as_it_is_here() {
        let now = Instant::now();
        let was = renamed("Sam");
        let mut sync = in_step(now, &was);
        let mut here = was.clone();
        here.sound_cues = false;
        sync.tick(now, ctx(&here));
        let mut newer = copy(4, &renamed("Robin"));
        let data = newer.data.as_object_mut().unwrap();
        data.remove("sound_cues");
        data.insert("mic_start".into(), "shouting".into());
        data.insert("laser_mode".into(), true.into());
        let effects = fetched(&mut sync, now, Some(newer), &here);
        let (next, _) = done(&effects, &here);
        assert_eq!(next.nickname, "Robin");
        assert!(!next.sound_cues);
        assert_eq!(next.mic_start, was.mic_start);
        let Some(Effect::Save { data, .. }) = effects.last() else {
            panic!("{effects:?}")
        };
        assert_eq!(data["laser_mode"], true, "another version's, untouched");
        assert_eq!(data["sound_cues"], false);
    }

    #[test]
    fn a_save_whose_answer_got_lost_is_known_when_it_comes_back() {
        let now = Instant::now();
        let was = renamed("Sam");
        let mut sync = in_step(now, &was);
        let sent = renamed("Sam B");
        sync.tick(now, ctx(&sent));
        assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&sent))), Some(3));
        // The server saved it as version 4, but its answer never came. Then the name changes
        // again: that is one change more, not one against it.
        let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
        assert!(sync.answer(now, lost, ctx(&sent)).is_empty());
        let here = renamed("Sam C");
        let later = now + SAVE_DELAY + RETRY;
        sync.tick(later, ctx(&here));
        let again = sync.tick(later + SAVE_DELAY, ctx(&here));
        assert_eq!(save_base(&again), Some(3), "{again:?}");
        let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
        assert_eq!(sync.answer(later, conflict, ctx(&here)), [Effect::Fetch]);
        let effects = fetched(&mut sync, later, Some(copy(4, &sent)), &here);
        let [Effect::Remember(4), Effect::Save { base: 4, data }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam C"));

        // The very first save of an account works the same: that copy is no one else's, so
        // there is nothing to choose.
        let mut sync = started(0, now, &sent);
        assert_eq!(save_base(&fetched(&mut sync, now, None, &sent)), Some(0));
        let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
        sync.answer(now, lost, ctx(&sent));
        sync.tick(now, ctx(&here));
        let effects = sync.tick(now + RETRY, ctx(&here));
        assert_eq!(save_base(&effects), Some(0), "{effects:?}");
        let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
        sync.answer(now, conflict, ctx(&here));
        let effects = fetched(&mut sync, now, Some(copy(1, &sent)), &here);
        assert!(matches!(
            &effects[..],
            [Effect::Remember(1), Effect::Save { base: 1, .. }]
        ));
        assert_eq!(sync.choice, None);
    }

    /// The server took the first of two saves without an answer, and was gone for the second.
    #[test]
    fn the_first_of_several_lost_saves_is_known_when_it_comes_back() {
        let now = Instant::now();
        let was = renamed("Sam");
        let mut sync = in_step(now, &was);
        let mut at = now;
        for name in ["Sam B", "Sam C"] {
            let here = renamed(name);
            sync.tick(at, ctx(&here));
            at += SAVE_DELAY + RETRY;
            assert_eq!(save_base(&sync.tick(at, ctx(&here))), Some(3), "{name}");
            let lost = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
            assert!(sync.answer(at, lost, ctx(&here)).is_empty());
        }
        let here = renamed("Sam D");
        sync.tick(at, ctx(&here));
        at += SAVE_DELAY + RETRY * 2;
        assert_eq!(save_base(&sync.tick(at, ctx(&here))), Some(3));
        let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
        assert_eq!(sync.answer(at, conflict, ctx(&here)), [Effect::Fetch]);
        let arrived = copy(4, &renamed("Sam B"));
        let effects = fetched(&mut sync, at, Some(arrived), &here);
        let [Effect::Remember(4), Effect::Save { base: 4, data }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(Synced::read(data).nickname.as_deref(), Some("Sam D"));
    }

    #[test]
    fn opening_the_chat_sends_nothing() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let mut open = local.clone();
        open.chat.hidden = !local.chat.hidden;
        sync.tick(now, ctx(&open));
        assert!(sync.tick(now + SAVE_DELAY, ctx(&open)).is_empty());
    }

    #[test]
    fn an_answer_that_comes_during_setup_holds_nothing_up_after_it() {
        let now = Instant::now();
        let local = renamed("Sam");
        let setup = Context {
            onboarding: true,
            ..ctx(&local)
        };
        // A check: it is asked again once setup is over.
        let mut sync = in_step(now, &local);
        assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
        let theirs = Some(copy(4, &renamed("Robin")));
        let answer = Answer::Fetched(sync.generation(), Ok(theirs));
        assert!(sync.answer(now, answer, setup).is_empty());
        assert!(sync.tick(now, setup).is_empty());
        assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch]);

        // A save the server took is one, whatever is on the screen here.
        let mut sync = in_step(now, &local);
        let mine = renamed("Sam B");
        sync.tick(now, ctx(&mine));
        assert_eq!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))), Some(3));
        let setup = Context {
            onboarding: true,
            ..ctx(&mine)
        };
        let answer = SettingsSaved {
            version: 4,
            updated_at: 1_700_000_000,
        };
        let answer = Answer::Saved(sync.generation(), Ok(answer));
        assert_eq!(sync.answer(now, answer, setup), [Effect::Remember(4)]);
        assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());

        // One that failed goes out after it.
        let newer = renamed("Sam C");
        sync.tick(now, ctx(&newer));
        assert_eq!(
            save_base(&sync.tick(now + SAVE_DELAY, ctx(&newer))),
            Some(4)
        );
        let setup = Context {
            onboarding: true,
            ..ctx(&newer)
        };
        let answer = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
        assert!(sync.answer(now, answer, setup).is_empty());
        assert_eq!(sync.tick(now, ctx(&newer)), [Effect::Fetch]);
        let effects = fetched(&mut sync, now, Some(copy(4, &mine)), &newer);
        assert_eq!(save_base(&effects), Some(4));
    }

    #[test]
    fn a_choice_counts_while_a_check_is_out_and_is_asked_once() {
        let now = Instant::now();
        let local = renamed("Sam");
        let theirs = renamed("Robin");
        let choosing = || {
            let mut sync = started(0, now, &local);
            fetched(&mut sync, now, Some(copy(6, &theirs)), &local);
            let later = now + FETCH_EVERY;
            assert_eq!(sync.tick(later, ctx(&local)), [Effect::Fetch]);
            let answer = Answer::Fetched(sync.generation(), Ok(Some(copy(6, &theirs))));
            (sync, answer)
        };
        let (mut sync, late) = choosing();
        let effects = sync.choose(Choice::Account, now, ctx(&local));
        assert!(matches!(
            &effects[..],
            [Effect::Apply(_), Effect::Remember(6)]
        ));
        assert!(sync.answer(now, late, ctx(&theirs)).is_empty());
        assert_eq!(sync.choice, None);
        assert_eq!(sync.tick(now, ctx(&theirs)), [Effect::Fetch], "made anew");

        // This computer's, with the server gone just then: it goes out when that is back.
        let (mut sync, late) = choosing();
        let effects = sync.choose(Choice::ThisComputer, now, ctx(&local));
        assert_eq!(save_base(&effects), Some(6));
        assert!(sync.answer(now, late, ctx(&local)).is_empty());
        let failed = Answer::Saved(sync.generation(), Err(problem(OFFLINE)));
        assert!(sync.answer(now, failed, ctx(&local)).is_empty());
        assert_eq!(sync.status(true), Status::Offline);
        assert_eq!(save_base(&sync.tick(now + RETRY, ctx(&local))), Some(6));
        // Another computer saves in between: what was chosen here still stands.
        let conflict = Answer::Saved(sync.generation(), Err(problem(problem::CONFLICT)));
        assert_eq!(sync.answer(now, conflict, ctx(&local)), [Effect::Fetch]);
        let mut newer = theirs.clone();
        newer.even_out_voices = true;
        let effects = fetched(&mut sync, now, Some(copy(7, &newer)), &local);
        let (next, sent) = done(&effects, &local);
        assert_eq!(next.nickname, "Sam");
        assert!(next.even_out_voices);
        assert_eq!(sent.map(|(base, _)| base), Some(7));
    }

    #[test]
    fn a_signed_out_answer_stops_and_forgets_the_version() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(3, now, &local);
        let generation = sync.generation();
        assert_eq!(
            sync.answer(
                now,
                Answer::Fetched(generation, Err(problem(problem::SIGNED_OUT))),
                ctx(&local)
            ),
            [Effect::Remember(0), Effect::SessionEnded]
        );
        assert_eq!(sync.seen, 0);
        // The app has no session now, so nothing more is asked.
        let gone = Context {
            signed_in: false,
            ..ctx(&local)
        };
        assert!(sync.tick(now + FETCH_EVERY, gone).is_empty());
        assert_eq!(sync.status(false), Status::SignedOut);
    }

    #[test]
    fn a_change_that_never_went_out_is_sent_at_the_next_look() {
        let now = Instant::now();
        let before = Settings::default();
        let after = renamed("Kim");
        // The server still has version 4, from before the nickname changed here.
        let mut sync = started(4, now, &after);
        let effects = fetched(&mut sync, now, Some(copy(4, &before)), &after);
        assert_eq!(save_base(&effects), Some(4));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Apply(_))));
    }

    #[test]
    fn offline_leaves_everything_alone_and_tries_again_soon() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        let mine = renamed("Sam B");
        sync.tick(now, ctx(&mine));
        assert!(save_base(&sync.tick(now + SAVE_DELAY, ctx(&mine))).is_some());
        let generation = sync.generation();
        assert!(
            sync.answer(
                now + SAVE_DELAY,
                Answer::Saved(generation, Err(problem(OFFLINE))),
                ctx(&mine)
            )
            .is_empty(),
            "nothing applied, nothing forgotten"
        );
        assert_eq!(sync.seen, 3);
        assert_eq!(sync.status(true), Status::Offline);
        assert!(
            sync.tick(now + SAVE_DELAY + RETRY / 2, ctx(&mine))
                .is_empty()
        );
        let effects = sync.tick(now + SAVE_DELAY + RETRY, ctx(&mine));
        assert_eq!(save_base(&effects), Some(3), "{effects:?}");
        assert_eq!(saved(&mut sync, now, 4, &mine), [Effect::Remember(4)]);
        assert_eq!(sync.status(true), Status::UpToDate(Some(now)));

        // A check that fails is tried again too, and changes nothing.
        let mut sync = started(3, now, &local);
        let generation = sync.generation();
        assert!(
            sync.answer(
                now,
                Answer::Fetched(generation, Err(problem(problem::SERVER))),
                ctx(&local)
            )
            .is_empty()
        );
        assert_eq!(sync.status(true), Status::Offline);
        assert_eq!(sync.tick(now + RETRY, ctx(&local)), [Effect::Fetch]);
    }

    #[test]
    fn a_server_that_stays_away_is_asked_less_and_less_often() {
        let local = renamed("Sam");
        let mut now = Instant::now();
        let mut sync = started(3, now, &local);
        let fail = |sync: &mut SettingsSync, now| {
            let generation = sync.generation();
            sync.answer(
                now,
                Answer::Fetched(generation, Err(problem(problem::SERVER))),
                ctx(&local),
            );
        };
        for wait in [30, 60, 120, 240, 300, 300] {
            fail(&mut sync, now);
            let wait = Duration::from_secs(wait);
            let early = now + wait - Duration::from_secs(1);
            assert_eq!(sync.tick(early, ctx(&local)), []);
            now += wait;
            assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch], "{wait:?}");
        }
        // Once it answers, the next failure is tried again soon.
        fetched(&mut sync, now, Some(copy(3, &local)), &local);
        assert_eq!(sync.status(true), Status::UpToDate(Some(now)));
        now += FETCH_EVERY;
        assert_eq!(sync.tick(now, ctx(&local)), [Effect::Fetch]);
        fail(&mut sync, now);
        assert_eq!(sync.tick(now + RETRY, ctx(&local)), [Effect::Fetch]);
    }

    #[test]
    fn nothing_is_sent_or_checked_before_the_first_answer() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(3, now, &local);
        let mine = renamed("Sam B");
        sync.tick(now, ctx(&mine));
        assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());
        // The change waits for the check, then goes based on what it found, and only once.
        let effects = fetched(&mut sync, now, Some(copy(3, &local)), &mine);
        assert_eq!(save_base(&effects), Some(3));
        assert!(sync.tick(now + SAVE_DELAY, ctx(&mine)).is_empty());
    }

    #[test]
    fn not_during_first_run_setup() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = SettingsSync::new(3);
        let setup = Context {
            onboarding: true,
            ..ctx(&local)
        };
        assert!(sync.signed_in(now, setup).is_empty());
        assert!(sync.tick(now + FETCH_EVERY, setup).is_empty());
        let unsaved = Context {
            local: None,
            ..ctx(&local)
        };
        assert!(sync.tick(now + FETCH_EVERY, unsaved).is_empty());
        assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
    }

    #[test]
    fn signing_out_forgets_the_version_and_drops_answers_on_their_way() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(3, now, &local);
        let generation = sync.generation();
        assert_eq!(sync.signed_out(), [Effect::Remember(0)]);
        assert!(sync.signed_out().is_empty(), "once");
        assert_eq!(sync.seen, 0);
        // Signed in again straight away, the old answer doesn't count for the new session.
        assert_eq!(sync.signed_in(now, ctx(&local)), [Effect::Fetch]);
        let late = Answer::Fetched(generation, Ok(Some(copy(9, &renamed("Robin")))));
        assert!(sync.answer(now, late, ctx(&local)).is_empty());
        assert_eq!(sync.status(true), Status::Syncing);
    }

    #[test]
    fn checks_every_five_minutes() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = in_step(now, &local);
        assert!(sync.tick(now + FETCH_EVERY / 2, ctx(&local)).is_empty());
        assert_eq!(sync.tick(now + FETCH_EVERY, ctx(&local)), [Effect::Fetch]);
    }

    #[test]
    fn a_save_keeps_fields_only_a_newer_version_knows() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(3, now, &local);
        let mut newer = copy(3, &local);
        newer.data["laser_mode"] = serde_json::json!(true);
        fetched(&mut sync, now, Some(newer), &local);
        let mine = renamed("Sam B");
        sync.tick(now, ctx(&mine));
        let effects = sync.tick(now + SAVE_DELAY, ctx(&mine));
        let [Effect::Save { data, .. }] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(data["laser_mode"], true);
        assert_eq!(data["nickname"], "Sam B");
    }

    #[test]
    fn a_server_that_lost_its_copy_is_given_this_computers_again() {
        let now = Instant::now();
        let local = renamed("Sam");
        let mut sync = started(3, now, &local);
        assert_eq!(save_base(&fetched(&mut sync, now, None, &local)), Some(0));
    }

    #[test]
    fn the_status_line_says_how_long_ago_in_words() {
        assert_eq!(ago(Duration::from_secs(20)), "just now");
        assert_eq!(ago(Duration::from_secs(60)), "1 minute ago");
        assert_eq!(ago(Duration::from_secs(150)), "2 minutes ago");
        assert_eq!(ago(Duration::from_secs(3_700)), "1 hour ago");
        assert_eq!(ago(Duration::from_secs(3 * 3_600)), "3 hours ago");
    }
}
