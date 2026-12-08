//! Saved channel chat: what is said in the channels of the one TeamSpeak server the backend
//! serves, sent by the apps there and read back by people who join later, and room on
//! Zirkumflex Files for the files sent there. Who may read, add or send is asked of that server
//! ([`crate::teamspeak`]); `flexspeak_api` sets out the rules.

use axum::{Json, extract::State};
use flexspeak_api::{
    CHAT_FILE_BYTES, CHAT_FILE_NAME_CHARS, CHAT_FILE_SECONDS, CHAT_KEPT_LINES, CHAT_KEPT_SECONDS,
    CHAT_LINE_BYTES, CHAT_SAVE_GRACE, CHAT_SAVE_LINES, CHAT_SAVE_WITHIN_MS, ChatFile, ChatLine,
    ChatLines, ChatLinesQuery, ChatSaved, ChatServer, NewChatFile, NewChatLine, SaveChatLines,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    AppState,
    error::{ApiError, ApiResult, Body, Query},
    files::Refused,
    hit, hits,
    me::Caller,
    teamspeak::{FRESH, Presence},
};

/// Reads of a channel's lines an account may make in a minute.
const READS_PER_MINUTE: i64 = 30;
/// Saves an account may make in a minute, and in an hour.
const SAVES_PER_MINUTE: i64 = 120;
const SAVES_PER_HOUR: i64 = 2000;
/// How far apart two apps' copies of one line can be dated, in milliseconds.
const SAME_LINE_MS: i64 = 15_000;
/// How long a claim is kept, in milliseconds: past the time an app may still send a line.
const CLAIM_MS: i64 = 3600 * 1000;
/// The longest key, uid or name a line may carry, in characters.
const FIELD_CHARS: usize = 64;
/// Files an account may ask room for in a minute, and in a day.
const FILES_PER_MINUTE: i64 = 20;
const FILES_PER_DAY: i64 = 500;
const DAY: i64 = 24 * 3600;

pub fn read_bucket(user: i64) -> String {
    format!("chat-read:{user}")
}

pub fn save_bucket(user: i64) -> String {
    format!("chat-save:{user}")
}

pub fn file_bucket(user: i64) -> String {
    format!("chat-file:{user}")
}

fn presence(state: &AppState) -> ApiResult<&Presence> {
    state
        .presence
        .as_ref()
        .ok_or_else(|| ApiError::not_found("This server keeps no channel chat."))
}

fn unavailable(why: String) -> ApiError {
    ApiError::unavailable(&why)
}

pub async fn server(State(state): State<AppState>, _caller: Caller) -> ApiResult<Json<ChatServer>> {
    let uid = presence(&state)?
        .server_uid(state.now())
        .await
        .map_err(unavailable)?;
    Ok(Json(ChatServer {
        uid,
        files: state.files.is_some(),
    }))
}

