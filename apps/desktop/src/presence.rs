//! What one server is told about you besides whether you are muted: the name you go by there,
//! that you are away, and which audio devices you have. The server has to agree to the first
//! two. It can also be too busy or not answer, and all of it lasts through a connection that
//! drops and comes back.

use crate::command_flow::Ticket;
use crate::hub::Ends;
use std::time::{Duration, Instant};

/// How often to ask for your own name again after a reconnect, ten seconds apart. The server
/// drops a lost connection after about thirty.
const RENAMES: u8 = 5;

/// How long to wait before trying again when a command found no room among the others.
const NO_ROOM: Duration = Duration::from_secs(2);

/// Whether the server put a number behind the name we asked for, as it does while the
/// connection we just lost still holds it.
fn numbered(own: &str, wanted: &str) -> bool {
    own.strip_prefix(wanted)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// The name you go by.
pub struct Nickname {
    /// The one you connected with, or the last one the server agreed to.
    name: String,
    /// One you chose since, until the server has answered it.
    chosen: Option<String>,
    /// After a lost connection: when to ask for your own name again, and how often still.
    again: Option<(Instant, u8)>,
    /// What the server was asked and hasn't answered.
    pending: Option<(Ticket, String)>,
    /// When there may be room for the command again.
    room: Option<Instant>,
}

impl Nickname {
    pub fn new(name: String) -> Self {
        Self {
            name,
            chosen: None,
            again: None,
            pending: None,
            room: None,
        }
    }

    pub fn choose(&mut self, name: String) {
        self.chosen = Some(name);
    }

    /// There is a connection. One that comes after a `lost` one can have a number behind your
    /// name, as long as that one still holds it.
    pub fn connected(&mut self, lost: bool, now: Instant) {
        self.again = lost.then(|| (now + Duration::from_secs(1), RENAMES));
    }

    /// The server shows you as `own`. If that is your name with a number, `yours` says whether
    /// an earlier connection of yours holds the name, as after a crash. Then it is asked for
    /// again as after a lost one, and otherwise it is somebody else's.
    pub fn shown_as(&mut self, own: &str, yours: impl FnOnce(&str) -> bool, now: Instant) {
        let settled = self.again.is_none() && self.chosen.is_none();
        if settled && numbered(own, &self.name) && yours(&self.name) {
            self.connected(true, now);
        }
    }

    /// The connection dropped, and with it whatever the server was asked.
    pub fn lost(&mut self) {
        self.again = None;
        self.pending = None;
        self.room = None;
    }

    /// Whether it's time to look for a name to ask for.
    pub fn due(&self, now: Instant) -> bool {
        self.pending.is_none()
            && self.room.is_none_or(|at| now >= at)
            && (self.chosen.is_some() || self.again.is_some_and(|(at, _)| now >= at))
    }

    /// The name to ask for now, if any. The server shows you as `own`, and `taken` says whether
    /// somebody goes by a name.
    pub fn next(
        &mut self,
        own: &str,
        taken: impl FnOnce(&str) -> bool,
        now: Instant,
    ) -> Option<String> {
        if let Some(chosen) = self.chosen.take_if(|chosen| chosen.as_str() == own) {
            // It got through, and only the answer didn't.
            self.name = chosen;
        }
        if self.chosen.is_some() {
            return self.chosen.clone();
        }
        let (_, left) = self.again?;
        if left == 0 || !numbered(own, &self.name) {
            self.again = None;
            return None;
        }
        if taken(&self.name) {
            self.again = Some((now + Duration::from_secs(1), left));
            return None;
        }
        self.again = Some((now + Duration::from_secs(10), left - 1));
        Some(self.name.clone())
    }

    /// Notes the command that asks for `name`; without a ticket there was no room for it.
    pub fn asked(&mut self, name: String, ticket: Option<Ticket>, now: Instant) {
        self.room = ticket.is_none().then(|| now + NO_ROOM);
        self.pending = ticket.map(|ticket| (ticket, name));
    }

    pub fn waits_for(&self, ticket: Ticket) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == ticket)
    }

    /// Takes in the server's answer, and hands back a name you chose that you can't have.
    pub fn answered(&mut self, agreed: bool, flooded: bool) -> Option<String> {
        let (_, name) = self.pending.take()?;
        let chosen = self.chosen.as_ref() == Some(&name);
        if agreed {
            self.again = None;
            self.chosen.take_if(|_| chosen);
            self.name = name;
            return None;
        }
        // One that is only too busy is asked again, and a name that is yours already is still
        // held by the lost connection.
        if flooded || !chosen {
            return None;
        }
        self.chosen = None;
        Some(name)
    }

    /// The server didn't answer. A name you chose is asked for again.
    pub fn unanswered(&mut self) {
        self.pending = None;
    }
}

