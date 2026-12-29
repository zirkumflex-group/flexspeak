//! One server you are connected to, or connecting to, with what the window shows for it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tokio::sync::mpsc;

use super::microphone::MicBack;
use super::passing_name::PassingName;
use super::resharing::{EndedShares, SHARE_ENDED_WITH};
use crate::alerts::Source;
use crate::connection_charts::ConnectionHistory;
use crate::pokes::Pokes;
use crate::{
    GroupEditDraft, ModerationDraft, Person, PokeDraft, Reshare, ShareEnd, chat, chat_files,
    chat_share, client, command_flow, hub, identity_app, monster, resume, role_icons, server_log,
    settings, streaming, ui, usage,
};

/// One server you're connected to, or connecting to, and what the window shows for it.
pub struct ServerSession {
    pub log: server_log::Log,
    /// The public key of the identity you are here with; `None` for Flexspeak's own.
    pub identity: Option<tsproto_types::crypto::EccKeyPubP256>,
    /// Whether the server knows you by it.
    pub recognition: identity_app::Recognition,
    /// The connection dropped and is coming back.
    pub reconnecting: bool,
    /// Why it isn't back yet and when it is next tried, once the client has said.
    pub outage: Option<Outage>,
    /// Why the connection is ending, as the client read it from the server's answer.
    pub refusal: Option<client::Refusal>,
    /// The first list of streams after joining shows who was already live, not who just went live.
    pub catalog_seen: bool,
    /// Until then the list is still filling up, as it does over a moment once you have arrived
    /// on the server, in the channel or from another server: what it adds was live before.
    pub catalog_quiet: Option<Instant>,
    /// What to watch again once it is in the list of streams: what you watched when the
    /// connection dropped or you went to another server, and those you always watch who went
    /// live meanwhile.
    pub rewatch: Vec<Again>,
    /// When whatever isn't live by then is no longer waited for. Set once this server is the one
    /// shown and connected.
    pub rewatch_until: Option<Instant>,
    /// How long after that first list they may still come back.
    pub rewatch_wait: std::time::Duration,
    /// Who left your channel while you watched them, until you are told or they are back.
    pub departures: Vec<Departure>,
    /// Streams of people you auto-watch whose watch failed, by stream, to be tried again.
    pub watch_retries: HashMap<String, WatchRetry>,
    /// The channel you asked to join, to tell that apart from being moved.
    pub expected_channel: Option<u64>,
    pub quiet_channel_change: bool,
    /// You were just kicked out of your channel, which has its own sound: the change of channel
    /// that follows isn't heard as being moved as well.
    pub kicked: bool,
    pub id: hub::SessionId,
    /// The name it's saved under, if it has one.
    pub name: String,
    /// The name you go by there, as last asked for: the one you connected with, or chose since.
    /// The tree has the one you got.
    pub nickname: String,
    /// Your message while you are away there, which can be empty; `None` while you are there.
    pub away: Option<String>,
    pub address: String,
    pub password: String,
    /// One an invitation brought while it was connecting, tried should the server refuse the other.
    pub invited_password: Option<String>,
    pub session: Option<mpsc::Sender<client::Command>>,
    pub connected: bool,
    pub stopping: bool,
    pub muted: bool,
    pub deafened: bool,
    pub server_controls: Option<command_flow::AudioState>,
    pub controls_pending: bool,
    pub status: String,
    pub detail: String,
    /// The devices every server shares, as this one's connection last told of them.
    pub devices: hub::Devices,
    /// Your microphone came on here with a device missing: once that is there people hear you,
    /// which is still to be said.
    pub mic_notice_due: bool,
    pub sent: u64,
    pub received: u64,
    pub state: client::Snapshot,
    pub collapsed_channels: HashSet<u64>,
    /// The labels of a large server's tree whose sections were opened or closed by hand
    /// (`ui::sections`).
    pub open_sections: HashSet<u64>,
    pub closed_sections: HashSet<u64>,
    /// See every channel's people here, or only your own channel's, as the connection reads it.
    /// Kept for the server with what its tree folds away.
    pub subscribe_all: Arc<AtomicBool>,
    /// Who people are by their roles, on a server Flexspeak knows.
    pub role_icons: role_icons::RoleIcons,
    /// What Flexspeak knows about LiveYourLife isn't shown (`extras::Extra::Lyl`).
    pub lyl_off: bool,
    /// What the server called itself last time, until it says so again.
    pub known_as: String,
    /// Members picked in the tree (`Pick`), to move several at once.
    pub selected_members: BTreeSet<u16>,
    /// Whom the last click without Shift was on, where a range starts while anybody is picked.
    pub picked_last: Option<u16>,
    /// The name being typed on your own row.
    pub passing_name: Option<PassingName>,
    /// The poke being written.
    pub poke: Option<PokeDraft>,
    /// The last one sent, until the server has taken it.
    pub poke_sent: Option<PokeDraft>,
    /// How many sent ones the server hasn't answered yet.
    pub pokes_unanswered: u32,
    /// The message to go away with, being written.
    pub away_draft: Option<String>,
    /// The kick or ban awaiting confirmation.
    pub moderation: Option<ModerationDraft>,
    /// The last one confirmed, until the server has done it.
    pub moderation_sent: Option<ModerationDraft>,
    /// How many confirmed ones the server hasn't answered yet.
    pub moderations_unanswered: u32,
    /// The dialog with somebody's groups, and its ticks until the server confirms them.
    pub group_edit: Option<GroupEditDraft>,
    /// The server was asked for its groups and doesn't show them all.
    pub groups_hidden: bool,
    /// Pokes received and not yet closed or answered.
    pub pokes: Pokes,
    /// Pokes that arrived while another server was active, for the marker on the rail.
    pub unseen_pokes: u32,
    /// Channel and server lines that named you while another server was active.
    pub unseen_mentions: u32,
    /// When this server was last the one shown, counted in switches: the last one you looked
    /// at comes forward when the one on screen goes.
    pub shown: u64,
    /// Text messages and pokes since connecting.
    pub chat: chat::Chat,
    /// This connection still has to bring the saved conversations back, which its first tree
    /// does: one try, as History allows then, so turning History on later doesn't load the
    /// disk under what was said meanwhile.
    pub history_due: bool,
    /// This connection's share of the channel history the backend keeps.
    pub share: chat_share::Share,
    /// Whether sharing was on, or why not, as last written to the log.
    pub share_logged: &'static str,
    /// Files on their way to Zirkumflex Files from this server's chat.
    pub files: chat_files::Queue,
    /// Files waiting in this server's message boxes to go with the next message.
    pub staged: chat_files::Tray,
    /// Files can be sent here just now: it's the backend's server, and you're signed in with
    /// the identity in use linked.
    pub files_ready: bool,
    pub expanded_client: Option<u16>,
    /// Clients heard right now, including yourself while you transmit.
    pub talking: BTreeSet<u16>,
    /// Who turned out to be a music bot, since connecting.
    pub music_bots: BTreeSet<u16>,
    /// Who whispers to you there right now.
    pub whisperers: BTreeSet<u16>,
    /// Your microphone is open here just now: on, and by the key or your voice if it needs one.
    pub transmitting: bool,
    /// Who just opened a Monster card, shown on their row for a few seconds.
    pub unboxed: BTreeMap<u16, monster::Lit>,
    pub client_usage: BTreeMap<u16, Result<usage::ServerUsage, &'static str>>,
    /// What the server said about each person whose Stats page was opened, and when it said it.
    pub member_stats: BTreeMap<u16, (Instant, client::MemberStats)>,
    /// The description of the channel About Channel was last opened for, as it is read; `None`
    /// until the server has answered.
    pub description: Option<(u64, client::Description)>,
    /// Each sampled peer's health as their globe shows it.
    pub client_health: BTreeMap<u16, usage::SteadyHealth>,
    /// Your own health as the footer shows it.
    pub connection_health: usage::SteadyHealth,
    /// The server is refusing commands as flooding; Flexspeak resends what it must later.
    pub limited: bool,
    pub connection_history: ConnectionHistory,
    pub client_history: ConnectionHistory,
    pub network_usage: usage::NetworkUsage,
    pub connection_usage: usage::ConnectionUsage,
    pub channel_password: String,
    pub password_channel: Option<u64>,
    pub password_error: Option<String>,
    /// The password last used to join a channel, so an update's restart can rejoin it.
    pub channel_secret: Option<(u64, String)>,
    pub streaming: streaming::View,
    /// Bring this server to the front once it connects, since you just asked for it.
    pub activate_on_connect: bool,
    /// Where to go once connected: the saved server's default channel, or where this server
    /// was before an update's restart.
    pub resume: Option<resume::Server>,
    /// The microphone and the sound as they are to be once connected, after an update's restart.
    pub mic: Option<MicBack>,
    /// Until when `resume` waits for its channel: the server sends the channel list in parts,
    /// and can place you in the lobby before the rest of the list has arrived.
    pub resume_until: Option<Instant>,
    /// What you shared here before an update's restart, until it is live again or given up on.
    pub reshare: Option<Reshare>,
    /// How you last came to be in another channel here, and when.
    pub changed_channel: Option<(ShareEnd, Instant)>,
    /// Shares that ended without you stopping them, for the card that offers them again.
    pub ended_shares: Option<EndedShares>,
}

