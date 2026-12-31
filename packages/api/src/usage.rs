//! Usage data for the recap: what someone did with Flexspeak on a day, hour by hour, and who
//! and where they were together.
//!
//! Nothing is counted or sent until the person says yes ([`AgreeUsage`]), and only days that are
//! over everywhere are sent. [`UsageDay`] is all a day can hold: totals by [`Metric`], the people
//! of the day and its channels. What was said, written or shown is never part of it.
//!
//! A day belongs to the account that sends it and is only given back to that account. The people
//! in it are others, who may not use Flexspeak: never show it to anyone else.
//!
//! The rules both sides follow are here: when a day starts and ends ([`Day`]), what can be
//! counted and the most it can come to ([`Metric`]), and what doesn't add up
//! ([`UsageDay::check`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};

use serde::{Deserialize, Serialize};

/// The version of what someone says yes to: the app's question and the README's section on
/// usage data. It goes up when more is sent than they said, and everyone is asked again.
pub const TERMS: u32 = 1;
/// The first day the backend takes: nothing was counted before.
pub const FIRST_DAY: Day = Day(20_811);
/// How far back a day may lie when it arrives, for computers that were offline.
pub const OLDEST_DAYS: i64 = 400;
/// The most days one [`ReportUsage`] carries, and the most bytes it can take.
pub const REPORT_DAYS: usize = 7;
pub const REPORT_BYTES: usize = 512 * 1024;
/// The most computers that can report the same day for one account.
pub const DEVICES: usize = 4;
/// The most people and channels a day names: those with the most time.
pub const DAY_PEOPLE: usize = 100;
pub const DAY_ROOMS: usize = 30;
/// The most bytes of a name or an id in it.
pub const NAME_BYTES: usize = 128;
/// No hour holds more. In the night the clocks go back, one hour comes twice and counts once.
pub const HOUR_SECONDS: u64 = 3600;
pub const DAY_SECONDS: u64 = 24 * HOUR_SECONDS;

/// A day starts at five in the morning on the clock of the computer that counts it, so an
/// evening that runs past midnight stays one day.
pub const DAY_STARTS: i64 = 5 * 3600;
/// When the last place on earth (UTC-12) is done with a day, in seconds after it began in UTC.
const OVER_EVERYWHERE: i64 = (24 + 5 + 12) * 3600;

/// A calendar day, written `2026-12-24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Day(i64);

impl Day {
    /// The day a moment belongs to, where clocks are `offset` seconds ahead of UTC.
    pub fn of(unix: i64, offset: i64) -> Self {
        Self((unix + offset - DAY_STARTS).div_euclid(86_400))
    }

    /// Whether the day is over everywhere, so nobody can still add to it.
    pub fn over(self, now: i64) -> bool {
        now >= self.0 * 86_400 + OVER_EVERYWHERE
    }

    /// The day `days` later, or earlier.
    pub fn plus(self, days: i64) -> Self {
        Self(self.0 + days)
    }

    pub(crate) fn from_date(year: i64, month: i64, day: i64) -> Self {
        // Counts from the first of March, so a leap day is a year's last day.
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        Self(era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468)
    }

    /// Its number, counted from 1 January 1970, and the day with a number.
    pub(crate) fn number(self) -> i64 {
        self.0
    }

    pub(crate) fn numbered(days: i64) -> Self {
        Self(days)
    }

