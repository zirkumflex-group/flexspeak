//! What everyone did together, for the website: the few numbers anyone may see, and the totals its
//! admins see.
//!
//! Both are added up over accounts. Neither names anyone, says what a single person did, or looks
//! at the people and channels in a day: [`Counted`] doesn't even read them. A day's usage is only
//! given once [`TOGETHER`] people are in it, since with fewer a total says what one of them did.
//!
//! The sums are made by reading everything, on a connection of their own, and kept for a few
//! minutes; whoever asks meanwhile gets the same ones.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use flexspeak_api::{
    report::{Crash, End, Trouble as Shown},
    usage::{DAY_STARTS, Day, Join, Metric, Totals, UsageDay},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::{
    AppState, db,
    error::{ApiError, ApiResult},
    me::SESSION_SECONDS,
    release::Release,
};

/// The fewest people a usage total is given for.
pub const TOGETHER: usize = 3;

/// What a number has to come to before the website shows it: smaller ones say more about how new
/// Flexspeak is than about Flexspeak.
pub const SHOWN_PEOPLE: u64 = 25;
pub const SHOWN_HOURS: u64 = 500;
pub const SHOWN_CANS: u64 = 100;
pub const SHOWN_BUILDS: u64 = 50;

/// How long sums are kept, in seconds.
const FRESH: i64 = 5 * 60;
/// How many days the overview goes back, today included.
const DAYS: i64 = 366;
/// How many of them the week's pattern is taken from: eight weeks.
const PATTERN_DAYS: i64 = 56;
/// The most kinds of crashes and of problems listed.
const KINDS: usize = 12;

/// What anyone may see. A number that isn't worth showing yet is left out.
#[derive(Debug, Serialize)]
pub struct Numbers {
    /// At least this many people have an account.
    #[serde(skip_serializing_if = "Option::is_none")]
    people: Option<u64>,
    /// At least this many hours were spent on servers by those who keep usage data.
    #[serde(skip_serializing_if = "Option::is_none")]
    hours: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cans: Option<u64>,
    /// Releases so far.
    #[serde(skip_serializing_if = "Option::is_none")]
    builds: Option<u64>,
    /// The newest release, once one was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<Release>,
}

