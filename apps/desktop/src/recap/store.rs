//! The file the counting ends up in: `recap.sqlite` beside the settings file. What goes to the
//! account is what [`Store::due`] makes of it.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result};
use flexspeak_api::usage::{
    self, Day, FIRST_DAY, Join, Metric, REPORT_DAYS, Totals, UsageDay, Verdict,
};
use rusqlite::{Connection, OptionalExtension, params};

/// The file's name, beside `settings.json`.
pub const FILE: &str = "recap.sqlite";
/// How long somebody has to be there to be one of a day's people, and you in a channel to have
/// been there.
const A_WHILE_MS: i64 = 60_000;

/// An hour of a day: 0 to 23 on this computer's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot {
    pub day: Day,
    pub hour: u8,
}

/// What someone on this computer said about usage data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub agreed: bool,
    pub terms: u32,
    /// The agreement the server noted; nothing is sent before there is one.
    pub key: Option<String>,
    /// Deleted here, and still to be deleted on the server.
    pub erase: bool,
}

/// Time with somebody, in milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Company {
    pub name: String,
    pub together: u64,
    /// You watched their stream.
    pub watched: u64,
    /// They watched yours.
    pub viewed: u64,
}

/// Time together in a channel, in milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Room {
    pub server_name: String,
    pub name: String,
    pub together: u64,
}

/// What was counted in a while. Times are in milliseconds.
#[derive(Debug, Default)]
pub struct Counted {
    pub tally: HashMap<(Slot, Metric), u64>,
    /// By who they are.
    pub people: HashMap<(Day, String), Company>,
    /// By the server's uid and the channel's number.
    pub rooms: HashMap<(Day, String, u64), Room>,
}

impl Counted {
    pub fn is_empty(&self) -> bool {
        self.tally.is_empty() && self.people.is_empty() && self.rooms.is_empty()
    }
}

