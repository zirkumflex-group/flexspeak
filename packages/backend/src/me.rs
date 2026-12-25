//! Sessions, and the signed-in account.

use axum::{extract::FromRequestParts, http::StatusCode, http::request::Parts};
use flexspeak_api::{LinkedIdentity, Me, UpdateMe, username};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    AppState, chat,
    error::{ApiError, ApiResult, Body},
    secret, settings, site, usage,
};
use axum::{Json, extract::State};

/// How long a session lasts without being used.
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;

/// The account a request's session belongs to. Using a session renews it. The app sends its
/// session as a header, the website as a cookie.
pub struct Caller {
    pub user: i64,
    session_hash: Vec<u8>,
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let token = parts
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .or_else(|| site::session(parts, state))
            .ok_or_else(ApiError::signed_out)?;
        let session_hash = secret::sha256(token.as_bytes());
        let now = state.now();
        let db = state.db();
        let user = db
            .query_row(
                "UPDATE sessions SET expires_at = ?1
                 WHERE token_hash = ?2 AND expires_at > ?3
                 RETURNING user_id",
                params![now + SESSION_SECONDS, session_hash, now],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(ApiError::signed_out)?;
        Ok(Self { user, session_hash })
    }
}

impl Caller {
    /// Fails if the session ended since the request began. A body can take as long as it likes
    /// to arrive, and by then the account may be gone and its number somebody else's.
    pub fn still_here(&self, db: &Connection) -> ApiResult<()> {
        let here = db
            .prepare_cached("SELECT 1 FROM sessions WHERE token_hash = ?1 AND user_id = ?2")?
            .exists(params![self.session_hash, self.user])?;
        here.then_some(()).ok_or_else(ApiError::signed_out)
    }
}

/// Starts a session for `user` and gives back its token, which is stored only as a hash.
pub fn new_session(conn: &Connection, user: i64, now: i64) -> rusqlite::Result<String> {
    let token = secret::token();
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?1, ?2, ?3)",
        params![
            secret::sha256(token.as_bytes()),
            user,
            now + SESSION_SECONDS
        ],
    )?;
    Ok(token)
}

pub fn load_me(conn: &Connection, user: i64) -> rusqlite::Result<Me> {
    let mut me = conn.query_row(
        "SELECT id, name, email, hidden, imported, named FROM users WHERE id = ?1",
        [user],
        |row| {
            Ok(Me {
                id: row.get(0)?,
                name: row.get(1)?,
                email: row.get(2)?,
                hidden: row.get(3)?,
                imported: row.get(4)?,
                needs_name: !row.get::<_, bool>(5)?,
                identities: Vec::new(),
            })
        },
    )?;
    let mut stmt = conn.prepare(
        "SELECT uid, source, linked_at FROM identities WHERE user_id = ?1 ORDER BY linked_at, uid",
    )?;
    me.identities = stmt
        .query_map([user], |row| {
            Ok(LinkedIdentity {
                uid: row.get(0)?,
                source: row.get(1)?,
                linked_at: row.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(me)
}

pub async fn get_me(State(state): State<AppState>, caller: Caller) -> ApiResult<Json<Me>> {
    Ok(Json(load_me(&state.db(), caller.user)?))
}

/// Whether another account than `user` has this username, in any capitals.
fn name_taken(conn: &Connection, user: i64, name: &str) -> rusqlite::Result<bool> {
    // Compared here, as SQLite's lower() only knows ASCII.
    let name = name.to_lowercase();
    let mut stmt = conn.prepare("SELECT name FROM users WHERE id <> ?1")?;
    let mut rows = stmt.query([user])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(0)?.to_lowercase() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn update_me(
    State(state): State<AppState>,
    caller: Caller,
    Body(update): Body<UpdateMe>,
) -> ApiResult<Json<Me>> {
    let name = match &update.name {
        Some(name) => Some(username(name).map_err(ApiError::invalid)?),
        None => None,
    };
    let db = state.db();
    if let Some(name) = name {
        if name_taken(&db, caller.user, name)? {
            return Err(ApiError::taken(
                "Someone else has that username. Try another.",
            ));
        }
        db.execute(
            "UPDATE users SET name = ?1, named = 1 WHERE id = ?2",
            params![name, caller.user],
        )?;
    }
    if let Some(hidden) = update.hidden {
        db.execute(
            "UPDATE users SET hidden = ?1 WHERE id = ?2",
            params![hidden, caller.user],
        )?;
    }
    Ok(Json(load_me(&db, caller.user)?))
}

/// Removes the account; its sessions, passkeys, identities, cans, settings, usage data and
/// tickets go with it, and so does what its identities said in saved channel chat.
pub async fn delete_me(State(state): State<AppState>, caller: Caller) -> ApiResult<StatusCode> {
    delete_account(&mut state.db(), caller.user)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes `user` and everything that belongs to it, including rate-limit rows keyed by its
/// address or id. Needs a connection with foreign keys on, as [`crate::db::open`] makes.
pub fn delete_account(conn: &mut Connection, user: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let email: String = tx.query_row("SELECT email FROM users WHERE id = ?1", [user], |row| {
        row.get(0)
    })?;
    tx.execute("DELETE FROM login_codes WHERE email = ?1", [&email])?;
    tx.execute(
        "DELETE FROM hits WHERE bucket = ?1",
        [format!("code-email:{email}")],
    )?;
    for bucket in [
        settings::saves_bucket(user),
        chat::read_bucket(user),
        chat::save_bucket(user),
        chat::file_bucket(user),
        usage::bucket(user),
        usage::read_bucket(user),
    ] {
        tx.execute("DELETE FROM hits WHERE bucket = ?1", [bucket])?;
    }
    // What its identities said in saved channel chat, by either uid, before the identities
    // go. Lines its app sent for others stay, no longer tied to it (ON DELETE SET NULL).
    let own = "SELECT uid FROM identities WHERE user_id = ?1
               UNION SELECT uid6 FROM identities WHERE user_id = ?1 AND uid6 IS NOT NULL";
    tx.execute(
        &format!("DELETE FROM chat_lines WHERE uid IN ({own})"),
        [user],
    )?;
    tx.execute(
        &format!("DELETE FROM chat_claims WHERE claimant IN ({own})"),
        [user],
    )?;
    tx.execute("DELETE FROM users WHERE id = ?1", [user])?;
    tx.commit()
}

pub async fn sign_out(State(state): State<AppState>, caller: Caller) -> ApiResult<StatusCode> {
    state.db().execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        [&caller.session_hash],
    )?;
    Ok(StatusCode::NO_CONTENT)
}
