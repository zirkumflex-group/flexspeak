//! The page with a collection server behind it: what each tap asks of the server
//! ([`Effect`]), and what each answer changes ([`Tracker::answer`]). Nothing here touches the
//! network or the disk, so tests feed in made-up answers; `main` runs the effects.

use std::collections::HashSet;

use super::{
    Can, FoundIdentity, Gate, Notice, PasskeyStep, Person, Ranking, Section, Tracker, api,
    flavours, list,
};
use api::{Problem, problem};

/// The app an identity offered at the last step comes from: Flexspeak's own, or one brought
/// over.
pub const OWN_SOURCE: &str = "Flexspeak";
#[allow(dead_code)] // The iPhone app has only its own.
pub const TEAMSPEAK_SOURCE: &str = "TeamSpeak";

/// Something for `main` to do: a call to the server, or keeping what one gave.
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

/// A can sent to the server that it hasn't answered for. It may have it all the same.
#[derive(Debug, Clone)]
pub(super) struct Unanswered {
    can: api::AddCan,
    /// When it was sent, the first time and the last, in Unix seconds.
    first: i64,
    last: i64,
    /// The number of the newest can before it, if the collection was known.
    newest: Option<i64>,
}

impl Unanswered {
    /// Whether this can from the server is the one that was sent.
    fn is(&self, can: &Can) -> bool {
        can.flavour == self.can.flavour
            && can.at >= self.first - CLOCKS_APART
            && self.newest.is_none_or(|newest| can.id > newest)
    }
}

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

    /// Settings sync heard from the server that the session has ended: the page asks to sign
    /// in again, as it does when its own requests hear it.
    pub fn session_ended(&mut self) -> Vec<Effect> {
        if !self.online() || self.session.is_none() {
            return Vec::new();
        }
        self.ended()
    }

    /// The session ended on the server: sign in again, unless it ended with the account.
    fn ended(&mut self) -> Vec<Effect> {
        if self.deleting {
            // Whether the account is gone or only the session, the answer to that tells.
            return Vec::new();
        }
        if self.delete_unanswered {
            return self.account_gone();
        }
        let had = self.session.is_some();
        self.leave();
        self.gate = Some(Gate::Email);
        if had {
            self.gate_problem = Some("Your session has ended. Sign in again.".into());
            vec![Effect::Keep(None)]
        } else {
            Vec::new()
        }
    }

    /// The account is deleted, and the session with it.
    fn account_gone(&mut self) -> Vec<Effect> {
        self.leave();
        self.gate = Some(Gate::Email);
        self.deleted = true;
        vec![Effect::Keep(None)]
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

    /// Past the Name step: on to the identities while signing in, or back to the account.
    fn name_done(&mut self) {
        let Some(Gate::Name { asked }) = self.gate else {
            return;
        };
        self.gate_problem = None;
        self.gate = (!asked).then(|| Gate::Identity(Vec::new()));
        self.refresh_identities();
    }

    /// Whether the Identity step has nothing left to link.
    fn all_linked(&self) -> bool {
        matches!(&self.gate, Some(Gate::Identity(found))
            if found.iter().all(|identity| identity.linked))
    }

    fn leave_identities(&mut self) {
        self.gate = None;
        self.busy = false;
        self.gate_problem = None;
        self.linking_all = false;
        self.identities_asked = false;
    }

    /// The uid of the identity at this place in the list, which is now being linked or unlinked.
    /// One at a time.
    fn start_linking(&mut self, n: usize) -> Option<String> {
        let Some(Gate::Identity(found)) = &self.gate else {
            return None;
        };
        let uid = found.get(n).filter(|_| !self.busy)?.uid.clone();
        self.busy = true;
        self.gate_problem = None;
        self.identity_untouched = false;
        self.linking.clone_from(&uid);
        Some(uid)
    }

    /// Links the next one not linked yet, while linking all. What the server said about one it
    /// refused stays to be read.
    fn link_next(&mut self) -> Vec<Effect> {
        let next = match &self.gate {
            Some(Gate::Identity(found)) if self.linking_all => found
                .iter()
                .position(|identity| !identity.linked && !self.refused.contains(&identity.uid)),
            _ => None,
        };
        self.linking_all = next.is_some();
        let problem = self.gate_problem.take();
        let effects = next.map_or_else(Vec::new, |n| self.act(Action::Link(n)));
        self.gate_problem = problem;
        effects
    }

    /// Notes that the server refused the identity on its way, and goes on with the others.
    fn link_refused(&mut self, problem: &str) -> Vec<Effect> {
        let name = match &self.gate {
            Some(Gate::Identity(found)) => found
                .iter()
                .find(|identity| identity.uid == self.linking)
                .map_or("", |identity| identity.name.as_str()),
            _ => "",
        };
        let refused = format!("{name}: {problem}");
        self.gate_problem = Some(match self.gate_problem.take() {
            Some(before) => format!("{before}\n{refused}"),
            None => refused,
        });
        self.refused.push(self.linking.clone());
        self.link_next()
    }

    fn wait_for_passkey(&mut self, ticket: String, step: PasskeyStep) -> Vec<Effect> {
        self.poll += 1;
        self.busy = false;
        self.gate_problem = None;
        self.gate = Some(Gate::Passkey {
            ticket: ticket.clone(),
            step,
            waiting: true,
        });
        let page = api::passkey_page(self.server.as_deref().unwrap_or_default(), &ticket);
        vec![
            Effect::Browse(page),
            Effect::Poll {
                ticket,
                generation: self.poll,
            },
        ]
    }

    /// Signed in: keep the session, name the account if it has no username yet, offer the
    /// identity, and fetch the collection, sending the cans kept on this computer first if they
    /// haven't been.
    fn signed_in(&mut self, session: String, me: api::Me) -> Vec<Effect> {
        self.poll += 1;
        self.busy = false;
        self.gate_problem = None;
        self.session = Some(session.clone());
        self.hidden = me.hidden;
        // The nickname is its username. The step only asks where that can't be one, or is
        // somebody else's.
        let name = if me.needs_name {
            api::username(&self.nickname).ok().map(str::to_owned)
        } else {
            None
        };
        self.busy = name.is_some();
        self.naming = name.is_some();
        self.gate = Some(if me.needs_name {
            Gate::Name { asked: false }
        } else {
            Gate::Identity(Vec::new())
        });
        self.me = Some(me);
        self.identity_untouched = true;
        self.identities_asked = false;
        self.linking_all = false;
        self.refresh_identities();
        self.cans.clear();
        self.cans_known = false;
        let mut effects = vec![Effect::Keep(Some(session))];
        effects.extend(name.map(Effect::Name));
        if self.found.is_empty() {
            effects.push(Effect::FindIdentity);
        }
        if self.off {
            return effects;
        }
        self.loading = true;
        effects = self.with_flavours(effects);
        effects.push(self.import().unwrap_or(Effect::Cans));
        effects
    }

    /// Sends the cans kept on this computer to an account that has none from a computer yet,
    /// unless they are on their way.
    fn import(&mut self) -> Option<Effect> {
        let wanted = !self.off && self.me.as_ref().is_some_and(|me| !me.imported);
        if !wanted || self.importing || self.local.is_empty() {
            return None;
        }
        self.importing = true;
        let cans = self.local.iter().map(|can| api::ImportedCan {
            flavour: can.flavour.clone(),
            at: can.at,
            rarity: can.rarity,
            seed: can.seed,
        });
        Some(Effect::Import(api::Import {
            cans: cans.collect(),
        }))
    }

    /// The identities on this computer, looked up for the Identity step, Flexspeak's own first.
    pub fn found(&mut self, identities: Vec<FoundIdentity>) {
        self.found = identities;
        self.refresh_identities();
    }

    /// The Identity step's list, each marked linked if the account has its uid. A step that
    /// came with a sign-in and finds everything linked already goes by itself: there is
    /// nothing to do on it. Opened from the account it has every linked one, also from other
    /// computers, so each can be unlinked.
    fn refresh_identities(&mut self) {
        let Some(Gate::Identity(found)) = &mut self.gate else {
            return;
        };
        *found = self.found.clone();
        let linked = self.me.as_ref().map_or(&[][..], |me| &me.identities[..]);
        for identity in found.iter_mut() {
            identity.linked = linked.iter().any(|link| link.uid == identity.uid);
        }
        let all_linked = !found.is_empty() && found.iter().all(|identity| identity.linked);
        if self.identity_untouched && all_linked {
            self.identity_untouched = false;
            self.leave_identities();
        } else if self.identities_asked {
            let elsewhere = linked
                .iter()
                .filter(|link| !self.found.iter().any(|identity| identity.uid == link.uid));
            found.extend(elsewhere.map(|link| {
                FoundIdentity {
                    source: [OWN_SOURCE, TEAMSPEAK_SOURCE]
                        .into_iter()
                        .find(|source| *source == link.source)
                        .unwrap_or_default(),
                    name: String::new(),
                    uid: link.uid.clone(),
                    linked: true,
                    here: false,
                }
            }));
        }
    }

    /// Records a can of this flavour on the server, tapped at `now` (Unix seconds). Taps wait
    /// while a card opens or another can is on its way, so a double tap adds one.
    pub fn add_online(&mut self, flavour: usize, now: i64) -> Vec<Effect> {
        let Some(flavour) = flavours().get(flavour) else {
            return Vec::new();
        };
        if self.session.is_none() || self.adding || self.loading || self.reveal.is_some() {
            return Vec::new();
        }
        self.adding = true;
        vec![Effect::Add(self.can_to_send(flavour.id, now))]
    }

    /// The can a tap on this flavour sends. After one that got no answer it is the same can
    /// again, under its old key, so a server that has it already doesn't count it twice. The
    /// last of `unanswered` is the one on its way.
    fn can_to_send(&mut self, flavour: &str, now: i64) -> api::AddCan {
        let earlier = |sent: &Unanswered| sent.can.flavour == flavour;
        let earlier = self.unanswered.iter().position(earlier);
        let sent = match earlier.map(|n| self.unanswered.remove(n)) {
            Some(sent) if now - sent.last < SAME_CAN => Unanswered { last: now, ..sent },
            _ => Unanswered {
                can: api::AddCan {
                    flavour: flavour.to_owned(),
                    key: can_key(),
                },
                first: now,
                last: now,
                newest: self
                    .cans_known
                    .then(|| self.cans.iter().map(|can| can.id).max().unwrap_or(0)),
            },
        };
        let can = sent.can.clone();
        self.unanswered.push(sent);
        can
    }

    /// Cans that got no answer and are in the collection were added after all. The newest gets
    /// its card opened, unless there is something else to see.
    fn find_unanswered(&mut self) {
        let on_its_way = self.adding.then(|| self.unanswered.pop()).flatten();
        let mut found = None;
        self.unanswered.retain(|sent| {
            let can = self.cans.iter().rev().find(|can| sent.is(can));
            found = can.map(Can::identity).or(found.take());
            can.is_none()
        });
        let free = on_its_way.is_none() && self.reveal.is_none();
        self.unanswered.extend(on_its_way);
        if let Some(identity) = found.filter(|_| free) {
            self.added(identity);
        }
    }

    /// This can was just added: it is the one shown, and its card is to be opened.
    fn added(&mut self, identity: String) {
        let can = self.cans.iter().find(|can| can.identity() == identity);
        self.notice = can.map(|can| Notice::Added(can.rarity));
        self.selected = Some(identity);
        self.fresh = true;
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

    /// Hide Me or Show Me. It shows at once, and goes back if the server refuses.
    pub fn hide(&mut self, hidden: bool) -> Vec<Effect> {
        if self.session.is_none() {
            return Vec::new();
        }
        self.hidden = hidden;
        self.people_problem = None;
        vec![Effect::Hide(hidden)]
    }

    /// What an answer changes, and what to ask next.
    pub fn answer(&mut self, answer: Answer) -> Vec<Effect> {
        if !self.online() {
            return Vec::new();
        }
        // A data answer with no session behind it is from one that has ended.
        let signed = self.session.is_some();
        match answer {
            Answer::LoginStarted(email, result) => {
                if !self.busy {
                    return Vec::new();
                }
                self.busy = false;
                match result {
                    Ok(()) => {
                        let resent = matches!(&self.gate, Some(Gate::Code { email: to, .. }) if *to == email);
                        self.gate = Some(Gate::Code {
                            email,
                            wrong: false,
                            tries_left: None,
                            resent,
                        });
                    }
                    Err(problem) => self.gate_problem = Some(problem.message),
                }
                Vec::new()
            }
            Answer::LoginFinished(result) => {
                if !self.busy {
                    return Vec::new();
                }
                self.busy = false;
                match result {
                    Ok(api::LoginFinished::Passkey {
                        ticket,
                        has_passkey,
                    }) => {
                        self.gate = Some(Gate::Passkey {
                            ticket,
                            step: if has_passkey {
                                PasskeyStep::Confirm
                            } else {
                                PasskeyStep::Create
                            },
                            waiting: false,
                        });
                        Vec::new()
                    }
                    Ok(api::LoginFinished::SignedIn { session, me }) => self.signed_in(session, me),
                    Err(problem) => {
                        if problem.error == problem::WRONG_CODE
                            && let Some(Gate::Code {
                                wrong, tries_left, ..
                            }) = &mut self.gate
                        {
                            *wrong = true;
                            *tries_left = problem.tries_left;
                        } else {
                            self.gate_problem = Some(problem.message);
                        }
                        Vec::new()
                    }
                }
            }
            Answer::Ticket(result) => {
                if !self.busy {
                    return Vec::new();
                }
                self.busy = false;
                match result {
                    Ok(ticket) => self.wait_for_passkey(ticket.ticket, PasskeyStep::SignIn),
                    Err(problem) => {
                        self.gate_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
            Answer::Polled(generation, result) => {
                let Some(Gate::Passkey {
                    ticket,
                    waiting: true,
                    ..
                }) = &self.gate
                else {
                    return Vec::new();
                };
                if generation != self.poll {
                    return Vec::new();
                }
                let ticket = ticket.clone();
                match result {
                    Ok(api::Polled::Pending) => vec![Effect::Poll { ticket, generation }],
                    Ok(api::Polled::Done { session, me }) => self.signed_in(session, me),
                    // A dropped connection or a restarting server: keep asking until Cancel.
                    Err(problem) if no_answer(&problem) => {
                        vec![Effect::Poll { ticket, generation }]
                    }
                    Err(problem) => {
                        // The ticket ran out: it leads nowhere now, so start again.
                        self.poll += 1;
                        self.gate = Some(Gate::Email);
                        self.gate_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
            Answer::Linked(uid, result) => {
                if !signed {
                    return Vec::new();
                }
                // Done may have been pressed meanwhile, and another one be on its way since. The
                // account has the identity then all the same; what went wrong isn't said any
                // more.
                let waiting = self.busy && self.linking == uid;
                if waiting {
                    self.busy = false;
                }
                let had = (self.me.as_ref())
                    .is_some_and(|me| me.identities.iter().any(|linked| linked.uid == uid));
                match result {
                    Ok(me) => {
                        let account = |me: &api::Me| me.id;
                        if self.me.as_ref().map(account) == Some(me.id) {
                            self.me = Some(me);
                        }
                        self.refresh_identities();
                        if !waiting {
                            return Vec::new();
                        }
                        let effects = self.link_next();
                        // Signing in, that was the last of it.
                        let done = !self.identities_asked && self.gate_problem.is_none();
                        if done && effects.is_empty() && self.all_linked() {
                            self.leave_identities();
                        }
                        effects
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(_) if !waiting => Vec::new(),
                    // Unlinked already, from another computer: the account says what it has.
                    Err(problem) if had && problem.error == problem::NOT_FOUND => vec![Effect::Me],
                    // Of several, one that is another account's doesn't keep the rest back.
                    Err(problem) if self.linking_all && problem.error == problem::TAKEN => {
                        self.link_refused(&problem.message)
                    }
                    Err(problem) => {
                        self.linking_all = false;
                        self.gate_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
            Answer::Me(result) => match result {
                Ok(me) if signed => {
                    self.hidden = me.hidden;
                    self.me = Some(me);
                    self.delete_unanswered = false;
                    self.refresh_identities();
                    // Cans that couldn't be sent when signing in are still to come.
                    self.import().into_iter().collect()
                }
                Err(problem) if signed && signed_out(&problem) => self.ended(),
                // Offline, the page carries on with what it has.
                _ => Vec::new(),
            },
            Answer::Deleted(result) => {
                if !std::mem::take(&mut self.deleting) || !signed {
                    return Vec::new();
                }
                match result {
                    Ok(()) => self.account_gone(),
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.delete_unanswered |= no_answer(&problem);
                        self.account_problem = Some(problem.message);
                        // Whether the account is still there.
                        self.delete_unanswered
                            .then_some(Effect::Me)
                            .into_iter()
                            .collect()
                    }
                }
            }
            Answer::Cans(result) => {
                if !signed {
                    return Vec::new();
                }
                self.loading = false;
                let warming = std::mem::take(&mut self.warming);
                match result {
                    // Nobody asked yet: the page says so if it fails again once opened.
                    Err(problem) if warming && !signed_out(&problem) => Vec::new(),
                    Ok(cans) => {
                        self.cans_known = true;
                        let known = std::mem::take(&mut self.cans);
                        self.cans = cans.cans.into_iter().map(Can::from).collect();
                        // One added since this was asked isn't in it. Numbers only go up, so it
                        // is newer than everything that is.
                        let newest = self.cans.iter().map(|can| can.id).max();
                        let added = self.added_since.take();
                        self.cans.extend(known.into_iter().filter(|can| {
                            added.is_some_and(|first| can.id >= first) && Some(can.id) > newest
                        }));
                        let picked = self.selected.as_deref();
                        if !self
                            .cans
                            .iter()
                            .any(|can| Some(can.identity().as_str()) == picked)
                        {
                            self.selected = None;
                        }
                        self.find_unanswered();
                        if self.has_local() {
                            self.local_done = true;
                            self.clear_failure();
                        }
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.notice = Some(Notice::Failed(problem.message));
                        Vec::new()
                    }
                }
            }
            // Without an answer, or from a server that has no list, the flavours known here do.
            Answer::Flavours(result) => {
                match result {
                    Ok(items) => {
                        self.flavours_known = true;
                        list::take(items);
                    }
                    Err(problem) => tracing::debug!(
                        target: "flexspeak::monster",
                        error = %problem.error,
                        "the flavours weren't fetched"
                    ),
                }
                Vec::new()
            }
            Answer::Added(result) => {
                if !signed {
                    return Vec::new();
                }
                let on_its_way = std::mem::take(&mut self.adding);
                let sent = on_its_way.then(|| self.unanswered.pop()).flatten();
                match result {
                    Ok(can) => {
                        let can = Can::from(can);
                        let identity = can.identity();
                        // The collection may have been asked for before this can was in it.
                        self.added_since.get_or_insert(can.id);
                        // Sent again after a lost answer, the server returns the same can.
                        if !self.cans.iter().any(|old| old.id == can.id) {
                            self.cans.push(can);
                        }
                        self.added(identity);
                        // The server is there again after it wasn't: the rest of the cans too,
                        // and whether it has the others that got no answer.
                        if self.cans_known && self.unanswered.is_empty() {
                            Vec::new()
                        } else {
                            vec![Effect::Cans]
                        }
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        let lost = no_answer(&problem);
                        self.notice = Some(Notice::Failed(problem.message));
                        if !lost {
                            return Vec::new();
                        }
                        // It may be in the collection all the same.
                        self.unanswered.extend(sent);
                        vec![Effect::Cans]
                    }
                }
            }
            Answer::Imported(result) => {
                self.importing = false;
                // The account they went to has them, even if it was signed out of since.
                self.local_done |= !self.local.is_empty()
                    && result
                        .as_ref()
                        .is_ok_and(|done| done.imported >= self.local.len());
                if !signed {
                    return Vec::new();
                }
                match result {
                    Ok(_) => {
                        self.imported();
                        self.clear_failure();
                    }
                    // This account has its cans from a computer already.
                    Err(problem) if problem.error == problem::TAKEN => self.imported(),
                    Err(problem) if signed_out(&problem) => return self.ended(),
                    // Sent again the next time the account is asked for: at launch, or as the
                    // page opens.
                    Err(problem) => {
                        self.notice = Some(Notice::Failed(format!(
                            "Your cans from this computer aren't in your account yet. {}",
                            problem.message
                        )));
                    }
                }
                vec![Effect::Cans]
            }
            Answer::Leaderboard(ranking, result) => {
                if !signed || ranking != self.ranking {
                    return Vec::new();
                }
                self.people_loading = false;
                match result {
                    Ok(board) => {
                        self.people = board.rows.into_iter().map(Person::from).collect();
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.people_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
            Answer::Person(user, result) => {
                let Some(visit) = self.visit.as_mut().filter(|visit| visit.user == user) else {
                    return Vec::new();
                };
                match result {
                    Ok(collection) => {
                        visit.name = collection.name;
                        visit.cans = Some(collection.cans.into_iter().map(Can::from).collect());
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        visit.problem = Some(if problem.error == problem::NOT_FOUND {
                            "This board is hidden now, or no longer on the leaderboard.".into()
                        } else {
                            problem.message
                        });
                        Vec::new()
                    }
                }
            }
            Answer::Named(result) => {
                if !signed {
                    return Vec::new();
                }
                let waiting = self.busy && matches!(self.gate, Some(Gate::Name { .. }));
                if waiting {
                    self.busy = false;
                    self.naming = false;
                }
                match result {
                    Ok(me) => {
                        self.me = Some(me);
                        if waiting {
                            self.name_done();
                        }
                        // Your row there has the old name.
                        if self.section == Section::Leaderboard {
                            self.people_loading = true;
                            return vec![Effect::Leaderboard(self.ranking)];
                        }
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        if waiting {
                            self.gate_problem = Some(problem.message);
                        }
                        Vec::new()
                    }
                }
            }
            Answer::Hidden(hidden, result) => {
                if !signed {
                    return Vec::new();
                }
                match result {
                    Ok(me) => {
                        self.hidden = me.hidden;
                        self.me = Some(me);
                        if self.section == Section::Leaderboard {
                            self.people_loading = true;
                            return vec![Effect::Leaderboard(self.ranking)];
                        }
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.hidden = !hidden;
                        self.people_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
        }
    }

    fn imported(&mut self) {
        if let Some(me) = &mut self.me {
            me.imported = true;
        }
    }

    /// The account has the cans of this computer: what kept them back before is over.
    fn clear_failure(&mut self) {
        if matches!(self.notice, Some(Notice::Failed(_))) {
            self.notice = None;
        }
    }

    /// Whether the account has every can kept on this computer, from an import that finished
    /// before or whose answer got lost.
    fn has_local(&self) -> bool {
        if self.local.is_empty() {
            return false;
        }
        let card = |can: &Can| (can.at, can.seed, can.rarity.index(), can.flavour.clone());
        let known: HashSet<_> = self.cans.iter().map(card).collect();
        self.local.iter().all(|can| known.contains(&card(can)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monster::{Rarity, Standing};

    const SERVER: &str = "https://collection.example.com";
    const UID: &str = "Zk3vQ0pT8mYw1LhNf6RdXc2Ae9s=";
    /// When a can is tapped, in Unix seconds.
    const NOW: i64 = 1_798_100_000;
    /// What the page opening, or a launch, asks for.
    const OPENING: [Effect; 3] = [Effect::Me, Effect::Cans, Effect::Flavours];

    fn me() -> api::Me {
        api::Me {
            id: 1,
            name: "sam".into(),
            needs_name: false,
            email: "sam@example.com".into(),
            hidden: false,
            imported: true,
            identities: Vec::new(),
        }
    }

    fn online() -> Tracker {
        Tracker {
            server: Some(SERVER.into()),
            ..Default::default()
        }
    }

    fn signed_in() -> Tracker {
        let mut t = online();
        t.session = Some("s1".into());
        t.session_read = true;
        t.me = Some(me());
        t
    }

    fn problem(error: &str) -> Problem {
        Problem {
            error: error.into(),
            message: format!("{error} happened"),
            tries_left: None,
        }
    }

    fn can(id: i64, flavour: &str, rarity: Rarity) -> api::Can {
        api::Can {
            id,
            flavour: flavour.into(),
            at: 100 + id,
            rarity,
            seed: 7,
            legacy: false,
        }
    }

    fn own() -> FoundIdentity {
        FoundIdentity {
            source: OWN_SOURCE,
            name: "Sam".into(),
            uid: UID.into(),
            linked: false,
            here: true,
        }
    }

    /// Walks to the Code step for sam@example.com.
    fn at_code(t: &mut Tracker) {
        t.connect(None);
        t.act(Action::SendCode("sam@example.com".into()));
        t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
    }

    #[test]
    fn without_a_server_nothing_is_asked() {
        let mut t = Tracker::default();
        assert!(t.connect(Some("old".into())).is_empty());
        assert_eq!(t.gate, None);
        assert!(t.act(Action::SendCode("sam@example.com".into())).is_empty());
        assert!(t.show(Section::Leaderboard).is_empty());
    }

    #[test]
    fn a_kept_session_opens_the_page_and_loads_the_collection() {
        let mut t = online();
        assert_eq!(t.connect(Some("s1".into())), OPENING);
        assert_eq!(t.gate, None);
        assert!(t.loading);
        t.answer(Answer::Cans(Ok(api::Cans {
            cans: vec![can(1, "original", Rarity::Rare)],
        })));
        assert!(!t.loading);
        assert_eq!(t.cans[0].rarity, Rarity::Rare);
        // Without one, signing in.
        let mut t = online();
        assert!(t.connect(None).is_empty());
        assert_eq!(t.gate, Some(Gate::Email));
    }

    /// Signing in happens in Settings, so its last step may still be open there.
    #[test]
    fn the_page_loads_the_collection_while_the_identity_step_is_open() {
        let mut t = signed_in();
        t.gate = Some(Gate::Identity(Vec::new()));
        assert_eq!(t.connect(None), OPENING);
        assert!(matches!(t.gate, Some(Gate::Identity(_))));
    }

    #[test]
    fn a_collection_that_was_not_heard_of_yet_is_unknown_and_not_empty() {
        let none = || Answer::Cans(Ok(api::Cans { cans: Vec::new() }));
        let mut t = online();
        assert!(!t.unread(), "signing in shows no collection");
        t.connect(Some("s1".into()));
        assert!(t.unread());
        t.answer(none());
        assert!(!t.unread(), "nobody has added a can yet");

        // It can't be fetched, and stays unknown until a can goes through: then the server is
        // there, and has the others too.
        let mut t = online();
        t.connect(Some("s1".into()));
        t.answer(Answer::Cans(Err(problem(crate::backend_api::OFFLINE))));
        assert!(t.unread() && !t.loading);
        t.add_online(0, NOW);
        let next = t.answer(Answer::Added(Ok(can(3, "khaotic", Rarity::Rare))));
        assert_eq!(next, [Effect::Cans]);
        assert!(!t.unread(), "one of them is known");
        t.answer(Answer::Cans(Ok(api::Cans {
            cans: vec![can(1, "original", Rarity::Common)],
        })));
        assert_eq!(t.cans.iter().map(|can| can.id).collect::<Vec<_>>(), [1, 3]);
        t.add_online(0, NOW);
        let next = t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Rare))));
        assert!(next.is_empty(), "nothing more to ask");

        // Another account's cans are unknown again, and without a server none ever are.
        t.answer(Answer::Me(Err(problem(problem::SIGNED_OUT))));
        t.session = Some("s2".into());
        assert!(t.unread());
        assert!(!Tracker::default().unread());
    }

    #[test]
    fn launch_asks_for_the_cans_of_a_kept_session_and_never_for_a_sign_in() {
        let mut t = online();
        assert!(t.warm().is_empty());
        assert_eq!(t.gate, None, "signing in waits for the page");
        t.session = Some("s1".into());
        assert_eq!(t.warm(), OPENING);
        // Offline at launch is nothing to report on a page nobody has opened.
        t.answer(Answer::Cans(Err(Problem {
            error: problem::SERVER.into(),
            message: "down".into(),
            tries_left: None,
        })));
        assert_eq!(t.notice, None);
        assert!(Tracker::default().warm().is_empty(), "no server, no call");
    }

    #[test]
    fn a_code_goes_only_to_an_address_and_then_waits_for_the_answer() {
        let mut t = online();
        t.connect(None);
        assert!(t.act(Action::SendCode("sam".into())).is_empty());
        assert_eq!(
            t.act(Action::SendCode(" sam@example.com ".into())),
            [Effect::LoginStart("sam@example.com".into())]
        );
        assert!(t.busy);
        assert!(
            t.act(Action::SendCode("sam@example.com".into())).is_empty(),
            "one at a time"
        );
        t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
        assert_eq!(
            t.gate,
            Some(Gate::Code {
                email: "sam@example.com".into(),
                wrong: false,
                tries_left: None,
                resent: false
            })
        );
    }

    #[test]
    fn a_wrong_code_says_how_many_tries_are_left() {
        let mut t = online();
        at_code(&mut t);
        assert!(t.act(Action::CheckCode("12345".into())).is_empty());
        assert_eq!(
            t.act(Action::CheckCode("123456".into())),
            [Effect::LoginFinish {
                email: "sam@example.com".into(),
                code: "123456".into()
            }]
        );
        t.answer(Answer::LoginFinished(Err(Problem {
            tries_left: Some(3),
            ..problem(problem::WRONG_CODE)
        })));
        assert!(matches!(
            t.gate,
            Some(Gate::Code {
                wrong: true,
                tries_left: Some(3),
                ..
            })
        ));
        assert!(!t.busy);
        assert_eq!(t.session, None);
    }

    #[test]
    fn a_new_account_picks_a_username_before_the_identity_step() {
        let mut t = online();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let new = api::Me {
            name: "User 1".into(),
            needs_name: true,
            ..me()
        };
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: new,
        })));
        t.found(vec![own()]);
        assert_eq!(t.gate, Some(Gate::Name { asked: false }));
        // An address isn't one, and isn't sent.
        assert!(t.act(Action::SaveName("sam@example.com".into())).is_empty());
        assert!(t.gate_problem.is_some());
        assert_eq!(
            t.act(Action::SaveName(" Sam ".into())),
            [Effect::Name("Sam".into())]
        );
        assert!(
            t.act(Action::SaveName("Sam".into())).is_empty(),
            "one at a time"
        );
        t.act(Action::KeepName);
        assert_eq!(
            t.gate,
            Some(Gate::Name { asked: false }),
            "it is on its way"
        );
        t.answer(Answer::Named(Err(problem(problem::TAKEN))));
        assert_eq!(t.gate_problem.as_deref(), Some("taken happened"));
        assert_eq!(t.gate, Some(Gate::Name { asked: false }));
        t.act(Action::SaveName("Sam M".into()));
        t.answer(Answer::Named(Ok(api::Me {
            name: "Sam M".into(),
            ..me()
        })));
        assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
        assert_eq!(t.gate_problem, None);
        assert_eq!(t.me.unwrap().name, "Sam M");
    }

    #[test]
    fn another_username_from_the_account() {
        let mut t = signed_in();
        t.section = Section::Leaderboard;
        t.act(Action::Rename);
        assert_eq!(t.gate, Some(Gate::Name { asked: true }));
        t.act(Action::KeepName);
        assert_eq!(t.gate, None);
        t.act(Action::Rename);
        assert!(
            t.act(Action::SaveName("sam".into())).is_empty(),
            "no change"
        );
        assert_eq!(t.gate, None);
        t.act(Action::Rename);
        t.act(Action::SaveName("Robin".into()));
        let renamed = api::Me {
            name: "Robin".into(),
            ..me()
        };
        assert_eq!(
            t.answer(Answer::Named(Ok(renamed))),
            [Effect::Leaderboard(t.ranking)],
            "your row has the old name"
        );
        assert_eq!(t.gate, None);
        t.act(Action::Rename);
        t.act(Action::SaveName("Kim".into()));
        t.answer(Answer::Named(Err(problem(problem::SIGNED_OUT))));
        assert_eq!(t.gate, Some(Gate::Email));
        assert!(!t.busy);
    }

    #[test]
    fn send_again_and_another_address() {
        let mut t = online();
        at_code(&mut t);
        assert_eq!(
            t.act(Action::SendAgain),
            [Effect::LoginStart("sam@example.com".into())]
        );
        t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
        assert!(matches!(t.gate, Some(Gate::Code { resent: true, .. })));
        t.act(Action::OtherAddress);
        assert_eq!(t.gate, Some(Gate::Email));
        // A late answer to a request left behind changes nothing.
        t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
        assert_eq!(t.gate, Some(Gate::Email));
    }

    #[test]
    fn a_right_code_without_passkeys_signs_in_and_offers_the_identity() {
        let mut t = online();
        t.found(vec![own()]);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: me(),
        })));
        assert_eq!(
            effects,
            [
                Effect::Keep(Some("s1".into())),
                Effect::Flavours,
                Effect::Cans
            ]
        );
        assert_eq!(t.session.as_deref(), Some("s1"));
        assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
        assert_eq!(t.act(Action::Link(0)), [Effect::Link(UID.into())]);
        let mut linked = me();
        linked.identities.push(api::LinkedIdentity {
            uid: UID.into(),
            source: OWN_SOURCE.into(),
            linked_at: 5,
        });
        t.answer(Answer::Linked(UID.into(), Ok(linked)));
        assert_eq!(t.gate, None, "that was the last of signing in");
    }

    /// A new account is called what you are on the servers, and only asks where it can't be.
    #[test]
    fn the_nickname_becomes_the_username_by_itself() {
        let sign_in = |nickname: &str, needs_name: bool| {
            let mut t = online();
            t.nickname = nickname.into();
            t.found(vec![own()]);
            at_code(&mut t);
            t.act(Action::CheckCode("123456".into()));
            let me = api::Me { needs_name, ..me() };
            let session = "s1".into();
            let done = api::LoginFinished::SignedIn { session, me };
            let effects = t.answer(Answer::LoginFinished(Ok(done)));
            (t, effects)
        };
        let (mut t, effects) = sign_in(" Sam M ", true);
        let keep = Effect::Keep(Some("s1".into()));
        assert_eq!(effects[..2], [keep, Effect::Name("Sam M".into())]);
        assert!(t.naming && t.busy, "there is nothing to answer meanwhile");
        assert!(t.act(Action::SaveName("Other".into())).is_empty());
        t.answer(Answer::Named(Ok(me())));
        assert!(!t.naming && !t.busy);
        assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));

        // Somebody else has that one, so now it asks, and says why.
        let (mut t, _) = sign_in("Sam", true);
        t.answer(Answer::Named(Err(problem(problem::TAKEN))));
        assert!(!t.naming && !t.busy);
        assert_eq!(t.gate, Some(Gate::Name { asked: false }));
        assert_eq!(t.gate_problem.as_deref(), Some("taken happened"));
        let another = t.act(Action::SaveName("Sam M".into()));
        assert_eq!(another, [Effect::Name("Sam M".into())]);
        assert!(!t.naming, "it stays on screen until it is taken");

        let named = |effects: &[Effect]| effects.iter().any(|e| matches!(e, Effect::Name(_)));
        for unfit in ["", "sam@example.com"] {
            let (t, effects) = sign_in(unfit, true);
            assert!(!named(&effects) && !t.naming && !t.busy, "{unfit}");
            assert_eq!(t.gate, Some(Gate::Name { asked: false }));
        }
        let (t, effects) = sign_in("Sam M", false);
        assert!(!named(&effects), "an account that has one keeps it");
        assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
    }

    /// Signing in again with the identity linked before skips the step: nothing to do there.
    #[test]
    fn an_identity_linked_already_skips_its_step() {
        let mut linked = me();
        linked.identities.push(api::LinkedIdentity {
            uid: UID.into(),
            source: OWN_SOURCE.into(),
            linked_at: 5,
        });
        // Found before the sign-in ends.
        let mut t = online();
        t.found(vec![own()]);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: linked.clone(),
        })));
        assert_eq!(t.gate, None);
        // Found only after it.
        let mut t = online();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: linked,
        })));
        assert_eq!(t.gate, Some(Gate::Identity(Vec::new())));
        t.found(vec![own()]);
        assert_eq!(t.gate, None);
    }

    /// With identities brought over from TeamSpeak there are several, each linked by itself or
    /// all in turn. The step opens again later, for one that came after signing in.
    #[test]
    fn several_identities_are_linked_in_turn_and_the_step_opens_again() {
        let brought = |uid: &str| FoundIdentity {
            source: TEAMSPEAK_SOURCE,
            name: "Work".into(),
            uid: uid.into(),
            linked: false,
            here: true,
        };
        // The account with these linked, the last of them just now.
        let with = |uids: &[&str]| {
            let mut me = me();
            for uid in uids {
                me.identities.push(api::LinkedIdentity {
                    uid: (*uid).into(),
                    source: OWN_SOURCE.into(),
                    linked_at: 5,
                });
            }
            Answer::Linked(uids.last().unwrap().to_string(), Ok(me))
        };
        let mut t = online();
        t.found(vec![own(), brought("b"), brought("c")]);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: me(),
        })));
        assert_eq!(t.act(Action::Link(1)), [Effect::Link("b".into())]);
        assert!(t.act(Action::LinkAll).is_empty(), "one at a time");
        assert!(
            t.answer(with(&["b"])).is_empty(),
            "the press meanwhile did nothing"
        );
        assert_eq!(t.act(Action::LinkAll), [Effect::Link(UID.into())]);
        assert_eq!(t.answer(with(&["b", UID])), [Effect::Link("c".into())]);
        // One that is another account's is named and passed over, the rest still go.
        let taken = |uid: &str| {
            let problem = Problem {
                error: problem::TAKEN.into(),
                message: "taken".into(),
                tries_left: None,
            };
            Answer::Linked(uid.into(), Err(problem))
        };
        assert!(t.answer(taken("c")).is_empty());
        assert_eq!(t.gate_problem.as_deref(), Some("Work: taken"));
        t.found(vec![own(), brought("a"), brought("b"), brought("c")]);
        assert_eq!(t.act(Action::LinkAll), [Effect::Link("a".into())]);
        assert_eq!(t.gate_problem, None);
        assert_eq!(t.answer(taken("a")), [Effect::Link("c".into())]);
        assert_eq!(t.gate_problem.as_deref(), Some("Work: taken"));
        // Any other failure ends the round.
        let failed = |uid: &str| {
            let problem = Problem {
                error: problem::INVALID.into(),
                message: "no".into(),
                tries_left: None,
            };
            Answer::Linked(uid.into(), Err(problem))
        };
        t.answer(failed("c"));
        assert_eq!(t.gate_problem.as_deref(), Some("no"));
        t.found(vec![own(), brought("b"), brought("c")]);
        assert_eq!(t.act(Action::LinkAll), [Effect::Link("c".into())]);
        assert!(t.answer(with(&["b", UID, "c"])).is_empty());
        assert_eq!(t.gate, None, "that was the last of signing in");

        assert!(!t.identities_asked);
        assert_eq!(t.act(Action::Identities), [Effect::FindIdentity]);
        assert!(t.identities_asked);
        t.found(vec![own(), brought("d")]);
        let Some(Gate::Identity(found)) = &t.gate else {
            panic!("{:?}", t.gate)
        };
        assert!(found[0].linked && !found[1].linked);
        // Done while it is on its way: the account has it all the same.
        assert_eq!(t.act(Action::Link(1)), [Effect::Link("d".into())]);
        t.act(Action::Enter);
        assert!(t.answer(with(&["b", UID, "c", "d"])).is_empty());
        let linked = &t.me.as_ref().unwrap().identities;
        assert!(linked.iter().any(|identity| identity.uid == "d"));
        assert!(t.gate_problem.is_none() && t.gate.is_none());
        // What went wrong with one left that way isn't said of the next one.
        t.act(Action::Identities);
        t.found(vec![brought("e"), brought("f")]);
        t.act(Action::Link(0));
        t.act(Action::Enter);
        t.act(Action::Identities);
        assert_eq!(t.act(Action::Link(1)), [Effect::Link("f".into())]);
        assert!(t.answer(failed("e")).is_empty());
        assert!(t.gate_problem.is_none() && t.busy, "f is still on its way");
        t.answer(failed("f"));
        assert!(t.gate_problem.is_some() && !t.busy);
        t.act(Action::Enter);
        assert!(t.gate.is_none() && !t.identities_asked);
        // Signed out there is nothing to link to.
        t.act(Action::SignOut);
        assert!(t.act(Action::Identities).is_empty());
        assert_eq!(t.gate, Some(Gate::Email));
    }

    #[test]
    fn a_linked_identity_can_be_unlinked_again() {
        let linked = || {
            let mut me = me();
            me.identities.push(api::LinkedIdentity {
                uid: UID.into(),
                source: OWN_SOURCE.into(),
                linked_at: 5,
            });
            me
        };
        let shown = |t: &Tracker| match &t.gate {
            Some(Gate::Identity(found)) => found[0].linked,
            gate => panic!("{gate:?}"),
        };
        let mut t = signed_in();
        t.me = Some(linked());
        t.act(Action::Identities);
        t.found(vec![own()]);
        assert!(shown(&t));
        assert_eq!(t.act(Action::Unlink(0)), [Effect::Unlink(UID.into())]);
        assert!(t.busy && t.linking == UID);
        assert!(t.act(Action::Link(0)).is_empty(), "one at a time");
        t.answer(Answer::Linked(UID.into(), Err(lost())));
        assert_eq!(t.gate_problem.as_deref(), Some("offline happened"));
        assert!(shown(&t) && !t.busy);
        t.act(Action::Unlink(0));
        assert!(t.answer(Answer::Linked(UID.into(), Ok(me()))).is_empty());
        assert!(!shown(&t) && !t.busy);
        assert_eq!(t.gate_problem, None);

        // Another computer did it before: the account says what it has.
        t.answer(Answer::Me(Ok(linked())));
        assert!(shown(&t));
        t.act(Action::Unlink(0));
        let gone = Answer::Linked(UID.into(), Err(problem(problem::NOT_FOUND)));
        assert_eq!(t.answer(gone), [Effect::Me]);
        t.answer(Answer::Me(Ok(me())));
        assert!(!shown(&t));
        assert_eq!(t.gate_problem, None);
        // The step stays: it was opened to look at them.
        t.answer(Answer::Me(Ok(linked())));
        assert!(shown(&t));
        assert!(t.act(Action::Unlink(9)).is_empty(), "no such row");
    }

    #[test]
    fn what_other_computers_linked_is_listed_from_the_account_and_can_be_unlinked() {
        let mut account = me();
        for (uid, source) in [
            (UID, OWN_SOURCE),
            ("phone", OWN_SOURCE),
            ("old", TEAMSPEAK_SOURCE),
        ] {
            account.identities.push(api::LinkedIdentity {
                uid: uid.into(),
                source: source.into(),
                linked_at: 5,
            });
        }
        let rows = |t: &Tracker| match &t.gate {
            Some(Gate::Identity(found)) => found
                .iter()
                .map(|identity| (identity.uid.clone(), identity.linked, identity.here))
                .collect::<Vec<_>>(),
            gate => panic!("{gate:?}"),
        };
        // Signing in there is nothing to do with them, so that step still goes by itself.
        let mut t = online();
        t.found(vec![own()]);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: account.clone(),
        })));
        assert_eq!(t.gate, None);

        t.act(Action::Identities);
        t.found(vec![own()]);
        let here = (UID.to_owned(), true, true);
        let phone = ("phone".to_owned(), true, false);
        assert_eq!(
            rows(&t),
            [here.clone(), phone.clone(), ("old".into(), true, false)]
        );
        assert!(t.act(Action::LinkAll).is_empty(), "nothing is left to link");
        assert_eq!(t.act(Action::Unlink(2)), [Effect::Unlink("old".into())]);
        account.identities.pop();
        t.answer(Answer::Linked("old".into(), Ok(account)));
        assert_eq!(rows(&t), [here, phone]);
    }

    #[test]
    fn the_identity_is_looked_up_when_its_step_comes() {
        let mut t = online();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: me(),
        })));
        assert!(effects.contains(&Effect::FindIdentity));
        assert_eq!(t.gate, Some(Gate::Identity(Vec::new())));
        t.found(vec![own()]);
        assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
        // Skip stays possible.
        t.act(Action::Enter);
        assert_eq!(t.gate, None);
    }

    #[test]
    fn a_passkey_is_waited_for_until_the_page_is_done() {
        let mut t = online();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::Passkey {
            ticket: "t1".into(),
            has_passkey: false,
        })));
        assert!(matches!(
            t.gate,
            Some(Gate::Passkey {
                step: PasskeyStep::Create,
                waiting: false,
                ..
            })
        ));
        let effects = t.act(Action::OpenPasskey);
        let Effect::Poll { generation, .. } = effects[1].clone() else {
            panic!("{effects:?}")
        };
        assert_eq!(
            effects,
            [
                Effect::Browse(format!("{SERVER}/passkey#ticket=t1")),
                Effect::Poll {
                    ticket: "t1".into(),
                    generation
                }
            ]
        );
        assert_eq!(
            t.answer(Answer::Polled(generation, Ok(api::Polled::Pending))),
            [Effect::Poll {
                ticket: "t1".into(),
                generation
            }]
        );
        let effects = t.answer(Answer::Polled(
            generation,
            Ok(api::Polled::Done {
                session: "s2".into(),
                me: me(),
            }),
        ));
        assert_eq!(effects[0], Effect::Keep(Some("s2".into())));
        assert!(matches!(t.gate, Some(Gate::Identity(_))));
    }

    /// A code for an account that has a passkey leads to using it, not to making another.
    #[test]
    fn after_a_code_an_account_with_a_passkey_uses_it() {
        let mut t = online();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Ok(api::LoginFinished::Passkey {
            ticket: "t1".into(),
            has_passkey: true,
        })));
        assert!(matches!(
            t.gate,
            Some(Gate::Passkey {
                step: PasskeyStep::Confirm,
                waiting: false,
                ..
            })
        ));
        let effects = t.act(Action::OpenPasskey);
        assert_eq!(
            effects[0],
            Effect::Browse(format!("{SERVER}/passkey#ticket=t1"))
        );
        assert!(matches!(
            t.gate,
            Some(Gate::Passkey {
                step: PasskeyStep::Confirm,
                waiting: true,
                ..
            })
        ));
    }

    #[test]
    fn cancel_stops_the_polling() {
        let mut t = online();
        t.connect(None);
        assert_eq!(t.act(Action::PasskeySignIn), [Effect::LoginPasskey]);
        let effects = t.answer(Answer::Ticket(Ok(api::Ticket {
            ticket: "t9".into(),
        })));
        assert!(
            matches!(effects[0], Effect::Browse(_)),
            "opens straight away"
        );
        let Effect::Poll { generation, .. } = effects[1].clone() else {
            panic!()
        };
        assert!(matches!(
            t.gate,
            Some(Gate::Passkey {
                step: PasskeyStep::SignIn,
                waiting: true,
                ..
            })
        ));
        t.act(Action::CancelPasskey);
        assert!(
            t.answer(Answer::Polled(generation, Ok(api::Polled::Pending)))
                .is_empty()
        );
        assert!(
            t.answer(Answer::Polled(
                generation,
                Ok(api::Polled::Done {
                    session: "late".into(),
                    me: me()
                })
            ))
            .is_empty()
        );
        assert_eq!(t.session, None);
    }

    #[test]
    fn a_ticket_that_ran_out_starts_again() {
        let mut t = online();
        t.connect(None);
        t.act(Action::PasskeySignIn);
        let effects = t.answer(Answer::Ticket(Ok(api::Ticket { ticket: "t".into() })));
        let Effect::Poll { generation, .. } = effects[1].clone() else {
            panic!()
        };
        assert!(
            !t.answer(Answer::Polled(
                generation,
                Err(problem(crate::backend_api::OFFLINE))
            ))
            .is_empty(),
            "offline keeps asking"
        );
        t.answer(Answer::Polled(generation, Err(problem(problem::EXPIRED))));
        assert_eq!(t.gate, Some(Gate::Email));
        assert!(t.gate_problem.is_some());
    }

    #[test]
    fn a_signed_out_answer_mid_session_returns_to_sign_in() {
        let mut t = signed_in();
        t.cans = vec![can(1, "original", Rarity::Common).into()];
        t.section = Section::Leaderboard;
        let effects = t.answer(Answer::Leaderboard(
            Ranking::Collection,
            Err(problem(problem::SIGNED_OUT)),
        ));
        assert_eq!(effects, [Effect::Keep(None)]);
        assert_eq!(t.session, None);
        assert_eq!(t.gate, Some(Gate::Email));
        assert!(t.cans.is_empty());
        assert_eq!(t.section, Section::Overview);
        // Answers still on their way find nobody to change.
        t.answer(Answer::Cans(Ok(api::Cans {
            cans: vec![can(1, "original", Rarity::Common)],
        })));
        assert!(t.cans.is_empty());
    }

    #[test]
    fn a_kept_session_the_server_ended_asks_to_sign_in() {
        let mut t = online();
        t.connect(Some("old".into()));
        assert_eq!(
            t.answer(Answer::Me(Err(problem(problem::SIGNED_OUT)))),
            [Effect::Keep(None)]
        );
        assert_eq!(t.gate, Some(Gate::Email));
        assert!(t.gate_problem.is_some());
        // Offline, the page carries on.
        let mut t = online();
        t.connect(Some("s1".into()));
        assert!(
            t.answer(Answer::Me(Err(problem(crate::backend_api::OFFLINE))))
                .is_empty()
        );
        assert_eq!(t.session.as_deref(), Some("s1"));
        assert_eq!(t.gate, None);
    }

    #[test]
    fn a_can_is_added_when_the_server_answers_with_its_card() {
        let mut t = signed_in();
        let (index, _) = crate::monster::flavour_by_id("khaotic").unwrap();
        let effects = t.add_online(index, NOW);
        let [Effect::Add(add)] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(add.flavour, "khaotic");
        assert_eq!(add.key.len(), 32);
        assert!(t.add_online(index, NOW).is_empty(), "a request is out");
        assert!(t.cans.is_empty(), "nothing until the answer");
        t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Mythic))));
        assert_eq!(t.cans.len(), 1);
        assert_eq!(t.notice, Some(Notice::Added(Rarity::Mythic)));
        assert_eq!(t.selected.as_deref(), Some("can-4"));
        // The same can again, after a lost answer, isn't a second can.
        t.adding = true;
        t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Mythic))));
        assert_eq!(t.cans.len(), 1);
        // Another key per tap.
        let Effect::Add(next) = &t.add_online(index, NOW)[0] else {
            panic!()
        };
        assert_ne!(next.key, add.key);
    }

    /// The key a tap on this flavour goes out under.
    fn tap(t: &mut Tracker, flavour: usize, now: i64) -> String {
        match &t.add_online(flavour, now)[..] {
            [Effect::Add(add)] => add.key.clone(),
            effects => panic!("{effects:?}"),
        }
    }

    /// The collection as the server sends it.
    fn sent(cans: &[api::Can]) -> Answer {
        Answer::Cans(Ok(api::Cans {
            cans: cans.to_vec(),
        }))
    }

    fn lost() -> Problem {
        problem(crate::backend_api::OFFLINE)
    }

    #[test]
    fn a_can_tried_again_after_a_lost_answer_is_the_same_can() {
        let mut t = signed_in();
        t.answer(sent(&[]));
        let first = tap(&mut t, 0, NOW);
        // The server may have it, so the collection is asked for, and that fails too.
        assert_eq!(t.answer(Answer::Added(Err(lost()))), [Effect::Cans]);
        assert_eq!(t.notice, Some(Notice::Failed("offline happened".into())));
        assert!(!t.adding && !t.fresh);
        assert!(t.answer(Answer::Cans(Err(lost()))).is_empty());

        assert_eq!(tap(&mut t, 0, NOW + 60), first);
        let error = Answer::Added(Err(problem(problem::SERVER)));
        assert_eq!(t.answer(error), [Effect::Cans]);
        // A can of another flavour in between is its own.
        assert_ne!(tap(&mut t, 1, NOW + 70), first);
        let other = Answer::Added(Ok(can(8, "ultra-gold", Rarity::Rare)));
        assert_eq!(t.answer(other), [Effect::Cans], "is the first one there?");
        assert!(std::mem::take(&mut t.fresh));

        assert_eq!(tap(&mut t, 0, NOW + 80), first);
        let saved = Answer::Added(Ok(can(7, "original", Rarity::Common)));
        assert!(t.answer(saved).is_empty());
        assert_eq!(t.notice, Some(Notice::Added(Rarity::Common)));
        assert_eq!(t.selected.as_deref(), Some("can-7"));
        assert!(t.fresh, "its card is opened");
        // Once it is there, the next one is another can.
        assert_ne!(tap(&mut t, 0, NOW + 90), first);

        // Long after a lost answer, a tap means a new can too.
        let mut t = signed_in();
        let first = tap(&mut t, 0, NOW);
        t.answer(Answer::Added(Err(lost())));
        assert_ne!(tap(&mut t, 0, NOW + SAME_CAN), first);
        // So it does in another account.
        t.answer(Answer::Added(Err(lost())));
        t.act(Action::SignOut);
        assert!(t.unanswered.is_empty());
    }

    #[test]
    fn a_can_whose_answer_got_lost_is_opened_once_the_collection_has_it() {
        let at = |id, flavour: &str, at| api::Can {
            at,
            ..can(id, flavour, Rarity::Mythic)
        };
        let mut t = signed_in();
        t.answer(sent(&[at(3, "original", NOW - 30)]));
        let first = tap(&mut t, 0, NOW);
        t.answer(Answer::Added(Err(lost())));
        // It isn't there: the one from half a minute before is no answer to this tap.
        t.answer(sent(&[at(3, "original", NOW - 30)]));
        assert!(!t.fresh);
        assert!(matches!(t.notice, Some(Notice::Failed(_))));
        assert_eq!(tap(&mut t, 0, NOW + 60), first, "still the same can");
        t.answer(Answer::Added(Err(lost())));
        // The first try had made it.
        t.answer(sent(&[
            at(3, "original", NOW - 30),
            at(4, "khaotic", NOW - 5),
            at(5, "original", NOW + 1),
        ]));
        assert!(std::mem::take(&mut t.fresh), "its card is opened");
        assert_eq!(t.selected.as_deref(), Some("can-5"));
        assert_eq!(t.notice, Some(Notice::Added(Rarity::Mythic)));
        assert_ne!(tap(&mut t, 0, NOW + 120), first, "a second can is one");

        // With the collection unknown, one drunk long before isn't taken for it.
        let mut t = signed_in();
        tap(&mut t, 0, NOW);
        t.answer(Answer::Added(Err(lost())));
        t.answer(sent(&[at(3, "original", NOW - 3600)]));
        assert!(!t.fresh);
        assert_eq!(t.unanswered.len(), 1);

        // While another can is on its way, or a card is being opened, it is only counted.
        let mut t = signed_in();
        tap(&mut t, 0, NOW);
        t.answer(Answer::Added(Err(lost())));
        tap(&mut t, 1, NOW + 10);
        t.answer(sent(&[at(5, "original", NOW + 1)]));
        assert!(!t.fresh && t.adding);
        assert_eq!(t.unanswered.len(), 1, "the other one still has no answer");
    }

    #[test]
    fn a_can_the_server_refuses_isnt_counted() {
        let mut t = signed_in();
        t.add_online(0, NOW);
        assert!(
            t.answer(Answer::Added(Err(problem(problem::SLOW_DOWN))))
                .is_empty()
        );
        assert!(t.unanswered.is_empty(), "it was an answer");
        assert!(t.cans.is_empty());
        assert!(!t.adding);
        assert_eq!(t.notice, Some(Notice::Failed("slow_down happened".into())));
        // No taps while a card opens.
        t.answer(Answer::Added(Ok(can(1, "original", Rarity::Common))));
        assert!(t.start_reveal("can-1".into(), false).is_some());
        assert!(t.add_online(0, NOW).is_empty());
    }

    #[test]
    fn a_can_added_while_the_collection_was_on_its_way_stays_in_it() {
        let ids = |t: &Tracker| t.cans.iter().map(|can| can.id).collect::<Vec<_>>();
        let sent = |cans: &[i64]| {
            Answer::Cans(Ok(api::Cans {
                cans: cans
                    .iter()
                    .map(|id| can(*id, "original", Rarity::Common))
                    .collect(),
            }))
        };
        let mut t = online();
        t.connect(Some("s1".into()));
        t.answer(sent(&[1, 2]));
        // Asked for again as the page opens, and a can added before that answer is here: the
        // server read the collection first, so its answer doesn't have the can.
        t.connect(Some("s1".into()));
        t.add_online(0, NOW);
        t.answer(Answer::Added(Ok(can(3, "khaotic", Rarity::Rare))));
        t.start_reveal("can-3".into(), false);
        t.answer(sent(&[1, 2]));
        assert_eq!(ids(&t), [1, 2, 3]);
        assert_eq!(t.selected.as_deref(), Some("can-3"));
        assert!(t.opens_here("can-3"), "its opening goes on");
        // The next answer that knows of it has it once.
        t.reveal = None;
        t.connect(Some("s1".into()));
        t.answer(sent(&[1, 2, 3]));
        assert_eq!(ids(&t), [1, 2, 3]);
        // And one the server no longer has goes, whoever took it out.
        t.connect(Some("s1".into()));
        t.answer(sent(&[1, 2]));
        assert_eq!(ids(&t), [1, 2]);
        assert_eq!(t.selected, None);
    }

    #[test]
    fn the_cans_on_this_computer_are_sent_once() {
        let mut t = online();
        t.local = vec![Can {
            id: 1,
            flavour: "ultra-gold".into(),
            at: 50,
            rarity: Rarity::Legendary,
            seed: 3,
        }];
        let mut first = me();
        first.imported = false;
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: first,
        })));
        let Some(Effect::Import(import)) = effects.last() else {
            panic!("{effects:?}")
        };
        assert_eq!(
            import.cans,
            [api::ImportedCan {
                flavour: "ultra-gold".into(),
                at: 50,
                rarity: Rarity::Legendary,
                seed: 3
            }]
        );
        assert_eq!(
            t.answer(Answer::Imported(Ok(api::Imported { imported: 1 }))),
            [Effect::Cans]
        );
        assert!(t.me.as_ref().unwrap().imported);
        assert!(t.local_done);
        // Signing in again on an account that has them sends nothing.
        t.act(Action::SignOut);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s2".into(),
            me: me(),
        })));
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Import(_)))
        );
        assert_eq!(effects.last(), Some(&Effect::Cans));
        // Refused as taken (imported from another computer), it still loads the collection.
        let mut t = signed_in();
        t.local = old_cans();
        assert_eq!(
            t.answer(Answer::Imported(Err(problem(problem::TAKEN)))),
            [Effect::Cans]
        );
        assert!(!t.local_done, "the account has others");
    }

    /// Two cans from before there were accounts.
    fn old_cans() -> Vec<Can> {
        let can = |id: i64, flavour: &str| Can {
            id,
            flavour: flavour.into(),
            at: 50 * id,
            rarity: Rarity::Legendary,
            seed: 3,
        };
        vec![can(1, "ultra-gold"), can(2, "original")]
    }

    /// The same cans as the server has them after the import.
    fn as_imported(cans: &[Can], first: i64) -> Vec<api::Can> {
        let imported = cans.iter().zip(first..).map(|(can, id)| api::Can {
            id,
            flavour: can.flavour.clone(),
            at: can.at,
            rarity: can.rarity,
            seed: can.seed,
            legacy: true,
        });
        imported.collect()
    }

    #[test]
    fn cans_that_couldnt_be_sent_go_as_soon_as_the_account_answers_again() {
        let empty = || api::Me {
            imported: false,
            ..me()
        };
        let mut t = online();
        t.local = old_cans();
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: empty(),
        })));
        let Some(import @ Effect::Import(_)) = effects.last().cloned() else {
            panic!("{effects:?}")
        };
        assert!(t.answer(Answer::Me(Ok(empty()))).is_empty(), "on their way");
        assert_eq!(t.answer(Answer::Imported(Err(lost()))), [Effect::Cans]);
        let Some(Notice::Failed(said)) = &t.notice else {
            panic!("{:?}", t.notice)
        };
        assert!(said.contains("aren't in your account yet"), "{said}");
        assert!(!t.local_done);
        t.answer(sent(&[]));

        // The page opens again, or the app starts.
        assert_eq!(t.connect(None), OPENING);
        assert_eq!(t.answer(Answer::Me(Ok(empty()))), [import]);
        let done = Answer::Imported(Ok(api::Imported { imported: 2 }));
        assert_eq!(t.answer(done), [Effect::Cans]);
        assert_eq!(t.notice, None, "nothing keeps them back any more");
        assert!(t.local_done);
        assert!(t.answer(Answer::Me(Ok(me()))).is_empty());
        // Without any here there is nothing to send.
        t.local.clear();
        assert!(t.answer(Answer::Me(Ok(empty()))).is_empty());
    }

    #[test]
    fn the_cans_on_this_computer_are_done_with_once_an_account_has_them_all() {
        let old = old_cans();
        // From an import whose answer was lost, or one before the file was put away.
        let mut t = signed_in();
        t.local.clone_from(&old);
        t.notice = Some(Notice::Failed("They aren't in your account yet.".into()));
        t.answer(sent(&as_imported(&old[..1], 4)));
        assert!(!t.local_done, "one is only here");
        assert!(matches!(t.notice, Some(Notice::Failed(_))));
        let mut all = as_imported(&old, 4);
        all.push(can(6, "khaotic", Rarity::Common));
        t.answer(sent(&all));
        assert!(t.local_done);
        assert_eq!(t.notice, None, "they are now");
        // The same day, but not the same card.
        let mut t = signed_in();
        t.local.clone_from(&old);
        all[0].seed += 1;
        t.answer(sent(&all));
        assert!(!t.local_done);
        // Signed out before the import was answered: the account has them all the same.
        t.act(Action::SignOut);
        let done = Answer::Imported(Ok(api::Imported { imported: 2 }));
        assert!(t.answer(done).is_empty());
        assert!(t.local_done);
        // None here is nothing to put away.
        let mut t = signed_in();
        t.answer(sent(&all));
        assert!(!t.local_done);
    }

    #[test]
    fn the_leaderboard_comes_from_the_server_and_a_board_opens_from_it() {
        let mut t = signed_in();
        assert_eq!(
            t.show(Section::Leaderboard),
            [Effect::Leaderboard(Ranking::Collection)]
        );
        let row = |user: i64, name: &str, cards: usize| api::LeaderboardRow {
            user,
            name: name.into(),
            you: user == 1,
            standing: Standing {
                cards,
                legendary: 0,
                flavours: 1,
            },
        };
        t.answer(Answer::Leaderboard(
            Ranking::Collection,
            Ok(api::Leaderboard {
                rows: vec![row(7, "robin", 9), row(1, "sam", 4)],
            }),
        ));
        assert!(!t.people_loading);
        assert_eq!(t.people[0].name, "robin");
        assert_eq!(t.people[0].standing.cards, 9);
        // An answer for a ranking no longer asked for is dropped.
        assert_eq!(
            t.rank(Ranking::Legendary),
            [Effect::Leaderboard(Ranking::Legendary)]
        );
        t.answer(Answer::Leaderboard(
            Ranking::Collection,
            Ok(api::Leaderboard { rows: Vec::new() }),
        ));
        assert_eq!(t.people.len(), 2);

        assert_eq!(t.show(Section::Person(7)), [Effect::Person(7)]);
        assert_eq!(
            t.visit,
            Some(Visit {
                user: 7,
                name: "robin".into(),
                cans: None,
                problem: None
            })
        );
        t.answer(Answer::Person(
            7,
            Ok(api::Collection {
                user: 7,
                name: "robin".into(),
                cans: vec![can(1, "original", Rarity::Rare)],
            }),
        ));
        assert_eq!(t.visit.as_ref().unwrap().cans.as_ref().unwrap().len(), 1);
        // Hidden in the meantime.
        t.show(Section::Person(8));
        t.answer(Answer::Person(8, Err(problem(problem::NOT_FOUND))));
        assert!(t.visit.as_ref().unwrap().problem.is_some());
    }

    #[test]
    fn hide_shows_at_once_and_goes_back_if_refused() {
        let mut t = signed_in();
        t.section = Section::Leaderboard;
        assert_eq!(t.hide(true), [Effect::Hide(true)]);
        assert!(t.hidden);
        let mut hidden = me();
        hidden.hidden = true;
        assert_eq!(
            t.answer(Answer::Hidden(true, Ok(hidden))),
            [Effect::Leaderboard(Ranking::Collection)],
            "the board without you"
        );
        assert!(t.me.as_ref().unwrap().hidden);
        t.hide(false);
        assert!(!t.hidden);
        t.answer(Answer::Hidden(false, Err(problem(problem::SERVER))));
        assert!(t.hidden, "still hidden");
        assert!(t.people_problem.is_some());
    }

    #[test]
    fn sign_out_forgets_the_session_and_ends_it_on_the_server() {
        let mut t = signed_in();
        t.cans = vec![can(1, "original", Rarity::Common).into()];
        assert_eq!(
            t.act(Action::SignOut),
            [Effect::Keep(None), Effect::SignOut("s1".into())]
        );
        assert_eq!(t.session, None);
        assert_eq!(t.me, None);
        assert!(t.cans.is_empty());
        assert_eq!(t.gate, Some(Gate::Email));
    }

    #[test]
    fn an_account_deleted_without_an_answer_is_known_by_its_ended_session() {
        let signed_out = || Answer::Cans(Err(problem(problem::SIGNED_OUT)));
        let mut t = signed_in();
        t.act(Action::DeleteAccount);
        // Another request heard first that the session is over: the deletion's answer decides.
        assert!(t.answer(signed_out()).is_empty());
        assert!(t.session_ended().is_empty());
        assert!(t.deleting && t.session.is_some());
        assert_eq!(
            t.answer(Answer::Deleted(Ok(()))),
            [Effect::Keep(None)],
            "deleted"
        );
        assert!(t.deleted);

        // Its answer got lost. The account is asked for, and is gone.
        let mut t = signed_in();
        t.act(Action::DeleteAccount);
        assert_eq!(t.answer(Answer::Deleted(Err(lost()))), [Effect::Me]);
        assert!(t.account_problem.is_some() && !t.deleted && !t.deleting);
        assert!(t.answer(Answer::Me(Err(lost()))).is_empty());
        assert_eq!(t.session_ended(), [Effect::Keep(None)]);
        assert!(t.deleted);
        assert_eq!(t.gate, Some(Gate::Email));
        assert_eq!(t.gate_problem, None, "no session to sign in to again");
        // Deleted once more, that finds no account either.
        let mut t = signed_in();
        t.act(Action::DeleteAccount);
        t.answer(Answer::Deleted(Err(lost())));
        t.act(Action::DeleteAccount);
        t.answer(Answer::Deleted(Err(problem(problem::SIGNED_OUT))));
        assert!(t.deleted);

        // It is still there after all, and a session that ends later is only that.
        let mut t = signed_in();
        t.act(Action::DeleteAccount);
        t.answer(Answer::Deleted(Err(lost())));
        t.answer(Answer::Me(Ok(me())));
        t.answer(signed_out());
        assert!(!t.deleted && t.gate_problem.is_some());
        // So is one that had ended before the deletion reached the server: the account is there.
        let mut t = signed_in();
        t.act(Action::DeleteAccount);
        t.answer(Answer::Deleted(Err(problem(problem::SIGNED_OUT))));
        assert!(!t.deleted && t.gate_problem.is_some());
        assert_eq!(t.session, None);
    }

    #[test]
    fn another_server_starts_from_nothing() {
        let mut t = signed_in();
        t.set_server(Some("https://other.example.com".into()));
        assert_eq!(t.session, None);
        assert!(!t.session_read);
        t.set_server(None);
        assert!(!t.online());
        assert_eq!(t.gate, None);
    }

    #[test]
    fn a_server_address_must_be_a_web_address() {
        assert_eq!(server_address("  "), Ok(None));
        assert_eq!(
            server_address(" https://collection.example.com/ "),
            Ok(Some("https://collection.example.com".into()))
        );
        assert!(server_address("collection.example.com").is_err());
        assert!(server_address("https://").is_err());
        assert!(server_address("https://a b").is_err());
    }
}