    pub(crate) fn date(self) -> (i64, i64, i64) {
        let shifted = self.0 + 719_468;
        let era = shifted.div_euclid(146_097);
        let of_era = shifted.rem_euclid(146_097);
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let shifted_month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        (year + era * 400 + i64::from(month <= 2), month, day)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.date();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

impl FromStr for Day {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let wrong = || "A day is written like 2026-12-24.".to_owned();
        let parts: Vec<&str> = text.split('-').collect();
        let [year, month, day] = parts[..] else {
            return Err(wrong());
        };
        let digits = |part: &str, count: usize| {
            (part.len() == count && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse::<i64>().ok())
                .flatten()
                .ok_or_else(wrong)
        };
        let day = Self::from_date(digits(year, 4)?, digits(month, 2)?, digits(day, 2)?);
        // The 31st of February comes out as a day in March.
        if day.to_string() == text {
            Ok(day)
        } else {
            Err(wrong())
        }
    }
}

impl TryFrom<String> for Day {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Day> for String {
    fn from(day: Day) -> Self {
        day.to_string()
    }
}

/// How two parts of a day make one: two hours of it, or two computers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Sum,
    Most,
}

impl Join {
    pub fn join(self, one: u64, other: u64) -> u64 {
        match self {
            Self::Sum => one.saturating_add(other),
            Self::Most => one.max(other),
        }
    }
}

macro_rules! metrics {
    ($($(#[$doc:meta])* $name:ident = $id:literal, $join:ident, $most:expr;)*) => {
        /// Everything a report can hold. Times are in seconds.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Metric {
            $($(#[$doc])* $name,)*
        }

        impl Metric {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            /// Its name in a report. Never changes, and never means something else.
            pub fn id(self) -> &'static str {
                match self { $(Self::$name => $id,)* }
            }

            pub fn join(self) -> Join {
                match self { $(Self::$name => Join::$join,)* }
            }

            /// The most one hour can hold.
            pub fn most(self) -> u64 {
                match self { $(Self::$name => $most,)* }
            }
        }
    };
}

/// The most presses, messages and the like in an hour: one a second.
const MANY: u64 = 3_600;
/// The most people anywhere at once.
const CROWD: u64 = 1_000;

metrics! {
    /// Time on any server.
    Connected = "connected", Sum, HOUR_SECONDS;
    /// Time of that with nobody else in your channel.
    Alone = "alone", Sum, HOUR_SECONDS;
    /// Time in a channel with others while you and at least one of them were taking part.
    Together = "together", Sum, HOUR_SECONDS;
    /// The longest stretch of that without a real break, up to this hour.
    Sitting = "sitting", Most, DAY_SECONDS;
    /// The most people in your channel at once, you included.
    Crowd = "crowd", Most, CROWD;
    /// Time your voice went out.
    Talk = "talk", Sum, HOUR_SECONDS;
    /// How often you started to say something.
    Phrases = "phrases", Sum, MANY;
    /// The longest you talked without a pause.
    Monologue = "monologue", Most, DAY_SECONDS;
    /// Time you talked while somebody else did.
    TalkOver = "talk_over", Sum, HOUR_SECONDS;
    /// How often you noticed that you were talking while muted.
    MutedTalk = "muted_talk", Sum, MANY;
    /// How often you muted yourself.
    Mutes = "mutes", Sum, MANY;
    /// How often you deafened yourself.
    Deafens = "deafens", Sum, MANY;
    /// Time deafened.
    Deafened = "deafened", Sum, HOUR_SECONDS;
    /// Time a music bot played for you.
    Music = "music", Sum, HOUR_SECONDS;
    /// Shares started.
    Shares = "shares", Sum, MANY;
    /// Time something of yours was live.
    Share = "share", Sum, HOUR_SECONDS;
    /// Time of that with at least one viewer.
    ShareWatched = "share_watched", Sum, HOUR_SECONDS;
    /// Time of it with a camera.
    Camera = "camera", Sum, HOUR_SECONDS;
    /// The most viewers at once.
    Viewers = "viewers", Most, CROWD;
    /// The time all your viewers spent watching, added up.
    Audience = "audience", Sum, CROWD * HOUR_SECONDS;
    /// Streams of others you opened.
    Watches = "watches", Sum, MANY;
    /// Time you watched at least one.
    Watch = "watch", Sum, HOUR_SECONDS;
    /// Messages to a channel or a whole server. Private ones aren't counted.
    Messages = "messages", Sum, MANY;
    /// Files sent to a channel or a whole server.
    Files = "files", Sum, MANY;
    /// Their size, in bytes.
    FileBytes = "file_bytes", Sum, 1_000_000_000_000;
    /// Pokes sent and received.
    PokesSent = "pokes_sent", Sum, MANY;
    PokesGot = "pokes_got", Sum, MANY;
    /// Whispers sent.
    Whispers = "whispers", Sum, MANY;
    /// How often you went to another channel.
    Hops = "hops", Sum, MANY;
    /// How often you were kicked out of one.
    Kicked = "kicked", Sum, MANY;
    /// How often the connection to a server broke off.
    Drops = "drops", Sum, MANY;
    /// Updates installed.
    Updates = "updates", Sum, MANY;
}

impl Metric {
    /// Whether it is a length of time, in seconds.
    pub fn is_time(self) -> bool {
        use Metric::{Audience, Monologue, Sitting, Talk};
        matches!(self, Talk | Monologue | Sitting | Audience) || self.within().is_some()
    }

    /// Time that can only be spent during another one, so never more than it.
    fn within(self) -> Option<Self> {
        use Metric::{
            Alone, Camera, Connected, Deafened, Music, Share, ShareWatched, TalkOver, Together,
            Watch,
        };
        match self {
            // Nothing happens off every server. Itself, so it counts as a time.
            Connected | Alone | Together | TalkOver | Deafened | Music | Share | Watch => {
                Some(Connected)
            }
            ShareWatched | Camera => Some(Share),
            _ => None,
        }
    }

    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|metric| metric.id() == id)
    }
}

/// Totals by [`Metric::id`]. What is 0 is left out.
pub type Totals = BTreeMap<String, u64>;

fn total(totals: &Totals, metric: Metric) -> u64 {
    totals.get(metric.id()).copied().unwrap_or(0)
}

/// Two parts of a day as one, cut to what `most` allows.
fn join_totals(one: &Totals, other: &Totals, most: impl Fn(Metric) -> u64) -> Totals {
    (Metric::ALL.iter())
        .filter_map(|metric| {
            let value = metric
                .join()
                .join(total(one, *metric), total(other, *metric))
                .min(most(*metric));
            (value > 0).then(|| (metric.id().to_owned(), value))
        })
        .collect()
}

/// An hour's totals the backend knows, if they fit into an hour and into each other. A name it
/// doesn't know comes from a newer app and is left out.
fn check_hour(totals: &Totals) -> Result<Totals, String> {
    let known: Totals = (Metric::ALL.iter())
        .filter_map(|metric| Some((metric.id().to_owned(), *totals.get(metric.id())?)))
        .filter(|(_, value)| *value > 0)
        .collect();
    for metric in Metric::ALL {
        let value = total(&known, *metric);
        if value > metric.most() {
            return Err(format!("`{}` is more than an hour can hold.", metric.id()));
        }
        if let Some(whole) = metric
            .within()
            .filter(|whole| value > total(&known, *whole))
        {
            return Err(format!(
                "`{}` can't be longer than `{}`.",
                metric.id(),
                whole.id()
            ));
        }
    }
    // Both are cut to whole seconds, so the viewers can be a second ahead.
    let watched = total(&known, Metric::ShareWatched) + 1;
    if total(&known, Metric::Audience) > watched * total(&known, Metric::Viewers) {
        return Err("The viewers can't have watched that long together.".into());
    }
    Ok(known)
}

/// Time with somebody on a day, in seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Company {
    /// Their TeamSpeak uid, or their name where the server doesn't say.
    pub who: String,
    /// What they were called last.
    pub name: String,
    /// While both of you were taking part.
    pub together: u64,
    /// You watched a stream of theirs.
    pub watched: u64,
    /// They watched one of yours.
    pub viewed: u64,
}