impl ServerSession {
    pub(crate) fn new(
        id: hub::SessionId,
        name: String,
        address: String,
        password: String,
        surfaces: Arc<streaming::Surfaces>,
        visible: Arc<AtomicBool>,
    ) -> Self {
        Self {
            expected_channel: None,
            quiet_channel_change: false,
            kicked: false,
            log: server_log::Log::default(),
            identity: None,
            recognition: identity_app::Recognition::default(),
            reconnecting: false,
            outage: None,
            refusal: None,
            catalog_seen: false,
            catalog_quiet: None,
            rewatch: Vec::new(),
            rewatch_until: None,
            rewatch_wait: REWATCH_WAIT,
            departures: Vec::new(),
            shown: 0,
            watch_retries: HashMap::new(),
            resume_until: None,
            reshare: None,
            changed_channel: None,
            ended_shares: None,
            id,
            name,
            nickname: String::new(),
            away: None,
            address,
            password,
            invited_password: None,
            session: None,
            connected: false,
            stopping: false,
            muted: true,
            deafened: false,
            server_controls: None,
            controls_pending: false,
            status: "Ready to connect".into(),
            detail: String::new(),
            devices: hub::Devices::default(),
            mic_notice_due: false,
            sent: 0,
            received: 0,
            state: client::Snapshot::default(),
            collapsed_channels: HashSet::new(),
            open_sections: HashSet::new(),
            closed_sections: HashSet::new(),
            subscribe_all: Arc::new(AtomicBool::new(true)),
            role_icons: role_icons::RoleIcons::default(),
            lyl_off: false,
            known_as: String::new(),
            selected_members: BTreeSet::new(),
            picked_last: None,
            passing_name: None,
            poke: None,
            poke_sent: None,
            pokes_unanswered: 0,
            away_draft: None,
            moderation: None,
            moderation_sent: None,
            moderations_unanswered: 0,
            group_edit: None,
            groups_hidden: false,
            pokes: Pokes::default(),
            unseen_pokes: 0,
            unseen_mentions: 0,
            chat: chat::Chat::default(),
            history_due: false,
            share: chat_share::Share::default(),
            share_logged: "",
            files: chat_files::Queue::default(),
            staged: chat_files::Tray::default(),
            files_ready: false,
            expanded_client: None,
            talking: BTreeSet::new(),
            music_bots: BTreeSet::new(),
            whisperers: BTreeSet::new(),
            unboxed: BTreeMap::new(),
            client_usage: BTreeMap::new(),
            member_stats: BTreeMap::new(),
            description: None,
            client_health: BTreeMap::new(),
            connection_health: usage::SteadyHealth::default(),
            limited: false,
            connection_history: ConnectionHistory::new(),
            client_history: ConnectionHistory::new(),
            network_usage: usage::NetworkUsage::default(),
            connection_usage: usage::ConnectionUsage::default(),
            channel_password: String::new(),
            password_channel: None,
            password_error: None,
            channel_secret: None,
            streaming: streaming::View::sharing(surfaces, visible),
            activate_on_connect: false,
            transmitting: false,
            resume: None,
            mic: None,
        }
    }

