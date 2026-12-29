//! Conversations for the previews.

use chrono::NaiveDate;

use super::records::Kept;
use super::{Entry, Kind, Scope};

/// A short conversation that shows what a layout looks like, for setup and Settings.
pub fn demo() -> Vec<Entry> {
    let mara = || Scope::Private("mara".into());
    let line = |id, scope, own, from: &str, place: &str, text: &str, time: &str| Entry {
        id,
        scope,
        kind: Kind::Message,
        own,
        from: from.to_owned(),
        who: String::new(),
        place: place.to_owned(),
        room: 0,
        text: text.to_owned(),
        time: time.to_owned(),
        day: NaiveDate::default(),
        at: 0,
        mention: false,
        kept: Kept::No,
    };
    vec![
        line(
            0,
            Scope::Server,
            false,
            "Lukas",
            "",
            "Server restarts at 4 for the update",
            "20:58",
        ),
        line(
            1,
            Scope::Channel,
            false,
            "Theo",
            "Lobby",
            "back, had to restart my router",
            "21:04",
        ),
        line(
            2,
            Scope::Channel,
            false,
            "Mara",
            "Lobby",
            "we start the raid at half past",
            "21:05",
        ),
        line(
            3,
            mara(),
            false,
            "Mara",
            "Mara",
            "psst, can you bring the spare key?",
            "21:06",
        ),
        line(4, mara(), true, "Jan", "Mara", "yes, got it", "21:06"),
        line(
            5,
            Scope::Channel,
            false,
            "Theo",
            "Lobby",
            "can someone share the boss notes?",
            "21:07",
        ),
    ]
}