/// What admins see.
#[derive(Debug, Serialize)]
pub struct Overview {
    /// When it was added up, in Unix seconds.
    at: i64,
    /// [`TOGETHER`]
    together: usize,
    accounts: Accounts,
    /// The last day whose usage data can all be in. Later ones are still missing some or all.
    counted_to: Day,
    /// Every day from the first with something in it, at most a year back, to today.
    days: Vec<DayRow>,
    /// Seconds spent on servers in the last eight weeks: by weekday from Monday, and by hour.
    /// `None` under [`TOGETHER`] people.
    #[serde(skip_serializing_if = "Option::is_none")]
    week: Option<Vec<[u64; 24]>>,
    reports: Reports,
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<Release>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
struct Accounts {
    all: u32,
    /// Those who said yes to usage data.
    counted: u32,
    /// Those whose app or browser was signed in to within the last 24 hours, 7 and 30 days.
    day: u32,
    week: u32,
    month: u32,
}

/// What happened on a day. Sign-ups, downloads and cans are dated in UTC, but like the usage from
/// five to five.
#[derive(Debug, Clone, Default, Serialize)]
struct DayRow {
    day: String,
    signups: u32,
    downloads: u32,
    cans: u32,
    /// How many people's usage data there is.
    people: usize,
    /// Theirs by [`Metric::id`], added up; left out under [`TOGETHER`] people. What isn't a sum
    /// over the day, such as the longest anything, is one person's and never here.
    #[serde(skip_serializing_if = "Option::is_none")]
    totals: Option<Totals>,
}

/// The problem reports kept, which are 90 days of them.
#[derive(Debug, Clone, Default, Serialize)]
struct Reports {
    /// Runs of the app by the day they were on; days without any are left out.
    days: Vec<RunRow>,
    /// The most frequent first.
    crashes: Vec<Kind>,
    problems: Vec<Kind>,
}

#[derive(Debug, Clone, Default, Serialize)]
struct RunRow {
    day: String,
    crashed: u64,
    /// Ended without a word: closed from outside, or the computer went off.
    vanished: u64,
    /// Ended as they should, after a problem.
    troubled: u64,
}

/// A kind of crash or problem.
#[derive(Debug, Clone, Serialize)]
struct Kind {
    /// Where in the code, or the problem's name there.
    what: String,
    /// What the system called it, if anything.
    #[serde(skip_serializing_if = "String::is_empty")]
    code: String,
    runs: u64,
    computers: usize,
    /// The newest build it was in.
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<u32>,
}

/// A value that is made anew when it is asked for and too old, by one caller while others wait.
pub struct Kept<T>(Mutex<Option<(i64, Arc<T>)>>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Send + Sync + 'static> Kept<T> {
    async fn get(
        &self,
        state: &AppState,
        make: fn(&Connection, i64) -> rusqlite::Result<T>,
    ) -> ApiResult<Arc<T>> {
        let now = state.now();
        let mut kept = self.0.lock().await;
        if let Some((made, value)) = &*kept
            && now - made < FRESH
        {
            return Ok(value.clone());
        }
        let dir = state.config.data_dir.clone();
        let value = tokio::task::spawn_blocking(move || make(&db::open_reading(&dir)?, now))
            .await
            .map_err(|e| {
                tracing::error!("adding up the totals: {e}");
                ApiError::server()
            })??;
        let value = Arc::new(value);
        *kept = Some((now, value.clone()));
        Ok(value)
    }
}

/// What the state keeps for this module.
#[derive(Default)]
pub struct Cache {
    sums: Kept<Sums>,
    reports: Kept<Reports>,
}

pub async fn numbers(state: &AppState) -> ApiResult<Numbers> {
    let sums = state.totals.sums.get(state, Sums::make).await?;
    let release = state.releases.newest();
    let from = |least: u64| move |number: &u64| *number >= least;
    Ok(Numbers {
        people: Some(sums.accounts.all.into())
            .filter(from(SHOWN_PEOPLE))
            .map(rounded),
        hours: (sums.people >= TOGETHER)
            .then_some(sums.connected / 3600)
            .filter(from(SHOWN_HOURS))
            .map(rounded),
        cans: Some(sums.cans).filter(from(SHOWN_CANS)),
        builds: (release.as_ref())
            .and_then(|release| release.count)
            .filter(from(SHOWN_BUILDS)),
        release,
    })
}

pub async fn overview(state: &AppState) -> ApiResult<Overview> {
    let sums = state.totals.sums.get(state, Sums::make).await?;
    let reports = state.totals.reports.get(state, Reports::make).await?;
    Ok(Overview {
        at: sums.at,
        together: TOGETHER,
        accounts: sums.accounts,
        counted_to: sums.counted_to,
        days: sums.days.clone(),
        week: sums.week.clone(),
        reports: (*reports).clone(),
        release: state.releases.newest(),
    })
}

/// Down to its first two digits, so that watching the number says nothing about one person.
fn rounded(number: u64) -> u64 {
    let step = 10u64.pow(number.max(1).ilog10().saturating_sub(1));
    number / step * step
}

/// The part of a stored day that is added up: the hours, never its people and channels.
#[derive(Deserialize)]
struct Counted {
    #[serde(default)]
    hours: BTreeMap<u8, Totals>,
}

struct Sums {
    at: i64,
    accounts: Accounts,
    cans: u64,
    /// How many people's usage data there is, and their time on servers, of all time.
    people: usize,
    connected: u64,
    counted_to: Day,
    days: Vec<DayRow>,
    week: Option<Vec<[u64; 24]>>,
}

impl Sums {
    fn make(conn: &Connection, now: i64) -> rusqlite::Result<Self> {
        let today = Day::of(now, 0);
        let first = today.plus(1 - DAYS);
        let mut days: BTreeMap<Day, DayRow> = BTreeMap::new();

        for (day, count) in by_day(conn, "SELECT created_at AS at FROM users")? {
            days.entry(day).or_default().signups = count;
        }
        let cans = by_day(conn, "SELECT at FROM cans WHERE removed_at IS NULL")?;
        for (day, count) in &cans {
            days.entry(*day).or_default().cans = *count;
        }
        let mut stmt = conn.prepare("SELECT day, count FROM site_downloads")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if let Ok(day) = row.get::<_, String>(0)?.parse() {
                days.entry(day).or_default().downloads = row.get(1)?;
            }
        }
        let usage = Usage::read(conn, today)?;
        for (day, (people, totals)) in usage.days {
            let row = days.entry(day).or_default();
            row.people = people;
            row.totals = (people >= TOGETHER).then_some(totals);
        }

