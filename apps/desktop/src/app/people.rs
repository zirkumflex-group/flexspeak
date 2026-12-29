//! Other people on the server: picking them, poking, moving and kicking them, their groups, their
//! volume for you, and how their connection does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::alerts::Source;
use crate::{App, Message, Task, batches, chat, client, settings, ui, usage};

/// Somebody an open dialog is about. A server that restarts gives its client numbers out
/// afresh, so by the time you press the button the number alone could be somebody else's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub id: u16,
    /// Empty if the server hadn't said when the dialog opened.
    pub uid: String,
    pub name: String,
}

impl Person {
    pub(crate) fn of(member: &client::Member) -> Self {
        Self {
            id: member.id,
            uid: member.uid.clone(),
            name: member.name.clone(),
        }
    }

    /// Whether all of these are among the `earlier` people, whatever they are called by now. Of
    /// several, those it worked for may be gone or need nothing more.
    fn among(these: &[Self], earlier: &[Self]) -> bool {
        let known = |person: &Self| {
            (earlier.iter()).any(|other| other.id == person.id && other.uid == person.uid)
        };
        !these.is_empty() && these.iter().all(known)
    }

    /// Whether they are still there, under that number.
    pub(super) fn is_in(&self, state: &client::Snapshot) -> bool {
        let mut members = state.channels.iter().flat_map(|channel| &channel.members);
        members
            .any(|member| member.id == self.id && (self.uid.is_empty() || member.uid == self.uid))
    }
}

/// Names as a sentence lists them: “A”, “A and B”, “A, B and C”.
pub fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What a click on somebody in the tree does to who is picked, as in a list of files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Them alone, or nobody if they were that already.
    Only,
    /// ⌘/Ctrl: them too, or no longer them.
    Toggle,
    /// Shift: everybody from the one clicked last to them, and nobody else.
    Range,
    /// Both: the same, beside those picked already.
    AddRange,
}

impl Pick {
    pub(crate) fn with(mods: rune::Mods) -> Self {
        match (mods.shift, mods.cmd) {
            (false, false) => Self::Only,
            (false, true) => Self::Toggle,
            (true, false) => Self::Range,
            (true, true) => Self::AddRange,
        }
    }
}

/// How long a message to be away with can be: what TeamSpeak's servers take.
pub const AWAY_LENGTH: usize = 80;

/// A poke being written to one or several people.
#[derive(Debug, Clone, Default)]
pub struct PokeDraft {
    pub people: Vec<Person>,
    pub message: String,
}

impl PokeDraft {
    /// Whom it goes to, as the dialog's title says it.
    pub(crate) fn names(&self) -> String {
        let names: Vec<_> = (self.people.iter())
            .map(|person| person.name.as_str())
            .collect();
        batches::named(&names)
    }
}

/// A kick or ban, waiting for its reason and confirmation.
#[derive(Debug, Clone)]
pub struct ModerationDraft {
    pub people: Vec<Person>,
    pub action: client::Moderation,
    pub reason: String,
}

/// The dialog with somebody's groups; each tick applies to everyone in `people` at once.
#[derive(Debug, Clone, Default)]
pub struct GroupEditDraft {
    pub people: Vec<Person>,
    pub tab: ui::GroupsTab,
    /// What the list is narrowed to.
    pub query: String,
    /// The server groups any of them was in as the dialog opened, which stand first in it, and
    /// the channel groups.
    pub held: BTreeSet<u64>,
    pub held_here: BTreeSet<u64>,
    /// The server groups touched so far: added when true, removed when false.
    pub wanted: BTreeMap<u64, bool>,
    pub channel_group: Option<u64>,
    /// Why the last change wasn't made. Notices are out of sight behind the dialog.
    pub problem: Option<String>,
}

impl GroupEditDraft {
    pub(crate) fn ids(&self) -> Vec<u16> {
        self.people.iter().map(|person| person.id).collect()
    }
}

/// Whether the people being edited hold a server group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupMark {
    On,
    Off,
    Mixed,
}

impl GroupMark {
    pub(crate) fn of(wanted: Option<bool>, held: GroupMark) -> GroupMark {
        match wanted {
            Some(true) => GroupMark::On,
            Some(false) => GroupMark::Off,
            None => held,
        }
    }
}

