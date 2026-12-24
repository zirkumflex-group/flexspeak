//! Problem reports: what went wrong in one run of the app, so it can be fixed.
//!
//! A report says where in the code something happened, what the system called it and how the
//! app and the computer were doing. It never carries a problem's own words, since those name
//! people, servers and devices, and it isn't tied to an account: the call that sends it takes
//! no session. The app sends them at the next launch, to whoever said yes to it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::usage::Day;

/// The most runs one [`SendReports`] carries.
pub const REPORT_RUNS: usize = 10;
/// The most bytes one call can have.
pub const REPORT_BYTES: usize = 256 * 1024;
/// The most bytes the backend keeps of one run, as JSON. A longer one is left out.
pub const RUN_BYTES: usize = 32 * 1024;
/// The most entries in any list of a [`Run`].
pub const LIST: usize = 60;
/// The longest text in a [`Run`], in characters.
pub const TEXT: usize = 240;
/// How long a report is kept, in seconds.
pub const KEPT_SECONDS: i64 = 90 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReports {
    /// Made up by the app for this, 32 lowercase hex digits: reports from one computer can be
    /// told apart from those of others, and nothing more. The usage data's is another one.
    pub device: String,
    /// At most [`REPORT_RUNS`].
    pub runs: Vec<Run>,
}

/// One run of the app in which something went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// 16 lowercase hex digits, the same whenever this run is sent again.
    pub id: String,
    pub day: Day,
    pub version: String,
    pub build: String,
    pub os: String,
    pub arch: String,
    pub cpu: String,
    pub cores: u32,
    pub memory_mb: u64,
    /// How long it ran.
    pub minutes: u64,
    pub end: End,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash: Option<Crash>,
    /// Where in the code the last lines of the log came from, the latest last, if the run
    /// didn't end by itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trail: Vec<Step>,
    /// The last figures of the app's memory, by name, such as `commit_mb`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub memory: BTreeMap<String, u64>,
    /// How many streams were watched and shared then.
    pub watches: u32,
    pub shares: u32,
    /// Problems the app showed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Trouble>,
    /// Warnings and errors in the log, by where in the code they came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// Closed as it should be.
    Quit,
    Crashed,
    /// Its log just stops: ended from outside, or the computer went off.
    Vanished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crash {
    /// `panic`, or the exception's code, such as `0xc0000005`.
    pub code: String,
    pub thread: String,
    /// The source line of a panic, or the module of a native crash and how far into it.
    pub place: String,
    /// What a panic said, without anything in it that could be a name, a path or an address.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// Innermost first, each as `module+0xoffset`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// How long before the end.
    pub seconds: u64,
    /// Such as `client.rs:2064`.
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    /// The kind of problem by its name in the code, such as `StreamWatch`.
    pub what: String,
    /// What the system or the TeamSpeak server called it, such as `os error 5`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codes: Vec<String>,
    pub times: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub at: String,
    pub error: bool,
    pub times: u32,
}

/// Whether this is `count` lowercase hex digits.
pub fn is_hex(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Run {
    /// Whether it is what an app sends: ids that are ids, and no text or list longer than it can
    /// be. All of them that long at once is more than [`RUN_BYTES`].
    pub fn valid(&self) -> bool {
        let short =
            |text: &String| text.chars().count() <= TEXT && !text.chars().any(|c| c.is_control());
        let texts = [&self.version, &self.build, &self.os, &self.arch, &self.cpu];
        let crash = self.crash.as_ref().is_none_or(|crash| {
            [&crash.code, &crash.thread, &crash.place, &crash.message]
                .into_iter()
                .all(short)
                && crash.stack.len() <= LIST
                && crash.stack.iter().all(short)
        });
        is_hex(&self.id, 16)
            && texts.into_iter().all(short)
            && crash
            && self.trail.len() <= LIST
            && self.trail.iter().all(|step| short(&step.at))
            && self.memory.len() <= LIST
            && self.memory.keys().all(short)
            && self.problems.len() <= LIST
            && (self.problems.iter())
                .all(|p| short(&p.what) && p.codes.len() <= LIST && p.codes.iter().all(short))
            && self.warnings.len() <= LIST
            && self.warnings.iter().all(|warning| short(&warning.at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn run() -> Run {
        Run {
            id: "0123456789abcdef".into(),
            day: "2026-12-24".parse().unwrap(),
            version: "0.1.0".into(),
            build: "178".into(),
            os: "Windows 11".into(),
            arch: "x86_64".into(),
            cpu: "Ryzen".into(),
            cores: 16,
            memory_mb: 32_000,
            minutes: 90,
            end: End::Quit,
            crash: None,
            trail: vec![],
            memory: BTreeMap::new(),
            watches: 0,
            shares: 1,
            problems: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn a_run_that_is_too_much_isnt_valid() {
        assert!(run().valid());
        let wrong: [fn(&mut Run); 6] = [
            |run| run.id = "0123456789ABCDEF".into(),
            |run| run.os = "x".repeat(TEXT + 1),
            |run| run.cpu = "two\nlines".into(),
            |run| {
                run.crash = Some(Crash {
                    code: "panic".into(),
                    thread: "main".into(),
                    place: "main.rs:1".into(),
                    message: "x".repeat(TEXT + 1),
                    stack: vec![],
                });
            },
            |run| {
                run.warnings = vec![
                    Warning {
                        at: "a.rs:1".into(),
                        error: false,
                        times: 1
                    };
                    LIST + 1
                ];
            },
            |run| {
                run.memory.insert("x".repeat(TEXT + 1), 1);
            },
        ];
        for change in wrong {
            let mut run = run();
            change(&mut run);
            assert!(!run.valid(), "{run:?}");
        }
    }
}
