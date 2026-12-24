//! Usage data and problem reports on the app's side: what is going on right now for the
//! counter ([`crate::recap`]), sending what is due, and the card that starts both.

use std::time::Instant;

use flexspeak_api::usage::Metric;

use crate::alerts::Source;
use crate::recap::{self, Channel, Moment, Other, Person, Place, Signed, Wall};
use crate::streaming::{Phase, publishing};
use crate::{App, ServerSession, Task, chat, chat_preview, monster};
#[cfg(not(test))]
use crate::{Message, backend_api, reports};

/// This build, as `session start` names it.
pub fn build() -> &'static str {
    option_env!("NATIVE_VOICE_BUILD_NUMBER").unwrap_or("development")
}

/// What is going on in the channel you are in on a server.
fn place(session: &ServerSession) -> Place<'_> {
    let members = session.state.current_members();
    let person = |id: u16| {
        (session.state.channels.iter())
            .flat_map(|channel| &channel.members)
            .find(|member| member.id == id)
            .map(|member| Person {
                uid: &member.uid,
                name: &member.name,
            })
    };
    let mut place = Place {
        server: session.id.0,
        deafened: session.deafened,
        ..Place::default()
    };
    if let Some(channel) = &session.state.current {
        place.room = Channel {
            server: &session.state.server_uid,
            server_name: &session.state.server,
            id: channel.id,
            name: channel.title(),
        };
    }
    for member in members {
        let talking = session.talking.contains(&member.id);
        if member.is_self {
            place.you_talk = talking;
        } else if session.music_bots.contains(&member.id) {
            place.music |= talking;
        } else if !member.system {
            place.others.push(Other {
                person: Person {
                    uid: &member.uid,
                    name: &member.name,
                },
                talking,
            });
        }
    }
    let shares = &session.streaming.sharing.shares;
    for share in shares.iter().filter(|share| share.live) {
        let camera = (share.kind.as_ref()).is_some_and(publishing::SourceKind::is_camera);
        place.shares.push((share.key, camera));
    }
    // Somebody watching two of your shares is one viewer.
    let mut viewers: Vec<u16> = (shares.iter().filter(|share| share.live))
        .flat_map(|share| &share.viewers)
        .filter(|(_, _, ready)| *ready)
        .map(|(id, _, _)| *id)
        .collect();
    viewers.sort_unstable();
    viewers.dedup();
    place.viewers = viewers.into_iter().filter_map(person).collect();
    place.watches = (session.streaming.watching.iter())
        // One of your own isn't watched, and one that nobody looks at rests.
        .filter(|watch| {
            watch.own.is_none() && watch.phase == Phase::Receiving && !watch.stats.resting
        })
        .filter_map(|watch| Some((watch.stream.id.as_str(), person(watch.stream.publisher)?)))
        .collect();
    place
}

impl App {
    /// Once a second: counts what is going on, and sends what is due.
    pub(crate) fn recap_tick(&mut self, now: Instant) -> Vec<Task> {
        let talked = self.hub.talked();
        let mut recap = std::mem::take(&mut self.recap);
        if let Some(me) = &self.monster.me {
            recap.account(me.id);
        }
        let wall = Wall::now();
        if recap.counting() {
            let places = if self.loopback {
                Vec::new()
            } else {
                (self.sessions.iter())
                    .filter(|session| session.connected && !session.stopping)
                    .map(place)
                    .collect()
            };
            recap.look(now, wall, &Moment { talked, places });
        }
        let signed = match (&self.monster.session, &self.monster.me) {
            _ if !self.monster.online() || self.onboarding.is_some() => Signed::Out,
            (Some(_), Some(me)) => Signed::As(me.id),
            (Some(_), None) => Signed::In,
            (None, _) => Signed::Out,
        };
        let effect = recap.next(now, wall.unix, signed);
        self.recap = recap;
        let mut tasks: Vec<Task> = effect.map(|e| self.recap_effect(e)).into_iter().collect();
        tasks.extend(self.reports_tick(now));
        tasks
    }

    /// Counts something that just happened.
    pub(crate) fn recap_note(&mut self, metric: Metric, count: u64) {
        self.recap.note(metric, count, Wall::now());
    }

