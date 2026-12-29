//! The chat: opening it, whose conversation it shows, writing, and what arrives.

use std::time::Instant;

use crate::alerts::Source;
use crate::{
    App, Message, ServerSession, Tab, Task, chat, client, hub, identities, monster, settings,
    sounds, ui,
};

impl App {
    pub(super) fn chat_action(&mut self, action: chat::Action) -> Task {
        use chat::Action;
        // Whatever shows a conversation shows it from its newest lines, and not behind a search.
        if matches!(
            action,
            Action::Send
                | Action::Target(_)
                | Action::Filter(_)
                | Action::Narrow(_)
                | Action::Everything
                | Action::Message(_)
                | Action::MessageFrom(_)
                | Action::People
                | Action::Toggle
                | Action::Open(_)
        ) {
            self.server_mut().chat.end_search();
        }
        match action {
            // Asked for again, the search keeps what was typed and takes the keyboard back.
            // Opened, it offers what the last one that led somewhere was for, to go on from.
            Action::Search(true) => {
                let chat = &mut self.server_mut().chat;
                if !std::mem::replace(&mut chat.searching, true) && chat.query.is_empty() {
                    chat.query = chat.last_query.clone();
                    let query = chat.query.clone();
                    let field = &mut self.ui.chat_search;
                    field.replace_text(query);
                    (field.anchor, field.focus) = (0, field.text.len());
                }
                self.ui.chat_search.focused = true;
                return self.chat_read_older();
            }
            Action::Search(false) => {
                self.server_mut().chat.end_search();
                self.ui.chat_search.focused = false;
                // The conversation comes back at its newest line.
                self.ui.chat_back = false;
                self.chat_seen();
            }
            Action::Query(query) => {
                let chat = &mut self.server_mut().chat;
                chat.query = query;
                chat.earlier = 0;
            }
            Action::Earlier => {
                self.server_mut().chat.earlier += ui::CHAT_LINES;
            }
            Action::Show(id) => return self.chat_show(id),
            Action::Draft(text) => {
                let chat = &mut self.server_mut().chat;
                chat.begin();
                // More than a character over: a paste was cut, which the box says.
                chat.draft_cut = text.len() > chat::MAX_BYTES + 4;
                chat.draft = chat::fitting(&text).to_owned();
            }
            Action::Send => {
                let chat = &self.server().chat;
                let text = chat::outgoing(&chat.draft);
                let files = !chat.attached.is_empty();
                if text.is_none() && !files {
                    return Task::none();
                }
                let scope = chat.target.clone();
                // The box is locked where it can't write, so this is a race with someone leaving.
                let (Some(id), Some(target)) = (self.active, self.chat_target(&scope)) else {
                    return Task::none();
                };
                self.begin_alert(Source::Chat);
                // The files are looked at first: a message whose files can't go stays in the
                // box with them, and says why.
                let ready = if files {
                    match self.chat_attached(id) {
                        Ok(ready) => ready,
                        Err(why) => {
                            self.raise_for(id, Source::Chat, why);
                            return Task::none();
                        }
                    }
                } else {
                    Vec::new()
                };
                if let Some(text) = text {
                    let number = self.server_mut().chat.number();
                    if !self.command(client::Command::Chat(target, text.clone(), Some(number))) {
                        return Task::none();
                    }
                    let chat = &mut self.server_mut().chat;
                    chat.sent(number, scope, &text, Instant::now());
                    chat.draft.clear();
                    chat.draft_cut = false;
                }
                self.chat_show_sent();
                if files {
                    return self.chat_send_attached(id, ready);
                }
            }
            Action::Recall => {
                let chat = &mut self.server_mut().chat;
                if chat.draft.is_empty()
                    && let Some(text) = chat.last_own().map(str::to_owned)
                {
                    chat.begin();
                    chat.draft = text;
                }
            }
            Action::Target(scope) => {
                self.chat_open(scope);
                self.chat_seen();
                self.ui.chat_input.focused = self.chat_showing();
            }
            Action::Filter(filter) => {
                self.server_mut().chat.show_kind(filter);
                self.chat_seen();
            }
            Action::Narrow(scope) => {
                self.server_mut().chat.narrow(scope.clone());
                self.chat_seen();
                // Picked to talk there: the next key goes into the message, unless one to
                // someone else is still in the box.
                if self.chat_target(&scope).is_some() && self.server().chat.target == scope {
                    self.ui.chat_input.focused = self.chat_showing();
                }
            }
            Action::Everything => {
                self.server_mut().chat.everything = true;
                self.chat_seen();
            }
            Action::SendTo(scope) => {
                let name = match &scope {
                    chat::Scope::Private(key) => self
                        .chat_member(key)
                        .map(|member| member.name.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                self.server_mut().chat.aim(scope, &name);
                self.chat_pointed();
            }
            Action::BackToChannel => {
                self.server_mut().chat.back_to_channel();
                self.chat_pointed();
            }
            Action::Message(id) => {
                if let Some(member) = self.find_member(id).filter(|member| !member.is_self) {
                    let key = client::chat_key(&member.uid, member.id);
                    let name = member.name.clone();
                    self.chat_write_to(key, &name);
                }
            }
            Action::MessageFrom(entry) => {
                let other = self
                    .server()
                    .chat
                    .entries()
                    .find(|line| line.id == entry)
                    .and_then(|line| {
                        Some((line.other()?.to_owned(), line.other_name().to_owned()))
                    });
                if let Some((key, name)) = other {
                    self.chat_write_to(key, &name);
                }
            }
            Action::Retry(id) => self.chat_retry(id),
            Action::Discard(id) => {
                let chat = &mut self.server_mut().chat;
                if chat
                    .entries()
                    .any(|line| line.id == id && line.kind == chat::Kind::Unsent)
                {
                    chat.take_out(id);
                }
            }
            // What is shown instead is read from its newest line.
            Action::ClosePeer(key) => {
                self.chat_tab(&chat::Scope::Private(key.clone()), true);
                self.server_mut().chat.close_peer(&key);
                self.chat_seen();
            }
            Action::ClosePast(id) => {
                self.chat_tab(&chat::Scope::Past(id), true);
                self.server_mut().chat.close_past(id);
                self.chat_seen();
            }
            Action::ClearHistory => {
                self.ui.chat_clear_failed = !self.clear_history();
                if !self.ui.chat_clear_failed {
                    self.ui.chat_clear_asked = false;
                    self.settings_message = Some("Chat history cleared".into());
                }
            }
            Action::People => {
                let chat = &self.server().chat;
                let waiting =
                    |peer: &&chat::Peer| chat.unread(&chat::Scope::Private(peer.key.clone())) > 0;
                let pick = chat
                    .peers
                    .iter()
                    .find(waiting)
                    .or(chat.peers.last())
                    .map(|peer| chat::Scope::Private(peer.key.clone()));
                if let Some(scope) = pick {
                    return self.chat_action(Action::Target(scope));
                }
            }
            Action::Toggle => {
                if !self.live() {
                    return Task::none();
                }
                let open = if self.chat_fills() {
                    !self.ui.chat_input.focused
                } else {
                    self.chat_options.hidden
                };
                return self.update(Message::ChatOpen(open));
            }
            Action::Open(scope) => {
                self.chat_come_back();
                self.chat_open(scope);
                self.chat_focus();
                self.chat_seen();
            }
            Action::DismissToast => self.ui.chat_toast = None,
            Action::Layout(layout) => self.set_chat_options(settings::Chat {
                layout,
                ..self.chat_options
            }),
            Action::Options(options) => self.set_chat_options(options),
        }
        Task::none()
    }

    /// Opens the chat over the stage's corner or folds it away, and keeps that.
    pub(super) fn set_chat_open(&mut self, open: bool) {
        if self.chat_options.hidden != open {
            return;
        }
        self.chat_options.hidden = !open;
        self.ui.chat_lent = false;
        if !open {
            self.ui.chat_input.focused = false;
            self.ui.close_chat_lists();
            let chat = &mut self.server_mut().chat;
            chat.end_search();
            chat.all_known();
        }
        self.save_preference(
            |saved| saved.chat.hidden = !open,
            "The chat stays so for now but that was not saved",
        );
        self.chat_seen();
    }

    pub(super) fn open_chat(&mut self, open: bool) {
        // Opened to write in, or to see what waits: it goes there before anything counts
        // as read, and the caret is ready either way.
        let write = open && self.live();
        if write && self.chat_options.hidden {
            self.chat_show_waiting();
        }
        self.set_chat_open(open);
        if write {
            self.ui.chat_input.focused = true;
        }
    }

    pub(super) fn save_chat_height(&mut self) {
        let height = self.chat_height;
        self.save_preference(
            |saved| saved.chat_height = height,
            "The chat's height applies for now but was not saved",
        );
    }

    /// Changes a chat setting and stores only that. Setup keeps it for its own save.
    fn set_chat_options(&mut self, options: settings::Chat) {
        self.chat_options = options;
        // Open only for now, it is still kept as folded.
        let options = settings::Chat {
            hidden: options.hidden || self.ui.chat_lent,
            ..options
        };
        if self.onboarding.is_none() {
            self.save_preference(
                |saved| saved.chat = options,
                "The chat choice applies for now but was not saved",
            );
        }
        self.chat_seen();
    }

    /// Whether the chat is on screen right now, over the stage's corner or in its place.
    pub(super) fn chat_showing(&self) -> bool {
        self.live()
            // In the background, a message waits as unread for you to come back.
            && self.in_front()
            && !self.window_hidden
            // The collection takes the stage and leaves the chat where it is.
            && self.tab != Tab::Statistics
            && self.onboarding.is_none()
            // Settings covers it.
            && self.settings_page.is_none()
            && !self.chat_folded()
    }

    /// Whether the chat shows what a search found, not a conversation.
    pub(crate) fn chat_finding(&self) -> bool {
        !self.chat_folded() && self.server().chat.finding()
    }

    /// Another conversation, or another server's, is shown from its newest line, whatever was
    /// read back in the last one.
    fn chat_turned(&mut self) {
        let view = ui::chat_view(self);
        if view != self.ui.chat_view {
            self.ui.chat_view = view;
            self.ui.chat_back = false;
            let chat = &mut self.server_mut().chat;
            chat.earlier = 0;
            chat.all_known();
        }
    }

    /// Clears the unread counts of what the chat has on screen, and its pop-up.
    pub(crate) fn chat_seen(&mut self) {
        self.chat_turned();
        // Read back, the lines below wait under the "new messages" control. Behind a search's
        // finds they wait too.
        if self.chat_showing() && !self.ui.chat_back && !self.chat_finding() {
            let layout = self.chat_options.layout;
            self.server_mut().chat.mark_seen(layout);
            self.ui.chat_toast = None;
        }
    }

    /// Counts a message you haven't seen, and pops it up while the chat is hidden.
    pub(super) fn chat_arrived(&mut self, id: hub::SessionId, entry: chat::Entry) {
        // With the Monster page off, a card somebody opened is only a line in the chat.
        if entry.own || (!self.monster_on() && monster::Unboxed::parse(&entry.text).is_some()) {
            return;
        }
        let now = Instant::now();
        let (layout, options) = (self.chat_options.layout, self.chat_options);
        let active = self.active == Some(id);
        if active {
            self.chat_turned();
        }
        let showing = active && self.chat_showing();
        let finding = self.chat_finding();
        let back = self.ui.chat_back || finding;
        // A private message is for you alone, and so is a line that names you: they sound
        // unless their conversation is on screen, and in the background they flash the taskbar.
        // Other channel and server messages only wait as unread.
        let for_you = entry.scope.is_private() || entry.mention;
        let in_front = self.in_front();
        let on_screen = showing && !finding && self.server().chat.shows(layout, &entry.scope);
        if for_you && !on_screen {
            self.play_sound(sounds::Sound::PrivateMessage);
        }
        if for_you && !in_front {
            self.background_attention(Some(id), None);
            self.message_missed(id, &entry);
        }
        let Some(session) = self.session_mut(id) else {
            return;
        };
        if showing && !back && session.chat.shows(layout, &entry.scope) {
            return;
        }
        session.chat.mark_unread(&entry.scope);
        if entry.mention && !active {
            session.unseen_mentions = session.unseen_mentions.saturating_add(1);
        }
        if active
            && !showing
            && options.popups
            && (for_you || !options.popups_private_only)
            && self.onboarding.is_none()
        {
            self.ui.chat_toast = Some(ui::ChatToast {
                entry,
                until: now + ui::ChatToast::SHOWN,
            });
            self.ui.chat_toast_hover = false;
        }
    }

    /// The person a private conversation is with, while they're on the server and visible.
    pub(crate) fn chat_member(&self, key: &str) -> Option<&client::Member> {
        self.server()
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| !member.is_self && client::chat_key(&member.uid, member.id) == key)
    }

    /// Someone else on a server, by the key their private conversation is filed under.
    fn member_by_key<'a>(session: &'a ServerSession, key: &str) -> Option<&'a client::Member> {
        session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| !member.is_self && client::chat_key(&member.uid, member.id) == key)
    }

    /// [`App::private_target`] on any server.
    pub(super) fn private_client(session: &ServerSession, key: &str) -> Option<u16> {
        if let Some(member) = Self::member_by_key(session, key) {
            return Some(member.id);
        }
        session.chat.hidden_client(key, |id| {
            session
                .state
                .channels
                .iter()
                .flat_map(|channel| &channel.members)
                .any(|member| member.id == id)
        })
    }

    /// The client a private conversation writes to: the person the tree shows under that key,
    /// else someone it leaves out, such as a server query client, at the client number they
    /// last wrote from, while nobody the tree shows has that number. None while there is
    /// nobody to write to.
    pub(crate) fn private_target(&self, key: &str) -> Option<u16> {
        Self::private_client(self.server(), key)
    }

    /// Where the connection sends what is written to a conversation. None while it can't be
    /// written to: the person or the channel has been left, or you aren't connected.
    pub(crate) fn chat_target(&self, scope: &chat::Scope) -> Option<client::ChatTarget> {
        if !self.live() {
            return None;
        }
        match scope {
            chat::Scope::Channel => Some(client::ChatTarget::Channel),
            chat::Scope::Server => Some(client::ChatTarget::Server),
            chat::Scope::Private(key) => (self.private_target(key)).map(client::ChatTarget::Client),
            chat::Scope::Past(_) => None,
        }
    }

    /// Opens the private conversation filed under `key` and puts the cursor in its box. While
    /// they can't be written to it shows what was said, where there is such a conversation.
    /// `name` names its tab unless there is a newer one.
    pub(super) fn chat_write_to(&mut self, key: String, name: &str) {
        let known = self.server().chat.peer(&key);
        if !self.live() || (known.is_none() && self.private_target(&key).is_none()) {
            return;
        }
        let name = self
            .chat_member(&key)
            .map(|member| member.name.clone())
            .or_else(|| known.map(|peer| peer.name.clone()))
            .unwrap_or_else(|| name.to_owned());
        self.chat_turn_to(chat::Scope::Private(key), &name);
        self.chat_focus();
        self.chat_seen();
    }

    /// Shows a conversation and points the message box at it. `name` is whom it is with. One Feed
    /// shows one that can't be written to alone, as the box would only be locked by it.
    fn chat_turn_to(&mut self, scope: chat::Scope, name: &str) {
        let tabs = self.chat_options.layout == chat::Layout::Tabs;
        let over = matches!(scope, chat::Scope::Private(_) | chat::Scope::Past(_))
            && self.chat_target(&scope).is_none();
        let chat = &mut self.server_mut().chat;
        if over && !tabs {
            chat.read(scope, name);
        } else {
            chat.open(scope, name);
        }
    }

    /// Brings the stage back into view for a message answered from its notice: out of Settings
    /// and the dialog for a server, and off a page that has no stage.
    pub(super) fn chat_come_back(&mut self) {
        if self.settings_page.is_some() {
            self.close_settings();
        }
        self.server_editor = None;
        // The large chat stands on Home, but gives way there to a stream you watch.
        let large = self.large_chat() && !self.server().streaming.active();
        if self.tab == Tab::Statistics || (self.tab == Tab::Monster && large) {
            let _ = self.update(Message::ShowTab(Tab::Home));
        }
    }

    /// Puts the caret in the message box, opening the chat if it is folded away.
    fn chat_focus(&mut self) {
        if !self.chat_fills() {
            self.set_chat_open(true);
        }
        self.ui.chat_input.focused = true;
    }

    /// Shows a conversation, as `chat_turn_to` does, and remembers that it is open.
    fn chat_open(&mut self, scope: chat::Scope) {
        let name = match &scope {
            chat::Scope::Private(key) => {
                let chat = &self.server().chat;
                chat.peer(key)
                    .map(|peer| peer.name.clone())
                    .or_else(|| self.chat_member(key).map(|member| member.name.clone()))
                    .or_else(|| chat.called(key).map(str::to_owned))
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        if matches!(scope, chat::Scope::Private(_) | chat::Scope::Past(_)) {
            self.chat_tab(&scope, false);
        }
        self.chat_turn_to(scope, &name);
    }

    /// Tabs show one conversation at a time, so an opened chat goes to one with something
    /// unread: a private one first, since those are what its button counts, then the one that
    /// was open. A private one that was open and has some itself stays. Where every conversation
    /// is shown together, it opens at the first private line that waits.
    fn chat_show_waiting(&mut self) {
        let layout = self.chat_options.layout;
        let chat = &self.server().chat;
        if layout != chat::Layout::Tabs || chat.everything {
            if let Some(line) = chat.first_private(layout) {
                self.chat_turned();
                self.chat_reveal(line);
            }
            return;
        }
        let private = |scope: &chat::Scope| matches!(scope, chat::Scope::Private(_));
        let open = [chat.target.clone()];
        let waiting = (open.iter().filter(|open| private(open)).cloned())
            .chain((chat.peers.iter()).map(|peer| chat::Scope::Private(peer.key.clone())))
            .chain(open.iter().cloned())
            .chain([chat::Scope::Channel, chat::Scope::Server])
            .find(|scope| chat.unread(scope) > 0);
        if let Some(scope) = waiting.filter(|scope| *scope != chat.target) {
            self.chat_open(scope);
        }
    }

    /// Shows a line a search found in its conversation, with what was said around it, and marks
    /// it for a moment.
    fn chat_show(&mut self, id: u64) -> Task {
        let layout = self.chat_options.layout;
        let chat = &mut self.server_mut().chat;
        chat.last_query = std::mem::take(&mut chat.query);
        chat.end_search();
        let Some(scope) = chat
            .entries()
            .find(|entry| entry.id == id)
            .map(|entry| chat.conversation(entry))
        else {
            return Task::none();
        };
        match layout {
            // The box keeps pointing where it did: only the view moves.
            chat::Layout::Feed => {
                if !chat.shown(layout).iter().any(|entry| entry.id == id) {
                    chat.filter = chat::Filter::All;
                }
            }
            chat::Layout::Tabs if chat.everything => {}
            chat::Layout::Tabs => self.chat_open(scope),
        }
        self.chat_turned();
        self.chat_reveal(id);
        self.ui.chat_found = Some(id);
        Task::Perform(Box::new(move || {
            std::thread::sleep(ui::MARKED);
            Message::ChatFoundSeen(id)
        }))
    }

    /// Brings a line of what the chat shows into view.
    fn chat_reveal(&mut self, id: u64) {
        let layout = self.chat_options.layout;
        // As far back as the line, with some lines before it.
        let chat = &mut self.server_mut().chat;
        let shown = chat.shown(layout);
        if let Some(at) = shown.iter().position(|entry| entry.id == id) {
            let back = shown.len() - at + 20;
            chat.earlier = back.saturating_sub(ui::CHAT_LINES);
            self.ui.chat_reveal = Some(id);
        }
        self.ui.chat_back = false;
    }

    /// The message box was pointed somewhere: One Feed widens rather than hide what is said
    /// there, and the caret is ready.
    fn chat_pointed(&mut self) {
        let layout = self.chat_options.layout;
        let chat = &mut self.server_mut().chat;
        if layout == chat::Layout::Feed && !chat.shows(layout, &chat.target) {
            chat.filter = chat::Filter::All;
        }
        self.chat_seen();
        self.ui.chat_input.focused = self.chat_showing();
    }

    /// Asks before the chat history is cleared, or puts that question away.
    pub(super) fn chat_clear_ask(&mut self, open: bool) {
        self.ui.chat_clear_asked = open;
        self.ui.chat_clear_failed = false;
    }

    /// The large chat has just given its place to a stream. If you were writing in it, the small
    /// one opens for now, although it is kept folded, so the message box stays at hand.
    pub(crate) fn lend_small_chat(&mut self) {
        let writing = self.ui.chat_input.focused || !self.server().chat.box_empty();
        if writing && self.chat_options.hidden && self.server().streaming.active() {
            self.chat_options.hidden = false;
            self.ui.chat_lent = true;
        }
    }

    /// Folds the small chat again that [`App::lend_small_chat`] opened: the large one is back,
    /// or another server is on screen.
    pub(crate) fn return_small_chat(&mut self) {
        if std::mem::take(&mut self.ui.chat_lent) {
            self.chat_options.hidden = true;
            self.ui.chat_input.focused &= self.chat_fills();
        }
    }

    /// Sends a line the server turned away once more, to where it was going.
    fn chat_retry(&mut self, id: u64) {
        let chat = &self.server().chat;
        let Some((text, target)) = chat
            .entries()
            .find(|line| line.id == id && line.kind == chat::Kind::Unsent)
            .and_then(|line| {
                let target = self.chat_target(&chat.conversation(line))?;
                Some((chat::outgoing(&line.text)?, target))
            })
        else {
            return;
        };
        self.begin_alert(Source::Chat);
        let number = self.server_mut().chat.number();
        if self.command(client::Command::Chat(target, text.clone(), Some(number))) {
            let chat = &mut self.server_mut().chat;
            chat.sent_again(number, id, &text, Instant::now());
        }
    }

    /// One Feed narrowed to other conversations widens again as something is sent, so what you
    /// say is seen.
    fn chat_show_sent(&mut self) {
        let layout = self.chat_options.layout;
        let chat = &mut self.server_mut().chat;
        chat.all_known();
        if layout == chat::Layout::Feed && !chat.shows(layout, &chat.target) {
            chat.filter = chat::Filter::All;
            self.chat_seen();
        }
    }
}

/// The identities to offer for linking to the collection: Flexspeak's own, under the nickname in
/// use, and those brought over from TeamSpeak. One that can't be read is left out.
pub(super) fn linkable(nickname: &str, kept: &[identities::Kept]) -> Vec<monster::FoundIdentity> {
    let own = client::load_identity()
        .map_err(|error| {
            tracing::warn!("Flexspeak's identity can't be offered for linking: {error:#}");
        })
        .ok()
        .map(|identity| monster::FoundIdentity {
            source: monster::OWN_SOURCE,
            name: nickname.trim().to_owned(),
            uid: identity.key().to_pub().get_uid(),
            linked: false,
            here: true,
        });
    let names = identities::names(kept);
    own.into_iter()
        .chain(
            kept.iter()
                .zip(names)
                .map(|(kept, name)| monster::FoundIdentity {
                    source: monster::TEAMSPEAK_SOURCE,
                    name,
                    uid: kept.uid.clone(),
                    linked: false,
                    here: true,
                }),
        )
        .collect()
}