    /// What the rail calls this server: its saved name, else what the server calls itself.
    pub(crate) fn title(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.state.server.is_empty() {
            &self.state.server
        } else if !self.known_as.is_empty() {
            &self.known_as
        } else {
            self.address.trim()
        }
    }

    /// What the server calls itself, where the name you gave it hides that.
    pub(crate) fn also_called(&self) -> Option<&str> {
        settings::also_called(&self.name, &self.state.server)
    }

    /// Whether you see every channel's people here, not only your own channel's.
    pub(crate) fn sees_everyone(&self) -> bool {
        self.subscribe_all.load(Ordering::Relaxed)
    }

    /// What the channel tree shows. Not `everyone` while you see only your own channel's people.
    pub(crate) fn tree(&self, everyone: bool) -> ui::sections::Tree {
        let set = ui::sections::Set {
            folded: &self.collapsed_channels,
            open: &self.open_sections,
            closed: &self.closed_sections,
        };
        self.lay_out(set, everyone)
    }

    /// The channel tree with nothing folded, closed or left out, for a list of all channels.
    pub(crate) fn whole_tree(&self) -> ui::sections::Tree {
        let none = HashSet::new();
        let set = ui::sections::Set {
            folded: &none,
            open: &none,
            closed: &none,
        };
        self.lay_out(set, false)
    }

