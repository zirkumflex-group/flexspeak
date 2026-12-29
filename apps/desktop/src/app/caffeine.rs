//! Your caffeine level: the notice when it runs low, and the levels beside other people's names.

use std::time::Instant;

use super::notices::Toast;
use crate::{App, Message, Task, backend_api, client, monster, notify, settings};

impl App {
    /// Your caffeine at `now` (Unix seconds), from your own cans.
    pub(crate) fn own_caffeine(&self, now: i64) -> monster::Caffeine {
        monster::Caffeine::new(&self.monster.cans, now).weighing(self.caffeine_weight)
    }

    /// The level to show beside this member's name, in mg: yours from your cans, anyone
    /// else's from what the collection server told. `None` when the setting is off, nothing
    /// is known, or there is next to none.
    pub(crate) fn caffeine_beside(&self, member: &client::Member, now: i64) -> Option<f32> {
        if !self.caffeine.beside_names || !self.monster_on() {
            return None;
        }
        let level = if member.is_self {
            self.own_caffeine(now).mg(now)
        } else {
            self.levels.of(&member.uid, now)?.mg(now)
        };
        (level >= monster::CAFFEINE_TRACE_MG).then_some(level)
    }

    /// Works out again when your level falls under the notice's, after your cans or the
    /// switches changed. Heading back above it, or switched off, a notice still up goes away.
    pub(crate) fn watch_caffeine(&mut self) {
        let now = chrono::Utc::now().timestamp();
        let own = self.own_caffeine(now);
        let low = self.caffeine.low() as f32;
        let watched = self.caffeine.low_notice && self.monster_on();
        self.caffeine_low_at = watched.then(|| own.falls_below(low, now)).flatten();
        // A can just opened is still under it, and on its way back over.
        if !watched || self.caffeine_low_at.is_some() {
            self.caffeine_low = false;
        }
    }

    /// What the caffeine estimate needs done at this tick: the low notice once its time has
    /// come, and a request for the levels of the people in view when one is due.
    pub(crate) fn caffeine_tick(&mut self, now: Instant) -> Vec<Message> {
        let mut due = Vec::new();
        if self
            .caffeine_low_at
            .is_some_and(|at| chrono::Utc::now().timestamp() >= at)
        {
            due.push(Message::CaffeineLow);
        }
        if self.caffeine.beside_names
            && self.monster_on()
            && self.monster.online()
            && self.monster.session.is_some()
        {
            let members: Vec<&str> = self
                .sessions
                .iter()
                .chain(std::iter::once(&self.home))
                .filter(|session| session.connected)
                .flat_map(|session| &session.state.channels)
                .flat_map(|channel| &channel.members)
                .filter(|member| !member.is_self && !member.uid.is_empty())
                .map(|member| member.uid.as_str())
                .collect();
            if let Some(query) = self.levels.request(&members, now) {
                due.push(Message::CaffeineAsk(query));
            }
        }
        due
    }

    pub(super) fn tell_caffeine_low(&mut self) {
        let was_due = self.caffeine_low_at.is_some();
        self.watch_caffeine();
        // Still above it (the clock was set back): the new time stands.
        if was_due && self.caffeine_low_at.is_none() && self.caffeine.low_notice {
            self.caffeine_low = true;
            tracing::info!(
                target: "flexspeak::monster",
                under_mg = self.caffeine.low(),
                "caffeine low"
            );
            self.background_attention(
                None,
                Some(Toast {
                    title: "Caffeine running dangerously low".into(),
                    body: format!("You're under {} mg. Time for a can?", self.caffeine.low()),
                    about: notify::About::Caffeine,
                }),
            );
        }
    }

    /// Asks the collection server when the people in view drank their recent cans.
    pub(super) fn ask_levels(&mut self, query: backend_api::api::CaffeineQuery) -> Task {
        let Some(base) = self.monster.server.clone() else {
            return Task::none();
        };
        let server = backend_api::Server::new(&base, self.monster.session.clone());
        Task::perform(
            async move { server.caffeine(&query).await },
            Message::CaffeineLevels,
        )
    }

    pub(super) fn take_caffeine_levels(
        &mut self,
        result: Result<backend_api::api::CaffeineLevels, backend_api::Problem>,
    ) -> Task {
        if let Err(problem) = &result
            && problem.error == backend_api::problem::SIGNED_OUT
        {
            self.levels.answer(result);
            let effects = self.monster.session_ended();
            return self.monster_effects(effects);
        }
        self.levels.answer(result);
        Task::none()
    }

    pub(super) fn set_caffeine_options(&mut self, options: settings::Caffeine) {
        if !options.beside_names {
            self.levels.clear();
        }
        // The mark is saved as its options fold away or the app quits, not at every
        // step of the slider; a switch is saved at once.
        let slid = settings::Caffeine {
            low_mg: self.caffeine.low_mg,
            ..options
        } == self.caffeine;
        self.caffeine = options;
        self.caffeine_unsaved = true;
        self.watch_caffeine();
        if !slid {
            self.save_caffeine();
        }
    }

    pub(super) fn set_caffeine_weight(&mut self, weight: Option<u32>) {
        // As with the mark: a drag is saved once its options fold away or the app
        // quits, and the switch at once.
        let switched = weight.is_some() != self.caffeine_weight.is_some();
        self.caffeine_weight = weight.map(|kg| {
            kg.clamp(
                *monster::CAFFEINE_WEIGHT_RANGE.start(),
                *monster::CAFFEINE_WEIGHT_RANGE.end(),
            )
        });
        self.caffeine_unsaved = true;
        self.watch_caffeine();
        if switched {
            self.save_caffeine();
        }
    }

    /// Saves the caffeine switches and mark, if they changed since they were last saved.
    pub(super) fn save_caffeine(&mut self) {
        if !std::mem::take(&mut self.caffeine_unsaved) || self.onboarding.is_some() {
            return;
        }
        let (options, weight) = (self.caffeine, self.caffeine_weight);
        self.save_preference(
            |saved| {
                saved.caffeine = options;
                saved.caffeine_weight_kg = weight;
            },
            "The caffeine choice applies for now but was not saved",
        );
    }
}
