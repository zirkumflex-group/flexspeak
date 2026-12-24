//! The people you marked as a friend or blocked, and the ones TeamSpeak 3 has marked.
//!
//! A mark belongs to an identity, so it holds on every server that knows them by it and whatever
//! they are called there. Marking is off until Settings turns it on or an import does: until then
//! nobody looks different, nothing sounds different and no menu offers it. Turned off again, the
//! marks are kept for when it comes back.
//!
//! TeamSpeak 3 keeps its contacts in the `Contacts` table of its settings database, one record of
//! `Name=value` lines for each. The table is only there once somebody has been added. TeamSpeak
//! doesn't document it, so anything that doesn't look as expected is skipped. TeamSpeak 6 keeps
//! its contacts with the account online, and has no such table.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine as _;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

const NAME_CHARS: usize = 64;
/// The most marks taken over at once. They travel with the account's settings, which have a
/// limit, and a mark takes some 120 bytes there.
const MOST: usize = 500;

/// What you marked somebody as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Friend,
    Blocked,
}

impl Standing {
    pub fn title(self) -> &'static str {
        match self {
            Self::Friend => "Friend",
            Self::Blocked => "Blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Contact {
    pub standing: Standing,
    /// What they were called when they were marked, to list them by while they are away.
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Whether marks show, sound and can be made.
    pub on: bool,
    /// Everyone marked, by identity (`client::uid_key`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub people: BTreeMap<String, Contact>,
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What this person is marked as, while marks are on.
    pub fn standing(&self, uid: &str) -> Option<Standing> {
        self.on
            .then(|| self.people.get(uid))
            .flatten()
            .map(|contact| contact.standing)
    }

    /// Everyone marked, friends first and then by name.
    pub fn listed(&self) -> Vec<(&String, &Contact)> {
        let mut people: Vec<_> = self.people.iter().collect();
        people.sort_by_cached_key(|(uid, contact)| {
            (
                contact.standing,
                contact.name.to_lowercase(),
                (*uid).clone(),
            )
        });
        people
    }
}

/// A contact read from TeamSpeak 3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The identities filed under this contact, as the app keys them. There can be several.
    pub uids: BTreeSet<String>,
    pub name: String,
    pub standing: Standing,
    /// Whether TeamSpeak mutes them. Blocking does, but it can be taken back there.
    pub muted: bool,
}

/// A name as it is kept: on one line, and no longer than it could be.
pub fn tidy(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .collect();
    name.trim().to_owned()
}

/// TeamSpeak 3's settings among the databases found on this computer.
pub fn teamspeak3(databases: &[PathBuf]) -> Option<&PathBuf> {
    let six = crate::ts6_import::path();
    databases.iter().find(|path| Some(*path) != six.as_ref())
}

/// The friends and blocked people in TeamSpeak 3's settings, by name. TeamSpeak may be running.
pub fn read(path: &Path) -> Result<Vec<Found>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("Cannot open TeamSpeak's settings")?;
    db.busy_timeout(Duration::from_secs(1))?;
    let tables: i64 = db
        .query_row(
            "select count(*) from sqlite_master where type = 'table' and name = 'Contacts'",
            [],
            |row| row.get(0),
        )
        .context("Cannot read TeamSpeak's settings")?;
    if tables == 0 {
        return Ok(Vec::new());
    }
    let mut records = db.prepare("select value from Contacts")?;
    let mut rows = records.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        // Values aren't always valid UTF-8 despite the column type, so they're read as bytes.
        if let Ok(record) = row.get_ref(0)?.as_bytes() {
            found.extend(contact(&String::from_utf8_lossy(record)));
        }
    }
    found.sort_by_cached_key(|found| (found.standing, found.name.to_lowercase()));
    if found.len() > MOST {
        tracing::warn!(
            all = found.len(),
            taken = MOST,
            "too many TeamSpeak contacts"
        );
        found.truncate(MOST);
    }
    Ok(found)
}

