//! The page with a collection server behind it: what each tap asks of the server
//! ([`Effect`]), and what each answer changes ([`Tracker::answer`]). Nothing here touches the
//! network or the disk, so tests feed in made-up answers; `main` runs the effects.

use super::{
    Can, FLAVOURS, FoundIdentity, Gate, Notice, PasskeyStep, Person, Ranking, Section, Tracker, api,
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
    Cans,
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
    /// How linking the identity with this uid went.
    Linked(String, Result<api::Me, Problem>),
    Cans(Result<api::Cans, Problem>),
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

fn signed_out(problem: &Problem) -> bool {
    problem.error == problem::SIGNED_OUT
}

impl Tracker {
    /// Whether a collection server keeps the cans.
    pub fn online(&self) -> bool {
        self.server.is_some()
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
        self.gate_problem = None;
        self.linking_all = false;
        self.identities_asked = false;
        self.deleting = false;
        self.account_problem = None;
        self.poll += 1;
        self.loading = false;
        self.adding = false;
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
        self.loading = self.cans.is_empty();
        self.added_since = None;
        vec![Effect::Me, Effect::Cans]
    }

    /// What launch asks of the server, with a session kept from before: the account and its
    /// cans, so the caffeine from them is known before the page is opened. Without a session
    /// nothing, and no sign-in step either: that waits for the page.
    pub fn warm(&mut self) -> Vec<Effect> {
        if !self.online() || self.session.is_none() || self.gate.is_some() {
            return Vec::new();
        }
        self.warming = true;
        self.added_since = None;
        vec![Effect::Me, Effect::Cans]
    }

    /// Settings sync heard from the server that the session has ended: the page asks to sign
    /// in again, as it does when its own requests hear it.
    pub fn session_ended(&mut self) -> Vec<Effect> {
        if !self.online() || self.session.is_none() {
            return Vec::new();
        }
        self.ended()
    }

    /// The session ended on the server: sign in again.
    fn ended(&mut self) -> Vec<Effect> {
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
            Action::CheckCode(code) => {
                let code = code.trim().to_owned();
                let whole = code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit());
                match &self.gate {
                    Some(Gate::Code { email, .. }) if whole && !self.busy => {
                        self.busy = true;
                        self.gate_problem = None;
                        vec![Effect::LoginFinish {
                            email: email.clone(),
                            code,
                        }]
                    }
                    _ => Vec::new(),
                }
            }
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
            Action::Link(n) => match &self.gate {
                Some(Gate::Identity(found)) if !self.busy && n < found.len() => {
                    let uid = found[n].uid.clone();
                    self.busy = true;
                    self.gate_problem = None;
                    self.identity_untouched = false;
                    self.linking.clone_from(&uid);
                    vec![Effect::Link(uid)]
                }
                _ => Vec::new(),
            },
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

    fn leave_identities(&mut self) {
        self.gate = None;
        self.busy = false;
        self.gate_problem = None;
        self.linking_all = false;
        self.identities_asked = false;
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

    /// Signed in: keep the session, offer the identity, and fetch the collection, sending the
    /// cans kept on this computer first if they haven't been.
    fn signed_in(&mut self, session: String, me: api::Me) -> Vec<Effect> {
        self.poll += 1;
        self.busy = false;
        self.gate_problem = None;
        self.session = Some(session.clone());
        self.hidden = me.hidden;
        let import = !me.imported && !self.local.is_empty();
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
        self.loading = true;
        let mut effects = vec![Effect::Keep(Some(session))];
        if self.found.is_empty() {
            effects.push(Effect::FindIdentity);
        }
        effects.push(if import {
            Effect::Import(api::Import {
                cans: self
                    .local
                    .iter()
                    .map(|can| api::ImportedCan {
                        flavour: can.flavour.clone(),
                        at: can.at,
                        rarity: can.rarity,
                        seed: can.seed,
                    })
                    .collect(),
            })
        } else {
            Effect::Cans
        });
        effects
    }

    /// The identities on this computer, looked up for the Identity step, Flexspeak's own first.
    pub fn found(&mut self, identities: Vec<FoundIdentity>) {
        self.found = identities;
        self.refresh_identities();
    }

    /// The Identity step's list, each marked linked if the account has its uid. A step that
    /// came with a sign-in and finds everything linked already goes by itself: there is
    /// nothing to do on it.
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
        }
    }

    /// Records a can of this flavour on the server. Taps wait while a card opens or another
    /// can is on its way, so a double tap adds one.
    pub fn add_online(&mut self, flavour: usize) -> Vec<Effect> {
        let Some(flavour) = FLAVOURS.get(flavour) else {
            return Vec::new();
        };
        if self.session.is_none() || self.adding || self.loading || self.reveal.is_some() {
            return Vec::new();
        }
        self.adding = true;
        vec![Effect::Add(api::AddCan {
            flavour: flavour.id.to_owned(),
            key: can_key(),
        })]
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
                    Err(problem)
                        if problem.error == crate::backend_api::OFFLINE
                            || problem.error == problem::SERVER =>
                    {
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
                match result {
                    Ok(me) => {
                        let account = |me: &api::Me| me.id;
                        if self.me.as_ref().map(account) == Some(me.id) {
                            self.me = Some(me);
                        }
                        self.refresh_identities();
                        if waiting {
                            self.link_next()
                        } else {
                            Vec::new()
                        }
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(_) if !waiting => Vec::new(),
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
                    Vec::new()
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
                    Ok(()) => {
                        self.leave();
                        self.gate = Some(Gate::Email);
                        vec![Effect::Keep(None)]
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.account_problem = Some(problem.message);
                        Vec::new()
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
                        Vec::new()
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.notice = Some(Notice::Failed(problem.message));
                        Vec::new()
                    }
                }
            }
            Answer::Added(result) => {
                if !signed {
                    return Vec::new();
                }
                self.adding = false;
                match result {
                    Ok(can) => {
                        let can = Can::from(can);
                        let rarity = can.rarity;
                        self.selected = Some(can.identity());
                        // The collection may have been asked for before this can was in it.
                        self.added_since.get_or_insert(can.id);
                        // Sent again after a lost answer, the server returns the same can.
                        if !self.cans.iter().any(|old| old.id == can.id) {
                            self.cans.push(can);
                        }
                        self.notice = Some(Notice::Added(rarity));
                        // The server is there again after it wasn't: the rest of the cans too.
                        if self.cans_known {
                            Vec::new()
                        } else {
                            vec![Effect::Cans]
                        }
                    }
                    Err(problem) if signed_out(&problem) => self.ended(),
                    Err(problem) => {
                        self.notice = Some(Notice::Failed(problem.message));
                        Vec::new()
                    }
                }
            }
            Answer::Imported(result) => {
                if !signed {
                    return Vec::new();
                }
                match result {
                    // Taken: this account has its cans from a computer already.
                    Ok(_) => self.imported(),
                    Err(problem) if problem.error == problem::TAKEN => self.imported(),
                    Err(problem) if signed_out(&problem) => return self.ended(),
                    // Offered again at the next sign-in.
                    Err(problem) => self.notice = Some(Notice::Failed(problem.message)),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monster::{Rarity, Standing};

    const SERVER: &str = "https://collection.example.com";
    const UID: &str = "Zk3vQ0pT8mYw1LhNf6RdXc2Ae9s=";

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
        assert_eq!(t.connect(Some("s1".into())), [Effect::Me, Effect::Cans]);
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
        assert_eq!(t.connect(None), [Effect::Me, Effect::Cans]);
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
        t.add_online(0);
        let next = t.answer(Answer::Added(Ok(can(3, "khaotic", Rarity::Rare))));
        assert_eq!(next, [Effect::Cans]);
        assert!(!t.unread(), "one of them is known");
        t.answer(Answer::Cans(Ok(api::Cans {
            cans: vec![can(1, "original", Rarity::Common)],
        })));
        assert_eq!(t.cans.iter().map(|can| can.id).collect::<Vec<_>>(), [1, 3]);
        t.add_online(0);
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
        assert_eq!(t.warm(), [Effect::Me, Effect::Cans]);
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
        assert_eq!(effects, [Effect::Keep(Some("s1".into())), Effect::Cans]);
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
        let Some(Gate::Identity(found)) = &t.gate else {
            panic!("{:?}", t.gate)
        };
        assert!(found[0].linked);
        t.act(Action::Enter);
        assert_eq!(t.gate, None);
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
        assert!(t.gate.is_some(), "stays until left, having been used");
        t.act(Action::Enter);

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
        let effects = t.add_online(index);
        let [Effect::Add(add)] = &effects[..] else {
            panic!("{effects:?}")
        };
        assert_eq!(add.flavour, "khaotic");
        assert_eq!(add.key.len(), 32);
        assert!(t.add_online(index).is_empty(), "a request is out");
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
        let Effect::Add(next) = &t.add_online(index)[0] else {
            panic!()
        };
        assert_ne!(next.key, add.key);
    }

    #[test]
    fn a_can_the_server_refuses_isnt_counted() {
        let mut t = signed_in();
        t.add_online(0);
        t.answer(Answer::Added(Err(problem(problem::SLOW_DOWN))));
        assert!(t.cans.is_empty());
        assert!(!t.adding);
        assert_eq!(t.notice, Some(Notice::Failed("slow_down happened".into())));
        // No taps while a card opens.
        t.answer(Answer::Added(Ok(can(1, "original", Rarity::Common))));
        assert!(t.start_reveal("can-1".into(), false).is_some());
        assert!(t.add_online(0).is_empty());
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
        t.add_online(0);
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
        // Signing in again on an account that has them sends nothing.
        t.act(Action::SignOut);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
            session: "s2".into(),
            me: me(),
        })));
        assert_eq!(effects.last(), Some(&Effect::Cans));
        // Refused as taken (imported from another computer), it still loads the collection.
        let mut t = signed_in();
        assert_eq!(
            t.answer(Answer::Imported(Err(problem(problem::TAKEN)))),
            [Effect::Cans]
        );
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