/// Time together with others in a channel on a day, in seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    /// The TeamSpeak server's uid, and its name.
    pub server: String,
    pub server_name: String,
    /// The channel's number there, and its name.
    pub channel: u64,
    pub name: String,
    pub together: u64,
}

/// What was counted on a day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageDay {
    pub day: Day,
    /// The totals of each hour with something in it: 0 to 23, on the clock of the computer.
    #[serde(default)]
    pub hours: BTreeMap<u8, Totals>,
    /// At most [`DAY_PEOPLE`], the most time first.
    #[serde(default)]
    pub people: Vec<Company>,
    /// At most [`DAY_ROOMS`], the most time first.
    #[serde(default)]
    pub rooms: Vec<Room>,
}

/// A name or an id as a day can hold it: no control characters, and not too long.
fn fit(text: &str) -> String {
    let mut fit = String::new();
    for c in text.trim().chars().filter(|c| !c.is_control()) {
        if fit.len() + c.len_utf8() > NAME_BYTES {
            break;
        }
        fit.push(c);
    }
    fit
}

fn fits(text: &str) -> bool {
    text.len() <= NAME_BYTES && !text.chars().any(char::is_control)
}

impl UsageDay {
    pub fn is_empty(&self) -> bool {
        self.hours.is_empty() && self.people.is_empty() && self.rooms.is_empty()
    }