    fn lay_out(&self, set: ui::sections::Set, everyone: bool) -> ui::sections::Tree {
        let channels = &self.state.channels;
        let current = self.state.current.as_ref().map(|channel| channel.id);
        if self.as_lyl() {
            return ui::lyl::tree(channels, current, set.folded);
        }
        ui::sections::of(channels, current, set, everyone)
    }

    /// Keeps the section under this label of a large server's tree open or closed.
    pub(super) fn set_section(&mut self, label: u64, open: bool) {
        let (to, from) = if open {
            (&mut self.open_sections, &mut self.closed_sections)
        } else {
            (&mut self.closed_sections, &mut self.open_sections)
        };
        from.remove(&label);
        to.insert(label);
    }

    /// Notes what you watch, to watch it again once you are back from another server, laid out
    /// as it was. Not what somebody let you in to by hand: they would be asked again each time.
    pub(super) fn leave_streams(&mut self) {
        let watches = self.streaming.watches();
        let again = watches.filter(|watch| !watch.comeback.by_hand);
        let again: Vec<_> = again
            .map(|watch| Again::Stream(watch.stream.id.clone()))
            .collect();
        self.expect(again, REWATCH_WAIT);
        self.departures.clear();
        self.streaming.leave(|watch| !watch.comeback.by_hand);
        self.streaming.clear_picture();
    }

    /// Notes whom you watch as the connection drops, and how the stage is laid out: as it was
    /// `before` one stream took the whole screen, if one did. By the time you are back they may
    /// be on a new stream: a server that restarts throws everybody out.
    pub(super) fn lose_streams(&mut self, before: Option<streaming::Arrangement>) {
        if let Some(before) = before {
            self.streaming.arrange(before);
        }
        let members = || self.state.channels.iter().flat_map(|c| &c.members);
        let watched: Vec<_> = self
            .streaming
            .watches()
            .filter_map(|watch| members().find(|member| member.id == watch.stream.publisher))
            .filter(|member| !member.uid.is_empty())
            .map(|member| Again::Person(member.uid.clone()))
            .collect();
        if !watched.is_empty() {
            tracing::info!(
                target: "flexspeak::stream",
                session = self.id.0,
                streams = watched.len(),
                "to be watched again once the connection is back"
            );
        }
        self.expect(watched, REWATCH_WAIT_LOST);
        self.departures.clear();
        self.streaming.leave(|_| true);
    }

    /// Notes whoever you watch that your channel no longer has in its `next` state. Their app may
    /// only be starting again, as everybody's does for an update: their streams open again if
    /// they are back soon, as they do after a lost connection of your own.
    pub(super) fn note_departures(&mut self, next: &client::Snapshot, now: Instant) {
        let next = next.current_members();
        let gone: Vec<_> = self
            .state
            .current_members()
            .iter()
            .filter(|member| {
                let mut watches = self.streaming.watches();
                watches.any(|watch| watch.stream.publisher == member.id)
            })
            .filter(|member| {
                let mut there = next.iter();
                !there.any(|other| other.id == member.id && other.uid == member.uid)
            })
            .filter(|member| !member.uid.is_empty())
            .map(|member| Departure {
                uid: member.uid.clone(),
                name: member.name.clone(),
                tell: now + BACK_SOON,
            })
            .collect();
        if gone.is_empty() {
            return;
        }
        tracing::info!(
            target: "flexspeak::stream",
            session = self.id.0,
            people = gone.len(),
            "watched and left the channel; to be watched again if they are back soon"
        );
        let again = gone.iter().map(|gone| Again::Person(gone.uid.clone()));
        self.expect(again.collect(), REWATCH_WAIT_LOST);
        // You are here, so the wait starts now rather than with the next list of streams.
        self.rewatch_until = Some(now + self.rewatch_wait);
        self.departures
            .retain(|old| gone.iter().all(|new| new.uid != old.uid));
        self.departures.extend(gone);
    }

