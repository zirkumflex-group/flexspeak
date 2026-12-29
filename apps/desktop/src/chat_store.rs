//! Chat history on disk, so conversations come back after a restart.
//!
//! One SQLite file beside the settings file holds every server's lines, filed under the server's
//! own identity, with the channels whose tabs were open. The file stays on this computer, and
//! the text is stored as plainly as the settings are; Settings › Chat turns keeping it off and
//! clears it. Lines read back from the shared channel history (`chat_share`) aren't stored
//! here: the backend keeps those, and the next visit reads them again.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, Row, params};

use crate::chat::{Entry, Kind, Scope};
pub use crate::chat::{Loaded, Stored};

/// The file's name, beside `settings.json`.
pub const FILE: &str = "chat.db";
/// Lines brought back per conversation when a server connects.
const PER_CONVERSATION: usize = 200;
/// Lines kept per server; the oldest go when it connects.
const KEPT: usize = 10_000;

pub struct Store {
    db: Connection,
}

/// How a conversation is filed: its kind, and the channel number or the person's key.
fn filed(scope: &Scope, room: u64) -> (i64, String) {
    match scope {
        Scope::Channel => (0, room.to_string()),
        Scope::Past(id) => (0, id.to_string()),
        Scope::Server => (1, String::new()),
        Scope::Private(key) => (2, key.clone()),
    }
}

/// How a line's kind is stored. One a newer version added reads as a message.
fn stored(kind: Kind) -> i64 {
    match kind {
        Kind::Message | Kind::Notice => 0,
        Kind::Poke => 1,
        Kind::Unsent => 2,
    }
}

/// A row of `scope, key, kind, own, sender, place, body, at, who`.
fn line(row: &Row) -> rusqlite::Result<Stored> {
    let (scope, key): (i64, String) = (row.get(0)?, row.get(1)?);
    let room = if scope == 0 {
        key.parse().unwrap_or(0)
    } else {
        0
    };
    Ok(Stored {
        scope: match scope {
            0 => Scope::Channel,
            1 => Scope::Server,
            _ => Scope::Private(key),
        },
        kind: match row.get(2)? {
            1 => Kind::Poke,
            2 => Kind::Unsent,
            _ => Kind::Message,
        },
        own: row.get(3)?,
        from: row.get(4)?,
        who: row.get(8)?,
        place: row.get(5)?,
        room,
        text: row.get(6)?,
        at: row.get(7)?,
    })
}

