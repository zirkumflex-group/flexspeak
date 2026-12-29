//! Signing in: the session, the username, and the TeamSpeak identities linked to the account.

use super::super::api::{self};
use super::super::{FoundIdentity, Gate, PasskeyStep, Tracker};
use super::{Action, Effect, OWN_SOURCE, TEAMSPEAK_SOURCE};

impl Tracker {
    /// Settings sync heard from the server that the session has ended: the page asks to sign
    /// in again, as it does when its own requests hear it.
    pub fn session_ended(&mut self) -> Vec<Effect> {
        if !self.online() || self.session.is_none() {
            return Vec::new();
        }
        self.ended()
    }

    /// The session ended on the server: sign in again, unless it ended with the account.
    pub(super) fn ended(&mut self) -> Vec<Effect> {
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
    pub(super) fn account_gone(&mut self) -> Vec<Effect> {
        self.leave();
        self.gate = Some(Gate::Email);
        self.deleted = true;
        vec![Effect::Keep(None)]
    }

    /// Past the Name step: on to the identities while signing in, or back to the account.
    pub(super) fn name_done(&mut self) {
        let Some(Gate::Name { asked }) = self.gate else {
            return;
        };
        self.gate_problem = None;
        self.gate = (!asked).then(|| Gate::Identity(Vec::new()));
        self.refresh_identities();
    }

    /// Whether the Identity step has nothing left to link.
    pub(super) fn all_linked(&self) -> bool {
        matches!(&self.gate, Some(Gate::Identity(found))
            if found.iter().all(|identity| identity.linked))
    }

    pub(super) fn leave_identities(&mut self) {
        self.gate = None;
        self.busy = false;
        self.gate_problem = None;
        self.linking_all = false;
        self.identities_asked = false;
    }

    /// The uid of the identity at this place in the list, which is now being linked or unlinked.
    /// One at a time.
    pub(super) fn start_linking(&mut self, n: usize) -> Option<String> {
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
    pub(super) fn link_next(&mut self) -> Vec<Effect> {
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
    pub(super) fn link_refused(&mut self, problem: &str) -> Vec<Effect> {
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

    pub(super) fn wait_for_passkey(&mut self, ticket: String, step: PasskeyStep) -> Vec<Effect> {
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
    pub(super) fn signed_in(&mut self, session: String, me: api::Me) -> Vec<Effect> {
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

    /// The identities on this computer, looked up for the Identity step, Flexspeak's own first.
    pub fn found(&mut self, identities: Vec<FoundIdentity>) {
        self.found = identities;
        self.refresh_identities();
    }

    /// The Identity step's list, each marked linked if the account has its uid. A step that
    /// came with a sign-in and finds everything linked already goes by itself: there is
    /// nothing to do on it. Opened from the account it has every linked one, also from other
    /// computers, so each can be unlinked.
    pub(super) fn refresh_identities(&mut self) {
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
}
