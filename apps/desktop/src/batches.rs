//! What you ask the server to do with people: poke, move, kick or ban them, or change their
//! groups. People moved together share a command, otherwise each takes one of their own, but it is told as the one thing you asked
//! for: once every answer is in, one problem names whom it didn't work for, and why.

use tsclientlib::{CommandError, TsError};

use crate::alerts::Source;
use crate::client::{self, GONE, Moderation};
use crate::command_flow::Ticket;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Poke,
    Move,
    Moderate(Moderation),
    Groups,
}

impl Asked {
    fn source(self) -> Source {
        match self {
            Self::Poke => Source::Poke,
            Self::Move => Source::Move,
            Self::Moderate(_) => Source::Moderate,
            Self::Groups => Source::Groups,
        }
    }

    /// What couldn't be done with these people.
    fn failed(self, names: &[&str]) -> String {
        let who = named(names);
        let done = match self {
            Self::Poke => "poked",
            Self::Move => "moved",
            Self::Moderate(Moderation::KickChannel) => "kicked from the channel",
            Self::Moderate(Moderation::KickServer) => "kicked from the server",
            Self::Moderate(Moderation::Ban(_)) => "banned",
            Self::Groups if names.len() == 1 => {
                return format!("{who}'s groups couldn't be changed");
            }
            Self::Groups => return format!("The groups of {who} couldn't be changed"),
        };
        format!("{who} couldn't be {done}")
    }

    /// Whether the server turned it down only because it is so already, as when one of those
    /// moved together was in the channel before the others.
    fn already_so(self, error: TsError) -> bool {
        match self {
            Self::Move => error == TsError::ChannelAlreadyIn,
            Self::Groups => matches!(
                error,
                TsError::PermissionDuplicateEntry
                    | TsError::PermissionEmptyResult
                    | TsError::DatabaseDuplicateEntry
                    | TsError::DatabaseEmptyResult
            ),
            Self::Poke | Self::Moderate(_) => false,
        }
    }
}

/// Names as a sentence has them, all of up to three and two of more: "Theo and Mara", "Theo,
/// Mara and 3 more".
pub fn named(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        [first, second, more @ ..] => format!("{first}, {second} and {} more", more.len()),
    }
}

struct Person {
    name: String,
    /// Why it didn't work for them: the first reason, if several of their commands failed.
    failed: Option<&'static str>,
}

/// One thing asked for one or several people.
pub struct Batch {
    asked: Asked,
    people: Vec<Person>,
    /// The commands not answered yet, and whom of `people` each is about.
    waiting: Vec<(Ticket, usize)>,
    denied: bool,
    flooded: bool,
}

impl Batch {
    pub fn new(asked: Asked) -> Self {
        Self {
            asked,
            people: Vec::new(),
            waiting: Vec::new(),
            denied: false,
            flooded: false,
        }
    }

    /// Adds somebody it is for, and gives their number here. With nothing to send for them, it
    /// has worked for them already.
    pub fn person(&mut self, name: &str) -> usize {
        self.people.push(Person {
            name: name.chars().filter(|c| !c.is_control()).take(64).collect(),
            failed: None,
        });
        self.people.len() - 1
    }

    /// Takes in what became of queuing a command for this person.
    pub fn queued(&mut self, person: usize, queued: anyhow::Result<Ticket>) {
        match queued {
            Ok(ticket) => self.waiting.push((ticket, person)),
            Err(_) => self.fail(person, client::TOO_MANY),
        }
    }

    /// The same for one command that is for everybody added so far.
    pub fn queued_together(&mut self, queued: anyhow::Result<Ticket>) {
        match queued {
            Ok(ticket) => {
                let everybody = 0..self.people.len();
                self.waiting
                    .extend(everybody.map(|person| (ticket, person)));
            }
            Err(_) => (0..self.people.len()).for_each(|person| self.fail(person, client::TOO_MANY)),
        }
    }

    fn fail(&mut self, person: usize, why: &'static str) {
        self.people[person].failed.get_or_insert(why);
    }

