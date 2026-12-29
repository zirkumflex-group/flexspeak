//! When usage data goes to the server, and what each answer means. Nothing here touches the
//! network: [`Sending::next`] says what to ask, and `recap_app` asks it.

use std::time::{Duration, Instant};

use flexspeak_api::usage::{
    AgreeUsage, Day, ReportUsage, TERMS, UsageAgreement, UsageReported, Verdict,
};

use super::Recap;
use crate::backend_api::{OFFLINE, Problem, problem};

/// How often there may be a day to send. Looking costs no request.
const LOOK_EVERY: Duration = Duration::from_secs(30 * 60);
/// How soon a request that didn't get through is tried again; it doubles up to
/// [`LONGEST_WAIT`].
const RETRY: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(3600);
/// How long launch gets to find out whose session it has, before it is asked again.
const WHO_AM_I: Duration = Duration::from_secs(60);
/// How soon a backend from before usage data is asked again.
const NOT_OFFERED: Duration = Duration::from_secs(6 * 3600);

/// Something to ask of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Whose session this is: launch couldn't find out.
    WhoAmI,
    Agree(AgreeUsage),
    Report(ReportUsage),
    /// Delete the account's usage data.
    Erase,
}

/// What the server said to it.
#[derive(Debug, Clone)]
pub enum Answer {
    Agreed(Result<UsageAgreement, Problem>),
    Reported(Vec<Day>, Result<UsageReported, Problem>),
    Erased(Result<(), Problem>),
}

/// Who is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signed {
    Out,
    /// There is a session, and the server hasn't said yet whose.
    In,
    As(i64),
}

#[derive(Debug, Default)]
pub struct Sending {
    /// Goes up when what is on its way has nothing to say any more.
    generation: u64,
    busy: bool,
    /// Nothing is asked before then.
    due: Option<Instant>,
    /// When to ask whose session it is, while nobody has said.
    who_due: Option<Instant>,
    failures: u32,
}

impl Sending {
    /// Starts over: another account, or another choice.
    pub fn restart(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }
}

impl Recap {
    pub fn generation(&self) -> u64 {
        self.sending.generation
    }

    /// What to ask of the server now, if anything. Called every second.
    pub fn next(&mut self, now: Instant, unix: i64, signed: Signed) -> Option<Effect> {
        if self.sending.busy || self.sending.due.is_some_and(|due| now < due) {
            return None;
        }
        let choice = self.choice.clone()?;
        let agreed = self.counting();
        if signed == Signed::Out || !(agreed || choice.erase) {
            return None;
        }
        // Never under another account's session: `account` has to have seen this one first.
        if signed != Signed::As(self.who) {
            let due = *self.sending.who_due.get_or_insert(now + WHO_AM_I);
            if signed == Signed::In && now >= due {
                self.sending.who_due = Some(now + LOOK_EVERY);
                return Some(Effect::WhoAmI);
            }
            return None;
        }
        self.sending.who_due = None;
        let effect = if choice.erase {
            Effect::Erase
        } else if let Some(key) = choice.key {
            self.sending.due = Some(now + LOOK_EVERY);
            // What was counted until now, or a day that just ended would go without its end.
            if !self.save() {
                return None;
            }
            let days = self.with_store("read", |store, who| {
                Ok((store.device()?, store.due(who, unix)?))
            });
            let (device, days) = days.filter(|(_, days)| !days.is_empty())?;
            Effect::Report(ReportUsage { key, device, days })
        } else {
            Effect::Agree(AgreeUsage { terms: TERMS })
        };
        self.sending.busy = true;
        Some(effect)
    }

    /// Takes the server's answer. True when it said that the session has ended.
    pub fn answered(&mut self, now: Instant, generation: u64, answer: Answer) -> bool {
        if generation != self.sending.generation {
            return false;
        }
        self.sending.busy = false;
        let answer = match answer {
            // A backend that doesn't know usage data has none to delete.
            Answer::Erased(Err(problem)) if problem.error == problem::NOT_FOUND => {
                Answer::Erased(Ok(()))
            }
            answer => answer,
        };
        let problem = match answer {
            Answer::Agreed(Ok(agreement)) => {
                if let Some(mut choice) = self.choice.clone() {
                    choice.key = Some(agreement.key);
                    self.choose(choice);
                }
                self.sending.due = None;
                self.sending.failures = 0;
                return false;
            }
            Answer::Reported(days, Ok(reported)) => {
                let refused = reported.days.iter().filter(|v| **v == Verdict::Refused);
                tracing::info!(
                    target: "flexspeak::recap",
                    days = days.len(),
                    refused = refused.count(),
                    "usage days sent"
                );
                let settled = self.with_store("written", |store, who| {
                    store.settle(who, &days, &reported.days)
                });
                // The next ones, if there were more than fit; unless none went away, or the
                // same days would go round and round.
                let moved = reported.days.iter().any(|v| *v != Verdict::Early);
                if settled.is_some() && moved {
                    self.sending.due = Some(now + RETRY);
                }
                self.sending.failures = 0;
                return false;
            }
            Answer::Erased(Ok(())) => {
                if let Some(mut choice) = self.choice.clone() {
                    choice.erase = false;
                    self.choose(choice);
                }
                self.sending.due = None;
                self.sending.failures = 0;
                return false;
            }
            Answer::Agreed(Err(problem))
            | Answer::Reported(_, Err(problem))
            | Answer::Erased(Err(problem)) => problem,
        };
        match problem.error.as_str() {
            problem::SIGNED_OUT => return true,
            problem::WITHDRAWN => {
                tracing::info!(target: "flexspeak::recap", "usage data was deleted from another computer");
                self.withdrawn();
            }
            // A backend from before usage data. What is counted waits here until it can take it.
            problem::NOT_FOUND => self.sending.due = Some(now + NOT_OFFERED),
            error => {
                if error == OFFLINE {
                    tracing::debug!(target: "flexspeak::recap", "usage data: the server doesn't answer");
                } else {
                    tracing::warn!(target: "flexspeak::recap", "Usage data: {}", problem.message);
                }
                let doubled = RETRY * 2u32.pow(self.sending.failures.min(6));
                self.sending.failures = self.sending.failures.saturating_add(1);
                self.sending.due = Some(now + doubled.min(LONGEST_WAIT));
            }
        }
        false
    }
}
