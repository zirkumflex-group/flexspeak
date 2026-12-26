//! What every tracker is built from, whatever it keeps count of: what the days with an entry say
//! about a habit, and how much of a substance the entries leave in the body. Monster is the one
//! there is (`monster`). What can be added to one is a list the app and the backend share
//! (`flexspeak_api::tracker`).

// Named, so the iOS library, which takes this file in by path, finds them too.
#[path = "trackers/habit.rs"]
pub mod habit;
#[path = "trackers/level.rs"]
pub mod level;
