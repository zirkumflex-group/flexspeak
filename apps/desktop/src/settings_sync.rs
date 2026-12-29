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
//! takes the time and the settings as they are, and returns [`Effect`]s for `app` to run.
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

/// Something for `app` to do.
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
    /// settings here. `app` saves what is still being changed first, so that counts too.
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
            // It may lack the one setting that is left out until it is chosen.
            let lacks = synced.share_private.is_none() && local.share_private.is_some();
            if synced.matches(local) && !lacks {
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
        // Not chosen then, it isn't there either, and choosing it here since is news.
        before.share_private = was.share_private;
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
        let theirs = fields(there);
        let only_here = here.keys().filter(|name| !theirs.contains_key(*name));
        for name in theirs.keys().chain(only_here).cloned() {
            let (was, here, there) = (was.get(&name), here.get(&name), theirs.get(&name));
            let value = join(was, here, there, IN_PARTS.contains(&name.as_str()));
            if here != was && value.as_ref() != here {
                given_up.push(name.clone());
            }
            if value.as_ref() != there {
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
mod tests;
