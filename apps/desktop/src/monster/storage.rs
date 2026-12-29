//! The cans on this computer, from before there were accounts: the database, read and put away.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use flexspeak_api::monster::Rarity;
use rusqlite::{Connection, params};

#[allow(unused_imports)]
use super::online::TEAMSPEAK_SOURCE;
use super::{Can, legacy_roll};

pub fn path(settings: &Path) -> PathBuf {
    settings.with_file_name("monster.sqlite")
}

/// 1 was the scanning version, which kept barcodes and printed codes.
const SCHEMA_VERSION: i64 = 2;

/// What went wrong with the collection's file, whichever part of it was being read.
pub(super) const UNREADABLE: &str = "Can't read monster.sqlite";

pub(super) fn open_database(path: &Path) -> Result<Connection> {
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

/// The cans in `monster.sqlite`, or none if there's no such file.
pub(super) fn read_local(path: &Path) -> Result<Vec<Can>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    read_collection(&open_database(path)?)
}

pub(super) fn read_collection(connection: &Connection) -> Result<Vec<Can>> {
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
