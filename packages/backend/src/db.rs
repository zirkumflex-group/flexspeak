//! The one SQLite file and its tables.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// The database's file name inside the data folder.
pub const FILE: &str = "flexspeak.sqlite";

/// Its name before the backend was renamed. [`path`] moves a database by that name to [`FILE`].
const LEGACY_FILE: &str = "monster.sqlite";

/// The database in `dir`, after moving one left under [`LEGACY_FILE`] to [`FILE`]. SQLite names
/// its write-ahead log and shared-memory files after the database, so they move with it, and
/// before it: a database that took its new name without its log would lose the writes still in
/// the log, while a log moved first is found again on the next try. Nothing must have the old
/// file open meanwhile, which holds once the old server is stopped.
pub fn path(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join(FILE);
    let legacy = dir.join(LEGACY_FILE);
    if path.exists() || !legacy.exists() {
        return Ok(path);
    }
    for suffix in ["-wal", "-shm"] {
        let from = dir.join(format!("{LEGACY_FILE}{suffix}"));
        if from.exists() {
            let to = dir.join(format!("{FILE}{suffix}"));
            std::fs::rename(&from, &to).map_err(|e| {
                format!("could not move {} to {}: {e}", from.display(), to.display())
            })?;
        }
    }
    std::fs::rename(&legacy, &path).map_err(|e| {
        format!(
            "could not move {} to {}: {e}",
            legacy.display(),
            path.display()
        )
    })?;
    tracing::info!("moved the database from {LEGACY_FILE} to {FILE}");
    Ok(path)
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    -- What others see: 'User ' and the id until the person picks a username (`named`).
    name TEXT NOT NULL,
    named INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    hidden INTEGER NOT NULL DEFAULT 0,
    imported INTEGER NOT NULL DEFAULT 0,
    -- The secret every roll of this person's cans is made with. Never leaves the server.
    roll_key BLOB NOT NULL,
    -- What a passkey stores to say whose it is.
    handle TEXT NOT NULL UNIQUE,
    -- The last can number handed out, so a removed can's number is never given again.
    last_can INTEGER NOT NULL DEFAULT 0,
    -- May see the website's totals over everyone. Set on the server only: `flexspeak-backend admin`.
    admin INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS login_codes (
    email TEXT PRIMARY KEY,
    code_hash BLOB NOT NULL,
    expires_at INTEGER NOT NULL,
    tries_left INTEGER NOT NULL
);

-- One row for each thing that is rate limited, such as a code sent to an address.
CREATE TABLE IF NOT EXISTS hits (
    bucket TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS hits_bucket ON hits (bucket, at);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tickets (
    ticket_hash BLOB PRIMARY KEY,
    -- 'create': make a passkey for user_id. 'sign_in': use a passkey; user_id is whose it was.
    kind TEXT NOT NULL,
    user_id INTEGER REFERENCES users (id) ON DELETE CASCADE,
    done INTEGER NOT NULL DEFAULT 0,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS passkeys (
    credential_id BLOB PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    passkey TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);

CREATE TABLE IF NOT EXISTS challenges (
    challenge TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
);

-- `uid` is the TeamSpeak 3 uid (SHA-1). A TeamSpeak 6 server tells clients apart by `uid6`
-- instead (SHA-256 of the same key), filled in by `open` for rows from before it existed.
CREATE TABLE IF NOT EXISTS identities (
    uid TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    public_key TEXT NOT NULL,
    source TEXT NOT NULL,
    linked_at INTEGER NOT NULL,
    uid6 TEXT
);

CREATE TABLE IF NOT EXISTS cans (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    flavour TEXT NOT NULL,
    at INTEGER NOT NULL,
    rarity TEXT NOT NULL,
    seed INTEGER NOT NULL,
    legacy INTEGER NOT NULL DEFAULT 0,
    removed_at INTEGER,
    add_key TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (user_id, number),
    UNIQUE (user_id, add_key)
);

-- The account's settings as the app last saved them: JSON text the server never looks inside.
CREATE TABLE IF NOT EXISTS settings (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    data TEXT NOT NULL
);

-- What was said in the channels of the TeamSpeak server the backend serves, as the apps there
-- saw it (chat.rs). Kept 30 days, at most 500 lines for each channel.
CREATE TABLE IF NOT EXISTS chat_lines (
    id INTEGER PRIMARY KEY,
    -- The TeamSpeak server's uid, as TeamSpeak 6 writes it.
    server TEXT NOT NULL,
    channel INTEGER NOT NULL,
    -- Unix milliseconds, by the backend's clock.
    at INTEGER NOT NULL,
    -- Who said it, as the server listed them then.
    uid TEXT NOT NULL,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    -- The account whose app sent it first; NULL once that account is gone.
    uploader INTEGER REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS chat_lines_by_channel ON chat_lines (server, channel, at);
CREATE INDEX IF NOT EXISTS chat_lines_by_writer ON chat_lines (uid);

-- Which identity's app sent which line, under the key that app gave it: each app's copy of a
-- line is matched to a kept line once, and a line sent again after a lost answer is found by
-- its key. Kept an hour, past the time an app may still send a line.
CREATE TABLE IF NOT EXISTS chat_claims (
    claimant TEXT NOT NULL,
    key TEXT NOT NULL,
    line INTEGER NOT NULL REFERENCES chat_lines (id) ON DELETE CASCADE,
    at INTEGER NOT NULL,
    PRIMARY KEY (claimant, key)
);
CREATE INDEX IF NOT EXISTS chat_claims_by_line ON chat_claims (line, claimant);
CREATE INDEX IF NOT EXISTS chat_claims_by_time ON chat_claims (at);

-- Room asked of Zirkumflex Files for files sent in chat (chat.rs), to hold each account
-- to its allowance for a day; the files themselves are on Files. Kept a day.
CREATE TABLE IF NOT EXISTS chat_files (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Unix seconds.
    at INTEGER NOT NULL,
    bytes INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS chat_files_by_user ON chat_files (user_id, at);

-- Who said yes to usage data (usage.rs): to which terms, and when. `key` names that yes; every
-- report carries it, and deleting the usage data ends it.
CREATE TABLE IF NOT EXISTS usage_agreements (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    terms INTEGER NOT NULL,
    agreed_at INTEGER NOT NULL,
    key TEXT NOT NULL
);

-- What one computer counted on one day, as the JSON of flexspeak_api::usage::UsageDay. It names
-- the people and channels of the day. Written once and never changed.
CREATE TABLE IF NOT EXISTS usage_days (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Such as 2026-12-24; it starts at five in the morning, local time.
    day TEXT NOT NULL,
    -- A random id the app made up, to keep an account's computers apart.
    device TEXT NOT NULL,
    received_at INTEGER NOT NULL,
    counted TEXT NOT NULL,
    PRIMARY KEY (user_id, day, device)
) WITHOUT ROWID;

-- What went wrong in runs of the app (reports.rs), as JSON. Not tied to an account. Kept 90
-- days, and at most 20 000 of them.
CREATE TABLE IF NOT EXISTS reports (
    id INTEGER PRIMARY KEY,
    device TEXT NOT NULL,
    run TEXT NOT NULL,
    received_at INTEGER NOT NULL,
    data TEXT NOT NULL,
    UNIQUE (device, run)
);
CREATE INDEX IF NOT EXISTS reports_by_time ON reports (received_at);

-- How often the app was downloaded from the website on each day. A number and nothing else.
CREATE TABLE IF NOT EXISTS site_downloads (
    day TEXT PRIMARY KEY,
    count INTEGER NOT NULL
);
"#;

/// Opens (and if need be creates) the database in `dir`, moving it to its new name first.
pub fn open(dir: &Path) -> Result<Connection, String> {
    let path = path(dir)?;
    let conn =
        Connection::open(&path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
    prepare(&conn).map_err(|e| format!("could not prepare {}: {e}", path.display()))?;
    Ok(conn)
}

/// A second connection to the database in `dir` that can only read. Long sums run on it, so nobody
/// waits for them.
pub fn open_reading(dir: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        dir.join(FILE),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY)?;
    Ok(conn)
}

/// How long another program, such as a backup, may keep the server waiting.
const BUSY: std::time::Duration = std::time::Duration::from_secs(5);

fn prepare(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // What is deleted is overwritten, not only no longer listed.
    conn.pragma_update(None, "secure_delete", "ON")?;
    conn.busy_timeout(BUSY)?;
    conn.execute_batch(SCHEMA)?;
    add_uid6(conn)?;
    add_named(conn)?;
    if !has_column(conn, "users", "admin")? {
        conn.execute_batch("ALTER TABLE users ADD COLUMN admin INTEGER NOT NULL DEFAULT 0")?;
    }
    Ok(())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    conn.prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?
        .exists([table, column])
}

/// Takes the email address out of the names in a database from when a new account was named
/// after the part before the `@`: others saw it. Those accounts get a made-up name and are
/// asked for a username; a name somebody changed stays.
fn add_named(conn: &Connection) -> rusqlite::Result<()> {
    if has_column(conn, "users", "named")? {
        return Ok(());
    }
    // Both or neither: with the column there, this never looks at the names again.
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("ALTER TABLE users ADD COLUMN named INTEGER NOT NULL DEFAULT 0")?;
    tx.execute("UPDATE users SET named = 1", [])?;
    let renamed = tx.execute(
        "UPDATE users SET name = 'User ' || id, named = 0
         WHERE instr(name, '@') > 0
            OR lower(name) = lower(substr(email, 1, min(instr(email, '@') - 1, 32)))",
        [],
    )?;
    tx.commit()?;
    if renamed > 0 {
        tracing::info!("{renamed} accounts named after their email address got another name");
    }
    Ok(())
}

/// Gives `identities` its TeamSpeak 6 uid column, in a database made before it, and fills it
/// in from each row's key.
fn add_uid6(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "identities", "uid6")? {
        conn.execute_batch("ALTER TABLE identities ADD COLUMN uid6 TEXT")?;
    }
    let missing: Vec<(String, String)> = conn
        .prepare("SELECT uid, public_key FROM identities WHERE uid6 IS NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (uid, public_key) in missing {
        conn.execute(
            "UPDATE identities SET uid6 = ?1 WHERE uid = ?2",
            rusqlite::params![crate::identity::uid6(&public_key), uid],
        )?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS identities_uid6 ON identities (uid6)")
}

/// Drops rows that have run out, so the small tables stay small.
pub fn sweep(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM login_codes WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM hits WHERE at <= ?1", [now - 3600])?;
    conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM tickets WHERE expires_at <= ?1", [now])?;
    conn.execute("DELETE FROM challenges WHERE expires_at <= ?1", [now])?;
    crate::chat::sweep(conn, now * 1000)?;
    crate::reports::sweep(conn, now)?;
    Ok(())
}

/// Writes the log beside the database back into it, so what was deleted since is gone from both.
/// While a backup reads, it does what it can and the next time does the rest.
pub fn tidy(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::ZERO)?;
    let done = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    conn.busy_timeout(BUSY)?;
    done
}

/// Writes a consistent copy of the database in `dir` to `dest`, which must not exist yet,
/// and checks that the copy opens and is whole. Safe while the server is running: SQLite's
/// `VACUUM INTO` reads one snapshot, including what is still in the write-ahead log, which a
/// plain copy of the file would miss or tear.
pub fn backup(dir: &Path, dest: &Path) -> Result<(), String> {
    let source = path(dir)?;
    if !source.is_file() {
        return Err(format!("there is no database at {}", source.display()));
    }
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    let dest_text = dest
        .to_str()
        .ok_or_else(|| format!("{} is not a usable file name", dest.display()))?;
    let conn = Connection::open(&source)
        .map_err(|e| format!("could not open {}: {e}", source.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(30))
        .map_err(|e| e.to_string())?;
    conn.execute("VACUUM INTO ?1", [dest_text])
        .map_err(|e| format!("could not write {}: {e}", dest.display()))?;
    drop(conn);

    let copy = Connection::open(dest).map_err(|e| format!("the copy does not open: {e}"))?;
    let check: String = copy
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|e| format!("the copy could not be checked: {e}"))?;
    if check != "ok" {
        return Err(format!("the copy is damaged: {check}"));
    }
    Ok(())
}

/// The problem reports received in the last `days`, oldest first, each as one line of JSON, for
/// a server owner looking into them. Safe while the server is running.
pub fn reports(dir: &Path, days: i64) -> Result<Vec<String>, String> {
    let since = crate::Clock::system().now() - days.saturating_mul(86_400);
    crate::reports::list(&existing(dir)?, since).map_err(|e| e.to_string())
}

/// The database in `dir`, for a command run beside the server, which makes no new one.
fn existing(dir: &Path) -> Result<Connection, String> {
    let source = path(dir)?;
    if !source.is_file() {
        return Err(format!("there is no database at {}", source.display()));
    }
    open(dir)
}

/// Removes the account with `email` and everything in it, as `DELETE /v1/me` does, for a
/// server owner answering a request to delete someone's data. Safe while the server is
/// running. Answers whether there was such an account.
pub fn delete_account(dir: &Path, email: &str) -> Result<bool, String> {
    let email = email.trim().to_lowercase();
    let mut conn = existing(dir)?;
    let user: Option<i64> = conn
        .query_row("SELECT id FROM users WHERE email = ?1", [&email], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(user) = user else {
        return Ok(false);
    };
    crate::me::delete_account(&mut conn, user).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Lets the account with `email` see the website's totals, or no longer. Safe while the server is
/// running. Answers whether there is such an account.
pub fn set_admin(dir: &Path, email: &str, admin: bool) -> Result<bool, String> {
    let changed = existing(dir)?.execute(
        "UPDATE users SET admin = ?1 WHERE email = ?2",
        rusqlite::params![admin, email.trim().to_lowercase()],
    );
    changed.map(|rows| rows > 0).map_err(|e| e.to_string())
}

/// The addresses of the accounts that see the website's totals.
pub fn admins(dir: &Path) -> Result<Vec<String>, String> {
    let conn = existing(dir)?;
    let read = || {
        conn.prepare("SELECT email FROM users WHERE admin ORDER BY id")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()
    };
    read().map_err(|e| e.to_string())
}

#[cfg(test)]
mod uid6_tests {
    use super::*;

    #[test]
    fn a_database_from_before_teamspeak_6_uids_gets_them_on_opening() {
        let dir = tempfile::tempdir().unwrap();
        let key = "MEwDAgcAAgEgAiEA1gnT0Rq6nPc0bPQZ6Zr2rS/0H6bYQ3Nn6v1X0e4H5Q0CIBuh0Yx2p2u1w8Yw3l2jvH7m3Yq5yZx6e5o2j8e1t3cU";
        {
            let conn = Connection::open(dir.path().join(FILE)).unwrap();
            conn.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT, name TEXT);
                 INSERT INTO users (id) VALUES (1);
                 CREATE TABLE identities (
                     uid TEXT PRIMARY KEY,
                     user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                     public_key TEXT NOT NULL,
                     source TEXT NOT NULL,
                     linked_at INTEGER NOT NULL
                 );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO identities VALUES ('old', 1, ?1, 'Flexspeak', 0)",
                [key],
            )
            .unwrap();
        }
        for _ in 0..2 {
            let conn = open(dir.path()).unwrap();
            let uid6: String = conn
                .query_row("SELECT uid6 FROM identities WHERE uid = 'old'", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(uid6, crate::identity::uid6(key));
        }
    }
}

#[cfg(test)]
mod named_tests {
    use super::*;

    #[test]
    fn names_made_from_an_email_address_go_and_chosen_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let long = "l".repeat(40);
        {
            let conn = Connection::open(dir.path().join(FILE)).unwrap();
            conn.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, name TEXT NOT NULL)",
            )
            .unwrap();
            for (email, name) in [
                ("sam.miller@example.com", "sam.miller"),
                ("kim@example.com", "Raider"),
                (&format!("{long}@example.com"), &long[..32]),
                ("ann@example.com", "ann@example.com"),
            ] {
                conn.execute(
                    "INSERT INTO users (email, name) VALUES (?1, ?2)",
                    [email, name],
                )
                .unwrap();
            }
        }
        let names = |conn: &Connection| -> Vec<(String, bool)> {
            conn.prepare("SELECT name, named FROM users ORDER BY id")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let conn = open(dir.path()).unwrap();
        let expected = [
            ("User 1".to_string(), false),
            ("Raider".to_string(), true),
            ("User 3".to_string(), false),
            ("User 4".to_string(), false),
        ];
        assert_eq!(names(&conn), expected);
        // Someone may well pick what their address starts with; that is theirs to do.
        conn.execute("UPDATE users SET name = 'ann', named = 1 WHERE id = 4", [])
            .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(names(&conn)[3], ("ann".to_string(), true));
        // An account made after the move hasn't picked one either.
        conn.execute(
            "INSERT INTO users (email, name) VALUES ('new@example.com', '')",
            [],
        )
        .unwrap();
        assert!(!names(&conn)[4].1);
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    /// Not on Windows, which doesn't let a file move while the crashed server's stand-in here
    /// still has it open. The backend runs on Linux.
    #[cfg(not(windows))]
    #[test]
    fn a_database_under_the_old_name_moves_with_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(LEGACY_FILE);
        let conn = Connection::open(&legacy).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch("CREATE TABLE kept (v TEXT); INSERT INTO kept VALUES ('in the log');")
            .unwrap();
        // Left open, as a stopped server's crash would, so the row is only in the log.
        std::mem::forget(conn);
        assert!(dir.path().join(format!("{LEGACY_FILE}-wal")).exists());

        let conn = open(dir.path()).unwrap();
        let kept: String = conn
            .query_row("SELECT v FROM kept", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "in the log");
        assert!(!legacy.exists());
        assert!(!dir.path().join(format!("{LEGACY_FILE}-wal")).exists());
        assert!(dir.path().join(FILE).exists());
    }

    #[test]
    fn the_new_name_wins_over_an_old_file_left_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        drop(open(dir.path()).unwrap());
        std::fs::write(dir.path().join(LEGACY_FILE), b"not a database").unwrap();
        assert_eq!(path(dir.path()).unwrap(), dir.path().join(FILE));
        assert!(dir.path().join(LEGACY_FILE).exists());
    }
}

#[cfg(test)]
mod tidy_tests {
    use super::*;

    #[test]
    fn what_is_deleted_is_in_none_of_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        let there = |what: &str| {
            std::fs::read_dir(dir.path()).unwrap().any(|file| {
                let bytes = std::fs::read(file.unwrap().path()).unwrap_or_default();
                bytes.windows(what.len()).any(|at| at == what.as_bytes())
            })
        };
        let add = "INSERT INTO reports (device, run, received_at, data) VALUES ('d', ?1, 0, ?1)";
        conn.execute(add, ["mara-was-here"]).unwrap();
        tidy(&conn).unwrap();
        assert!(there("mara-was-here"));
        conn.execute("DELETE FROM reports", []).unwrap();
        tidy(&conn).unwrap();
        assert!(!there("mara-was-here"));
        // While somebody reads, it leaves the rest for the next time.
        let reader = open(dir.path()).unwrap();
        reader.execute_batch("BEGIN; SELECT * FROM users;").unwrap();
        conn.execute(add, ["theo-was-here"]).unwrap();
        tidy(&conn).unwrap();
    }
}