    /// How it went, once no answer is missing. `wait` is how many more seconds the server wants
    /// to be asked for less.
    fn outcome(self, wait: u64) -> Outcome {
        let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
        for person in &self.people {
            let Some(why) = person.failed else {
                continue;
            };
            match reasons.iter_mut().find(|(known, _)| *known == why) {
                Some((_, names)) => names.push(&person.name),
                None => reasons.push((why, vec![&person.name])),
            }
        }
        let mut sentences: Vec<String> = (reasons.iter())
            .map(|(why, names)| format!("{}: {why}.", self.asked.failed(names)))
            .collect();
        // Everybody it was for left before it went out, and their names with them.
        if self.people.is_empty() {
            sentences.push(client::sentence(GONE));
        }
        if self.flooded && wait > 0 {
            sentences.push(format!("Try again in about {wait} seconds."));
        }
        Outcome {
            source: self.asked.source(),
            problem: (!sentences.is_empty()).then(|| sentences.join(" ")),
            denied: self.denied,
        }
    }
}

/// How something you asked for went, for everybody it was for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub source: Source,
    /// Whom it didn't work for and why; `None` if it worked for all of them.
    pub problem: Option<String>,
    /// Somebody was refused for want of a permission.
    pub denied: bool,
}

/// What has been asked for on one connection and not been answered in full.
pub struct Batches {
    /// The connection's number in the log.
    session: u64,
    open: Vec<Batch>,
}

impl Batches {
    pub fn new(session: u64) -> Self {
        Self {
            session,
            open: Vec::new(),
        }
    }

    /// Waits for the answers to this one, or says at once how it went if nothing was sent.
    pub fn add(&mut self, batch: Batch) -> Option<Outcome> {
        if batch.waiting.is_empty() {
            return Some(batch.outcome(0));
        }
        self.open.push(batch);
        None
    }

    /// Whether this command was sent for one of them.
    pub fn holds(&self, ticket: Ticket) -> bool {
        let waiting = self.open.iter().flat_map(|batch| &batch.waiting);
        waiting.into_iter().any(|(known, _)| *known == ticket)
    }

    /// Leaves out the batch this command was sent for: it is asked for in another way.
    pub fn forget(&mut self, ticket: Ticket) {
        (self.open).retain(|batch| batch.waiting.iter().all(|(known, _)| *known != ticket));
    }

    /// Takes in what the server answered to a command. The last answer to a batch says how all
    /// of it went. `wait` is as [`Batch::outcome`] has it.
    pub fn answered(
        &mut self,
        ticket: Ticket,
        result: &Result<(), CommandError>,
        wait: u64,
    ) -> Option<Outcome> {
        let session = self.session;
        self.settle(ticket, wait, |batch, person| {
            let refused = result.as_ref().err();
            if let Some(error) = refused.filter(|error| !batch.asked.already_so(error.error)) {
                client::log_refusal(session, batch.asked.source(), error);
                batch.denied |= client::denied(error);
                batch.flooded |= error.error == TsError::ClientIsFlooding;
                batch.fail(person, client::refusal(error));
            }
        })
    }

    /// The server left a command without an answer for too long.
    pub fn unanswered(&mut self, ticket: Ticket) -> Option<Outcome> {
        self.settle(ticket, 0, |batch, person| {
            batch.fail(person, client::NO_ANSWER);
        })
    }

    fn settle(
        &mut self,
        ticket: Ticket,
        wait: u64,
        note: impl Fn(&mut Batch, usize),
    ) -> Option<Outcome> {
        let about = |batch: &Batch| batch.waiting.iter().any(|(known, _)| *known == ticket);
        let index = self.open.iter().position(about)?;
        let batch = &mut self.open[index];
        // One command may have been for several of them.
        let (settled, waiting) = std::mem::take(&mut batch.waiting)
            .into_iter()
            .partition(|(known, _)| *known == ticket);
        batch.waiting = waiting;
        let settled: Vec<(Ticket, usize)> = settled;
        for (_, person) in settled {
            note(batch, person);
        }
        let done = batch.waiting.is_empty();
        done.then(|| self.open.remove(index).outcome(wait))
    }

    /// The connection is gone, and with it every answer still on its way: how the last thing
    /// asked for went, as far as anybody can say.
    pub fn lost(&mut self) -> Option<Outcome> {
        let mut last = self.open.pop()?;
        self.clear();
        for (_, person) in std::mem::take(&mut last.waiting) {
            last.fail(person, client::NO_ANSWER);
        }
        Some(last.outcome(0))
    }

