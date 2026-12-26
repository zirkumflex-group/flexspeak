//! What can be added to each tracker: the list built in, with what the server's owner added or
//! corrected since (`flexspeak-backend items`). The apps ask for the whole of it.

use std::path::Path as FilePath;

use axum::{Json, extract::State};
use flexspeak_api::tracker::{Item, Items, Tracker, merge};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    AppState, Clock, db,
    error::{ApiError, ApiResult, Path},
    me::Caller,
};

pub async fn get(
    State(state): State<AppState>,
    _: Caller,
    Path(tracker): Path<String>,
) -> ApiResult<Json<Items>> {
    let Some(tracker) = Tracker::from_id(&tracker) else {
        return Err(ApiError::not_found("There's no such tracker."));
    };
    Ok(Json(Items {
        items: list(&state.db(), tracker)?,
    }))
}

/// Everything that can be added to this tracker, in the order the apps offer it.
pub fn list(conn: &Connection, tracker: Tracker) -> rusqlite::Result<Vec<Item>> {
    let mut stmt = conn
        .prepare("SELECT id, item FROM tracker_items WHERE tracker = ?1 ORDER BY added_at, id")?;
    let rows: Vec<(String, String)> = stmt
        .query_map([tracker.id()], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let added = rows.into_iter().filter_map(|(id, item)| {
        serde_json::from_str(&item)
            .inspect_err(|err| tracing::warn!("the item {id} can't be read: {err}"))
            .ok()
    });
    Ok(merge(tracker.built_in(), added))
}

/// Puts `item` on the list of the database in `dir`, in the place of the one with its id if there
/// is one. Safe while the server is running, which has it from then on.
pub fn put(dir: &FilePath, tracker: Tracker, item: &Item) -> Result<(), String> {
    let conn = db::existing(dir)?;
    let words = |err: rusqlite::Error| err.to_string();
    item.check_on(&list(&conn, tracker).map_err(words)?)?;
    let json = serde_json::to_string(item).map_err(|err| err.to_string())?;
    conn.execute(
        "INSERT INTO tracker_items (tracker, id, item, added_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (tracker, id) DO UPDATE SET item = excluded.item",
        params![tracker.id(), item.id, json, Clock::system().now()],
    )
    .map_err(words)?;
    Ok(())
}

/// Takes what was added or corrected under this id off the list again; one that is built in goes
/// back to how it was. Refused while someone has one that would be nothing any more.
pub fn remove(dir: &FilePath, tracker: Tracker, id: &str) -> Result<(), String> {
    let conn = db::existing(dir)?;
    let words = |err: rusqlite::Error| err.to_string();
    let built_in = tracker.built_in().iter().any(|item| item.id == id);
    let used: Option<i64> = match tracker {
        Tracker::Monster => conn
            .query_row(
                "SELECT 1 FROM cans WHERE flavour = ?1 LIMIT 1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(words)?,
    };
    if used.is_some() && !built_in {
        return Err(format!("somebody has added {id}, so it stays"));
    }
    let removed = conn
        .execute(
            "DELETE FROM tracker_items WHERE tracker = ?1 AND id = ?2",
            params![tracker.id(), id],
        )
        .map_err(words)?;
    match removed {
        0 if built_in => Err(format!("{id} is built in, and nothing on it was changed")),
        0 => Err(format!("there is no {id}")),
        _ => Ok(()),
    }
}
