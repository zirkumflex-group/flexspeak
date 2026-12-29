//! The page with a collection server behind it: what each tap asks of the server
//! ([`Effect`]), and what each answer changes ([`Tracker::answer`]). Nothing here touches the
//! network or the disk, so tests feed in made-up answers; `app` runs the effects.

#[path = "online/answers.rs"]
mod answers;
#[path = "online/cans.rs"]
mod cans;
#[path = "online/signing_in.rs"]
mod signing_in;

use super::{Can, Gate, Notice, Ranking, Section, Tracker, api};
use api::{Problem, problem};

pub(super) use cans::Unanswered;

/// The app an identity offered at the last step comes from: Flexspeak's own, or one brought
/// over.
pub const OWN_SOURCE: &str = "Flexspeak";

#[allow(dead_code)] // The iPhone app has only its own.
pub const TEAMSPEAK_SOURCE: &str = "TeamSpeak";

/// Something for `app` to do: a call to the server, or keeping what one gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Keep this session for the next launch, or forget the kept one.
    Keep(Option<String>),
    /// Open this page in the system browser.
    Browse(String),
    /// Look up the identities on this computer and hand them to `Tracker::found`.
    FindIdentity,
    Me,
    LoginStart(String),
    LoginFinish {
        email: String,
        code: String,
    },
    LoginPasskey,
    /// Ask, after a short pause, whether the passkey page is done.
    Poll {
        ticket: String,
        generation: u64,
    },
    /// Link the identity with this uid: challenge, signature, link.
    Link(String),
    Unlink(String),
    Cans,
    /// The flavours there are, by the server's list.
    Flavours,
    Add(api::AddCan),
    Import(api::Import),
    Leaderboard(Ranking),
    Person(i64),
    Hide(bool),
    /// Take this username.
    Name(String),
    /// Delete the account and everything in it.
    DeleteAccount,
    /// End this session on the server; the app has forgotten it already.
    SignOut(String),
}

/// What the server answered to an [`Effect`].
#[derive(Debug, Clone)]
pub enum Answer {
    Me(Result<api::Me, Problem>),
    /// A code was sent to this address.
    LoginStarted(String, Result<(), Problem>),
    LoginFinished(Result<api::LoginFinished, Problem>),
    Ticket(Result<api::Ticket, Problem>),
    Polled(u64, Result<api::Polled, Problem>),
    /// How linking the identity with this uid went, or unlinking it.
    Linked(String, Result<api::Me, Problem>),
    Cans(Result<api::Cans, Problem>),
    Flavours(Result<api::tracker::Items, Problem>),
    Added(Result<api::Can, Problem>),
    Imported(Result<api::Imported, Problem>),
    Leaderboard(Ranking, Result<api::Leaderboard, Problem>),
    Person(i64, Result<api::Collection, Problem>),
    Hidden(bool, Result<api::Me, Problem>),
    Named(Result<api::Me, Problem>),
    Deleted(Result<(), Problem>),
}

/// A tap on one of the sign-in or account buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    SendCode(String),
    SendAgain,
    OtherAddress,
    CheckCode(String),
    /// Sign in with a passkey made before, from the Email step.
    PasskeySignIn,
    OpenPasskey,
    CancelPasskey,
    /// Open the Name step, to pick another username.
    Rename,
    SaveName(String),
    /// Leave the Name step without a change.
    KeepName,
    /// Link the identity at this place in the Identity step's list.
    Link(usize),
    Unlink(usize),
    LinkAll,
    /// Open the Identity step again, for an identity that came after signing in.
    Identities,
    /// Leave the Identity step for the page, linked or not.
    Enter,
    SignOut,
    /// Delete the account, once that was confirmed.
    DeleteAccount,
}

/// Someone's board, opened from the leaderboard. `cans` is `None` until it arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    pub user: i64,
    pub name: String,
    pub cans: Option<Vec<Can>>,
    pub problem: Option<String>,
}

/// The collection server this build talks to, fixed when it is built from
/// `FLEXSPEAK_BACKEND_URL` (`.cargo/config.toml` sets it; the environment overrides).
/// Empty keeps the page on this computer only.
pub fn built_in_server() -> Option<String> {
    let address = option_env!("FLEXSPEAK_BACKEND_URL").unwrap_or_default();
    server_address(address).unwrap_or_else(|problem| {
        tracing::warn!("FLEXSPEAK_BACKEND_URL {address:?} is not used: {problem}");
        None
    })
}

/// A collection server address, tidied: `None` when empty, which keeps the page on this
/// computer only.
pub fn server_address(typed: &str) -> Result<Option<String>, &'static str> {
    let address = typed.trim().trim_end_matches('/');
    if address.is_empty() {
        return Ok(None);
    }
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .ok_or("Start the address with https://")?;
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return Err("That isn't a web address.");
    }
    Ok(Some(address.to_owned()))
}

/// A fresh key for one new can, so sending it again after a lost answer can't add two.
fn can_key() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        // Without randomness the time still tells two taps apart.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        bytes = nanos.to_le_bytes();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How long a tap on the flavour of a can that got no answer means that can, in seconds. Later
/// it is another one.
const SAME_CAN: i64 = 60 * 60;