        // A can from years ago, or a clock that was wrong, starts no year of empty days.
        days.retain(|day, _| (first..=today).contains(day));
        let start = days.keys().next().copied().unwrap_or(today);
        let days = std::iter::successors(Some(start), |day| Some(day.plus(1)))
            .take_while(|day| *day <= today)
            .map(|day| DayRow {
                day: day.to_string(),
                ..days.remove(&day).unwrap_or_default()
            })
            .collect();
        Ok(Self {
            at: now,
            accounts: Accounts::count(conn, now)?,
            cans: cans.iter().map(|(_, count)| u64::from(*count)).sum(),
            people: usage.people.len(),
            connected: usage.connected,
            counted_to: std::iter::successors(Some(today), |day| Some(day.plus(-1)))
                .find(|day| day.over(now))
                .unwrap_or(today),
            days,
            week: usage.week,
        })
    }
}

impl Accounts {
    fn count(conn: &Connection, now: i64) -> rusqlite::Result<Self> {
        let used_since = |seconds: i64| {
            // A session runs out a fixed time after it was last used.
            conn.query_row(
                "SELECT COUNT(DISTINCT user_id) FROM sessions WHERE expires_at > ?1",
                [now - seconds + SESSION_SECONDS],
                |row| row.get(0),
            )
        };
        let count = |sql| conn.query_row(sql, [], |row| row.get(0));
        Ok(Self {
            all: count("SELECT COUNT(*) FROM users")?,
            counted: count("SELECT COUNT(*) FROM usage_agreements")?,
            day: used_since(86_400)?,
            week: used_since(7 * 86_400)?,
            month: used_since(30 * 86_400)?,
        })
    }
}

/// How many rows of `select`, which names a column `at` in Unix seconds, are on each day.
fn by_day(conn: &Connection, select: &str) -> rusqlite::Result<Vec<(Day, u32)>> {
    conn.prepare(&format!(
        "SELECT MIN(at), COUNT(*) FROM ({select}) GROUP BY (at - ?1) / 86400"
    ))?
    .query_map([DAY_STARTS], |row| {
        Ok((Day::of(row.get(0)?, 0), row.get(1)?))
    })?
    .collect()
}

/// Everyone's usage data, added up.
#[derive(Default)]
struct Usage {
    people: HashSet<i64>,
    connected: u64,
    /// For each day, how many people there are, and their totals.
    days: BTreeMap<Day, (usize, Totals)>,
    week: Option<Vec<[u64; 24]>>,
}

impl Usage {
    fn read(conn: &Connection, today: Day) -> rusqlite::Result<Self> {
        let mut usage = Self::default();
        let recent = today.plus(-PATTERN_DAYS);
        let mut week = vec![[0u64; 24]; 7];
        let mut in_week = HashSet::new();
        let mut stmt = conn.prepare(
            "SELECT user_id, day, CAST(strftime('%w', day) AS INTEGER), counted
             FROM usage_days ORDER BY day, user_id",
        )?;
        let mut rows = stmt.query([])?;
        // A person's computers on a day come one after the other and make one day together.
        let mut open: Option<(i64, usize, UsageDay)> = None;
        let mut add = |(user, weekday, counted): (i64, usize, UsageDay)| {
            let totals = counted.totals();
            usage.people.insert(user);
            usage.connected += connected(&totals);
            let (people, sums) = usage.days.entry(counted.day).or_default();
            *people += 1;
            for metric in Metric::ALL {
                if let (Join::Sum, Some(value)) = (metric.join(), totals.get(metric.id())) {
                    *sums.entry(metric.id().into()).or_default() += value;
                }
            }
            if counted.day > recent {
                in_week.insert(user);
                for (hour, totals) in &counted.hours {
                    week[weekday][usize::from(*hour)] += connected(totals);
                }
            }
        };
        while let Some(row) = rows.next()? {
            let (user, day): (i64, String) = (row.get(0)?, row.get(1)?);
            // SQLite counts weekdays from Sunday.
            let weekday = usize::from((row.get::<_, u8>(2)? + 6) % 7);
            let (Ok(day), Ok(counted)) = (
                day.parse::<Day>(),
                serde_json::from_str::<Counted>(row.get_ref(3)?.as_str()?),
            ) else {
                tracing::error!("a stored usage day of account {user} is damaged");
                continue;
            };
            let counted = UsageDay {
                day,
                hours: counted.hours,
                people: vec![],
                rooms: vec![],
            };
            open = Some(match open.take() {
                Some((who, weekday, before)) if who == user && before.day == day => {
                    (who, weekday, before.joined(counted))
                }
                before => {
                    if let Some(before) = before {
                        add(before);
                    }
                    (user, weekday, counted)
                }
            });
        }
        if let Some(last) = open {
            add(last);
        }
        usage.week = (in_week.len() >= TOGETHER).then_some(week);
        Ok(usage)
    }
}

