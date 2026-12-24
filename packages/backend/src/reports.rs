//! Problem reports from the app: where it crashed and what failed. What one can hold is decided
//! in `flexspeak_api::report`.
//!
//! They come without a session, since a crash matters whether or not someone has an account and
//! nobody has to be told whose it was. So anyone can send one, and it is held to little: a few
//! runs an hour from one network address, a size, a number kept in all, and a time.

use axum::{extract::State, http::StatusCode};
use flexspeak_api::report::{KEPT_SECONDS, REPORT_RUNS, RUN_BYTES, SendReports, is_hex};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::{
    AppState, ClientIp,
    error::{ApiError, ApiResult, Body},
    hit, hits,
};

/// Runs taken from one network address in an hour. An app sends those since its last launch,
/// [`REPORT_RUNS`] at most.
pub const RUNS_PER_IP_HOUR: i64 = 30;
/// The most reports kept; the oldest go first.
pub const KEPT: i64 = 20_000;

/// What a network address is counted as: an IPv6 caller has a whole /64 to pick from.
fn network(ip: &str) -> String {
    match ip.parse() {
        Ok(std::net::IpAddr::V6(ip)) if ip.to_ipv4_mapped().is_none() => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{a:x}:{b:x}:{c:x}:{d:x}::/64")
        }
        _ => ip.to_owned(),
    }
}

pub async fn receive(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Body(req): Body<SendReports>,
) -> ApiResult<StatusCode> {
    let now = state.now();
    let mut db = state.db();
    let bucket = format!("reports-ip:{}", network(&ip.unwrap_or_default()));
    let runs = req.runs.len().clamp(1, REPORT_RUNS);
    if hits(&db, &bucket, now, 3600)? + runs as i64 > RUNS_PER_IP_HOUR {
        return Err(ApiError::slow_down(
            "Too many reports from here. Try again in an hour.",
        ));
    }
    for _ in 0..runs {
        hit(&db, &bucket, now)?;
    }
    if !is_hex(&req.device, 32)
        || req.runs.len() > REPORT_RUNS
        || !req.runs.iter().all(|run| run.valid())
    {
        return Err(ApiError::invalid("That isn't a problem report."));
    }
    let tx = db.transaction()?;
    for run in &req.runs {
        // Written out again from what was understood, so nothing else is kept.
        let data = serde_json::to_string(run).map_err(|_| ApiError::server())?;
        if data.len() > RUN_BYTES {
            // The others are none the worse for it.
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO reports (device, run, received_at, data)
             VALUES (?1, ?2, ?3, ?4)",
            params![req.device, run.id, now, data],
        )?;
    }
    tx.execute(
        "DELETE FROM reports WHERE id <= (SELECT MAX(id) FROM reports) - ?1",
        [KEPT],
    )?;
    tx.commit()?;
    Ok(StatusCode::NO_CONTENT)
}

/// The reports received since then, oldest first, as lines of JSON.
pub fn list(db: &Connection, since: i64) -> rusqlite::Result<Vec<String>> {
    db.prepare("SELECT received_at, device, data FROM reports WHERE received_at >= ?1 ORDER BY id")?
        .query_map([since], |row| {
            let data: String = row.get(2)?;
            let line = json!({
                "received_at": row.get::<_, i64>(0)?,
                "device": row.get::<_, String>(1)?,
                "run": serde_json::from_str::<Value>(&data).unwrap_or(Value::Null),
            });
            Ok(line.to_string())
        })?
        .collect()
}

pub fn sweep(db: &Connection, now: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM reports WHERE received_at <= ?1",
        [now - KEPT_SECONDS],
    )?;
    Ok(())
}