    /// The names of those who left while you watched them and aren't back by now.
    pub(super) fn gone_for_good(&mut self, now: Instant) -> Vec<String> {
        let members = self.state.current_members();
        let back = |uid: &str| members.iter().any(|member| member.uid == uid);
        let due = self.departures.extract_if(.., |gone| now >= gone.tell);
        let gone = due.filter(|gone| !back(&gone.uid));
        gone.map(|gone| gone.name).collect()
    }

    /// The people whose streams you watch here or still wait for, by identity, for after an
    /// update's restart. Not who let you in by hand: they would be asked again.
    pub(super) fn watched_people(&self, now: Instant) -> Vec<String> {
        let person = |publisher: u16| {
            let mut members = self.state.channels.iter().flat_map(|c| &c.members);
            let member = members.find(|member| member.id == publisher);
            member.map(|member| member.uid.clone())
        };
        let watches = self.streaming.watches();
        let mut people: Vec<String> = watches
            .filter(|watch| !watch.comeback.by_hand)
            .filter_map(|watch| person(watch.stream.publisher))
            .collect();
        if !self.rewatch_over(now) {
            people.extend(self.rewatch.iter().filter_map(|again| match again {
                Again::Person(uid) => Some(uid.clone()),
                Again::Stream(id) => {
                    let mut catalog = self.streaming.catalog.iter();
                    let stream = catalog.find(|stream| stream.id == *id);
                    stream.and_then(|stream| person(stream.publisher))
                }
            }));
        }
        people.retain(|uid| !uid.is_empty());
        people.sort();
        people.dedup();
        people
    }

    /// Once the update is in: watches them again as soon as they are live here.
    pub(super) fn watch_people_again(&mut self, people: &[String]) {
        let people = people.iter().cloned().map(Again::Person);
        self.expect(people.collect(), REWATCH_WAIT_LOST);
    }

    /// Adds to what is watched again, each thing once, and how long it is waited for at least.
    pub(super) fn expect(&mut self, streams: Vec<Again>, wait: std::time::Duration) {
        self.rewatch_wait = if self.rewatch.is_empty() {
            wait
        } else {
            self.rewatch_wait.max(wait)
        };
        for again in streams {
            if !self.rewatch.contains(&again) {
                self.rewatch.push(again);
            }
        }
        self.rewatch_until = None;
    }

    /// Whether nothing you watched before is expected any more.
    pub(super) fn rewatch_over(&self, now: Instant) -> bool {
        match self.rewatch_until {
            Some(until) => now >= until,
            None => self.rewatch.is_empty(),
        }
    }

    /// The streams in the new list that are to be watched again. Whoever isn't back in time is
    /// let go: a stream doesn't open by itself long after.
    pub(super) fn watch_again(
        &mut self,
        catalog: &[streaming::StreamInfo],
        now: Instant,
    ) -> Vec<String> {
        if self.rewatch_over(now) {
            self.rewatch.clear();
            self.streaming.settle();
        }
        if self.rewatch.is_empty() {
            return Vec::new();
        }
        let until = *self.rewatch_until.get_or_insert(now + self.rewatch_wait);
        let members = self.state.channels.iter().flat_map(|c| &c.members);
        let uids: BTreeMap<u16, &String> = members.map(|member| (member.id, &member.uid)).collect();
        let mut due = Vec::new();
        let mut waiting = Vec::new();
        for again in std::mem::take(&mut self.rewatch) {
            let mut there = catalog
                .iter()
                .filter(|stream| match &again {
                    Again::Stream(id) => stream.id == *id,
                    Again::Person(uid) => uids.get(&stream.publisher) == Some(&uid),
                })
                .peekable();
            if there.peek().is_none() && now < until {
                waiting.push(again.clone());
            }
            for stream in there {
                if self.streaming.watching(&stream.id).is_none() && !due.contains(&stream.id) {
                    due.push(stream.id.clone());
                }
            }
        }
        if waiting.is_empty() && due.is_empty() {
            self.streaming.settle();
        }
        for stream in &due {
            self.show_what_opens(stream);
        }
        self.rewatch = waiting;
        due
    }