/// One record. `None` for somebody who is neither, whom TeamSpeak keeps for a name or a volume
/// you gave them, and for a record that names nobody.
fn contact(record: &str) -> Option<Found> {
    let value = |wanted: &str| {
        record.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == wanted).then(|| value.trim())
        })
    };
    let standing = match value("Friend")? {
        "0" => Standing::Friend,
        "1" => Standing::Blocked,
        _ => return None,
    };
    let uids: BTreeSet<String> = value("IDS")?.split(',').filter_map(uid_key).collect();
    if uids.is_empty() {
        return None;
    }
    let name = value("Nickname").map(tidy).unwrap_or_default();
    Some(Found {
        uids,
        name: if name.is_empty() {
            "Unnamed".into()
        } else {
            name
        },
        standing,
        muted: value("Automute").is_some_and(|on| on.eq_ignore_ascii_case("true")),
    })
}

/// TeamSpeak's base64 identity as the app keys it. A TeamSpeak 3 server's is a SHA-1 and a
/// TeamSpeak 6 server's a SHA-256; anything else is no person's.
fn uid_key(uid: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(uid.trim())
        .ok()?;
    matches!(bytes.len(), 20 | 32).then(|| crate::client::uid_key(&bytes))
}

/// The import being looked through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Import {
    pub found: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub found: Found,
    pub picked: bool,
    /// What they are marked as here, where that is something else.
    pub here: Option<Standing>,
}

impl Import {
    /// What importing would change here. A mark you made here stays unless it is picked.
    pub fn new(found: Vec<Found>, here: &Settings) -> Self {
        let mark = |uid: &String| here.people.get(uid).map(|contact| contact.standing);
        Self {
            found: found
                .into_iter()
                .filter(|found| {
                    found
                        .uids
                        .iter()
                        .any(|uid| mark(uid) != Some(found.standing))
                })
                .map(|found| {
                    let here = found
                        .uids
                        .iter()
                        .filter_map(mark)
                        .find(|here| *here != found.standing);
                    Candidate {
                        picked: here.is_none(),
                        here,
                        found,
                    }
                })
                .collect(),
        }
    }