pub async fn lines(
    State(state): State<AppState>,
    caller: Caller,
    Query(query): Query<ChatLinesQuery>,
) -> ApiResult<Json<ChatLines>> {
    let channel = channel(query.channel)?;
    let presence = presence(&state)?;
    let now = state.now();
    // The database isn't held while the TeamSpeak server is asked.
    let uids = {
        let db = state.db();
        limit(
            &db,
            &read_bucket(caller.user),
            now,
            &[(READS_PER_MINUTE, 60)],
        )?;
        linked(&db, caller.user, &query.identity)?
    };
    let server = presence.server_uid(now).await.map_err(unavailable)?;
    if !presence
        .listed(&uids, query.channel, now, FRESH)
        .await
        .map_err(unavailable)?
    {
        return Err(ApiError::absent("You aren't in that channel."));
    }
    let since = state.now_ms() - CHAT_KEPT_SECONDS * 1000;
    let db = state.db();
    let mut lines = db
        .prepare_cached(
            "SELECT id, at, uid, name, text FROM chat_lines
             WHERE server = ?1 AND channel = ?2 AND at >= ?3
             ORDER BY at DESC, id DESC LIMIT ?4",
        )?
        .query_map(
            params![server, channel, since, CHAT_KEPT_LINES as i64],
            |row| {
                Ok(ChatLine {
                    id: row.get(0)?,
                    at: row.get(1)?,
                    uid: row.get(2)?,
                    name: row.get(3)?,
                    text: row.get(4)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    lines.reverse();
    Ok(Json(ChatLines { lines }))
}

pub async fn save(
    State(state): State<AppState>,
    caller: Caller,
    Body(req): Body<SaveChatLines>,
) -> ApiResult<Json<ChatSaved>> {
    check(&req)?;
    let channel = channel(req.channel)?;
    let presence = presence(&state)?;
    let now = state.now();
    let uids = {
        let db = state.db();
        limit(
            &db,
            &save_bucket(caller.user),
            now,
            &[(SAVES_PER_MINUTE, 60), (SAVES_PER_HOUR, 3600)],
        )?;
        linked(&db, caller.user, &req.identity)?
    };
    let server = presence.server_uid(now).await.map_err(unavailable)?;
    // Lines said just before leaving arrive after it.
    if !presence
        .listed(&uids, req.channel, now, CHAT_SAVE_GRACE)
        .await
        .map_err(unavailable)?
    {
        return Err(ApiError::absent("You aren't in that channel."));
    }
    // A line is kept only under the name of someone the server listed there.
    let wanted: Vec<(&str, &str)> = req
        .lines
        .iter()
        .map(|line| (line.uid.trim(), line.name.trim()))
        .collect();
    let writers = presence
        .writers(&wanted, req.channel, now)
        .await
        .map_err(unavailable)?;

    let batch = Batch {
        server: &server,
        channel,
        claimant: &uids[0],
        user: caller.user,
        now_ms: state.now_ms(),
    };
    let mut db = state.db();
    let tx = db.transaction()?;
    let mut ids = Vec::with_capacity(req.lines.len());
    for (line, writer) in req.lines.iter().zip(writers) {
        ids.push(match writer {
            Some(writer) if line.ago_ms <= CHAT_SAVE_WITHIN_MS => {
                Some(batch.keep(&tx, line, &writer)?)
            }
            _ => None,
        });
    }
    batch.prune(&tx)?;
    tx.commit()?;
    Ok(Json(ChatSaved { ids }))
}

/// Room on Zirkumflex Files for a file sent in the caller's channel. The app sends the bytes
/// there itself and posts the link once they are in.
pub async fn file(
    State(state): State<AppState>,
    caller: Caller,
    Body(req): Body<NewChatFile>,
) -> ApiResult<Json<ChatFile>> {
    let name = file_name(&req.name)?;
    if req.size == 0 || req.size > CHAT_FILE_BYTES {
        return Err(ApiError::invalid(format!(
            "A file can be 1 byte to {} GB.",
            CHAT_FILE_BYTES / 1_000_000_000
        )));
    }
    let channel = channel(req.channel)?;
    let (files, daily_bytes) = state
        .files
        .clone()
        .ok_or_else(|| ApiError::not_found("This server takes no chat files."))?;
    let presence = presence(&state)?;
    let now = state.now();
    let uids = {
        let db = state.db();
        limit(
            &db,
            &file_bucket(caller.user),
            now,
            &[(FILES_PER_MINUTE, 60)],
        )?;
        allowance(&db, caller.user, now, req.size, daily_bytes)?;
        linked(&db, caller.user, &req.identity)?
    };
    if !presence
        .listed(&uids, req.channel, now, FRESH)
        .await
        .map_err(unavailable)?
    {
        return Err(ApiError::absent("You aren't in that channel."));
    }
    let room = files
        .room(name, req.size, caller.user)
        .await
        .map_err(|refused| match refused {
            Refused::Full => ApiError::full(),
            Refused::Invalid(why) => ApiError::invalid(why),
            Refused::Unavailable(why) => ApiError::files_unavailable(&why),
        })?;
    state.db().execute(
        "INSERT INTO chat_files (user_id, at, bytes) VALUES (?1, ?2, ?3)",
        params![caller.user, now, stored_bytes(req.size)],
    )?;
    tracing::info!(
        "chat file room for account {}: {} bytes in channel {channel}",
        caller.user,
        req.size
    );
    Ok(Json(ChatFile {
        upload_url: room.upload_url,
        upload_token: room.upload_token,
        link: room.link,
        // Files counts its days from the same moment, on the same clock to the second.
        expires_at: now + CHAT_FILE_SECONDS,
    }))
}

/// A file's size as SQLite keeps it; [`CHAT_FILE_BYTES`] is far below `i64::MAX`.
fn stored_bytes(size: u64) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

/// A file name without folders, as Files is asked to keep it.
fn file_name(name: &str) -> ApiResult<&str> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > CHAT_FILE_NAME_CHARS
        || name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
        || name == "."
        || name == ".."
    {
        return Err(ApiError::invalid(format!(
            "A file's name is 1 to {CHAT_FILE_NAME_CHARS} characters, without folders."
        )));
    }
    Ok(name)
}

/// Refuses a file that would take the account past its files or bytes for the last day.
fn allowance(db: &Connection, user: i64, now: i64, size: u64, daily_bytes: u64) -> ApiResult<()> {
    db.execute("DELETE FROM chat_files WHERE at <= ?1", [now - DAY])?;
    let (count, bytes): (i64, i64) = db.query_row(
        "SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM chat_files WHERE user_id = ?1",
        [user],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if count >= FILES_PER_DAY {
        return Err(ApiError::slow_down(format!(
            "That's {FILES_PER_DAY} files in a day. Wait a while before sending more."
        )));
    }
    let sent = u64::try_from(bytes).unwrap_or(0);
    if sent.saturating_add(size) > daily_bytes {
        let gb = |bytes: u64| bytes as f64 / 1e9;
        return Err(ApiError::slow_down(format!(
            "Files sent in a day can come to {:.0} GB, and {:.1} GB went in the last day. \
             Wait a while or send a smaller file.",
            gb(daily_bytes),
            gb(sent)
        )));
    }
    Ok(())
}

/// Lines from one app, said in one channel.
struct Batch<'a> {
    server: &'a str,
    channel: i64,
    /// The sending identity, by the uid the server knows it by.
    claimant: &'a str,
    user: i64,
    now_ms: i64,
}

impl Batch<'_> {
    /// Keeps a line, or finds the copy kept already, and answers its id. `writer` is who said
    /// it, `(uid, name)` as the server listed them.
    fn keep(
        &self,
        db: &Connection,
        line: &NewChatLine,
        writer: &(String, String),
    ) -> rusqlite::Result<i64> {
        // The same line sent again after a lost answer.
        if let Some(id) = db
            .query_row(
                "SELECT line FROM chat_claims WHERE claimant = ?1 AND key = ?2",
                params![self.claimant, line.key],
                |row| row.get(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        let at = self.now_ms - i64::from(line.ago_ms);
        // Another app's copy that this app hasn't matched yet. Something said twice is two
        // lines, each matched once by each app.
        let found: Option<i64> = db
            .query_row(
                "SELECT id FROM chat_lines AS l
                 WHERE server = ?1 AND channel = ?2 AND uid = ?3 AND text = ?4
                   AND at BETWEEN ?5 - ?6 AND ?5 + ?6
                   AND NOT EXISTS (
                       SELECT 1 FROM chat_claims AS c WHERE c.line = l.id AND c.claimant = ?7
                   )
                 ORDER BY abs(at - ?5), id LIMIT 1",
                params![
                    self.server,
                    self.channel,
                    writer.0,
                    line.text,
                    at,
                    SAME_LINE_MS,
                    self.claimant
                ],
                |row| row.get(0),
            )
            .optional()?;
        let id = match found {
            Some(id) => id,
            None => {
                db.execute(
                    "INSERT INTO chat_lines (server, channel, at, uid, name, text, uploader)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        self.server,
                        self.channel,
                        at,
                        writer.0,
                        writer.1,
                        line.text,
                        self.user
                    ],
                )?;
                db.last_insert_rowid()
            }
        };
        db.execute(
            "INSERT INTO chat_claims (claimant, key, line, at) VALUES (?1, ?2, ?3, ?4)",
            params![self.claimant, line.key, id, self.now_ms],
        )?;
        Ok(id)
    }

    /// Keeps the channel to its newest lines, and drops what is past its time everywhere.
    fn prune(&self, db: &Connection) -> rusqlite::Result<()> {
        db.execute(
            "DELETE FROM chat_lines WHERE id IN (
                 SELECT id FROM chat_lines WHERE server = ?1 AND channel = ?2
                 ORDER BY at DESC, id DESC LIMIT -1 OFFSET ?3
             )",
            params![self.server, self.channel, CHAT_KEPT_LINES as i64],
        )?;
        sweep(db, self.now_ms)
    }
}

/// Drops lines past their days and claims past their hour.
pub fn sweep(db: &Connection, now_ms: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM chat_lines WHERE at < ?1",
        [now_ms - CHAT_KEPT_SECONDS * 1000],
    )?;
    db.execute("DELETE FROM chat_claims WHERE at < ?1", [now_ms - CLAIM_MS])?;
    Ok(())
}

fn channel(id: u64) -> ApiResult<i64> {
    i64::try_from(id)
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| ApiError::invalid("That isn't a channel."))
}

