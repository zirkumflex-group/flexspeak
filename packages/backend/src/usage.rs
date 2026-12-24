//! Usage data: what the apps of those who said yes to it counted each day, for their recap. What
//! a day may hold is decided in `flexspeak_api::usage`; this keeps it.
//!
//! - Whose days they are comes from the session alone. Nothing in a report names an account.
//! - Nothing is kept without the account's agreement, and only under its key.
//! - A day is kept the first time a computer sends it and never changes, so a report sent
//!   again, by the app or by someone who recorded it, does nothing.
//! - A day has to be over everywhere, and has to add up.
//! - An account gets its own days back and nobody else's: they name the people it was with.
//!
//! What a day holds is never logged.

use axum::{Json, extract::State, http::StatusCode};
use flexspeak_api::usage::{
    AgreeUsage, DEVICES, FIRST_DAY, OLDEST_DAYS, REPORT_BYTES, REPORT_DAYS, ReportUsage, Usage,
    UsageAgreement, UsageDay, UsageReported, Verdict,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    AppState,
    error::{ApiError, ApiResult, Body},
    hit, hits,
    me::Caller,
    secret,
};

/// Reports and agreements one account may send in an hour. An app sends one a day, and a few
/// in a row after a long time offline.
pub const CALLS_PER_HOUR: i64 = 60;

/// The most a report can take.
pub const BYTES: usize = REPORT_BYTES;

/// The rate-limit bucket for an account's reports.
pub fn bucket(user: i64) -> String {
    format!("usage:{user}")
}

/// The one for reading them back.
pub fn read_bucket(user: i64) -> String {
    format!("usage-read:{user}")
}

fn limit(db: &Connection, bucket: String, now: i64) -> ApiResult<()> {
    if hits(db, &bucket, now, 3600)? >= CALLS_PER_HOUR {
        return Err(ApiError::slow_down(
            "Usage data was asked for or sent too often in the last hour. Try again later.",
        ));
    }
    hit(db, &bucket, now)?;
    Ok(())
}

fn agreement(db: &Connection, user: i64) -> rusqlite::Result<Option<UsageAgreement>> {
    db.query_row(
        "SELECT terms, agreed_at, key FROM usage_agreements WHERE user_id = ?1",
        [user],
        |row| {
            Ok(UsageAgreement {
                terms: row.get(0)?,
                agreed_at: row.get(1)?,
                key: row.get(2)?,
            })
        },
    )
    .optional()
}

/// Notes that the account agreed. A second computer gets the agreement there is; newer terms
/// replace older ones in it, with the time they were agreed to.
pub async fn agree(
    State(state): State<AppState>,
    caller: Caller,
    Body(req): Body<AgreeUsage>,
) -> ApiResult<Json<UsageAgreement>> {
    let now = state.now();
    let db = state.db();
    caller.still_here(&db)?;
    limit(&db, bucket(caller.user), now)?;
    if req.terms == 0 {
        return Err(ApiError::invalid("Terms are counted from 1."));
    }
    db.execute(
        "INSERT INTO usage_agreements (user_id, terms, agreed_at, key) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id) DO UPDATE
         SET terms = excluded.terms, agreed_at = excluded.agreed_at
         WHERE excluded.terms > terms",
        params![caller.user, req.terms, now, secret::token()],
    )?;
    agreement(&db, caller.user)?
        .map(Json)
        .ok_or_else(ApiError::server)
}