    /// Before a stream opens by itself: put away while it was only on offer, it would be heard
    /// and not seen. One you watched and put away stays away.
    pub(super) fn show_what_opens(&mut self, stream: &str) {
        if !self.streaming.had_a_place(stream) {
            self.streaming.unhide(stream);
        }
    }

    /// How long until a connection that dropped, or one made at sign-in that hasn't got through
    /// yet, is tried again; `None` while an attempt is under way.
    pub(crate) fn retry_in(&self, now: Instant) -> Option<std::time::Duration> {
        self.outage
            .filter(|_| !self.connected)
            .map(|outage| outage.next_try.saturating_duration_since(now))
            .filter(|wait| !wait.is_zero())
    }

    /// Everybody between the one clicked last and this one as the tree shows them, both with
    /// them. `None` where there is nothing to start from: nobody is picked, or one of the two is
    /// folded away or gone.
    pub(super) fn range_to(&self, id: u16) -> Option<Vec<u16>> {
        let from = self
            .picked_last
            .filter(|_| !self.selected_members.is_empty())?;
        let shown = ui::people_shown(self);
        let at = |id: u16| shown.iter().position(|other| *other == id);
        let (one, other) = (at(from)?, at(id)?);
        Some(shown[one.min(other)..=one.max(other)].to_vec())
    }

    /// Lets go of the people who aren't in the tree any more: picked, or what an open dialog is
    /// about. A dialog left with nobody closes.
    pub(super) fn drop_absent(&mut self) {
        let state = &self.state;
        let members = state.channels.iter().flat_map(|channel| &channel.members);
        let there: BTreeSet<u16> = members.map(|member| member.id).collect();
        self.selected_members.retain(|id| there.contains(id));
        let here = |people: &mut Vec<Person>| {
            people.retain(|person| person.is_in(state));
            !people.is_empty()
        };
        self.poke.take_if(|draft| !here(&mut draft.people));
        self.moderation.take_if(|draft| !here(&mut draft.people));
        self.group_edit.take_if(|draft| !here(&mut draft.people));
    }

    /// Takes back the ticks the server has confirmed. From then on a group shows as it is, also
    /// when somebody else changes it.
    pub(super) fn settle_groups(&mut self) {
        let Some(draft) = &mut self.group_edit else {
            return;
        };
        let ids = draft.ids();
        let members = self.state.channels.iter().flat_map(|c| &c.members);
        let members: Vec<_> = members.filter(|m| ids.contains(&m.id)).collect();
        draft.wanted.retain(|group, add| {
            let as_wanted = |m: &&client::Member| m.server_groups.contains(group) == *add;
            !members.iter().all(as_wanted)
        });
        let picked = |group: &mut u64| members.iter().all(|m| m.channel_group == *group);
        draft.channel_group.take_if(picked);
    }

    /// The server answered a poke, or a kick or ban, and did it unless `refused`. What was
    /// written is kept until every one sent is answered: the last could be the one refused.
    pub(super) fn answered(&mut self, source: Source, refused: bool) {
        let (left, sent_gone): (&mut u32, fn(&mut Self)) = match source {
            Source::Poke => (&mut self.pokes_unanswered, |s| s.poke_sent = None),
            Source::Moderate => (&mut self.moderations_unanswered, |s| {
                s.moderation_sent = None;
            }),
            _ => return,
        };
        // Once one was refused, what is kept stays: the answers of earlier ones say nothing of it.
        if refused {
            *left = 0;
        } else if *left > 0 {
            *left -= 1;
            if *left == 0 {
                sent_gone(self);
            }
        }
    }

    /// Closes whatever is about people and channels of a connection that is gone. The next one
    /// gives its client numbers out afresh.
    pub(super) fn drop_people(&mut self) {
        self.selected_members.clear();
        self.passing_name = None;
        self.poke = None;
        self.poke_sent = None;
        self.pokes_unanswered = 0;
        self.moderation = None;
        self.moderation_sent = None;
        self.moderations_unanswered = 0;
        self.group_edit = None;
        self.expected_channel = None;
        self.password_error = None;
    }

    /// Goes to `channel` once connected.
    pub(super) fn join_on_connect(&mut self, channel: u64) {
        self.resume = Some(resume::Server {
            channel: Some(channel),
            ..resume::Server::default()
        });
    }

