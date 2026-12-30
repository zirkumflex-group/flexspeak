//! How the page puts numbers, days and moments into words. A person's Stats page takes its dates
//! from here too.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};

/// A moment on the clock on this computer.
pub fn local(at: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(at, 0).earliest()
}

pub fn local_date(at: i64) -> Option<NaiveDate> {
    local(at).map(|time| time.date_naive())
}

/// A moment as the clock shows it, with the day when it isn't today's.
pub fn clock(at: i64, now: i64) -> String {
    let (Some(time), Some(today)) = (local(at), local(now)) else {
        return String::new();
    };
    let hour = time.format("%H:%M");
    match (time.date_naive() - today.date_naive()).num_days() {
        0 => hour.to_string(),
        1 => format!("{hour} tomorrow"),
        -1 => format!("{hour} yesterday"),
        _ => time.format("%H:%M on %A").to_string(),
    }
}

/// How long this many seconds are: "3 h 5 min", "40 min".
pub fn span(seconds: i64) -> String {
    let minutes = seconds.abs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// How far a moment is from now, in words: "in 3 h 5 min", "40 min ago", "now".
pub fn from_now(at: i64, now: i64) -> String {
    if (at - now).abs() < 60 {
        "now".to_owned()
    } else if at > now {
        format!("in {}", span(at - now))
    } else {
        format!("{} ago", span(now - at))
    }
}

/// When something was, as you'd say it today: "Today, 10:24", "12 Dec, 18:03".
pub fn moment(at: i64) -> String {
    let Some(time) = local(at) else {
        return String::new();
    };
    let day = day(time.date_naive(), crate::clock::now().date_naive());
    format!("{day}, {}", time.format("%H:%M"))
}

/// A day, as near as it is: "Today", "Yesterday", "12 Dec", "12 Dec 2025".
pub fn day(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => short_date(date, today),
    }
}

/// "12 Dec", with the year only when it isn't this one.
pub fn short_date(date: NaiveDate, today: NaiveDate) -> String {
    if date.year() == today.year() {
        date.format("%-d %b").to_string()
    } else {
        date.format("%-d %b %Y").to_string()
    }
}

/// From one day to another: "4 – 12 Dec", "28 Nov – 3 Dec".
pub fn date_range(from: NaiveDate, to: NaiveDate, today: NaiveDate) -> String {
    if from == to {
        short_date(from, today)
    } else if (from.year(), from.month()) == (to.year(), to.month()) && to.year() == today.year() {
        format!("{} – {}", from.day(), to.format("%-d %b"))
    } else {
        format!("{} – {}", short_date(from, today), short_date(to, today))
    }
}

pub fn days(n: u32) -> String {
    counted(n, "day", "days")
}

pub fn cans(n: u32) -> String {
    counted(n, "can", "cans")
}

/// A count with its noun: "1 day", "1,204 cans".
pub fn counted(n: u32, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        crate::monster::facts::thousands(n),
        if n == 1 { one } else { many }
    )
}

/// "1st", "2nd", "13th": where something comes in a row.
pub fn ordinal(n: usize) -> String {
    let ending = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{ending}")
}

/// Part of a whole, in as many digits as say something: "75%", "2.4%".
pub fn percent(part: u32, whole: u32) -> String {
    let share = part as f32 / whole.max(1) as f32 * 100.0;
    if share == 0.0 || share >= 9.95 {
        format!("{share:.0}%")
    } else {
        format!("{share:.1}%")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn a_range_of_days_says_each_month_and_year_once() {
        let today = date(2026, 12, 22);
        let range = |from, to| date_range(from, to, today);
        assert_eq!(range(date(2026, 12, 4), date(2026, 12, 12)), "4 – 12 Dec");
        assert_eq!(
            range(date(2026, 11, 28), date(2026, 12, 3)),
            "28 Nov – 3 Dec"
        );
        assert_eq!(range(date(2026, 12, 4), date(2026, 12, 4)), "4 Dec");
        assert_eq!(
            range(date(2025, 12, 4), date(2025, 12, 6)),
            "4 Dec 2025 – 6 Dec 2025"
        );
    }

    #[test]
    fn a_day_is_named_by_how_near_it_is() {
        let today = date(2026, 12, 22);
        assert_eq!(day(today, today), "Today");
        assert_eq!(day(date(2026, 12, 21), today), "Yesterday");
        assert_eq!(day(date(2026, 12, 1), today), "1 Dec");
        assert_eq!(day(date(2025, 12, 1), today), "1 Dec 2025");
        let now = Local::now().timestamp();
        assert!(moment(now).starts_with("Today, "));
        assert!(moment(now - 86400).starts_with("Yesterday, "));
    }

    #[test]
    fn a_share_keeps_a_decimal_only_while_it_is_small() {
        assert_eq!(percent(48, 64), "75%");
        assert_eq!(percent(2, 64), "3.1%");
        assert_eq!(percent(0, 64), "0%");
        assert_eq!(percent(0, 0), "0%");
        assert_eq!(percent(1, 1), "100%");
    }

    #[test]
    fn a_place_in_a_row_gets_its_ending() {
        let said = |n| ordinal(n);
        assert_eq!(
            [1, 2, 3, 4, 11, 12, 13, 21, 102, 111].map(said),
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "102nd", "111th"
            ]
        );
    }
}