/// How far this computer's clock and the server's may be apart, in seconds.
const CLOCKS_APART: i64 = 2 * 60;

fn signed_out(problem: &Problem) -> bool {
    problem.error == problem::SIGNED_OUT
}

/// Whether the request may have been carried out all the same: its answer was lost, or the
/// server broke off.
fn no_answer(problem: &Problem) -> bool {
    problem.error == crate::backend_api::OFFLINE || problem.error == problem::SERVER
}

impl Tracker {
    /// Whether a collection server keeps the cans.
    pub fn online(&self) -> bool {
        self.server.is_some()
    }

    /// Whether the server has said what is in the collection.
    pub fn cans_known(&self) -> bool {
        self.cans_known
    }

    /// Whether what is in the collection is still to be heard from the server: it is on its way,
    /// or couldn't be fetched. Its figures aren't zero then, they are unknown.
    pub fn unread(&self) -> bool {
        self.online() && self.session.is_some() && !self.cans_known && self.cans.is_empty()
    }

    /// Switches to another server, or back to this computer only. Everything from the old one
    /// is dropped, the session with it; the page reads its collection again when it opens.
    pub fn set_server(&mut self, server: Option<String>) {
        if self.server == server {
            return;
        }
        self.leave();
        self.gate = None;
        self.session_read = false;
        self.cans.clear();
        self.db = None;
        self.key = None;
        self.load_error = None;
        self.local.clear();
        self.local_read = false;
        self.section = Section::Overview;
        self.server = server;
    }

    /// Forgets the session and everything it showed.
    fn leave(&mut self) {
        self.session = None;
        self.me = None;
        self.busy = false;
        self.naming = false;
        self.gate_problem = None;
        self.linking_all = false;
        self.identities_asked = false;
        self.deleting = false;
        self.delete_unanswered = false;
        self.account_problem = None;
        self.poll += 1;
        self.loading = false;
        self.adding = false;
        self.unanswered.clear();
        self.fresh = false;
        self.importing = false;
        self.people.clear();
        self.people_loading = false;
        self.people_problem = None;
        self.hiding_problem = None;
        self.visit = None;
        self.hidden = false;
        self.notice = None;
        self.selected = None;
        self.reveal = None;
        if self.online() {
            self.cans.clear();
            self.cans_known = false;
        }
        if matches!(self.section, Section::Leaderboard | Section::Person(_)) {
            self.section = Section::Overview;
        }
    }

    /// What opening the page asks of the server: with a session kept from before, who it
    /// belongs to and the collection; without one, signing in. `saved` is that session, read
    /// the first time only.
    pub fn connect(&mut self, saved: Option<String>) -> Vec<Effect> {
        if !self.online() {
            return Vec::new();
        }
        if !self.session_read {
            self.session_read = true;
            if self.session.is_none() {
                self.session = saved;
            }
        }
        if self.session.is_none() {
            if self.gate.is_none() {
                self.gate = Some(Gate::Email);
            }
            return Vec::new();
        }
        if self.off {
            return vec![Effect::Me];
        }
        self.loading = self.cans.is_empty();
        self.added_since = None;
        self.with_flavours(vec![Effect::Me, Effect::Cans])
    }

    /// These requests and the one for the flavours, unless this run has them.
    fn with_flavours(&self, mut effects: Vec<Effect>) -> Vec<Effect> {
        if !self.flavours_known {
            effects.push(Effect::Flavours);
        }
        effects
    }

    /// What launch asks of the server, with a session kept from before: the account and its
    /// cans, so the caffeine from them is known before the page is opened. Without a session
    /// nothing, and no sign-in step either: that waits for the page.
    pub fn warm(&mut self) -> Vec<Effect> {
        if !self.online() || self.session.is_none() || self.gate.is_some() {
            return Vec::new();
        }
        if self.off {
            return vec![Effect::Me];
        }
        self.warming = true;
        self.added_since = None;
        self.with_flavours(vec![Effect::Me, Effect::Cans])
    }