    /// The whole day's totals.
    pub fn totals(&self) -> Totals {
        self.hours.values().fold(Totals::new(), |day, hour| {
            join_totals(&day, hour, |_| u64::MAX)
        })
    }

    /// The day cut to what the backend takes: nothing longer than what it is part of, everyone
    /// once, and the longest first.
    pub fn fitted(mut self) -> Self {
        for totals in self.hours.values_mut() {
            let mut hour = join_totals(totals, &Totals::new(), Metric::most);
            for metric in Metric::ALL {
                if let Some(whole) = metric.within() {
                    let most = total(&hour, whole);
                    if let Some(value) = hour.get_mut(metric.id()) {
                        *value = most.min(*value);
                    }
                }
            }
            let most = (total(&hour, Metric::ShareWatched) + 1) * total(&hour, Metric::Viewers);
            if let Some(audience) = hour.get_mut(Metric::Audience.id()) {
                *audience = most.min(*audience);
            }
            hour.retain(|_, value| *value > 0);
            *totals = hour;
        }
        self.hours
            .retain(|hour, totals| *hour < 24 && !totals.is_empty());
        let day = self.totals();
        let together = total(&day, Metric::Together);

        let mut people: BTreeMap<String, Company> = BTreeMap::new();
        for person in self.people {
            let who = fit(&person.who);
            if who.is_empty() {
                continue;
            }
            let one = people.entry(who.clone()).or_default();
            one.together = (one.together.saturating_add(person.together)).min(together);
            one.watched =
                (one.watched.saturating_add(person.watched)).min(total(&day, Metric::Watch));
            one.viewed =
                (one.viewed.saturating_add(person.viewed)).min(total(&day, Metric::ShareWatched));
            one.name = fit(&person.name);
            one.who = who;
        }
        self.people = people.into_values().collect();
        self.people.retain(|one| one.time() > 0);
        self.people.sort_by_key(|one| std::cmp::Reverse(one.time()));
        self.people.truncate(DAY_PEOPLE);

        let mut rooms: BTreeMap<(String, u64), Room> = BTreeMap::new();
        for room in self.rooms {
            let server = fit(&room.server);
            let one = rooms.entry((server.clone(), room.channel)).or_default();
            *one = Room {
                together: (one.together.saturating_add(room.together)).min(together),
                server,
                server_name: fit(&room.server_name),
                channel: room.channel,
                name: fit(&room.name),
            };
        }
        self.rooms = rooms.into_values().collect();
        self.rooms.retain(|room| room.together > 0);
        self.rooms
            .sort_by_key(|room| std::cmp::Reverse(room.together));
        self.rooms.truncate(DAY_ROOMS);
        self
    }