/// Every line kept of a server, oldest first, for the chat's search. Read beside the open
/// store, on a thread of its own: [`Store::load`] brings back only the latest.
pub fn all(path: &Path, server: &str) -> Result<Vec<Stored>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Could not open {}", path.display()))?;
    let lines = db
        .prepare(
            "SELECT scope, key, kind, own, sender, place, body, at, who FROM lines
             WHERE server = ?1 ORDER BY id",
        )?
        .query_map(params![server], line)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lines)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("Could not create {}", folder.display()))?;
        }
        let db =
            Connection::open(path).with_context(|| format!("Could not open {}", path.display()))?;
        // Write-ahead logging keeps a line's insert off the disk's sync path.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS lines (
                 id INTEGER PRIMARY KEY,
                 server TEXT NOT NULL,
                 scope INTEGER NOT NULL,
                 key TEXT NOT NULL,
                 kind INTEGER NOT NULL,
                 own INTEGER NOT NULL,
                 sender TEXT NOT NULL,
                 place TEXT NOT NULL,
                 body TEXT NOT NULL,
                 at INTEGER NOT NULL,
                 who TEXT NOT NULL DEFAULT ''
             );
             CREATE INDEX IF NOT EXISTS lines_by_conversation
                 ON lines (server, scope, key, id);
             CREATE TABLE IF NOT EXISTS closed (
                 server TEXT NOT NULL,
                 scope INTEGER NOT NULL,
                 key TEXT NOT NULL,
                 upto INTEGER NOT NULL,
                 PRIMARY KEY (server, scope, key)
             );
             CREATE TABLE IF NOT EXISTS tabs (
                 server TEXT NOT NULL,
                 channel INTEGER NOT NULL,
                 PRIMARY KEY (server, channel)
             );",
        )
        .context("Could not prepare the chat history")?;
        // A file from before lines knew their writer: theirs stay unknown.
        let knows_writers = db
            .prepare("SELECT 1 FROM pragma_table_info('lines') WHERE name = 'who'")?
            .exists([])?;
        if !knows_writers {
            db.execute_batch("ALTER TABLE lines ADD COLUMN who TEXT NOT NULL DEFAULT ''")
                .context("Could not prepare the chat history")?;
        }
        Ok(Self { db })
    }

    /// Adds lines to a server's history, in order.
    pub fn append(&mut self, server: &str, entries: &[Entry]) -> Result<()> {
        let change = self.db.transaction()?;
        {
            let mut insert = change.prepare_cached(
                "INSERT INTO lines (server, scope, key, kind, own, sender, who, place, body, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for entry in entries {
                let (scope, key) = filed(&entry.scope, entry.room);
                insert.execute(params![
                    server,
                    scope,
                    key,
                    stored(entry.kind),
                    entry.own,
                    entry.from,
                    entry.who,
                    entry.place,
                    entry.text,
                    entry.at,
                ])?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// Takes lines back out of a server's history, each the latest kept like it: messages the
    /// server refused after they were shown as sent.
    pub fn forget(&mut self, server: &str, entries: &[Entry]) -> Result<()> {
        let change = self.db.transaction()?;
        {
            let mut delete = change.prepare_cached(
                "DELETE FROM lines WHERE id = (
                     SELECT id FROM lines
                     WHERE server = ?1 AND scope = ?2 AND key = ?3 AND kind = ?4
                       AND own = ?5 AND body = ?6 AND at = ?7
                     ORDER BY id DESC LIMIT 1
                 )",
            )?;
            for entry in entries {
                let (scope, key) = filed(&entry.scope, entry.room);
                delete.execute(params![
                    server,
                    scope,
                    key,
                    stored(entry.kind),
                    entry.own,
                    entry.text,
                    entry.at,
                ])?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// The channels with a tab on a server now: the next time it connects, those reopen.
    pub fn keep_tabs(&mut self, server: &str, channels: &[u64]) -> Result<()> {
        let change = self.db.transaction()?;
        change.execute("DELETE FROM tabs WHERE server = ?1", params![server])?;
        {
            let mut insert = change
                .prepare_cached("INSERT OR IGNORE INTO tabs (server, channel) VALUES (?1, ?2)")?;
            for channel in channels {
                insert.execute(params![server, *channel as i64])?;
            }
        }
        change.commit()?;
        Ok(())
    }

    /// A server's latest lines, up to `PER_CONVERSATION` of each conversation, oldest first.
    /// Lines past what is kept per server are dropped on the way.
    pub fn load(&mut self, server: &str) -> Result<Loaded> {
        self.db.execute(
            "DELETE FROM lines WHERE server = ?1 AND id <= (
                 SELECT id FROM lines WHERE server = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2
             )",
            params![server, KEPT as i64],
        )?;
        let mut lines = self
            .db
            .prepare(
                "SELECT scope, key, kind, own, sender, place, body, at, who FROM (
                     SELECT *, ROW_NUMBER() OVER (
                         PARTITION BY scope, key ORDER BY id DESC
                     ) AS nth FROM lines WHERE server = ?1
                 ) WHERE nth <= ?2 ORDER BY id DESC LIMIT ?3",
            )?
            .query_map(
                params![server, PER_CONVERSATION as i64, crate::chat::LIMIT as i64],
                line,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        lines.reverse();
        let closed = self
            .db
            .prepare(
                "SELECT scope, key FROM closed WHERE server = ?1 AND upto >= (
                     SELECT COALESCE(MAX(id), 0) FROM lines
                     WHERE lines.server = closed.server
                       AND lines.scope = closed.scope
                       AND lines.key = closed.key
                 )",
            )?
            .query_map(params![server], |row| {
                let (scope, key): (i64, String) = (row.get(0)?, row.get(1)?);
                Ok(match scope {
                    0 => Scope::Past(key.parse().unwrap_or(0)),
                    1 => Scope::Server,
                    _ => Scope::Private(key),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let tabs = self
            .db
            .prepare("SELECT channel FROM tabs WHERE server = ?1 ORDER BY channel")?
            .query_map(params![server], |row| row.get::<_, i64>(0))?
            .map(|channel| channel.map(|channel| channel as u64))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Loaded {
            lines,
            closed,
            tabs,
        })
    }

    /// A conversation's tab was closed: it stays away after a restart until something new is
    /// said there.
    pub fn close(&mut self, server: &str, scope: &Scope) -> Result<()> {
        let (kind, key) = filed(scope, 0);
        self.db.execute(
            "INSERT INTO closed (server, scope, key, upto)
             VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(id), 0) FROM lines))
             ON CONFLICT (server, scope, key) DO UPDATE SET upto = excluded.upto",
            params![server, kind, key],
        )?;
        Ok(())
    }

    /// Files what was kept under one name under another: a server's history kept under the
    /// address it was reached by moves to its identity. Closed tabs keep the later of the two,
    /// and the open tabs of both stay open.
    pub fn refile(&mut self, from: &str, to: &str) -> Result<()> {
        if from == to {
            return Ok(());
        }
        let change = self.db.transaction()?;
        change.execute(
            "UPDATE lines SET server = ?2 WHERE server = ?1",
            params![from, to],
        )?;
        change.execute(
            "INSERT INTO closed (server, scope, key, upto)
             SELECT ?2, scope, key, upto FROM closed WHERE server = ?1
             ON CONFLICT (server, scope, key) DO UPDATE SET upto = MAX(upto, excluded.upto)",
            params![from, to],
        )?;
        change.execute("DELETE FROM closed WHERE server = ?1", params![from])?;
        change.execute(
            "INSERT OR IGNORE INTO tabs (server, channel)
             SELECT ?2, channel FROM tabs WHERE server = ?1",
            params![from, to],
        )?;
        change.execute("DELETE FROM tabs WHERE server = ?1", params![from])?;
        change.commit()?;
        Ok(())
    }

    /// A closed conversation was opened again.
    pub fn reopen(&mut self, server: &str, scope: &Scope) -> Result<()> {
        let (kind, key) = filed(scope, 0);
        self.db.execute(
            "DELETE FROM closed WHERE server = ?1 AND scope = ?2 AND key = ?3",
            params![server, kind, key],
        )?;
        Ok(())
    }

    /// Forgets every server's history and gives the space back.
    pub fn clear(&mut self) -> Result<()> {
        self.db
            .execute_batch("DELETE FROM lines; DELETE FROM closed; DELETE FROM tabs; VACUUM;")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{Chat, Incoming};

    fn folder(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "flexspeak-chat-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn said(chat: &mut Chat, scope: Scope, from: &str, text: &str) {
        chat.receive(
            Incoming {
                scope,
                own: false,
                sender: 0,
                who: format!("{}-uid", from.to_lowercase()),
                uid: String::new(),
                channel: 0,
                from: from.into(),
                peer: from.into(),
                text: text.into(),
            },
            "Lobby",
        );
    }

    #[test]
    fn lines_come_back_per_server_in_order_with_their_conversation() {
        let root = folder("roundtrip");
        let path = root.join("nested").join(FILE);
        let mut chat = Chat::default();
        chat.enter(7, "Lobby");
        said(&mut chat, Scope::Channel, "Theo", "in the lobby");
        said(&mut chat, Scope::Server, "Lukas", "restart at 4");
        said(&mut chat, Scope::Private("uid-2".into()), "Mara", "psst");
        chat.poke("uid-2".into(), "Mara", true, "wake up");
        {
            let mut store = Store::open(&path).unwrap();
            store.append("one.example", &chat.unsaved()).unwrap();
            assert!(chat.unsaved().is_empty(), "Saved once");
            store.append("two.example", &[]).unwrap();
        }
        // A new run of the app.
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.load("two.example").unwrap(), Loaded::default());
        let loaded = store.load("one.example").unwrap();
        let texts: Vec<_> = loaded.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["in the lobby", "restart at 4", "psst", "wake up"]);
        assert_eq!(
            (loaded.lines[0].room, &loaded.lines[0].scope),
            (7, &Scope::Channel)
        );
        assert_eq!(loaded.lines[3].kind, Kind::Poke);
        assert!(loaded.lines[3].own && !loaded.lines[2].own);
        assert!(loaded.lines[0].at > 1_700_000_000);

        let mut restored = Chat::default();
        restored.restore(loaded);
        restored.enter(7, "Lobby");
        assert_eq!(
            restored.shown(crate::chat::Layout::Tabs)[0].text,
            "in the lobby"
        );
        assert_eq!(restored.peers[0].name, "Mara");
        assert!(
            restored.unsaved().is_empty(),
            "What came from disk isn't written again"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_closed_tab_stays_closed_until_something_new_is_said() {
        let root = folder("closed");
        let mut store = Store::open(&root.join(FILE)).unwrap();
        let mara = Scope::Private("uid-2".into());
        let mut chat = Chat::default();
        said(&mut chat, mara.clone(), "Mara", "psst");
        store.append("one.example", &chat.unsaved()).unwrap();
        store.close("one.example", &mara).unwrap();

        let loaded = store.load("one.example").unwrap();
        assert_eq!(loaded.closed, std::slice::from_ref(&mara));
        let mut restored = Chat::default();
        restored.restore(loaded);
        assert!(restored.peers.is_empty(), "No tab");
        restored.open(mara.clone(), "Mara");
        assert_eq!(
            restored.shown(crate::chat::Layout::Tabs).len(),
            1,
            "The lines are there"
        );

        said(&mut chat, mara.clone(), "Mara", "hello?");
        store.append("one.example", &chat.unsaved()).unwrap();
        assert!(store.load("one.example").unwrap().closed.is_empty());
        store.close("one.example", &mara).unwrap();
        store.reopen("one.example", &mara).unwrap();
        assert!(store.load("one.example").unwrap().closed.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_history_filed_under_the_address_joins_the_servers_own() {
        let root = folder("refile");
        let mut store = Store::open(&root.join(FILE)).unwrap();
        let mara = Scope::Private("uid-2".into());
        let mut chat = Chat::default();
        said(&mut chat, mara.clone(), "Mara", "psst");
        store.append("one.example", &chat.unsaved()).unwrap();
        store.close("one.example", &mara).unwrap();
        said(&mut chat, Scope::Server, "Lukas", "restart at 4");
        store.append("ts:abc", &chat.unsaved()).unwrap();

        store.refile("one.example", "ts:abc").unwrap();
        assert_eq!(store.load("one.example").unwrap(), Loaded::default());
        let loaded = store.load("ts:abc").unwrap();
        let texts: Vec<_> = loaded.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["psst", "restart at 4"]);
        assert_eq!(loaded.closed, std::slice::from_ref(&mara), "Still closed");
        // Once moved there is nothing left to move.
        store.refile("one.example", "ts:abc").unwrap();
        assert_eq!(store.load("ts:abc").unwrap().lines.len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn each_conversation_keeps_its_latest_lines_and_clearing_empties_it() {
        let root = folder("limits");
        let mut store = Store::open(&root.join(FILE)).unwrap();
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        said(
            &mut chat,
            Scope::Private("uid-2".into()),
            "Mara",
            "an old private line",
        );
        for index in 0..PER_CONVERSATION + 20 {
            said(&mut chat, Scope::Channel, "Theo", &index.to_string());
        }
        store.append("one.example", &chat.unsaved()).unwrap();
        let loaded = store.load("one.example").unwrap();
        // A busy channel doesn't push a quiet conversation out.
        assert_eq!(loaded.lines.len(), PER_CONVERSATION + 1);
        assert_eq!(loaded.lines[0].text, "an old private line");
        assert_eq!(loaded.lines[1].text, "20");

        store.clear().unwrap();
        assert_eq!(store.load("one.example").unwrap(), Loaded::default());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lines_keep_who_wrote_them_and_an_older_file_gains_the_column() {
        let root = folder("who");
        let path = root.join(FILE);
        // A file as earlier versions wrote it, without the writer's key.
        std::fs::create_dir_all(&root).unwrap();
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE lines (
                     id INTEGER PRIMARY KEY, server TEXT NOT NULL, scope INTEGER NOT NULL,
                     key TEXT NOT NULL, kind INTEGER NOT NULL, own INTEGER NOT NULL,
                     sender TEXT NOT NULL, place TEXT NOT NULL, body TEXT NOT NULL,
                     at INTEGER NOT NULL
                 );
                 INSERT INTO lines (server, scope, key, kind, own, sender, place, body, at)
                     VALUES ('one.example', 1, '', 0, 0, 'Lukas', '', 'restart at 4', 1);",
            )
            .unwrap();
        }
        let mut store = Store::open(&path).unwrap();
        let mut chat = Chat::default();
        said(&mut chat, Scope::Server, "Theo", "back");
        store.append("one.example", &chat.unsaved()).unwrap();
        let loaded = store.load("one.example").unwrap();
        let writers: Vec<_> = loaded
            .lines
            .iter()
            .map(|line| (line.from.as_str(), line.who.as_str()))
            .collect();
        assert_eq!(writers, [("Lukas", ""), ("Theo", "theo-uid")]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn open_channel_tabs_come_back_and_move_with_the_history() {
        let root = folder("tabs");
        let mut store = Store::open(&root.join(FILE)).unwrap();
        store.keep_tabs("one.example", &[2, 5]).unwrap();
        store.keep_tabs("one.example", &[5, 7]).unwrap();
        assert_eq!(store.load("one.example").unwrap().tabs, [5, 7]);
        assert!(store.load("two.example").unwrap().tabs.is_empty());

        store.keep_tabs("ts:abc", &[7, 9]).unwrap();
        store.refile("one.example", "ts:abc").unwrap();
        let mut tabs = store.load("ts:abc").unwrap().tabs;
        tabs.sort_unstable();
        assert_eq!(tabs, [5, 7, 9]);
        assert!(store.load("one.example").unwrap().tabs.is_empty());

        store.clear().unwrap();
        assert!(store.load("ts:abc").unwrap().tabs.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_message_that_wasnt_sent_comes_back_as_one_and_a_kind_from_later_as_a_message() {
        let root = folder("unsent");
        let path = root.join(FILE);
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        chat.draft = "[b]pull[/b]".into();
        let number = chat.number();
        chat.sent(
            number,
            Scope::Channel,
            "[b]pull[/b]",
            std::time::Instant::now(),
        );
        chat.draft = "next".into();
        chat.refused(Some(number), true);
        let lines = chat.unsaved();
        {
            let mut store = Store::open(&path).unwrap();
            store.append("one.example", &lines).unwrap();
            store
                .db
                .execute(
                    "INSERT INTO lines (server, scope, key, kind, own, sender, place, body, at)
                     VALUES ('one.example', 1, '', 99, 0, 'Lukas', '', 'restart at 4', 1)",
                    [],
                )
                .unwrap();
        }
        let mut store = Store::open(&path).unwrap();
        let loaded = store.load("one.example").unwrap();
        let kinds: Vec<_> = loaded.lines.iter().map(|line| line.kind).collect();
        assert_eq!(kinds, [Kind::Unsent, Kind::Message]);
        assert_eq!(loaded.lines[0].text, "[b]pull[/b]", "As it was typed");
        // Sent after all, it leaves the file as well.
        store.forget("one.example", &lines).unwrap();
        assert_eq!(store.load("one.example").unwrap().lines.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_line_taken_back_leaves_the_history() {
        let root = folder("forget");
        let mut store = Store::open(&root.join(FILE)).unwrap();
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        said(&mut chat, Scope::Channel, "Theo", "hello");
        said(&mut chat, Scope::Channel, "Theo", "hello");
        said(&mut chat, Scope::Server, "Theo", "hello");
        let lines = chat.unsaved();
        store.append("one.example", &lines).unwrap();
        store
            .forget("one.example", std::slice::from_ref(&lines[1]))
            .unwrap();
        let loaded = store.load("one.example").unwrap();
        let left: Vec<_> = loaded.lines.iter().map(|line| &line.scope).collect();
        assert_eq!(left, [&Scope::Channel, &Scope::Server], "One of the two");
        let _ = std::fs::remove_dir_all(root);
    }
}