    /// A button on the sign-in steps or the account line.
    pub fn act(&mut self, action: Action) -> Vec<Effect> {
        if !self.online() {
            return Vec::new();
        }
        match action {
            Action::SendCode(email) => {
                let email = email.trim().to_owned();
                if self.busy || !email.contains('@') {
                    return Vec::new();
                }
                self.busy = true;
                self.gate_problem = None;
                vec![Effect::LoginStart(email)]
            }
            Action::SendAgain => match &self.gate {
                Some(Gate::Code { email, .. }) if !self.busy => {
                    self.busy = true;
                    self.gate_problem = None;
                    vec![Effect::LoginStart(email.clone())]
                }
                _ => Vec::new(),
            },
            Action::OtherAddress => {
                self.busy = false;
                self.gate_problem = None;
                self.gate = Some(Gate::Email);
                Vec::new()
            }
            Action::CheckCode(code) => match (&self.gate, super::whole_code(&code)) {
                (Some(Gate::Code { email, .. }), Some(code)) if !self.busy => {
                    self.busy = true;
                    self.gate_problem = None;
                    vec![Effect::LoginFinish {
                        email: email.clone(),
                        code,
                    }]
                }
                _ => Vec::new(),
            },
            Action::PasskeySignIn => {
                if self.busy {
                    return Vec::new();
                }
                self.busy = true;
                self.gate_problem = None;
                vec![Effect::LoginPasskey]
            }
            Action::OpenPasskey => match &self.gate {
                Some(Gate::Passkey { ticket, step, .. }) => {
                    let (ticket, step) = (ticket.clone(), *step);
                    self.wait_for_passkey(ticket, step)
                }
                _ => Vec::new(),
            },
            Action::CancelPasskey => {
                self.poll += 1;
                if let Some(Gate::Passkey { waiting, .. }) = &mut self.gate {
                    *waiting = false;
                }
                Vec::new()
            }
            Action::Rename => {
                if self.session.is_none() || self.me.is_none() || self.gate.is_some() {
                    return Vec::new();
                }
                self.gate = Some(Gate::Name { asked: true });
                self.gate_problem = None;
                Vec::new()
            }
            Action::SaveName(name) => {
                if self.busy || !matches!(self.gate, Some(Gate::Name { .. })) {
                    return Vec::new();
                }
                match api::username(&name) {
                    // The one it has already.
                    Ok(name)
                        if (self.me.as_ref())
                            .is_some_and(|me| !me.needs_name && me.name == name) =>
                    {
                        self.name_done();
                        Vec::new()
                    }
                    Ok(name) => {
                        self.busy = true;
                        self.gate_problem = None;
                        vec![Effect::Name(name.to_owned())]
                    }
                    Err(problem) => {
                        self.gate_problem = Some(problem);
                        Vec::new()
                    }
                }
            }
            Action::KeepName => {
                if !self.busy {
                    self.name_done();
                }
                Vec::new()
            }
            Action::Link(n) => self
                .start_linking(n)
                .map(Effect::Link)
                .into_iter()
                .collect(),
            Action::Unlink(n) => {
                let uid = self.start_linking(n);
                uid.map(Effect::Unlink).into_iter().collect()
            }
            Action::LinkAll => {
                if self.busy {
                    return Vec::new();
                }
                self.linking_all = true;
                self.refused.clear();
                self.gate_problem = None;
                self.link_next()
            }
            Action::Identities => {
                if self.session.is_none() || self.me.is_none() || self.gate.is_some() {
                    return Vec::new();
                }
                self.gate = Some(Gate::Identity(Vec::new()));
                self.gate_problem = None;
                self.identity_untouched = false;
                self.identities_asked = true;
                self.refresh_identities();
                vec![Effect::FindIdentity]
            }
            Action::Enter => {
                if matches!(self.gate, Some(Gate::Identity(_))) {
                    self.leave_identities();
                }
                Vec::new()
            }
            Action::SignOut => {
                let session = self.session.clone();
                self.leave();
                self.gate = Some(Gate::Email);
                let mut effects = vec![Effect::Keep(None)];
                effects.extend(session.map(Effect::SignOut));
                effects
            }
            Action::DeleteAccount => {
                if self.session.is_none() || self.deleting {
                    return Vec::new();
                }
                self.deleting = true;
                self.account_problem = None;
                vec![Effect::DeleteAccount]
            }
        }
    }

    /// Shows a part of the page, fetching what it needs from the server.
    pub fn show(&mut self, section: Section) -> Vec<Effect> {
        self.section = section;
        if self.session.is_none() {
            return Vec::new();
        }
        match section {
            Section::Leaderboard => {
                self.people_loading = true;
                self.people_problem = None;
                vec![Effect::Leaderboard(self.ranking)]
            }
            Section::Person(user) => {
                let name = self
                    .people
                    .iter()
                    .find(|person| person.user == user)
                    .map_or_else(String::new, |person| person.name.clone());
                self.visit = Some(Visit {
                    user,
                    name,
                    cans: None,
                    problem: None,
                });
                vec![Effect::Person(user)]
            }
            _ => Vec::new(),
        }
    }

    pub fn rank(&mut self, ranking: Ranking) -> Vec<Effect> {
        self.ranking = ranking;
        if self.session.is_none() {
            return Vec::new();
        }
        self.people_loading = true;
        self.people_problem = None;
        vec![Effect::Leaderboard(ranking)]
    }

    /// Share what you track, off or on. It shows at once, and goes back if the server refuses.
    pub fn hide(&mut self, hidden: bool) -> Vec<Effect> {
        if self.session.is_none() {
            return Vec::new();
        }
        self.hidden = hidden;
        self.people_problem = None;
        self.hiding_problem = None;
        vec![Effect::Hide(hidden)]
    }

    /// The account has the cans of this computer: what kept them back before is over.
    fn clear_failure(&mut self) {
        if matches!(self.notice, Some(Notice::Failed(_))) {
            self.notice = None;
        }
    }
}

#[cfg(test)]
#[path = "online/tests.rs"]
mod tests;