    /// Goes to `channel` once connected, in place of where it was going. What else it takes up
    /// there stays.
    pub(super) fn go_to_on_connect(&mut self, channel: u64) {
        match &mut self.resume {
            Some(back) if back.channel == Some(channel) => {}
            Some(back) => {
                back.channel = Some(channel);
                back.channel_password.clear();
            }
            None => self.join_on_connect(channel),
        }
    }

    pub(super) fn clear_client_details(&mut self) {
        self.expanded_client = None;
        self.client_history = ConnectionHistory::new();
    }

    /// Whether the server can be asked to let you into this channel, one that was full the last
    /// time included. The tree greys that one (`can_request_join_channel`), but dropping yourself
    /// on it or picking it in a list still gets the server's answer.
    pub(crate) fn can_request_join(&self, loopback: bool, id: u64) -> bool {
        self.connected
            && !loopback
            && !self.stopping
            && self
                .state
                .current
                .as_ref()
                .is_none_or(|current| current.id != id)
            && self.state.channels.iter().any(|channel| {
                channel.id == id && channel.join_access.open_to_you() && channel.spacer().is_none()
            })
    }

    /// Why this channel can't be joined, where there is something to say about that: that you are
    /// in it, or not connected, speaks for itself.
    pub(super) fn join_refusal(&self, id: u64) -> Option<&'static str> {
        let current = self.state.current.as_ref().map(|current| current.id);
        if !self.connected || self.stopping || current == Some(id) {
            return None;
        }
        match self.state.channels.iter().find(|channel| channel.id == id) {
            Some(channel) => channel.join_access.refusal(),
            None => Some(client::NO_CHANNEL),
        }
    }

    /// Keeps how you came to be in another channel, for the card about what you shared before.
    /// The server may have ended that a moment earlier, for the same reason.
    pub(super) fn noted_channel_change(&mut self, kind: client::ActivityKind, now: Instant) {
        let how = match kind {
            client::ActivityKind::Switched => ShareEnd::ChangedChannels,
            client::ActivityKind::Moved => ShareEnd::Moved,
            client::ActivityKind::KickedFromChannel => ShareEnd::Kicked,
            _ => return,
        };
        self.changed_channel = Some((how, now));
        if let Some(ended) = &mut self.ended_shares
            && ended.by == ShareEnd::ByServer
            && now.saturating_duration_since(ended.at) < SHARE_ENDED_WITH
        {
            ended.by = how;
        }
    }

    /// Connected to a TeamSpeak 6 server and in `channel`, where a share can go live.
    pub(super) fn can_share_in(&self, channel: u64) -> bool {
        self.connected
            && !self.stopping
            && self.state.server_version.starts_with("6.")
            && self.state.current.as_ref().map(|current| current.id) == Some(channel)
    }

    /// Whether joining a channel of this server is offered where the channel shows. Not once it
    /// turned you away as full.
    pub(crate) fn can_request_join_channel(
        &self,
        loopback: bool,
        channel: &client::Channel,
    ) -> bool {
        self.connected
            && !loopback
            && !self.stopping
            && self
                .state
                .current
                .as_ref()
                .is_none_or(|current| current.id != channel.id)
            && channel.join_access.can_request()
            && channel.spacer().is_none()
    }

    /// Whether what you say goes to this server, as soon as you say it or hold the key.
    pub(crate) fn hears_you(&self) -> bool {
        self.connected
            && !self.stopping
            && !self.muted
            && !self.deafened
            && !self.state.silenced
            && self.voiceless().is_none()
    }

    /// Why no server can hear you, when that is for want of a device: a microphone, or anything
    /// to play through, without which nothing you say goes out either.
    pub(crate) fn voiceless(&self) -> Option<&str> {
        let missing = self.devices.ends != hub::Ends::default();
        let trouble = self.devices.trouble.as_ref().filter(|_| missing)?;
        Some(&trouble.what)
    }

    /// Whether the microphone and sound can be switched: while connected, and while a dropped
    /// connection comes back, when the change waits and applies once it's back.
    pub(crate) fn controls_reachable(&self) -> bool {
        (self.connected || self.reconnecting) && !self.stopping
    }

    /// Whether the connection dropped and is on its way back.
    pub(crate) fn coming_back(&self) -> bool {
        self.reconnecting && !self.connected
    }

    /// Whether it keeps trying to get a connection, one that dropped or one made at sign-in:
    /// then you can have it tried now.
    pub(crate) fn keeps_trying(&self) -> bool {
        self.outage.is_some() && !self.connected && !self.stopping
    }

    /// How far a connection that isn't up has got, in a word or two.
    pub(crate) fn progress(&self) -> &'static str {
        // Connected and in no channel: the server has taken you off, and hangs up next.
        let removed = self.connected && !self.state.channels.is_empty();
        if self.stopping || removed {
            "Disconnecting"
        } else if !self.reconnecting {
            "Connecting"
        } else if self.retry_in(Instant::now()).is_some() {
            "Connection lost"
        } else {
            "Reconnecting"
        }
    }

    /// Your microphone is on here, but the channel you are in doesn't let you talk.
    pub(crate) fn blocks_you(&self) -> bool {
        (self.connected || self.reconnecting)
            && !self.muted
            && !self.deafened
            && self.state.silenced
    }

    /// Whether your microphone is on here, as its button shows it: you are heard, or will be as
    /// soon as the connection is back.
    pub(crate) fn microphone_on(&self) -> bool {
        let returning = self.coming_back() && !self.stopping;
        self.hears_you() || (returning && !self.muted && !self.deafened && !self.state.silenced)
    }

    /// Whether this is the server with that ID, as TeamSpeak 3 or 6 has it. No server has none.
    pub(crate) fn has_uid(&self, uid: &str) -> bool {
        let state = &self.state;
        !uid.is_empty() && [state.server_uid.as_str(), &state.server_uid6].contains(&uid)
    }

    /// Your microphone is on here, but a device is missing that your voice needs.
    pub(super) fn lacks_devices(&self) -> bool {
        self.connected && !self.muted && !self.deafened && self.voiceless().is_some()
    }

    pub(crate) fn own_id(&self) -> Option<u16> {
        let mut members = self.state.channels.iter().flat_map(|c| &c.members);
        members
            .find(|member| member.is_self)
            .map(|member| member.id)
    }

    /// Your message while you are away, as the server shows you to everyone.
    pub(super) fn own_away(&self) -> Option<String> {
        let mut members = self.state.channels.iter().flat_map(|c| &c.members);
        members
            .find(|member| member.is_self)?
            .away
            .clone()
            .map(|away| away.0)
    }

    /// The channel you are in and your own id there, once the server has said.
    pub(crate) fn own_place(&self) -> Option<(u64, u16)> {
        let channel = self.state.current.as_ref()?;
        let me = channel.members.iter().find(|member| member.is_self)?;
        Some((channel.id, me.id))
    }

    /// Whether your voice is going out here right now.
    pub(crate) fn hearing_you(&self) -> bool {
        self.own_id().is_some_and(|id| self.talking.contains(&id))
    }

    /// Whether someone else is talking here.
    pub(crate) fn others_talking(&self) -> bool {
        let own = self.own_id();
        self.talking.iter().any(|id| Some(*id) != own)
    }
}