/// Whether you are away.
#[derive(Default)]
pub struct Away {
    /// Your message, which can be empty, or nothing while you are there.
    message: Option<String>,
    /// When to tell the server, while it may not know.
    due: Option<Instant>,
    pending: Option<Ticket>,
}

impl Away {
    pub fn set(&mut self, message: Option<String>, now: Instant) {
        self.message = message;
        self.due = Some(now);
    }

    /// There is a connection, made anew: it has to be told again.
    pub fn connected(&mut self, now: Instant) {
        if self.message.is_some() {
            self.due = Some(now);
        }
    }

    /// The connection dropped, and with it whatever the server was told and didn't confirm.
    pub fn lost(&mut self, now: Instant) {
        if self.pending.take().is_some() {
            self.due = Some(now);
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        self.pending.is_none() && self.due.is_some_and(|at| now >= at)
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Notes the command that tells the server; without a ticket there was no room for it.
    pub fn told(&mut self, ticket: Option<Ticket>, now: Instant) {
        self.due = ticket.is_none().then(|| now + NO_ROOM);
        self.pending = ticket;
    }

    pub fn waits_for(&self, ticket: Ticket) -> bool {
        self.pending == Some(ticket)
    }

    /// Takes in the server's answer. True if you wanted to be away and it won't have it: then
    /// you aren't, and it is told so, as the connection already took you for away.
    pub fn answered(&mut self, agreed: bool, flooded: bool, now: Instant) -> bool {
        self.pending = None;
        if flooded {
            self.due = Some(now);
        }
        // What you set since then is on its way.
        if agreed || self.due.is_some() {
            return false;
        }
        let refused = self.message.take().is_some();
        self.due = refused.then_some(now);
        refused
    }

    /// The server didn't answer, so it is told again.
    pub fn unanswered(&mut self, now: Instant) {
        self.pending = None;
        self.due = Some(now);
    }
}

/// Which audio devices you have. Others see who can't hear or can't be heard for want of them.
pub struct Hardware {
    ends: Ends,
    /// When to tell the server, while it may not know.
    due: Option<Instant>,
    pending: Option<Ticket>,
}

impl Hardware {
    /// The connection is made with these, which tells the server.
    pub fn new(ends: Ends) -> Self {
        Self {
            ends,
            due: None,
            pending: None,
        }
    }

    pub fn ends(&self) -> Ends {
        self.ends
    }

    pub fn set(&mut self, ends: Ends, now: Instant) {
        if self.ends != ends {
            self.ends = ends;
            self.due = Some(now);
        }
    }

    pub fn due(&self, now: Instant) -> bool {
        self.pending.is_none() && self.due.is_some_and(|at| now >= at)
    }

    /// Notes the command that tells the server; without a ticket there was no room for it.
    pub fn told(&mut self, ticket: Option<Ticket>, now: Instant) {
        self.due = ticket.is_none().then(|| now + NO_ROOM);
        self.pending = ticket;
    }

    pub fn waits_for(&self, ticket: Ticket) -> bool {
        self.pending == Some(ticket)
    }

    /// The server answered, or never did. It is told `again` if that, or being too busy, is why
    /// it may not know.
    pub fn answered(&mut self, again: bool, now: Instant) {
        self.pending = None;
        if again {
            self.due = Some(now);
        }
    }

    /// The connection dropped, and with it whatever the server was told and didn't confirm.
    pub fn lost(&mut self, now: Instant) {
        if self.pending.take().is_some() {
            self.due = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_flow::{Flow, Operation};

    /// Tickets as the queue hands them out.
    fn tickets() -> impl FnMut() -> Option<Ticket> {
        let mut flow = Flow::default();
        move || {
            let command = tsclientlib::messages::c2s::OutServerGroupListRequestMessage::new();
            flow.enqueue(command, Operation::Rename).ok()
        }
    }

    fn free(_: &str) -> bool {
        false
    }

    #[test]
    fn a_number_behind_the_name_is_the_servers_doing() {
        assert!(numbered("Alex1", "Alex"));
        assert!(numbered("Alex12", "Alex"));
        assert!(!numbered("Alex", "Alex"));
        // Another name, given by someone else, is left alone.
        assert!(!numbered("Alexa", "Alex"));
        assert!(!numbered("Sam1", "Alex"));
        assert!(!numbered("", "Alex"));
        assert!(!numbered("Alex 1", "Alex"));
    }

    #[test]
    fn a_name_you_choose_is_asked_for_once_and_a_refusal_is_told() {
        let mut ticket = tickets();
        let now = Instant::now();
        let mut name = Nickname::new("Ada".into());
        assert!(!name.due(now), "you go by it already");
        name.choose("Grace".into());
        assert!(name.due(now));
        assert_eq!(name.next("Ada", free, now).as_deref(), Some("Grace"));
        let asked = ticket();
        name.asked("Grace".into(), asked, now);
        assert!(!name.due(now) && name.waits_for(asked.unwrap()));
        // The server is too busy: it is asked again.
        assert_eq!(name.answered(false, true), None);
        assert_eq!(name.next("Ada", free, now).as_deref(), Some("Grace"));
        name.asked("Grace".into(), ticket(), now);
        // Somebody has it. You keep the old one, and it isn't tried again.
        assert_eq!(name.answered(false, false).as_deref(), Some("Grace"));
        assert!(!name.due(now + Duration::from_secs(60)));

        // Another one while the first is on its way: both are settled, the last one wins.
        name.choose("Grace".into());
        let first = name.next("Ada", free, now).unwrap();
        name.asked(first, ticket(), now);
        name.choose("Joan".into());
        assert_eq!(name.answered(false, false), None, "you moved on from it");
        assert_eq!(name.next("Ada", free, now).as_deref(), Some("Joan"));
        name.asked("Joan".into(), ticket(), now);
        assert_eq!(name.answered(true, false), None);
        assert!(!name.due(now));
    }

    #[test]
    fn a_name_you_choose_survives_a_full_queue_silence_and_a_dropped_connection() {
        let mut ticket = tickets();
        let now = Instant::now();
        let mut name = Nickname::new("Ada".into());
        name.choose("Grace".into());
        let asked = name.next("Ada", free, now).unwrap();
        name.asked(asked, None, now);
        assert!(!name.due(now), "not every tick while there is no room");
        let later = now + NO_ROOM;
        assert!(name.due(later));

        name.asked("Grace".into(), ticket(), later);
        name.unanswered();
        assert_eq!(name.next("Ada", free, later).as_deref(), Some("Grace"));
        // The answer got lost, not the name.
        assert_eq!(name.next("Grace", free, later), None);
        assert!(!name.due(later));

        name.choose("Joan".into());
        name.asked("Joan".into(), ticket(), later);
        name.lost();
        name.connected(true, later);
        assert_eq!(name.next("Grace", free, later).as_deref(), Some("Joan"));
    }

    #[test]
    fn after_a_reconnect_the_name_you_go_by_now_is_asked_for_again() {
        let mut ticket = tickets();
        let now = Instant::now();
        let mut name = Nickname::new("Ada".into());
        name.choose("Grace".into());
        name.asked("Grace".into(), ticket(), now);
        name.answered(true, false);
        name.lost();
        name.connected(true, now);
        assert!(!name.due(now), "the lost connection still has it");
        let mut at = now + Duration::from_secs(1);
        assert!(name.due(at));
        assert_eq!(name.next("Grace1", |_| true, at), None);
        at += Duration::from_secs(1);
        assert_eq!(name.next("Grace1", free, at).as_deref(), Some("Grace"));
        name.asked("Grace".into(), ticket(), at);
        // Refused, that is no news: it is tried a few times, ten seconds apart.
        assert_eq!(name.answered(false, false), None);
        let mut tries = 1;
        for _ in 0..20 {
            at += Duration::from_secs(10);
            if name.due(at)
                && let Some(wanted) = name.next("Grace1", free, at)
            {
                name.asked(wanted, ticket(), at);
                assert_eq!(name.answered(false, false), None);
                tries += 1;
            }
        }
        assert_eq!(tries, RENAMES);

        // Without a number behind it there is nothing to ask for.
        name.connected(true, at);
        at += Duration::from_secs(1);
        assert_eq!(name.next("Grace", free, at), None);
        assert!(!name.due(at + Duration::from_secs(60)));
    }

    /// The crashed connection comes into view a moment after you, as anybody else does.
    #[test]
    fn a_name_that_an_earlier_connection_of_yours_holds_is_asked_for_once_it_is_gone() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let mut name = Nickname::new("Ada".into());
        name.connected(false, now);
        name.shown_as("Ada", |_| panic!("nothing is wrong with it"), now);
        name.shown_as("Ada1", |_| false, now);
        assert!(!name.due(later), "somebody else is called that");
        name.shown_as("Ada1", |held| held == "Ada", now);
        assert!(name.due(later));
        assert_eq!(name.next("Ada1", |_| true, later), None);
        let gone = later + Duration::from_secs(1);
        name.shown_as("Ada1", |_| false, gone);
        assert_eq!(name.next("Ada1", free, gone).as_deref(), Some("Ada"));
    }

    #[test]
    fn being_away_is_told_again_after_a_drop_until_you_are_back() {
        let mut ticket = tickets();
        let now = Instant::now();
        let mut away = Away::default();
        away.connected(now);
        assert!(!away.due(now), "nothing to tell");
        away.set(Some("back at 8".into()), now);
        assert!(away.due(now));
        let told = ticket();
        away.told(told, now);
        assert!(!away.due(now) && away.waits_for(told.unwrap()));
        assert!(!away.answered(true, false, now));
        assert!(!away.due(now));
        away.lost(now);
        away.connected(now);
        assert!(away.due(now));
        assert_eq!(away.message(), Some("back at 8"));

        // Back while the connection is down: the next one, which starts out as the old one
        // was, hears of it.
        away.lost(now);
        away.set(None, now);
        away.connected(now);
        assert!(away.due(now) && away.message().is_none());
        away.told(ticket(), now);
        away.lost(now);
        away.connected(now);
        assert!(away.due(now), "the drop may have swallowed it");
        away.told(ticket(), now);
        away.answered(true, false, now);
        away.lost(now);
        away.connected(now);
        assert!(!away.due(now));
    }

    #[test]
    fn a_busy_server_is_told_again_and_one_that_refuses_leaves_you_there() {
        let mut ticket = tickets();
        let now = Instant::now();
        let mut away = Away::default();
        away.set(Some(String::new()), now);
        away.told(None, now);
        assert!(!away.due(now), "not every tick while there is no room");
        assert!(away.due(now + NO_ROOM));
        away.told(ticket(), now);
        assert!(!away.answered(false, true, now));
        assert!(away.due(now) && away.message().is_some());
        away.told(ticket(), now);
        away.unanswered(now);
        assert!(away.due(now));

        away.told(ticket(), now);
        assert!(away.answered(false, false, now), "that is worth a word");
        assert!(away.due(now) && away.message().is_none());
        // Told that you are there, it can say what it likes.
        away.told(ticket(), now);
        assert!(!away.answered(false, false, now));
        assert!(!away.due(now));
    }

    #[test]
    fn the_server_hears_of_a_device_that_goes_or_comes_until_it_knows() {
        let mut ticket = tickets();
        let now = Instant::now();
        let no_microphone = Ends {
            microphone: false,
            output: true,
        };
        let mut hardware = Hardware::new(no_microphone);
        hardware.set(no_microphone, now);
        assert!(!hardware.due(now), "the connection was made with that");
        hardware.set(Ends::default(), now);
        hardware.told(None, now);
        assert!(!hardware.due(now), "not every tick while there is no room");
        assert!(hardware.due(now + NO_ROOM));
        let told = ticket();
        hardware.told(told, now);
        assert!(!hardware.due(now) && hardware.waits_for(told.unwrap()));
        hardware.answered(true, now);
        assert!(hardware.due(now), "it was too busy");
        hardware.told(ticket(), now);
        hardware.lost(now);
        assert!(hardware.due(now), "the drop may have swallowed it");
        hardware.told(ticket(), now);
        // Pulled out while the last word on it is on its way.
        hardware.set(no_microphone, now);
        hardware.answered(false, now);
        assert!(hardware.due(now) && hardware.ends() == no_microphone);
        hardware.told(ticket(), now);
        hardware.answered(false, now);
        hardware.lost(now);
        assert!(!hardware.due(now), "it knows");
    }
}
