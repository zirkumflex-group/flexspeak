//! The Monster page: adding and opening cans, telling your channel, and talking to the backend
//! about the collection.

use std::path::Path;
#[cfg(not(windows))]
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::chat_panel::linkable;
#[cfg(windows)]
use crate::permissions;
use crate::{
    App, Message, SettingsPage, Tab, Task, backend_api, client, file_words, hub, monster,
    reveal_sound, ui,
};

impl App {
    pub(super) fn monster_action(&mut self, action: monster::Action) -> Task {
        self.ui.monster.leave();
        let entering = matches!(
            action,
            monster::Action::SendCode(_) | monster::Action::SendAgain
        );
        let renaming = matches!(action, monster::Action::Rename);
        let effects = self.monster.act(action);
        if entering && !effects.is_empty() {
            self.ui.monster_login_code.replace_text("");
        }
        if renaming {
            self.offer_username();
            // The step is in Settings, wherever it was asked for.
            if self.settings_page != Some(SettingsPage::Profile) {
                self.open_settings(SettingsPage::Profile);
            }
        }
        self.monster_effects(effects)
    }

    pub(super) fn monster_answer(&mut self, answer: monster::Answer) -> Task {
        let naming = matches!(self.monster.gate, Some(monster::Gate::Name { .. }));
        self.monster.nickname = self.usual_nickname().to_owned();
        let effects = self.monster.answer(answer);
        self.note_monster_use();
        if !naming {
            self.offer_username();
        }
        let task = self.monster_effects(effects);
        if std::mem::take(&mut self.monster.local_done)
            && let Some(settings) = collection_home(self.settings_path.as_deref())
        {
            self.monster.put_local_away(settings, "moved");
        }
        if std::mem::take(&mut self.monster.fresh) {
            return Task::batch([task, self.after_submit()]);
        }
        task
    }

    /// Runs what the Monster page asked for. Tests run nothing and keep the list instead.
    pub(crate) fn monster_effects(&mut self, effects: Vec<monster::Effect>) -> Task {
        #[cfg(test)]
        {
            self.monster.sent.extend(effects);
            Task::none()
        }
        #[cfg(not(test))]
        {
            let tasks: Vec<Task> = effects
                .into_iter()
                .map(|effect| self.monster_effect(effect))
                .collect();
            Task::batch(tasks)
        }
    }