/// The uids of `identity`, TeamSpeak 6's first, if the caller has it linked.
fn linked(db: &Connection, user: i64, identity: &str) -> ApiResult<Vec<String>> {
    let found: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT uid, uid6 FROM identities WHERE user_id = ?1 AND (uid = ?2 OR uid6 = ?2)",
            params![user, identity.trim()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (uid, uid6) =
        found.ok_or_else(|| ApiError::absent("That identity isn't linked to your account."))?;
    Ok([uid6, Some(uid)].into_iter().flatten().collect())
}

/// Counts a call against `bucket`, refused if any `(most, seconds)` rule is used up.
fn limit(db: &Connection, bucket: &str, now: i64, rules: &[(i64, i64)]) -> ApiResult<()> {
    for &(most, window) in rules {
        if hits(db, bucket, now, window)? >= most {
            return Err(ApiError::slow_down(
                "Too many chat requests at once. Wait a moment.",
            ));
        }
    }
    hit(db, bucket, now)?;
    Ok(())
}

fn check(req: &SaveChatLines) -> ApiResult<()> {
    if req.lines.is_empty() || req.lines.len() > CHAT_SAVE_LINES {
        return Err(ApiError::invalid(format!(
            "Send 1 to {CHAT_SAVE_LINES} lines at a time."
        )));
    }
    let fits = |s: &str| s.chars().count() <= FIELD_CHARS && !s.chars().any(char::is_control);
    for line in &req.lines {
        if line.key.is_empty() || !fits(&line.key) {
            return Err(ApiError::invalid(format!(
                "A line's key is 1 to {FIELD_CHARS} characters."
            )));
        }
        if !fits(&line.uid)
            || !fits(&line.name)
            || (line.uid.trim().is_empty() && line.name.trim().is_empty())
        {
            return Err(ApiError::invalid(format!(
                "A line needs its writer's uid or name, each at most {FIELD_CHARS} characters."
            )));
        }
        if line.text.trim().is_empty()
            || line.text.len() > CHAT_LINE_BYTES
            || line.text.contains('\0')
        {
            return Err(ApiError::invalid(format!(
                "A line is 1 to {CHAT_LINE_BYTES} bytes."
            )));
        }
    }
    Ok(())
}