/// A connection on its way back, or one made at sign-in on its way, as the client last
/// described it. The client tries again by itself, less often the longer the server stays away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outage {
    /// Why it isn't back yet.
    pub cause: client::Cause,
    /// When the next attempt starts; one is under way once this has passed.
    pub next_try: Instant,
}

/// Something to watch again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Again {
    /// This very stream, by ID: somebody may run a screen and a camera, and you watched one.
    Stream(String),
    /// Whatever this person streams, by identity.
    Person(String),
}

/// How long somebody you watched is waited for once you are back.
pub(super) const REWATCH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The same after a lost connection. What cut you off may have cut them off as well, and their
/// app takes half a minute to notice and then has to share again.
pub(super) const REWATCH_WAIT_LOST: std::time::Duration = std::time::Duration::from_secs(60);

/// Somebody you watched who is no longer in your channel.
pub struct Departure {
    uid: String,
    name: String,
    /// When you are told of it, unless they are back by then.
    tell: Instant,
}

/// How long somebody you watched may be gone before you are told. An app that restarts for an
/// update is back within two seconds.
pub const BACK_SOON: std::time::Duration = std::time::Duration::from_secs(5);

/// The tries at a stream since its watch broke off or failed.
#[derive(Debug, Clone, Copy)]
pub struct WatchRetry {
    pub(super) tries: usize,
    pub(super) failed: Instant,
    /// When to try next: none once the tries are used up or the last one went out.
    pub(super) due: Option<Instant>,
}