    // Built in tests too, so it keeps compiling there, though tests never run it.
    #[cfg_attr(test, allow(dead_code))]
    fn monster_effect(&mut self, effect: monster::Effect) -> Task {
        use monster::{Answer, Effect};
        let Some(base) = self.monster.server.clone() else {
            return Task::none();
        };
        let server = backend_api::Server::new(&base, self.monster.session.clone());
        let answer = |answer: Answer| Message::MonsterAnswer(answer);
        match effect {
            Effect::Keep(session) => {
                self.keep_backend_session(session);
                Task::none()
            }
            Effect::Browse(url) => {
                self.open_in_browser(&url);
                Task::none()
            }
            Effect::FindIdentity => {
                let found = linkable(&self.nickname, &self.identities.kept);
                self.monster.found(found);
                Task::none()
            }
            Effect::Me => Task::perform(async move { server.me().await }, move |result| {
                answer(Answer::Me(result))
            }),
            Effect::LoginStart(email) => Task::perform(
                async move {
                    let result = server.login_start(&email).await;
                    (email, result)
                },
                move |(email, result)| answer(Answer::LoginStarted(email, result)),
            ),
            Effect::LoginFinish { email, code } => Task::perform(
                async move { server.login_finish(&email, &code).await },
                move |result| answer(Answer::LoginFinished(result)),
            ),
            Effect::LoginPasskey => {
                Task::perform(async move { server.login_passkey().await }, move |result| {
                    answer(Answer::Ticket(result))
                })
            }
            Effect::Poll { ticket, generation } => Task::perform(
                async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    server.login_poll(&ticket).await
                },
                move |result| answer(Answer::Polled(generation, result)),
            ),
            Effect::Link(uid) => {
                let kept = self.identities.kept.iter().find(|kept| kept.uid == uid);
                let (identity, source) = match kept {
                    Some(kept) => (self.identities.load(&kept.id), monster::TEAMSPEAK_SOURCE),
                    None => (client::load_identity(), monster::OWN_SOURCE),
                };
                let identity = identity.map_err(|error| backend_api::Problem {
                    error: backend_api::problem::INVALID.into(),
                    message: file_words::sentence(&error),
                    tries_left: None,
                });
                Task::perform(
                    async move { server.link_identity(&identity?, source).await },
                    move |result| answer(Answer::Linked(uid, result)),
                )
            }
            Effect::Unlink(uid) => Task::perform(
                async move {
                    let result = server.unlink(&uid).await;
                    (uid, result)
                },
                move |(uid, result)| answer(Answer::Linked(uid, result)),
            ),
            Effect::Cans => Task::perform(async move { server.cans().await }, move |result| {
                answer(Answer::Cans(result))
            }),
            Effect::Flavours => {
                let settings = self.settings_path.clone();
                Task::perform(
                    async move {
                        let flavours = server.items(monster::api::tracker::Tracker::Monster).await;
                        if let (Some(settings), Ok(flavours)) = (&settings, &flavours) {
                            monster::list::keep(settings, flavours);
                        }
                        flavours
                    },
                    move |result| answer(Answer::Flavours(result)),
                )
            }
            Effect::Add(can) => {
                Task::perform(async move { server.add_can(&can).await }, move |result| {
                    answer(Answer::Added(result))
                })
            }
            Effect::Import(cans) => {
                Task::perform(async move { server.import(&cans).await }, move |result| {
                    answer(Answer::Imported(result))
                })
            }
            Effect::Leaderboard(ranking) => Task::perform(
                async move { server.leaderboard(ranking).await },
                move |result| answer(Answer::Leaderboard(ranking, result)),
            ),
            Effect::Person(user) => Task::perform(
                async move { server.collection(user).await },
                move |result| answer(Answer::Person(user, result)),
            ),
            Effect::DeleteAccount => {
                Task::perform(async move { server.delete_me().await }, move |result| {
                    answer(Answer::Deleted(result))
                })
            }
            Effect::Hide(hidden) => Task::perform(
                async move {
                    server
                        .update_me(&backend_api::UpdateMe {
                            hidden: Some(hidden),
                            ..Default::default()
                        })
                        .await
                },
                move |result| answer(Answer::Hidden(hidden, result)),
            ),
            Effect::Name(name) => Task::perform(
                async move {
                    server
                        .update_me(&backend_api::UpdateMe {
                            name: Some(name),
                            ..Default::default()
                        })
                        .await
                },
                move |result| answer(Answer::Named(result)),
            ),
            // Nothing waits on it: the app has forgotten the session either way.
            Effect::SignOut(session) => Task::perform(
                async move {
                    let server = backend_api::Server::new(&base, Some(session));
                    if let Err(problem) = server.sign_out().await {
                        tracing::warn!("Signing out on the server failed: {}", problem.message);
                    }
                },
                |()| Message::MonsterSignInTyped,
            ),
        }
    }

    pub(super) fn monster_warm(&mut self) -> Task {
        if self.onboarding.is_some() {
            return Task::none();
        }
        let effects = if self.monster.online() {
            // Cans kept here that never reached the account go to it now.
            if self.monster.session.is_some() {
                self.monster
                    .read(collection_home(self.settings_path.as_deref()));
            }
            self.monster.warm()
        } else {
            // Only a collection already kept: launch never makes the file.
            if let Some(path) = collection_home(self.settings_path.as_deref())
                && monster::path(path).exists()
            {
                self.monster.read(Some(path));
            }
            Vec::new()
        };
        self.watch_caffeine();
        self.monster_effects(effects)
    }

    /// Opens a web page in the system browser.
    fn open_in_browser(&mut self, url: &str) {
        // Windows is handed the address itself: `explorer` can't be trusted with the part
        // after `#`, where the passkey page's ticket rides.
        #[cfg(windows)]
        let opened = permissions::shell_open(url);
        #[cfg(not(windows))]
        let opened = {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            Command::new(opener)
                .arg(url)
                .spawn()
                .map(|mut child| {
                    // Waited on elsewhere so it can't linger as a zombie.
                    std::thread::spawn(move || child.wait());
                })
                .inspect_err(|error| tracing::warn!(%error, opener, "no browser"))
                .is_ok()
        };
        if !opened {
            self.monster.gate_problem = Some("Your browser didn't open. Try again.".into());
        }
    }

    pub(super) fn monster_add(&mut self, flavour: usize) -> Task {
        self.monster.confirming = None;
        self.ui.monster.offered = None;
        // A can tapped while another is being opened waits for it to finish.
        if self.monster.reveal.is_some() {
            return Task::none();
        }
        let now = crate::clock::timestamp();
        if self.monster.online() {
            let effects = self.monster.add_online(flavour, now);
            return self.monster_effects(effects);
        }
        self.monster.add(flavour, now);
        self.after_submit()
    }

    /// A newly added can gets opened, if you are there to see it.
    fn after_submit(&mut self) -> Task {
        if !matches!(self.monster.notice, Some(monster::Notice::Added(_))) {
            return Task::none();
        }
        // The Add panel goes back to what is likely next. After a can that couldn't be added it
        // stays as it was, ready for another try.
        self.ui.monster.added();
        self.monster.query.clear();
        let Some(identity) = self.monster.selected.clone() else {
            return Task::none();
        };
        // One still waiting to be told, from an opening that never got to its end, goes first.
        let earlier = self.announce_card();
        self.announce = self
            .monster
            .cans
            .iter()
            .find(|can| can.identity() == identity)
            .map(monster::Can::unboxed);
        let watched = self.opening_shows(&identity);
        let began = watched && self.begin_reveal(identity, false);
        if began {
            return earlier;
        }
        // Nothing to wait for: tell the channel now.
        Task::batch([earlier, self.announce_card()])
    }

    /// Whether an opening of this card would be on screen: the page is open, on a part that
    /// shows it, with nothing over it, in a window that can be seen.
    fn opening_shows(&self, identity: &str) -> bool {
        self.tab == Tab::Monster
            && self.onboarding.is_none()
            && self.settings_page.is_none()
            && !self.ui.unseen
            && self.monster.opens_here(identity)
    }

    /// Shows how a month went on the leaderboard, from its arrows or the winners' shelf below.
    pub(super) fn monster_month(&mut self, month: monster::Month) -> Task {
        self.ui.monster.leave();
        let now = monster::Month::of(crate::clock::timestamp());
        self.ui.monster.month = Some(month).filter(|month| *month != now);
        let effects = if self.monster.ranking == monster::Ranking::Month {
            Vec::new()
        } else {
            self.monster.rank(monster::Ranking::Month)
        };
        Task::batch([
            self.monster_effects(effects),
            Task::ScrollTo(
                "monster-scroll-leaderboard",
                "monster-leaderboard-head".into(),
            ),
        ])
    }

    /// Starts opening a card, with its sound. With animations off there is nothing
    /// to watch: the card is just there, with a short sound, and this returns false.
    fn begin_reveal(&mut self, identity: String, again: bool) -> bool {
        let still = self.appearance.disable_animations || self.ui.reduced_motion;
        let Some(reveal) = self.monster.start_reveal(identity, again) else {
            return false;
        };
        self.ui.monster.show_stage = true;
        let reveal = reveal.clone();
        let (output, volume) = (self.output.clone(), self.playback_volume.percent());
        self.reveal_sound = Some(if still {
            self.monster.reveal = None;
            reveal_sound::play_chime(reveal.rarity, output, volume)
        } else {
            reveal_sound::play(&reveal, output, volume)
        });
        !still
    }

    pub(super) fn monster_reveal_tick(&mut self) -> Task {
        if self.monster.reveal.is_none() {
            return Task::none();
        }
        if self.monster.advance_reveal().is_none() {
            // The last of the sound rings on over the page as it comes back.
            return self.announce_card();
        }
        Task::none()
    }

    pub(super) fn monster_reveal_skip(&mut self) -> Task {
        if self.monster.reveal.is_none() {
            return Task::none();
        }
        match self.monster.skip_reveal() {
            Some(_) => self.sound_reveal(),
            None => return self.finish_reveal(),
        }
        Task::none()
    }

    pub(super) fn monster_replay(&mut self, identity: String) {
        let free = self.monster.reveal.is_none() && !self.monster.adding;
        if free && self.opening_shows(&identity) {
            self.ui.monster.viewing = None;
            self.begin_reveal(identity, true);
        }
    }

    /// The rest of the card's sound, from the beat it is at after a skip.
    fn sound_reveal(&mut self) {
        if let Some(reveal) = &self.monster.reveal {
            self.reveal_sound = Some(reveal_sound::play(
                reveal,
                self.output.clone(),
                self.playback_volume.percent(),
            ));
        }
    }

    /// Ends an opening wherever it is, because you left it: the sound fades, the card is in the
    /// collection, and your channel hears about it.
    pub(super) fn finish_reveal(&mut self) -> Task {
        self.monster.reveal = None;
        self.reveal_sound = None;
        self.announce_card()
    }

    /// Whether a card is being opened where nobody can see it any more: the page was left for
    /// another one or for another part of it, Settings covers it, the window went to the tray,
    /// or its can is gone. It would play on unseen, and stand half open when you come back, so
    /// `update` finishes it, whichever message it was that hid it.
    pub(super) fn reveal_unseen(&self) -> bool {
        let reveal = self.monster.reveal.as_ref();
        reveal.is_some_and(|reveal| !self.opening_shows(&reveal.identity))
    }

    /// Tells your channel about the card just opened, once, whatever its rarity. Only when the
    /// account has the identity you're connected with linked, and not with that switched off.
    fn announce_card(&mut self) -> Task {
        let Some(card) = self.announce.take().filter(|_| self.announce_cards) else {
            return Task::none();
        };
        if !self.server().connected || self.loopback {
            return Task::none();
        }
        let Some(own) = self
            .server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
            .map(|member| (member.id, member.uid.clone()))
        else {
            return Task::none();
        };
        // A TeamSpeak 6 server shows your row by a uid the account doesn't keep, so the key of the
        // identity you're there with decides.
        let linked = self.monster.linked(&own.1)
            || match self.server().identity.clone() {
                Some(key) => Some(key),
                None => self.own_key(),
            }
            .is_some_and(|key| self.monster.linked_key(&key, &own.1));
        if !linked {
            return Task::none();
        }
        // Every card goes to your channel: most servers don't let people write to server chat.
        let target = client::ChatTarget::Channel;
        if !self.command(client::Command::Chat(target, card.announcement(), None)) {
            return Task::none();
        }
        self.light(own.0, card)
    }

    pub(super) fn set_announce_cards(&mut self, on: bool) {
        self.announce_cards = on;
        self.save_preference(
            |saved| saved.announce_cards = on,
            "The choice applies for now but was not saved",
        );
    }

    /// Someone's card line arrived: their row lights up and, for anyone but you, the chime
    /// plays (you heard the whole reveal already).
    pub(super) fn card_heard(
        &mut self,
        id: hub::SessionId,
        client: u16,
        own: bool,
        card: monster::Unboxed,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let deafened = session.deafened;
        session
            .unboxed
            .insert(client, monster::Lit::new(card.clone()));
        let volume = f32::from(self.playback_volume.percent()) * self.sounds.gain();
        if !own && !deafened && self.active == Some(id) && self.sound_cues && volume > 0.0 {
            self.unbox_sound = Some(reveal_sound::play_chime(
                card.rarity,
                self.output.clone(),
                volume.round().min(255.0) as u8,
            ));
        }
        if std::mem::replace(&mut self.unbox_ticking, true) {
            return Task::none();
        }
        Self::unbox_tick()
    }

    /// Lights a row for a card its person opened, and keeps the pulse going.
    fn light(&mut self, client: u16, card: monster::Unboxed) -> Task {
        self.server_mut()
            .unboxed
            .insert(client, monster::Lit::new(card));
        if std::mem::replace(&mut self.unbox_ticking, true) {
            return Task::none();
        }
        Self::unbox_tick()
    }

    fn unbox_tick() -> Task {
        Task::Perform(Box::new(|| {
            std::thread::sleep(monster::PULSE);
            Message::UnboxTick
        }))
    }

    pub(super) fn advance_unboxing(&mut self) -> Task {
        let now = Instant::now();
        let mut lit = false;
        for session in self
            .sessions
            .iter_mut()
            .chain(std::iter::once(&mut self.home))
        {
            session
                .unboxed
                .retain(|_, row| row.glow(now - row.at).is_some());
            lit |= !session.unboxed.is_empty();
        }
        self.unbox_ticking = lit;
        if lit {
            return Self::unbox_tick();
        }
        Task::none()
    }

    pub(crate) fn sync_page_visibility(&self) {
        let normal = self.onboarding.is_none();
        // Statistics and the Monster page cover the server view without ending its streams:
        // your share and the ones you watch keep running and are there again on the way back.
        let server_view = normal && matches!(self.tab, Tab::Home | Tab::Statistics | Tab::Monster);
        self.server()
            .streaming
            .visible
            .store(server_view, Ordering::Relaxed);
        self.channel_health_visible
            .store(server_view, Ordering::Relaxed);
    }

    /// Back to the stage from the collection, for what only shows there.
    pub(super) fn leave_collection(&mut self) {
        if self.tab == Tab::Monster {
            let _ = self.update(Message::ShowTab(Tab::Home));
        }
    }
}

/// Where your cans are kept: beside the settings. A tooling run (`--scene`, …) has no such
/// place. Its collection is made up and lasts as long as its window, so it neither reads yours
/// nor adds to it.
pub(super) fn collection_home(settings: Option<&Path>) -> Option<&Path> {
    settings.filter(|_| !ui::tooling())
}
