//! The time of day the app shows and counts from. A scene stops it, so its picture doesn't change
//! with the hour it is taken at.

use std::cell::Cell;

use chrono::{DateTime, Local, TimeZone};

thread_local! {
    static HELD: Cell<Option<DateTime<Local>>> = const { Cell::new(None) };
}

/// Now, or the moment the clock stands at.
pub fn now() -> DateTime<Local> {
    HELD.get().unwrap_or_else(Local::now)
}

/// The same in Unix seconds.
pub fn timestamp() -> i64 {
    now().timestamp()
}

/// Stops the clock, for this thread and from here on, at the evening the scenes play on.
pub fn hold() {
    HELD.set(Local.with_ymd_and_hms(2026, 12, 8, 21, 40, 0).earliest());
}