fn connected(totals: &Totals) -> u64 {
    totals.get(Metric::Connected.id()).copied().unwrap_or(0)
}

/// The part of a problem report that is counted.
#[derive(Deserialize)]
struct Ran {
    day: Day,
    build: String,
    end: End,
    crash: Option<Crash>,
    #[serde(default)]
    problems: Vec<Shown>,
}

#[derive(Default)]
struct Seen {
    runs: u64,
    computers: HashSet<String>,
    build: Option<u32>,
}

impl Seen {
    fn add(&mut self, device: &str, build: Option<u32>) {
        self.runs += 1;
        self.build = self.build.max(build);
        if !self.computers.contains(device) {
            self.computers.insert(device.into());
        }
    }

    fn listed(kinds: HashMap<(String, String), Self>) -> Vec<Kind> {
        let mut kinds: Vec<Kind> = kinds
            .into_iter()
            .map(|((what, code), seen)| Kind {
                what,
                code,
                runs: seen.runs,
                computers: seen.computers.len(),
                build: seen.build,
            })
            .collect();
        kinds.sort_by(|one, other| {
            (other.runs, other.computers, &one.what, &one.code).cmp(&(
                one.runs,
                one.computers,
                &other.what,
                &other.code,
            ))
        });
        kinds.truncate(KINDS);
        kinds
    }
}

impl Reports {
    fn make(conn: &Connection, now: i64) -> rusqlite::Result<Self> {
        let today = Day::of(now, 0);
        // Anyone can send a report and put any day into it.
        let possible = today.plus(1 - DAYS)..=today;
        let mut days: BTreeMap<Day, RunRow> = BTreeMap::new();
        let mut crashes: HashMap<_, Seen> = HashMap::new();
        let mut problems: HashMap<_, Seen> = HashMap::new();
        let mut stmt = conn.prepare("SELECT device, data FROM reports")?;
        let mut rows = stmt.query(params![])?;
        while let Some(row) = rows.next()? {
            let device: String = row.get(0)?;
            let Ok(run) = serde_json::from_str::<Ran>(row.get_ref(1)?.as_str()?) else {
                continue;
            };
            if !possible.contains(&run.day) {
                continue;
            }
            let build = run.build.parse().ok();
            let day = days.entry(run.day).or_default();
            *match run.end {
                End::Crashed => &mut day.crashed,
                End::Vanished => &mut day.vanished,
                End::Quit => &mut day.troubled,
            } += 1;
            if let Some(crash) = run.crash {
                (crashes.entry((crash.place, crash.code)).or_default()).add(&device, build);
            }
            for problem in run.problems {
                // One of its codes is enough to tell it by.
                let code = problem.codes.into_iter().next().unwrap_or_default();
                (problems.entry((problem.what, code)).or_default()).add(&device, build);
            }
        }
        Ok(Self {
            days: days
                .into_iter()
                .map(|(day, row)| RunRow {
                    day: day.to_string(),
                    ..row
                })
                .collect(),
            crashes: Seen::listed(crashes),
            problems: Seen::listed(problems),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_number_keeps_two_digits() {
        for (number, shown) in [
            (0, 0),
            (7, 7),
            (25, 25),
            (129, 120),
            (999, 990),
            (1_284, 1_200),
            (48_310, 48_000),
        ] {
            assert_eq!(rounded(number), shown);
        }
    }
}