    /// Asks the server what the counter wants. Tests ask nothing and keep the list instead.
    fn recap_effect(&mut self, effect: recap::Effect) -> Task {
        #[cfg(test)]
        {
            self.recap_sent.push(effect);
            Task::none()
        }
        #[cfg(not(test))]
        {
            use recap::{Answer, Effect};
            let Some(base) = self.monster.server.clone() else {
                return Task::none();
            };
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            let generation = self.recap.generation();
            let answer = move |answer| Message::RecapAnswer(generation, answer);
            match effect {
                Effect::WhoAmI => self.monster_effects(vec![monster::Effect::Me]),
                Effect::Agree(agree) => Task::perform(
                    async move { server.agree_usage(&agree).await },
                    move |result| answer(Answer::Agreed(result)),
                ),
                Effect::Report(report) => {
                    let days = report.days.iter().map(|day| day.day).collect();
                    Task::perform(
                        async move { server.report_usage(&report).await },
                        move |result| answer(Answer::Reported(days, result)),
                    )
                }
                Effect::Erase => {
                    Task::perform(async move { server.delete_usage().await }, move |result| {
                        answer(Answer::Erased(result))
                    })
                }
            }
        }
    }

    pub(crate) fn recap_answered(&mut self, generation: u64, answer: recap::Answer) -> Task {
        if self.recap.answered(Instant::now(), generation, answer) {
            let effects = self.monster.session_ended();
            return self.monster_effects(effects);
        }
        Task::none()
    }

    /// Whether the card about usage data and problem reports is up, and which of the two it is
    /// about: those not switched in Settings yet. Another account signing in here only has its
    /// usage data to say OK to.
    pub(crate) fn data_notice(&self) -> Option<DataNotice> {
        if !self.monster.online() || self.onboarding.is_some() || self.saved.is_none() {
            return None;
        }
        let notice = DataNotice {
            usage: self.recap.asks(),
            reports: self.problem_reports.is_none(),
        };
        (notice.usage || notice.reports).then_some(notice)
    }

    /// OK, to whatever it was about.
    pub(crate) fn data_notice_ok(&mut self) {
        let Some(notice) = self.data_notice() else {
            return;
        };
        if notice.reports {
            self.set_problem_reports(true);
        }
        // Last, as the settings saved for the other one would take its problem back.
        if notice.usage {
            self.set_usage_data(true);
        }
    }

    pub(crate) fn set_usage_data(&mut self, on: bool) {
        if !self.recap.answer(on) {
            self.alerts.raise(
                Source::SettingsSave,
                "Your choice about usage data holds until you quit",
            );
        }
    }

    pub(crate) fn usage_data_not_deleted(&mut self) {
        self.alerts.raise(
            Source::SettingsSave,
            "The usage data couldn't be deleted from this computer. Try again.",
        );
    }

    pub(crate) fn set_problem_reports(&mut self, on: bool) {
        let was = self.problem_reports.replace(on);
        self.save_preference(
            |saved| saved.problem_reports = Some(on),
            "Your choice about problem reports holds until you quit",
        );
        // On from now on, whatever is left from an earlier time.
        if on && was != Some(true) {
            self.reports_chosen(false);
        }
        self.reports_chosen(on);
        tracing::info!(target: "flexspeak::reports", on, "problem reports");
    }

    /// What reports.json is to hold from now on.
    pub(crate) fn reports_chosen(&mut self, on: bool) {
        if let Some(path) = &self.settings_path
            && !crate::ui::tooling()
        {
            self.reports.choose(path, on);
        }
    }

    /// Looks through finished runs' logs once after launch, and sends what went wrong in them.
    fn reports_tick(&mut self, now: Instant) -> Option<Task> {
        if self.problem_reports != Some(true) || self.onboarding.is_some() || crate::ui::tooling() {
            return None;
        }
        let base = self.monster.server.clone()?;
        let job = self.reports.due(self.settings_path.as_deref()?, now)?;
        #[cfg(test)]
        {
            let _ = (base, job);
            None
        }
        #[cfg(not(test))]
        Some(Task::perform(
            reports::run(job, backend_api::Server::new(&base, None)),
            Message::ReportsSent,
        ))
    }

    /// Whether this line of yours is one for the recap: said to a channel or the server, and
    /// neither a file's link nor a card's announcement.
    pub(crate) fn counts_as_message(incoming: &chat::Incoming) -> bool {
        incoming.own
            && matches!(incoming.scope, chat::Scope::Channel | chat::Scope::Server)
            && monster::Unboxed::parse(&incoming.text).is_none()
            && chat_preview::Shared::parse(&chat::plain(&incoming.text)).is_none()
    }
}

/// What the card is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataNotice {
    pub usage: bool,
    pub reports: bool,
}

#[cfg(test)]
mod tests;