    pub fn picked(&self) -> usize {
        self.found
            .iter()
            .filter(|candidate| candidate.picked)
            .count()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A record as TeamSpeak 3 writes it.
    pub fn record(name: &str, friend: u8, muted: bool, ids: &str) -> String {
        format!(
            "Nickname={name}\nFriend={friend}\nAutomute={muted}\nIgnorePublicMessages={muted}\n\
             IgnorePrivateMessages={muted}\nIgnorePokes={muted}\nIgnoreAvatar={muted}\n\
             IgnoreAwayMessage={muted}\nNickShowType=0\nHaveVolumeModifier=false\n\
             VolumeModifier=0\nWhisperAllow=true\nPhoneticNickname=\nLastSeen=\n\
             LastSeenServerName=\nLastSeenServerAddress=\nIDS={ids}\n"
        )
    }

    pub fn uid(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    pub fn database(name: &str, records: Option<&[String]>) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("flexspeak-contacts-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.db");
        let _ = std::fs::remove_file(&path);
        let db = Connection::open(&path).unwrap();
        db.execute_batch("create table General (timestamp integer, key varchar, value varchar)")
            .unwrap();
        if let Some(records) = records {
            db.execute_batch(
                "create table Contacts (timestamp integer, key varchar, value varchar)",
            )
            .unwrap();
            for (key, record) in records.iter().enumerate() {
                db.execute(
                    "insert into Contacts values (0, ?1, ?2)",
                    rusqlite::params![key.to_string(), record],
                )
                .unwrap();
            }
        }
        path
    }

    #[test]
    fn friends_and_blocked_people_are_read_and_nobody_else() {
        let (old, new) = ([7; 20], [9; 32]);
        let path = database(
            "read",
            Some(&[
                record("Mara = the \u{7}boss ", 0, false, &uid(&new)),
                record("Theo", 1, true, &format!("{},{}", uid(&old), uid(&[8; 32]))),
                record("Bot", 1, false, &uid(&[1; 32])),
                record("Neither", 2, true, &uid(&[2; 32])),
                record("Nobody", 0, false, ""),
                record("Damaged", 0, false, "not an id"),
                "Friend=0".into(),
                String::new(),
            ]),
        );
        let before = std::fs::read(&path).unwrap();
        let found = read(&path).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "TeamSpeak's file is only read"
        );
        let summary: Vec<_> = found
            .iter()
            .map(|found| (found.name.as_str(), found.standing, found.muted))
            .collect();
        assert_eq!(
            summary,
            [
                ("Mara = the boss", Standing::Friend, false),
                ("Bot", Standing::Blocked, false),
                ("Theo", Standing::Blocked, true),
            ]
        );
        assert_eq!(found[0].uids, [crate::client::uid_key(&new)].into());
        assert_eq!(found[2].uids.len(), 2, "both identities of one contact");
        assert!(found[2].uids.contains(&crate::client::uid_key(&old)));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_teamspeak_without_contacts_has_none_and_another_file_is_an_error() {
        let path = database("none", None);
        assert!(read(&path).unwrap().is_empty());
        std::fs::write(&path, b"not sqlite, but long enough to be looked at").unwrap();
        assert!(read(&path).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert!(read(&path).is_err(), "gone");
    }

    fn found(name: &str, standing: Standing, uids: &[&str]) -> Found {
        Found {
            uids: uids.iter().map(|uid| (*uid).to_owned()).collect(),
            name: name.into(),
            standing,
            muted: standing == Standing::Blocked,
        }
    }

    #[test]
    fn an_import_offers_what_is_new_and_leaves_your_own_marks_unpicked() {
        let contact = |standing| Contact {
            standing,
            name: String::new(),
        };
        let here = Settings {
            on: false,
            people: BTreeMap::from([
                ("a".into(), contact(Standing::Friend)),
                ("b".into(), contact(Standing::Friend)),
            ]),
        };
        let import = Import::new(
            vec![
                found("Same", Standing::Friend, &["a"]),
                found("Differs", Standing::Blocked, &["b"]),
                found("New", Standing::Friend, &["c"]),
                found("One more identity", Standing::Friend, &["a", "d"]),
            ],
            &here,
        );
        let offered: Vec<_> = import
            .found
            .iter()
            .map(|candidate| {
                (
                    candidate.found.name.as_str(),
                    candidate.picked,
                    candidate.here,
                )
            })
            .collect();
        assert_eq!(
            offered,
            [
                ("Differs", false, Some(Standing::Friend)),
                ("New", true, None),
                ("One more identity", true, None),
            ]
        );
        assert_eq!(import.picked(), 2);
    }

    #[test]
    fn marks_only_count_while_they_are_on() {
        let mut settings = Settings {
            on: true,
            people: BTreeMap::from([(
                "a".into(),
                Contact {
                    standing: Standing::Blocked,
                    name: "Theo".into(),
                },
            )]),
        };
        assert_eq!(settings.standing("a"), Some(Standing::Blocked));
        assert_eq!(settings.standing("b"), None);
        assert_eq!(settings.standing(""), None);
        settings.on = false;
        assert_eq!(settings.standing("a"), None);
        assert_eq!(settings.people.len(), 1, "kept for when it comes back");
    }

    /// Counts what this computer's TeamSpeak 3 has, and prints nothing that is in it:
    /// `cargo test -p flexspeak contacts::tests::on_this_computer -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this computer's TeamSpeak settings"]
    fn on_this_computer() {
        let databases = crate::identities::databases();
        let path = teamspeak3(&databases).expect("TeamSpeak 3's settings");
        let found = read(path).unwrap();
        let count = |standing| {
            found
                .iter()
                .filter(|found| found.standing == standing)
                .count()
        };
        println!(
            "{} friends, {} blocked, {} muted",
            count(Standing::Friend),
            count(Standing::Blocked),
            found.iter().filter(|found| found.muted).count()
        );
    }
}