impl App {
    pub(crate) fn find_member(&self, id: u16) -> Option<&client::Member> {
        self.server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.id == id)
    }

    pub(crate) fn member_channel(&self, id: u16) -> Option<u64> {
        self.server()
            .state
            .channels
            .iter()
            .find(|channel| channel.members.iter().any(|member| member.id == id))
            .map(|channel| channel.id)
    }

    pub(crate) fn own_id(&self) -> Option<u16> {
        self.server().own_id()
    }

    /// These people but for yourself, as a dialog about them keeps them.
    fn others(&self, ids: &[u16]) -> Vec<Person> {
        let members = ids.iter().filter_map(|id| self.find_member(*id));
        members
            .filter(|member| !member.is_self)
            .map(Person::of)
            .collect()
    }

    /// The client numbers of those of these people who are still there, to do something about
    /// them that `source` tells the problems of. Nothing without a connection, which the window
    /// says already, and nothing but word of it once all of them have left.
    fn reachable(&mut self, people: &[Person], source: Source) -> Option<Vec<u16>> {
        if !self.live() {
            return None;
        }
        self.begin_alert(source);
        let state = &self.server().state;
        let there = people.iter().filter(|person| person.is_in(state));
        let ids: Vec<u16> = there.map(|person| person.id).collect();
        if ids.is_empty() {
            self.raise_active(source, client::sentence(client::GONE));
            return None;
        }
        Some(ids)
    }

    pub(super) fn select_member(&mut self, id: u16, pick: Pick) {
        let server = self.server_mut();
        if matches!(pick, Pick::Range | Pick::AddRange)
            && let Some(range) = server.range_to(id)
        {
            // It still starts where it did, so the next Shift-click makes it longer or shorter.
            if pick == Pick::Range {
                server.selected_members.clear();
            }
            server.selected_members.extend(range);
            return;
        }
        let picked = &mut server.selected_members;
        match pick {
            Pick::Toggle if picked.remove(&id) => {}
            Pick::Toggle | Pick::AddRange => {
                picked.insert(id);
            }
            Pick::Only if picked.len() == 1 && picked.contains(&id) => picked.clear(),
            Pick::Only | Pick::Range => *picked = BTreeSet::from([id]),
        }
        server.picked_last = Some(id);
    }

    pub(super) fn select_client(&mut self, id: Option<u16>) {
        if id.is_some_and(|id| {
            !self
                .server()
                .state
                .current_members()
                .iter()
                .any(|member| member.id == id)
        }) {
            return;
        }
        self.server_mut().clear_client_details();
        self.server_mut().expanded_client = id;
    }

    pub(super) fn toggle_client(&mut self, id: u16) {
        if self.server().connected
            && !self.loopback
            && !self.server().stopping
            && self
                .server()
                .state
                .current_members()
                .iter()
                .any(|member| member.id == id)
        {
            self.select_client((self.server().expanded_client != Some(id)).then_some(id));
        }
    }

    pub(crate) fn can_request_join(&self, id: u64) -> bool {
        self.server().can_request_join(self.loopback, id)
    }

    /// Whether these clients can be moved: the server hasn't denied it for any of them.
    pub(crate) fn can_move(&self, ids: &[u16]) -> bool {
        self.server().connected
            && !self.loopback
            && !self.server().stopping
            && !ids.is_empty()
            && ids.iter().all(|id| {
                self.find_member(*id)
                    .is_some_and(|member| member.is_self || member.can_move != Some(false))
            })
    }

    pub(super) fn move_members(&mut self, ids: Vec<u16>, channel: u64) -> Task {
        if !(self.live()) {
            return Task::none();
        }
        self.server_mut().selected_members.clear();
        let own = self.own_id();
        let others: Vec<u16> = ids
            .iter()
            .copied()
            .filter(|id| Some(*id) != own && self.member_channel(*id) != Some(channel))
            .collect();
        if !others.is_empty() {
            self.begin_alert(Source::Move);
            self.command(client::Command::Move(others, channel));
        }
        if own.is_some_and(|own| ids.contains(&own)) {
            return self.update(Message::Join(channel));
        }
        Task::none()
    }

    /// Whom Move Everyone Here takes along: those in your channel and yourself, but for the ones
    /// the server has said you may not move, who come second.
    pub(crate) fn your_channel_moves(&self) -> (Vec<u16>, Vec<&client::Member>) {
        let members = self.server().state.current_members();
        let (go, stay): (Vec<_>, Vec<_>) =
            (members.iter()).partition(|member| member.is_self || member.can_move != Some(false));
        (go.iter().map(|member| member.id).collect(), stay)
    }

    pub(super) fn poke_people(&mut self, ids: Vec<u16>) -> Task {
        let people = self.others(&ids);
        if self.live() && !people.is_empty() {
            let server = self.server_mut();
            // What the server refused the last time waits here for them.
            let sent = (server.poke_sent).take_if(|sent| Person::among(&people, &sent.people));
            server.poke = Some(PokeDraft {
                people,
                message: sent.map(|sent| sent.message).unwrap_or_default(),
            });
            return Task::Focus(ui::Field::PokeMessage);
        }
        Task::none()
    }

    /// It shows in the conversation, and counts, once the server has taken it. Until then the
    /// draft is kept: the dialog for the same people brings it back.
    pub(super) fn submit_poke(&mut self) {
        if let Some(draft) = self.server().poke.clone()
            && let Some(ids) = self.reachable(&draft.people, Source::Poke)
            && self.command(client::Command::Poke(ids, draft.message.clone()))
        {
            let server = self.server_mut();
            server.poke = None;
            server.poke_sent = Some(draft);
            server.pokes_unanswered += 1;
        }
    }

    /// Closes somebody's pokes, and hands back what was written on their card. The field that is
    /// on the next one then waits to be pressed, so that nothing typed on goes to them.
    pub(super) fn close_poke(&mut self, key: &str) -> String {
        let pokes = &mut self.server_mut().pokes;
        let had_field = pokes.to() == Some(key);
        let written = pokes.close(key);
        if had_field {
            self.ui.poke_reply.focused = false;
        }
        written
    }

    /// Sends what was written on a poke's card as a private message, and closes the card. It
    /// stays, with what is on it, where they can't be written to.
    pub(super) fn send_poke_reply(&mut self) {
        let pokes = &self.server().pokes;
        let written = pokes.draft().to_owned();
        let Some(key) = pokes.to().map(str::to_owned) else {
            return;
        };
        let scope = chat::Scope::Private(key.clone());
        let (Some(text), Some(target)) = (chat::outgoing(&written), self.chat_target(&scope))
        else {
            return;
        };
        self.begin_alert(Source::Chat);
        let number = self.server_mut().chat.number();
        if self.command(client::Command::Chat(target, text.clone(), Some(number))) {
            let chat = &mut self.server_mut().chat;
            chat.sent_beside(number, scope, &text, &written, Instant::now());
            self.close_poke(&key);
        }
    }

    /// Opens the conversation with whoever poked you, with what was written on their card in its
    /// box, under what waits there already. The card stays where there is none to open, and with
    /// its words where the box can't take them.
    pub(super) fn open_poke_chat(&mut self, key: &str) {
        let pokes = &self.server().pokes;
        let Some(name) = (pokes.iter().rfind(|poke| poke.key == key)).map(|poke| poke.from.clone())
        else {
            return;
        };
        let known = self.server().chat.peer(key).is_some() || self.private_target(key).is_some();
        if !self.live() || !known {
            return;
        }
        self.chat_come_back();
        self.chat_write_to(key.to_owned(), &name);
        let server = self.server_mut();
        let (chat, written) = (&mut server.chat, server.pokes.written(key));
        if !written.trim().is_empty() {
            let draft = if chat.draft.trim().is_empty() {
                written.to_owned()
            } else {
                format!("{}\n{written}", chat.draft)
            };
            let theirs = chat.target == chat::Scope::Private(key.to_owned());
            if !theirs || draft.len() > chat::MAX_BYTES {
                return;
            }
            chat.draft = draft;
        }
        self.close_poke(key);
    }

    pub(super) fn open_moderation(&mut self, ids: Vec<u16>, action: client::Moderation) -> Task {
        let people = self.others(&ids);
        if self.live() && !people.is_empty() {
            use std::mem::discriminant;
            let server = self.server_mut();
            // As for a poke. A ban has its length back too.
            let sent = server.moderation_sent.take_if(|sent| {
                discriminant(&sent.action) == discriminant(&action)
                    && Person::among(&people, &sent.people)
            });
            let (action, reason) =
                sent.map_or((action, String::new()), |sent| (sent.action, sent.reason));
            server.moderation = Some(ModerationDraft {
                people,
                action,
                reason,
            });
            return Task::Focus(ui::Field::ModerationReason);
        }
        Task::none()
    }

    pub(super) fn submit_moderation(&mut self) {
        if let Some(draft) = self.server().moderation.clone()
            && let Some(ids) = self.reachable(&draft.people, Source::Moderate)
            && self.command(client::Command::Moderate(
                ids,
                draft.action,
                draft.reason.clone(),
            ))
        {
            let server = self.server_mut();
            server.selected_members.clear();
            server.moderation = None;
            server.moderation_sent = Some(draft);
            server.moderations_unanswered += 1;
        }
    }

    pub(super) fn open_groups(&mut self, ids: Vec<u16>) -> Task {
        let draft = self.group_draft(&ids);
        if self.live() && !draft.people.is_empty() {
            self.server_mut().group_edit = Some(draft);
            let state = &self.server().state;
            let searched = ui::groups::searched(&state.server_groups);
            if state.server_groups.is_empty() || state.channel_groups.is_empty() {
                self.command(client::Command::RequestGroups);
            }
            if searched {
                return Task::Focus(ui::Field::GroupSearch);
            }
        }
        Task::none()
    }

    /// The dialog with these people's groups as it opens.
    fn group_draft(&self, ids: &[u16]) -> GroupEditDraft {
        let members = || ids.iter().filter_map(|id| self.find_member(*id));
        GroupEditDraft {
            people: members().map(Person::of).collect(),
            held: members().flat_map(|m| m.server_groups.clone()).collect(),
            held_here: members().map(|m| m.channel_group).collect(),
            ..Default::default()
        }
    }

    /// Whether all, none or some of these clients are in a server group.
    pub(crate) fn server_group_mark(&self, ids: &[u16], group: u64) -> GroupMark {
        let holds = |id: &u16| {
            self.find_member(*id)
                .is_some_and(|member| member.server_groups.contains(&group))
        };
        if ids.iter().all(holds) {
            GroupMark::On
        } else if ids.iter().any(holds) {
            GroupMark::Mixed
        } else {
            GroupMark::Off
        }
    }

    /// The channel group these clients share, if they all have the same one.
    pub(crate) fn shared_channel_group(&self, ids: &[u16]) -> Option<u64> {
        let mut groups = ids
            .iter()
            .map(|id| self.find_member(*id).map(|member| member.channel_group));
        let first = groups.next()??;
        groups.all(|group| group == Some(first)).then_some(first)
    }

    pub(super) fn submit_group(&mut self) -> Task {
        let server = self.server();
        let draft = server.group_edit.as_ref();
        let only = draft.and_then(|draft| {
            ui::groups::only(&server.state, draft).map(|group| (draft.tab, group))
        });
        match only {
            Some((ui::GroupsTab::Server, group)) => self.update(Message::ToggleServerGroup(group)),
            Some((ui::GroupsTab::Channel, group)) => self.update(Message::PickChannelGroup(group)),
            None => Task::None,
        }
    }

    pub(super) fn toggle_server_group(&mut self, group: u64) {
        if let Some(draft) = &self.server().group_edit {
            let ids = draft.ids();
            let held = self.server_group_mark(&ids, group);
            let waiting = draft
                .wanted
                .get(&group)
                .is_some_and(|wanted| GroupMark::of(Some(*wanted), held) != held);
            if !waiting {
                let add = held != GroupMark::On;
                if let Some(draft) = &mut self.server_mut().group_edit {
                    draft.wanted.insert(group, add);
                    draft.problem = None;
                }
                let (added, removed) = if add {
                    (vec![group], Vec::new())
                } else {
                    (Vec::new(), vec![group])
                };
                self.send_group_edit(client::GroupEdit {
                    add: added,
                    remove: removed,
                    channel_group: None,
                });
            }
        }
    }

    pub(super) fn pick_channel_group(&mut self, group: u64) {
        if let Some(draft) = &self.server().group_edit {
            let shared = self.shared_channel_group(&draft.ids());
            let waiting = draft
                .channel_group
                .is_some_and(|picked| Some(picked) != shared);
            if !waiting && shared != Some(group) {
                if let Some(draft) = &mut self.server_mut().group_edit {
                    draft.channel_group = Some(group);
                    draft.problem = None;
                }
                self.send_group_edit(client::GroupEdit {
                    channel_group: Some(group),
                    ..Default::default()
                });
            }
        }
    }

    fn send_group_edit(&mut self, edit: client::GroupEdit) {
        let Some(draft) = &self.server().group_edit else {
            return;
        };
        let people = draft.people.clone();
        if let Some(ids) = self.reachable(&people, Source::Groups) {
            self.command(client::Command::SetGroups(ids, edit));
        }
    }

    pub(crate) fn user_audio(&self, uid: &str) -> settings::UserAudio {
        self.user_audio.get(uid).copied().unwrap_or_default()
    }

    pub(super) fn open_user_volume(&mut self, id: u16) {
        if let Some(member) = self.find_member(id).filter(|m| !m.uid.is_empty()) {
            self.ui.user_volume = Some(ui::UserVolumeTarget {
                uid: member.uid.clone(),
                name: member.name.clone(),
            });
        }
    }

    pub(super) fn set_user_volume(&mut self, percent: u16) {
        if let Some(uid) = self.ui.user_volume.as_ref().map(|t| t.uid.clone()) {
            self.change_user_audio(uid, |audio| {
                audio.volume_percent = percent.min(settings::UserAudio::MAX_PERCENT);
            });
        }
    }

    pub(super) fn toggle_user_mute(&mut self, id: u16) {
        if let Some(uid) = self
            .find_member(id)
            .filter(|m| !m.uid.is_empty())
            .map(|m| m.uid.clone())
        {
            self.change_user_audio(uid, |audio| audio.muted = !audio.muted);
            self.save_user_audio();
        }
    }

    pub(super) fn mute_people(&mut self, ids: Vec<u16>, muted: bool) {
        for person in self.others(&ids) {
            if !person.uid.is_empty() {
                self.change_user_audio(person.uid, |audio| audio.muted = muted);
            }
        }
        self.save_user_audio();
    }

    /// Applies a change to one person, forgetting them again once they're back to normal.
    pub(crate) fn change_user_audio(
        &mut self,
        uid: String,
        change: impl FnOnce(&mut settings::UserAudio),
    ) {
        let mut audio = self.user_audio(&uid);
        change(&mut audio);
        if audio == settings::UserAudio::default() {
            self.user_audio.remove(&uid);
        } else {
            self.user_audio.insert(uid, audio);
        }
        self.sync_listening();
    }

    pub(super) fn save_user_audio(&mut self) {
        let audio = self.user_audio.clone();
        self.save_preference(
            |saved| saved.user_audio = audio,
            "That volume applies for now but was not saved",
        );
    }

    /// How the voice threads play each person. Everyone unset stays out of the map.
    pub(crate) fn sync_listening(&self) {
        self.listening
            .even_out
            .store(self.even_out_voices, Ordering::Relaxed);
        *self.listening.people.lock().unwrap() = self
            .user_audio
            .iter()
            .map(|(uid, audio)| (uid.clone(), *audio))
            .collect();
    }

    pub(super) fn open_member_stats(&mut self, id: u16) {
        self.ui.member_stats = true;
        self.ui.move_menu = false;
        self.ui.whisper_menu = false;
        self.ui.manage_menu = false;
        // A client number can pass to someone else, so the page waits for fresh figures.
        self.server_mut().member_stats.remove(&id);
        if self.find_member(id).is_some() && self.server().connected && !self.loopback {
            self.command(client::Command::MemberStats(id));
        }
    }

    pub(crate) fn connection_status(&self) -> (usage::Health, &'static str, String) {
        if self.live() && self.server().state.current.is_some() {
            let usage = self.server().connection_usage;
            // Unstable has already lasted seconds: it shows at once, not after the usual hold.
            let health = if usage.unstable() {
                usage.health()
            } else {
                self.server().connection_health.show(usage.health())
            };
            let label = if health == usage::Health::Unknown {
                "Unknown"
            } else {
                health.label()
            };
            (
                health,
                label,
                self.server().connection_usage.health_tooltip(),
            )
        } else {
            let session = self.server();
            let label = if self.loopback && session.connected && !session.stopping {
                "Microphone test"
            } else if self.idle() && !session.stopping {
                "Offline"
            } else {
                session.progress()
            };
            (usage::Health::Unknown, label, session.status.clone())
        }
    }

    pub(crate) fn member_health(
        &self,
        member: &client::Member,
        current_channel: bool,
    ) -> (usage::Health, String) {
        if member.is_self {
            let (health, _, detail) = self.connection_status();
            (health, detail)
        } else if !current_channel {
            (
                usage::Health::Unknown,
                "Connection health is only sampled for your current channel.".into(),
            )
        } else if let Some(Err(error)) = self.server().client_usage.get(&member.id) {
            (usage::Health::Unknown, (*error).into())
        } else {
            let quality = self.client_quality(member.id, Instant::now());
            let reading = quality.health();
            let health = self
                .server()
                .client_health
                .get(&member.id)
                .map_or(reading, |steady| steady.show(reading));
            (health, quality.health_tooltip())
        }
    }

    pub(crate) fn client_quality(&self, id: u16, now: Instant) -> usage::ConnectionUsage {
        self.server()
            .client_usage
            .get(&id)
            .and_then(|result| result.as_ref().ok())
            .map_or_else(usage::ConnectionUsage::default, |sample| sample.sample(now))
    }
}