/// The tables with what was counted.
const COUNTED: [&str; 4] = ["tally", "people", "rooms", "sent"];

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("Could not create {}", folder.display()))?;
        }
        let db =
            Connection::open(path).with_context(|| format!("Could not open {}", path.display()))?;
        // The window's thread writes it: another program holding it can't stop that for long.
        db.busy_timeout(Duration::from_millis(250))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // What is deleted is overwritten, not only no longer listed.
        db.pragma_update(None, "secure_delete", "ON")?;
        Self::prepare(db)
    }

    /// One that is gone with the app: for tests and drawn scenes.
    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(db: Connection) -> Result<Self> {
        // `account` is the Flexspeak account's number, 0 before anyone signed in here.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS facts (
                 name TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS choices (
                 account INTEGER PRIMARY KEY,
                 agreed INTEGER NOT NULL,
                 terms INTEGER NOT NULL,
                 key TEXT,
                 erase INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tally (
                 account INTEGER NOT NULL,
                 day TEXT NOT NULL,
                 hour INTEGER NOT NULL,
                 metric TEXT NOT NULL,
                 value INTEGER NOT NULL,
                 PRIMARY KEY (account, day, hour, metric)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS people (
                 account INTEGER NOT NULL,
                 day TEXT NOT NULL,
                 who TEXT NOT NULL,
                 name TEXT NOT NULL,
                 together INTEGER NOT NULL,
                 watched INTEGER NOT NULL,
                 viewed INTEGER NOT NULL,
                 PRIMARY KEY (account, day, who)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS rooms (
                 account INTEGER NOT NULL,
                 day TEXT NOT NULL,
                 server TEXT NOT NULL,
                 channel INTEGER NOT NULL,
                 server_name TEXT NOT NULL,
                 name TEXT NOT NULL,
                 together INTEGER NOT NULL,
                 PRIMARY KEY (account, day, server, channel)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS sent (
                 account INTEGER NOT NULL,
                 day TEXT NOT NULL,
                 PRIMARY KEY (account, day)
             ) WITHOUT ROWID;",
        )
        .context("Could not prepare the recap's file")?;
        Ok(Self { db })
    }

    pub fn fact(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM facts WHERE name = ?1", [name], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_fact(&self, name: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO facts (name, value) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            [name, value],
        )?;
        Ok(())
    }

    /// This computer's number in reports, made up the first time.
    pub fn device(&self) -> Result<String> {
        if let Some(device) = self.fact("device")? {
            return Ok(device);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
        let device: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        self.set_fact("device", &device)?;
        Ok(device)
    }

    pub fn choice(&self, account: i64) -> Result<Option<Choice>> {
        Ok(self
            .db
            .query_row(
                "SELECT agreed, terms, key, erase FROM choices WHERE account = ?1",
                [account],
                |row| {
                    Ok(Choice {
                        agreed: row.get(0)?,
                        terms: row.get(1)?,
                        key: row.get(2)?,
                        erase: row.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_choice(&self, account: i64, choice: &Choice) -> Result<()> {
        self.db.execute(
            "INSERT INTO choices (account, agreed, terms, key, erase) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (account) DO UPDATE
             SET agreed = excluded.agreed, terms = excluded.terms, key = excluded.key,
                 erase = excluded.erase",
            params![
                account,
                choice.agreed,
                choice.terms,
                choice.key,
                choice.erase
            ],
        )?;
        Ok(())
    }

    /// Adds what was counted since the last time.
    pub fn add(&mut self, account: i64, counted: &Counted) -> Result<()> {
        let change = self.db.transaction()?;
        {
            let mut sum = change.prepare_cached(
                "INSERT INTO tally (account, day, hour, metric, value) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO UPDATE SET value = value + excluded.value",
            )?;
            let mut most = change.prepare_cached(
                "INSERT INTO tally (account, day, hour, metric, value) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO UPDATE SET value = MAX(value, excluded.value)",
            )?;
            for ((slot, metric), value) in &counted.tally {
                let add = match metric.join() {
                    Join::Sum => &mut sum,
                    Join::Most => &mut most,
                };
                add.execute(params![
                    account,
                    slot.day.to_string(),
                    slot.hour,
                    metric.id(),
                    *value as i64
                ])?;
            }
            let mut with = change.prepare_cached(
                "INSERT INTO people (account, day, who, name, together, watched, viewed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT DO UPDATE
                 SET name = excluded.name, together = together + excluded.together,
                     watched = watched + excluded.watched, viewed = viewed + excluded.viewed",
            )?;
            for ((day, who), company) in &counted.people {
                with.execute(params![
                    account,
                    day.to_string(),
                    who,
                    company.name,
                    company.together as i64,
                    company.watched as i64,
                    company.viewed as i64,
                ])?;
            }
            let mut inside = change.prepare_cached(
                "INSERT INTO rooms (account, day, server, channel, server_name, name, together)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT DO UPDATE
                 SET server_name = excluded.server_name, name = excluded.name,
                     together = together + excluded.together",
            )?;
            for ((day, server, channel), room) in &counted.rooms {
                inside.execute(params![
                    account,
                    day.to_string(),
                    server,
                    *channel as i64,
                    room.server_name,
                    room.name,
                    room.together as i64,
                ])?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// Files what was counted before anyone signed in under the account that now has.
    pub fn adopt(&mut self, account: i64) -> Result<()> {
        let change = self.db.transaction()?;
        for table in ["choices"].into_iter().chain(COUNTED) {
            // An account that was here before keeps what it said and has.
            change.execute(
                &format!("UPDATE OR IGNORE {table} SET account = ?1 WHERE account = 0"),
                [account],
            )?;
            change.execute(&format!("DELETE FROM {table} WHERE account = 0"), [])?;
        }
        change.commit()?;
        Ok(())
    }

    /// Deletes everything counted for an account. What it said stays.
    pub fn wipe(&mut self, account: i64) -> Result<()> {
        let change = self.db.transaction()?;
        for table in COUNTED {
            change.execute(
                &format!("DELETE FROM {table} WHERE account = ?1"),
                [account],
            )?;
        }
        change.commit()?;
        // The log beside the file still has them until it is written back.
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    /// Forgets an account that is no more.
    pub fn forget(&mut self, account: i64) -> Result<()> {
        self.db
            .execute("DELETE FROM choices WHERE account = ?1", [account])?;
        self.wipe(account)
    }

    /// Whether anything was counted for an account.
    pub fn holds(&self, account: i64) -> Result<bool> {
        Ok(self
            .db
            .prepare("SELECT 1 FROM tally WHERE account = ?1 LIMIT 1")?
            .exists([account])?)
    }

    /// The days to send, oldest first: over everywhere, not sent before, and with something in
    /// them.
    pub fn due(&mut self, account: i64, now: i64) -> Result<Vec<UsageDay>> {
        let days: Vec<Day> = self
            .db
            .prepare_cached(
                "SELECT DISTINCT day FROM tally WHERE account = ?1
                 AND day NOT IN (SELECT day FROM sent WHERE account = ?1) ORDER BY day",
            )?
            .query_map([account], |row| row.get::<_, String>(0))?
            .filter_map(|day| day.ok()?.parse().ok())
            .filter(|day: &Day| *day >= FIRST_DAY && day.over(now))
            .collect();
        let mut due = Vec::new();
        for day in days {
            let counted = self.day(account, day)?;
            if counted.is_empty() {
                // Less than a second of anything.
                self.mark(account, day)?;
                continue;
            }
            due.push(counted);
            if due.len() == REPORT_DAYS {
                break;
            }
        }
        Ok(due)
    }

    /// What the server is told about a day.
    pub fn day(&self, account: i64, day: Day) -> Result<UsageDay> {
        let date = day.to_string();
        let seconds = |ms: i64| ms.max(0) as u64 / 1000;
        let mut hours: BTreeMap<u8, Totals> = BTreeMap::new();
        let mut tally = self.db.prepare_cached(
            "SELECT hour, metric, value FROM tally WHERE account = ?1 AND day = ?2",
        )?;
        let mut rows = tally.query(params![account, date])?;
        while let Some(row) = rows.next()? {
            // Any other name is from a newer build that was here before.
            let Some(metric) = Metric::named(&row.get::<_, String>(1)?) else {
                continue;
            };
            let value: i64 = row.get(2)?;
            let value = if metric.is_time() {
                seconds(value)
            } else {
                value.max(0) as u64
            };
            (hours.entry(row.get(0)?).or_default()).insert(metric.id().to_owned(), value);
        }
        let people = self
            .db
            .prepare_cached(
                "SELECT who, name, together, watched, viewed FROM people
                 WHERE account = ?1 AND day = ?2 AND together + watched + viewed >= ?3",
            )?
            .query_map(params![account, date, A_WHILE_MS], |row| {
                Ok(usage::Company {
                    who: row.get(0)?,
                    name: row.get(1)?,
                    together: seconds(row.get(2)?),
                    watched: seconds(row.get(3)?),
                    viewed: seconds(row.get(4)?),
                })
            })?
            .collect::<Result<_, _>>()?;
        let rooms = self
            .db
            .prepare_cached(
                "SELECT server, server_name, channel, name, together FROM rooms
                 WHERE account = ?1 AND day = ?2 AND together >= ?3",
            )?
            .query_map(params![account, date, A_WHILE_MS], |row| {
                Ok(usage::Room {
                    server: row.get(0)?,
                    server_name: row.get(1)?,
                    channel: row.get::<_, i64>(2)? as u64,
                    name: row.get(3)?,
                    together: seconds(row.get(4)?),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(UsageDay {
            day,
            hours,
            people,
            rooms,
        }
        .fitted())
    }

    /// Notes what the server said to the days sent. One it finds too early goes again.
    pub fn settle(&mut self, account: i64, days: &[Day], verdicts: &[Verdict]) -> Result<()> {
        for (day, verdict) in days.iter().zip(verdicts) {
            if *verdict != Verdict::Early {
                self.mark(account, *day)?;
            }
        }
        Ok(())
    }

    fn mark(&self, account: i64, day: Day) -> Result<()> {
        self.db
            .prepare_cached("INSERT OR IGNORE INTO sent (account, day) VALUES (?1, ?2)")?
            .execute(params![account, day.to_string()])?;
        Ok(())
    }

    #[cfg(test)]
    pub fn read_only(&self, on: bool) {
        self.db.pragma_update(None, "query_only", on).unwrap();
    }

    #[cfg(test)]
    pub fn company(&self, account: i64) -> Vec<(String, Company)> {
        self.db
            .prepare(
                "SELECT who, MAX(name), SUM(together), SUM(watched), SUM(viewed) FROM people
                 WHERE account = ?1 GROUP BY who ORDER BY who",
            )
            .unwrap()
            .query_map([account], |row| {
                let ms = |column| row.get::<_, i64>(column).map(|ms| ms as u64);
                Ok((
                    row.get(0)?,
                    Company {
                        name: row.get(1)?,
                        together: ms(2)?,
                        watched: ms(3)?,
                        viewed: ms(4)?,
                    },
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The channels, by server and number, all days joined.
    #[cfg(test)]
    pub fn rooms(&self, account: i64) -> Vec<(String, u64, Room)> {
        self.db
            .prepare(
                "SELECT server, channel, MAX(server_name), MAX(name), SUM(together) FROM rooms
                 WHERE account = ?1 GROUP BY server, channel ORDER BY server, channel",
            )
            .unwrap()
            .query_map([account], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, i64>(1)? as u64,
                    Room {
                        server_name: row.get(2)?,
                        name: row.get(3)?,
                        together: row.get::<_, i64>(4)? as u64,
                    },
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// Everything counted for an account, by name, its hours joined.
    #[cfg(test)]
    pub fn counted(&self, account: i64) -> BTreeMap<String, u64> {
        self.db
            .prepare(
                "SELECT metric, SUM(value), MAX(value) FROM tally WHERE account = ?1 GROUP BY metric",
            )
            .unwrap()
            .query_map([account], |row| {
                let name: String = row.get(0)?;
                let most = Metric::named(&name).is_some_and(|m| m.join() == Join::Most);
                let value: i64 = row.get(if most { 2 } else { 1 })?;
                Ok((name, value as u64))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
}