pub async fn report(
    State(state): State<AppState>,
    caller: Caller,
    Body(req): Body<ReportUsage>,
) -> ApiResult<Json<UsageReported>> {
    let now = state.now();
    let mut db = state.db();
    caller.still_here(&db)?;
    limit(&db, bucket(caller.user), now)?;
    let device = &req.device;
    if device.len() != 32
        || !device
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ApiError::invalid("A device is 32 lowercase hex digits."));
    }
    if req.days.len() > REPORT_DAYS {
        return Err(ApiError::invalid(format!(
            "A report holds at most {REPORT_DAYS} days."
        )));
    }
    let tx = db.transaction()?;
    if agreement(&tx, caller.user)?.is_none_or(|agreed| agreed.key != req.key) {
        return Err(ApiError::withdrawn());
    }
    let mut verdicts = Vec::with_capacity(req.days.len());
    for day in &req.days {
        verdicts.push(keep(&tx, caller.user, device, day, now)?);
    }
    tx.commit()?;
    let kept = verdicts.iter().filter(|v| **v == Verdict::Kept).count();
    let refused = verdicts.iter().filter(|v| **v == Verdict::Refused).count();
    if refused > 0 {
        tracing::warn!(
            "usage data of account {}: {kept} days kept, {refused} refused",
            caller.user
        );
    }
    Ok(Json(UsageReported { days: verdicts }))
}

fn keep(
    db: &Connection,
    user: i64,
    device: &str,
    counted: &UsageDay,
    now: i64,
) -> rusqlite::Result<Verdict> {
    let day = counted.day;
    if !day.over(now) {
        return Ok(Verdict::Early);
    }
    if day < FIRST_DAY || day.plus(OLDEST_DAYS).over(now) {
        return Ok(Verdict::Refused);
    }
    let known = db
        .prepare_cached("SELECT 1 FROM usage_days WHERE user_id = ?1 AND day = ?2 AND device = ?3")?
        .exists(params![user, day.to_string(), device])?;
    if known {
        return Ok(Verdict::Known);
    }
    let devices: i64 = db.query_row(
        "SELECT COUNT(*) FROM usage_days WHERE user_id = ?1 AND day = ?2",
        params![user, day.to_string()],
        |row| row.get(0),
    )?;
    if devices >= DEVICES as i64 {
        return Ok(Verdict::Refused);
    }
    let Ok(counted) = counted.check() else {
        return Ok(Verdict::Refused);
    };
    let text = serde_json::to_string(&counted)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    db.execute(
        "INSERT INTO usage_days (user_id, day, device, received_at, counted)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![user, day.to_string(), device, now, text],
    )?;
    Ok(Verdict::Kept)
}

/// Everything kept for the account, its computers' days joined.
pub async fn get(State(state): State<AppState>, caller: Caller) -> ApiResult<Json<Usage>> {
    let (agreement, rows) = read(&state, caller.user)?;
    // Years of days take a while to put together, and nobody else waits for the database then.
    let mut days: Vec<UsageDay> = Vec::new();
    for row in rows {
        let Ok(counted) = serde_json::from_str::<UsageDay>(&row) else {
            tracing::error!("a stored usage day of account {} is damaged", caller.user);
            continue;
        };
        match days.pop_if(|last| last.day == counted.day) {
            Some(last) => days.push(last.joined(counted)),
            None => days.push(counted),
        }
    }
    Ok(Json(Usage { agreement, days }))
}

/// What there is of an account, its days as they are stored. The computer that sent a day last
/// comes last, and has the last word on what someone is called.
fn read(state: &AppState, user: i64) -> ApiResult<(Option<UsageAgreement>, Vec<String>)> {
    let db = state.db();
    limit(&db, read_bucket(user), state.now())?;
    let rows = db
        .prepare(
            "SELECT counted FROM usage_days WHERE user_id = ?1 ORDER BY day, received_at, device",
        )?
        .query_map([user], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok((agreement(&db, user)?, rows))
}

/// Deletes the account's usage data and ends its agreement, which stops its other computers.
pub async fn delete(State(state): State<AppState>, caller: Caller) -> ApiResult<StatusCode> {
    let mut db = state.db();
    let tx = db.transaction()?;
    tx.execute("DELETE FROM usage_days WHERE user_id = ?1", [caller.user])?;
    tx.execute(
        "DELETE FROM usage_agreements WHERE user_id = ?1",
        [caller.user],
    )?;
    tx.commit()?;
    Ok(StatusCode::NO_CONTENT)
}