    /// The day as the backend keeps it, without what it doesn't know, if it adds up. Otherwise,
    /// what is wrong. A day that was [`Self::fitted`] always does.
    pub fn check(&self) -> Result<Self, String> {
        let mut hours = BTreeMap::new();
        for (hour, totals) in &self.hours {
            if *hour > 23 {
                return Err("A day has 24 hours.".into());
            }
            let totals = check_hour(totals)?;
            if !totals.is_empty() {
                hours.insert(*hour, totals);
            }
        }
        let day = Self {
            hours,
            ..self.clone()
        };
        let totals = day.totals();
        let most = |metric| total(&totals, metric);
        if day.people.len() > DAY_PEOPLE || day.rooms.len() > DAY_ROOMS {
            return Err("That is too many people or channels for a day.".into());
        }
        let mut seen = BTreeSet::new();
        for one in &day.people {
            if one.who.is_empty() || !fits(&one.who) || !fits(&one.name) {
                return Err("That isn't a name.".into());
            }
            if !seen.insert(&one.who) {
                return Err("Everyone is there once.".into());
            }
            if one.together > most(Metric::Together)
                || one.watched > most(Metric::Watch)
                || one.viewed > most(Metric::ShareWatched)
            {
                return Err("Nobody can be there for longer than you were.".into());
            }
        }
        let mut seen = BTreeSet::new();
        for room in &day.rooms {
            if ![&room.server, &room.server_name, &room.name]
                .into_iter()
                .all(|text| fits(text))
            {
                return Err("That isn't a name.".into());
            }
            if !seen.insert((&room.server, room.channel)) {
                return Err("Every channel is there once.".into());
            }
            if room.together > most(Metric::Together) {
                return Err("No channel can hold more than the day.".into());
            }
        }
        Ok(day)
    }

    /// What two computers counted on the same day, as one. Being on both at once doesn't make an
    /// hour longer.
    pub fn joined(mut self, other: Self) -> Self {
        for (hour, totals) in other.hours {
            let one = self.hours.entry(hour).or_default();
            *one = join_totals(one, &totals, Metric::most);
        }
        self.people.extend(other.people);
        self.rooms.extend(other.rooms);
        self.fitted()
    }
}

impl Company {
    /// All of it, to tell who counts most.
    fn time(&self) -> u64 {
        (self.together)
            .saturating_add(self.watched)
            .saturating_add(self.viewed)
    }
}

/// Says yes to usage data being kept in the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgreeUsage {
    /// The [`TERMS`] the person was shown.
    pub terms: u32,
}

/// That yes, as the backend keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageAgreement {
    pub terms: u32,
    /// Unix seconds.
    pub agreed_at: i64,
    /// Names this yes. Deleting the usage data ends it, and a computer that still reports under
    /// it learns that way that it was deleted.
    pub key: String,
}

/// Days counted on one computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportUsage {
    /// The [`UsageAgreement::key`] the days are sent under.
    pub key: String,
    /// Made up by the app once for each computer: 32 lowercase hex digits. It says nothing
    /// about the computer; it only keeps two computers' days apart.
    pub device: String,
    /// At most [`REPORT_DAYS`].
    pub days: Vec<UsageDay>,
}

/// What became of each day sent, in the same order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReported {
    pub days: Vec<Verdict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Kept now.
    Kept,
    /// Kept before, and left as it was: a day can't be changed once it arrived.
    Known,
    /// Not over everywhere yet, by the backend's clock. Send it again later.
    Early,
    /// Not kept: from before [`FIRST_DAY`], too old, from too many computers, or it doesn't add
    /// up. Sending it again changes nothing.
    Refused,
}

