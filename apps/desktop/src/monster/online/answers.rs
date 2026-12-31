//! What the server answered, put into the page.

use super::super::api::{self, problem};
use super::super::{Can, Gate, Notice, PasskeyStep, Person, Section, Tracker, list};
use super::{Answer, Effect, no_answer, signed_out};

impl Tracker {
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
                            spent: false,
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
                        if let Some(Gate::Code { spent, .. }) = &mut self.gate {
                            *spent = problem.error == problem::EXPIRED
                                || (problem.error == problem::WRONG_CODE
                                    && problem.tries_left == Some(0));
                        }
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
                        if matches!(self.notice, Some(Notice::NotLoaded(_))) {
                            self.notice = None;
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
                        // Why a can wasn't added says more than that they weren't fetched again.
                        if self.unread() || !matches!(self.notice, Some(Notice::Failed(_))) {
                            self.notice = Some(Notice::NotLoaded(problem.message));
                        }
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
                        let mut effects = Vec::new();
                        if !self.cans_known || !self.unanswered.is_empty() {
                            effects.push(Effect::Cans);
                        }
                        // Its card says where it got you.
                        if !self.hidden {
                            effects.push(Effect::Leaderboard(self.ranking));
                        }
                        effects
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
                        self.hiding_problem = Some(problem.message.clone());
                        self.people_problem = Some(problem.message);
                        Vec::new()
                    }
                }
            }
        }
    }
}