    /// Lets go of whatever is still being answered.
    pub fn clear(&mut self) {
        self.open.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_flow::{Flow, Operation};
    use tsclientlib::messages::c2s;

    fn refused(error: TsError) -> Result<(), CommandError> {
        Err(CommandError {
            error,
            missing_permission: None,
        })
    }

    /// One command each for these people, and the tickets of those commands.
    fn sent(batches: &mut Batches, asked: Asked, names: &[&str]) -> Vec<Ticket> {
        // One scheduler for all of them, or two batches would have the same tickets.
        thread_local! {
            static FLOW: std::cell::RefCell<Flow> = std::cell::RefCell::default();
        }
        let mut batch = Batch::new(asked);
        let mut tickets = Vec::new();
        for name in names {
            let person = batch.person(name);
            let ticket = FLOW.with_borrow_mut(|flow| {
                flow.enqueue(
                    c2s::OutServerGroupListRequestMessage::new(),
                    Operation::Move,
                )
            });
            let ticket = ticket.unwrap();
            tickets.push(ticket);
            batch.queued(person, Ok(ticket));
        }
        assert_eq!(batches.add(batch), None, "the answers are still to come");
        tickets
    }

    fn problem(outcome: Option<Outcome>) -> String {
        outcome.unwrap().problem.unwrap()
    }

    #[test]
    fn whom_it_did_not_work_for_is_told_once_everybody_is_answered() {
        let mut batches = Batches::new(1);
        let asked = sent(&mut batches, Asked::Move, &["Theo", "Mara", "Jan"]);
        let denied = refused(TsError::PermissionsClientInsufficient);
        assert_eq!(batches.answered(asked[0], &denied, 0), None);
        assert_eq!(batches.answered(asked[1], &Ok(()), 0), None);
        let outcome = batches.answered(asked[2], &Ok(()), 0).unwrap();
        assert_eq!(
            outcome,
            Outcome {
                source: Source::Move,
                problem: Some("Theo couldn't be moved: you don't have permission.".into()),
                denied: true,
            }
        );
        assert!(!batches.holds(asked[0]) && batches.open.is_empty());
        // The answer to something else is nobody's here.
        assert_eq!(batches.answered(asked[0], &Ok(()), 0), None);
    }

    #[test]
    fn a_batch_that_worked_says_so_once() {
        let mut batches = Batches::new(1);
        let asked = sent(&mut batches, Asked::Poke, &["Theo", "Mara"]);
        assert_eq!(batches.answered(asked[1], &Ok(()), 0), None);
        let outcome = batches.answered(asked[0], &Ok(()), 0).unwrap();
        assert_eq!((outcome.problem, outcome.denied), (None, false));
        // Two going at once don't get in each other's way.
        let first = sent(&mut batches, Asked::Move, &["Theo", "Mara"]);
        let second = sent(&mut batches, Asked::Move, &["Jan"]);
        assert_eq!(
            batches.answered(first[0], &refused(TsError::ChannelMaxclientsReached), 0),
            None
        );
        assert_eq!(
            batches.answered(second[0], &Ok(()), 0).unwrap().problem,
            None
        );
        assert_eq!(
            problem(batches.answered(first[1], &Ok(()), 0)),
            "Theo couldn't be moved: the channel is full."
        );
    }

    #[test]
    fn one_command_for_several_people_answers_for_all_of_them() {
        let mut batches = Batches::new(1);
        let mut flow = Flow::default();
        let mut together = |batches: &mut Batches| {
            let command = c2s::OutServerGroupListRequestMessage::new();
            let ticket = flow.enqueue(command, Operation::Move).unwrap();
            let mut batch = Batch::new(Asked::Move);
            batch.person("Theo");
            batch.person("Mara");
            batch.queued_together(Ok(ticket));
            assert_eq!(batches.add(batch), None);
            ticket
        };
        let ticket = together(&mut batches);
        assert_eq!(batches.answered(ticket, &Ok(()), 0).unwrap().problem, None);
        let ticket = together(&mut batches);
        assert_eq!(
            problem(batches.unanswered(ticket)),
            "Theo and Mara couldn't be moved: the server didn't answer."
        );
        // Asked for one by one instead, nothing is told of it.
        let ticket = together(&mut batches);
        batches.forget(ticket);
        assert!(!batches.holds(ticket) && batches.open.is_empty());
        let mut batch = Batch::new(Asked::Move);
        batch.person("Theo");
        batch.queued_together(Err(anyhow::anyhow!("full")));
        assert_eq!(
            problem(batches.add(batch)),
            "Theo couldn't be moved: too many requests at once. Try again in a moment."
        );
    }

    #[test]
    fn people_with_the_same_reason_share_a_sentence() {
        let mut batches = Batches::new(1);
        let ban = Asked::Moderate(Moderation::Ban(None));
        let names = ["Theo", "Mara", "Jan", "Pia", "Ben", "Kim"];
        let asked = sent(&mut batches, ban, &names);
        for ticket in &asked[..5] {
            let gone = refused(TsError::ClientInvalidId);
            assert_eq!(batches.answered(*ticket, &gone, 0), None);
        }
        assert_eq!(
            problem(batches.unanswered(asked[5])),
            "Theo, Mara and 3 more couldn't be banned: they're no longer on the server. \
             Kim couldn't be banned: the server didn't answer."
        );
        let asked = sent(&mut batches, Asked::Groups, &["Theo", "Mara"]);
        let flooded = refused(TsError::ClientIsFlooding);
        assert_eq!(batches.answered(asked[0], &flooded, 10), None);
        assert_eq!(
            problem(batches.answered(asked[1], &flooded, 9)),
            "The groups of Theo and Mara couldn't be changed: the server asked Flexspeak to slow \
             down. Try again in about 9 seconds."
        );
    }

    #[test]
    fn someone_who_is_there_already_has_been_moved() {
        let mut batches = Batches::new(1);
        let there = refused(TsError::ChannelAlreadyIn);
        let asked = sent(&mut batches, Asked::Move, &["Theo"]);
        let outcome = batches.answered(asked[0], &there, 0).unwrap();
        assert_eq!(outcome.problem, None);
        // A group they already have, or no longer have, is the same.
        for error in [
            TsError::PermissionDuplicateEntry,
            TsError::PermissionEmptyResult,
        ] {
            let asked = sent(&mut batches, Asked::Groups, &["Theo"]);
            let outcome = batches.answered(asked[0], &refused(error), 0).unwrap();
            assert_eq!(outcome.problem, None);
        }
        // Kicked out of the channel they would be sent to, they stay where they are.
        let kick = Asked::Moderate(Moderation::KickChannel);
        let asked = sent(&mut batches, kick, &["Theo"]);
        assert_eq!(
            problem(batches.answered(asked[0], &there, 0)),
            "Theo couldn't be kicked from the channel: they're in the default channel already."
        );
    }

    #[test]
    fn nothing_to_send_is_settled_at_once() {
        let mut batches = Batches::new(1);
        let mut batch = Batch::new(Asked::Move);
        batch.person("Theo");
        assert_eq!(batches.add(batch).unwrap().problem, None);
        assert_eq!(
            problem(batches.add(Batch::new(Asked::Poke))),
            "They're no longer on the server."
        );
        let mut batch = Batch::new(Asked::Groups);
        let theo = batch.person("Theo");
        batch.queued(theo, Err(anyhow::anyhow!("full")));
        assert_eq!(
            problem(batches.add(batch)),
            "Theo's groups couldn't be changed: too many requests at once. Try again in a moment."
        );
    }

    #[test]
    fn names_are_listed_up_to_three() {
        assert_eq!(named(&[]), "");
        assert_eq!(named(&["Theo"]), "Theo");
        assert_eq!(named(&["Theo", "Mara"]), "Theo and Mara");
        assert_eq!(named(&["Theo", "Mara", "Jan"]), "Theo, Mara and Jan");
        assert_eq!(
            named(&["Theo", "Mara", "Jan", "Pia"]),
            "Theo, Mara and 2 more"
        );
    }

    #[test]
    fn a_drop_says_once_what_was_still_unanswered() {
        let mut batches = Batches::new(1);
        assert_eq!(batches.lost(), None);
        sent(&mut batches, Asked::Move, &["Theo"]);
        let asked = sent(&mut batches, Asked::Poke, &["Mara", "Jan"]);
        assert_eq!(batches.answered(asked[1], &Ok(()), 0), None);
        let lost = batches.lost().unwrap();
        assert_eq!(lost.source, Source::Poke);
        assert_eq!(
            lost.problem.as_deref(),
            Some("Mara couldn't be poked: the server didn't answer.")
        );
        assert_eq!(batches.lost(), None);
    }
}