/// The usage data an account has: several computers' days joined into one, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<UsageAgreement>,
    pub days: Vec<UsageDay>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        text.parse().unwrap()
    }

    fn totals(of: &[(Metric, u64)]) -> Totals {
        of.iter().map(|(m, v)| (m.id().to_owned(), *v)).collect()
    }

    #[test]
    fn days_are_written_and_read_back() {
        assert_eq!(FIRST_DAY.to_string(), "2026-12-24");
        assert_eq!(day("1970-01-01"), Day(0));
        // Every day of eight centuries, both ways, in order.
        let mut last = day("1599-12-31");
        for _ in 0..300_000 {
            let next = last.plus(1);
            assert_eq!(day(&next.to_string()), next);
            assert!(next.to_string() > last.to_string());
            last = next;
        }
        for wrong in [
            "",
            "2026-12",
            "2026-2-03",
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "+026-04-01",
            "2026-12-24T00",
            "12345-01-01",
        ] {
            assert!(wrong.parse::<Day>().is_err(), "{wrong}");
        }
        assert_eq!(
            serde_json::to_string(&day("2028-02-29")).unwrap(),
            r#""2028-02-29""#
        );
        assert!(serde_json::from_str::<Day>(r#""yesterday""#).is_err());
    }

    #[test]
    fn a_day_runs_from_five_to_five_on_the_local_clock() {
        // 2026-12-24 00:00 UTC.
        let midnight = 1_798_070_400;
        let berlin = 3600;
        assert_eq!(
            Day::of(midnight + 4 * 3600 - 1, berlin).to_string(),
            "2026-12-23"
        );
        assert_eq!(
            Day::of(midnight + 4 * 3600, berlin).to_string(),
            "2026-12-24"
        );
        // One in the morning on the 25th still belongs to Christmas Eve.
        assert_eq!(
            Day::of(midnight + 24 * 3600, berlin).to_string(),
            "2026-12-24"
        );
    }

    #[test]
    fn a_day_is_over_once_nobody_anywhere_can_add_to_it() {
        let midnight = 1_798_070_400;
        let eve = day("2026-12-24");
        let end = midnight + 41 * 3600;
        assert!(!eve.over(end - 1));
        assert!(eve.over(end));
        // The last second anybody's clock counts toward it is just before.
        assert_eq!(Day::of(end - 1, -12 * 3600), eve);
        assert_eq!(Day::of(end, -12 * 3600), eve.plus(1));
    }

    #[test]
    fn names_are_unique_and_found_again() {
        for metric in Metric::ALL {
            assert_eq!(Metric::named(metric.id()), Some(*metric));
        }
        assert_eq!(Metric::named("window_titles"), None);
    }

    /// A day with these totals in its hours.
    fn counted(hours: &[(u8, &[(Metric, u64)])]) -> UsageDay {
        UsageDay {
            day: FIRST_DAY,
            hours: hours.iter().map(|(hour, of)| (*hour, totals(of))).collect(),
            people: vec![],
            rooms: vec![],
        }
    }

    fn with(who: &str, together: u64, watched: u64, viewed: u64) -> Company {
        Company {
            who: who.into(),
            name: who.to_uppercase(),
            together,
            watched,
            viewed,
        }
    }

    fn room(channel: u64, together: u64) -> Room {
        Room {
            server: "server=".into(),
            server_name: "Server".into(),
            channel,
            name: "Lobby".into(),
            together,
        }
    }

    /// An hour with everything in it that others are part of.
    const FULL: &[(Metric, u64)] = &[
        (Metric::Connected, HOUR_SECONDS),
        (Metric::Share, HOUR_SECONDS),
        (Metric::ShareWatched, HOUR_SECONDS),
        (Metric::Viewers, CROWD),
    ];

    #[test]
    fn a_day_that_fits_is_kept_without_what_nobody_knows() {
        let fine: &[(Metric, u64)] = &[(Metric::Connected, 3600), (Metric::Talk, 600)];
        let mut sent = counted(&[(20, fine)]);
        let hour = sent.hours.get_mut(&20).unwrap();
        hour.insert("from_next_year".into(), 5);
        hour.insert(Metric::Drops.id().into(), 0);
        sent.hours.insert(21, totals(&[(Metric::Drops, 0)]));
        assert_eq!(sent.check().unwrap(), counted(&[(20, fine)]));
    }

    #[test]
    fn what_no_hour_can_hold_is_refused() {
        for metric in Metric::ALL {
            let mut full = counted(&[(3, FULL)]);
            let hour = full.hours.get_mut(&3).unwrap();
            hour.insert(metric.id().into(), metric.most());
            assert!(full.check().is_ok(), "{metric:?}");
            let hour = full.hours.get_mut(&3).unwrap();
            hour.insert(metric.id().into(), metric.most() + 1);
            assert!(full.check().is_err(), "{metric:?}");
        }
        assert!(counted(&[(23, FULL)]).check().is_ok());
        assert!(counted(&[(24, FULL)]).check().is_err());
        for wrong in [
            &[(Metric::Together, 5)][..],
            &[(Metric::Connected, 5), (Metric::Watch, 6)],
            &[
                (Metric::Connected, 50),
                (Metric::Share, 5),
                (Metric::Camera, 6),
            ],
        ] {
            assert!(counted(&[(3, wrong)]).check().is_err(), "{wrong:?}");
        }
        let viewers = |audience| {
            counted(&[(
                3,
                &[
                    (Metric::Connected, 100),
                    (Metric::Share, 100),
                    (Metric::ShareWatched, 100),
                    (Metric::Viewers, 3),
                    (Metric::Audience, audience),
                ],
            )])
            .check()
        };
        assert!(viewers(303).is_ok());
        assert!(viewers(304).is_err());
    }

    #[test]
    fn people_and_channels_fit_into_the_day_and_are_there_once() {
        let day = |people: Vec<Company>, rooms: Vec<Room>| UsageDay {
            people,
            rooms,
            ..counted(&[(
                20,
                &[
                    (Metric::Connected, 900),
                    (Metric::Together, 600),
                    (Metric::Watch, 300),
                    (Metric::Share, 200),
                    (Metric::ShareWatched, 100),
                    (Metric::Viewers, 1),
                ],
            )])
        };
        let fine = day(
            vec![with("ann=", 600, 300, 100), with("ben=", 0, 0, 5)],
            vec![room(1, 600), room(2, 4)],
        );
        assert_eq!(fine.check().as_ref(), Ok(&fine));
        let long = "x".repeat(NAME_BYTES + 1);
        for (people, rooms) in [
            (vec![with("ann=", 601, 0, 0)], vec![]),
            (vec![with("ann=", 0, 301, 0)], vec![]),
            (vec![with("ann=", 0, 0, 101)], vec![]),
            (vec![with("ann=", 1, 0, 0), with("ann=", 1, 0, 0)], vec![]),
            (vec![with("", 1, 0, 0)], vec![]),
            (vec![with(&long, 1, 0, 0)], vec![]),
            (vec![with("a\nb", 1, 0, 0)], vec![]),
            (vec![], vec![room(1, 601)]),
            (vec![], vec![room(1, 1), room(1, 1)]),
            (
                vec![],
                vec![Room {
                    name: long.clone(),
                    ..room(1, 1)
                }],
            ),
            (
                (0..=DAY_PEOPLE)
                    .map(|n| with(&n.to_string(), 1, 0, 0))
                    .collect(),
                vec![],
            ),
            (vec![], (0..=DAY_ROOMS as u64).map(|n| room(n, 1)).collect()),
        ] {
            let day = day(people, rooms);
            assert!(day.check().is_err(), "{day:?}");
            // The app cuts it to what fits instead.
            let fitted = day.fitted();
            assert_eq!(fitted.check().as_ref(), Ok(&fitted));
        }
    }

    #[test]
    fn a_fitted_day_is_always_taken() {
        let everything: Vec<(Metric, u64)> = Metric::ALL
            .iter()
            .map(|metric| (*metric, u64::MAX))
            .collect();
        let nobody: Vec<(Metric, u64)> = (everything.iter().copied())
            .filter(|(metric, _)| *metric != Metric::Connected)
            .collect();
        let mut day = counted(&[(0, &everything), (5, &nobody), (99, &everything)]);
        day.people = (0..300).map(|n| with(&format!("{n}="), n, n, n)).collect();
        day.people.push(with("  \t ", 5, 5, 5));
        day.people.push(with(&"\u{1f3b5}".repeat(500), 900, 5, 5));
        day.rooms = (0..300).map(|n| room(n, n)).collect();
        let fitted = day.fitted();
        assert_eq!(fitted.check().as_ref(), Ok(&fitted));
        assert_eq!(
            (fitted.people.len(), fitted.rooms.len()),
            (DAY_PEOPLE, DAY_ROOMS)
        );
        assert_eq!(fitted.people[0].who, "\u{1f3b5}".repeat(32));
        assert_eq!(fitted.people[1].who, "299=", "the longest are kept");
        assert_eq!(fitted.rooms[0].channel, 299);
        assert_eq!(total(&fitted.totals(), Metric::Connected), HOUR_SECONDS);
        assert_eq!(total(&fitted.hours[&5], Metric::Together), 0);
    }

    #[test]
    fn the_hours_add_up_to_the_day() {
        let day = counted(&[
            (23, &[(Metric::Talk, 100), (Metric::Crowd, 4)]),
            (0, &[(Metric::Talk, 50), (Metric::Crowd, 7)]),
        ]);
        assert_eq!(
            day.totals(),
            totals(&[(Metric::Talk, 150), (Metric::Crowd, 7)])
        );
    }

    #[test]
    fn two_computers_make_one_day_and_no_longer_one() {
        let busy: &[(Metric, u64)] = &[
            (Metric::Connected, 3000),
            (Metric::Together, 3000),
            (Metric::Crowd, 4),
        ];
        let mut one = counted(&[(20, busy), (21, &[(Metric::Mutes, 1)])]);
        one.people = vec![with("ann=", 3000, 0, 0), with("ben=", 10, 0, 0)];
        one.rooms = vec![room(1, 3000)];
        let mut other = counted(&[(20, busy)]);
        other.people = vec![Company {
            name: "Anna".into(),
            ..with("ann=", 3000, 0, 0)
        }];
        other.rooms = vec![room(2, 3000)];
        let day = one.joined(other);
        assert_eq!(
            day.hours,
            counted(&[
                (
                    20,
                    &[
                        (Metric::Connected, HOUR_SECONDS),
                        (Metric::Together, HOUR_SECONDS),
                        (Metric::Crowd, 4),
                    ]
                ),
                (21, &[(Metric::Mutes, 1)]),
            ])
            .hours
        );
        assert_eq!(day.people.len(), 2);
        assert_eq!(
            (day.people[0].name.as_str(), day.people[0].together),
            ("Anna", 3600)
        );
        assert_eq!(day.rooms.len(), 2);
        assert_eq!(day.check().as_ref(), Ok(&day));
    }

    #[test]
    fn a_day_is_written_with_its_hours_by_number() {
        let day = counted(&[(20, &[(Metric::Talk, 60)])]);
        let text = serde_json::to_value(&day).unwrap();
        assert_eq!(
            text,
            serde_json::json!({
                "day": "2026-12-24", "hours": { "20": { "talk": 60 } }, "people": [], "rooms": [],
            })
        );
        assert_eq!(serde_json::from_value::<UsageDay>(text).unwrap(), day);
        // What is empty can be left out.
        let bare: UsageDay = serde_json::from_str(r#"{ "day": "2026-12-24" }"#).unwrap();
        assert!(bare.is_empty());
    }
}
