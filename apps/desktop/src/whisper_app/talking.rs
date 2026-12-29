//! Whispering: a list's key held, whom it reaches, and what the bar says meanwhile.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::editor::{group_title, nodes};
use super::{EDITOR, Status, Whisperer, Whispering, numbered_group};
use crate::armed::Armed;
use crate::whisper::{self, Entry, Going, Key, List, Target, Whom};
use crate::{App, hub, shortcuts};

impl App {
    /// A list's key, or the reply's, as the shortcut rows show it.
    pub(crate) fn whisper_key(&self, binding: shortcuts::Binding) -> String {
        match binding {
            shortcuts::Binding::Whisper(Key::List(EDITOR)) => self
                .whisper_editor
                .as_ref()
                .map(|editor| editor.list.key.clone())
                .unwrap_or_default(),
            shortcuts::Binding::Whisper(key) => self.whisper.shortcut(key).to_owned(),
            other => self.keybind_draft.get(other).to_owned(),
        }
    }

    /// You are whispering on the server shown.
    pub(crate) fn whispering_here(&self) -> bool {
        let server = self.whispering.as_ref().and_then(|w| w.server);
        server.is_some() && server == self.active
    }

    /// What a list whispers to, in a few words, with its group's name if its server says it.
    pub(crate) fn whisper_summary(&self, list: &List) -> String {
        match &list.to {
            Whom::Group(group) => match self.whisper_server(list).and_then(|id| self.session(id)) {
                Some(server) => group_title(&server.state, group),
                None => group.title(),
            },
            Whom::Listed(_) => list.summary(),
        }
    }

    /// The channels a whisper goes to on the server shown, and the people there who hear it,
    /// while one is going on there.
    pub(crate) fn whisper_reach(&self) -> Option<(Vec<u64>, Vec<u16>)> {
        let whispering = self.whispering.as_ref()?;
        let server = self
            .session(whispering.server?)
            .filter(|server| Some(server.id) == self.active)
            .filter(|server| server.connected && !server.muted && !server.deafened)?;
        let (channels, clients, own) = nodes(&server.state);
        let to = whisper::resolve(&whispering.target, &channels, &clients, own);
        let people = whisper::hearers(&to, &channels, &clients, own).unwrap_or_default();
        Some(match to {
            whisper::Resolved::Listed { channels, .. } => (channels, people),
            whisper::Resolved::Group { .. } => (Vec::new(), people),
        })
    }

    /// What the whisper going on is called, and who hears it, or why nobody does.
    pub(crate) fn whisper_status(&self) -> Option<Status> {
        let whispering = self.whispering.as_ref()?;
        let status = |detail: String, reaches: bool| {
            Some(Status {
                name: whispering.name.clone(),
                detail,
                reaches,
            })
        };
        if let Some(trouble) = &whispering.trouble {
            return status(trouble.clone(), false);
        }
        let server = self.session(whispering.server?)?;
        if !server.connected {
            return status("Reconnecting…".into(), false);
        }
        if server.muted || server.deafened {
            let how = if server.deafened { "deafened" } else { "muted" };
            return status(format!("You're {how}, so nobody hears you"), false);
        }
        if let Some(missing) = server.voiceless() {
            return status(format!("{missing}, so nobody hears you"), false);
        }
        let (channels, clients, own) = nodes(&server.state);
        let to = whisper::resolve(&whispering.target, &channels, &clients, own);
        let on = if self.active == Some(server.id) {
            String::new()
        } else {
            format!(" on {}", server.title())
        };
        let Some(hearers) = whisper::hearers(&to, &channels, &clients, own) else {
            return status(format!("Channel commanders{on}"), true);
        };
        let names: Vec<&str> = server
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .filter(|member| hearers.contains(&member.id))
            .map(|member| member.name.as_str())
            .collect();
        let entries = match &*whispering.target {
            Target::List(list) => list.to.entries(),
            Target::Person { .. } | Target::Nobody => &[],
        };
        // The name right above says it already.
        let named = || {
            let person = |entry: &Entry| matches!(entry, Entry::Client { .. });
            names.len() == entries.len()
                && entries.iter().all(person)
                && names.iter().all(|name| whispering.name.contains(name))
        };
        match (names.as_slice(), &*whispering.target) {
            ([], Target::Person { .. }) => status("Not on the server right now".into(), false),
            ([], Target::List(list)) if list.to == Whom::Listed(Vec::new()) => {
                status("Nobody is on this list yet".into(), false)
            }
            ([], _) => status(format!("Nobody it reaches is here{on}"), false),
            ([_], Target::Person { .. }) => status(format!("Only they hear you{on}"), true),
            _ if named() => status(format!("Only they hear you{on}"), true),
            ([one], _) => status(format!("{one} hears you{on}"), true),
            ([one, two], _) => status(format!("{one} and {two} hear you{on}"), true),
            (more, _) => status(format!("{} people hear you{on}", more.len()), true),
        }
    }

    pub(crate) fn start_whisper(&mut self, key: Key, held: bool) {
        let nobody = |trouble: String| (None, Target::Nobody, Some(trouble));
        let (name, (server, target, trouble)) = match key {
            Key::Reply => match self.last_whisper.clone() {
                Some(last) if self.session(last.server).is_some_and(|s| s.connected) => {
                    let target = Target::Person {
                        id: last.id,
                        uid: last.uid,
                    };
                    (last.name, (Some(last.server), target, None))
                }
                Some(last) => {
                    let trouble = "You are no longer on their server".into();
                    (last.name, nobody(trouble))
                }
                None => {
                    let trouble = "Nobody has whispered to you yet".into();
                    ("Whisper back".into(), nobody(trouble))
                }
            },
            Key::List(index) => {
                let Some(list) = self.whisper.lists.get(index).cloned() else {
                    return;
                };
                let to = match self.whisper_server(&list) {
                    _ if numbered_group(&list) == Some(0) => nobody(list.summary()),
                    Some(server) => (Some(server), Target::List(list.clone()), None),
                    None => nobody(format!(
                        "You aren't connected to {}",
                        self.whisper_server_name(&list.server)
                    )),
                };
                (list.name, to)
            }
        };
        self.whisper_to(Whispering {
            server,
            key: Some(key),
            name,
            target: Arc::new(target),
            trouble,
            held,
        });
    }

    pub(super) fn whisper_to(&mut self, whispering: Whispering) {
        // Nobody could hear you anyway, whatever you say. One that is running still changes: its
        // server may be coming back.
        let heard = !self.loopback && self.sessions.iter().any(|session| session.connected);
        if !heard && self.whispering.is_none() {
            return;
        }
        tracing::debug!(
            target: "flexspeak::whisper",
            session = whispering.server.map(|id| id.0),
            reply = whispering.key == Some(Key::Reply),
            held = whispering.held,
            "whisper started"
        );
        // Not when one that is running goes on with nobody or somebody else.
        if self.whispering.is_none() {
            self.recap_note(flexspeak_api::usage::Metric::Whispers, 1);
        }
        let going = Going {
            server: whispering.server.map_or(0, |id| id.0),
            target: whispering.target.clone(),
        };
        self.whisper_shared
            .set(Some(going), whispering.key.filter(|_| whispering.held));
        self.whispering = Some(whispering);
    }

    pub(crate) fn stop_whisper(&mut self) {
        self.whisper_shared.set(None, None);
        if self.whispering.take().is_some() {
            tracing::debug!(target: "flexspeak::whisper", "whisper ended");
        }
    }

    /// The whisper going on stays with its list as the settings change from `before`: ending it
    /// would let your channel hear the rest of what you say. So does the editor with its own, and
    /// a shortcut being recorded on a list's row.
    pub(crate) fn whisper_follows(&mut self, before: &whisper::Settings) {
        if let Some(capture) = &mut self.key_capture
            && let shortcuts::Binding::Whisper(Key::List(at)) = capture.binding
            && let Some(old) = before.lists.get(at)
        {
            match (self.whisper.lists.iter()).position(|list| list.id == old.id) {
                Some(now) => capture.binding = shortcuts::Binding::Whisper(Key::List(now)),
                None => self.end_recording(),
            }
        }
        if let Some(editor) = &mut self.whisper_editor
            && let Some(old) = editor.index.and_then(|at| before.lists.get(at))
        {
            // Deleted meanwhile, it is a new list if you save it.
            editor.index = (self.whisper.lists.iter()).position(|list| list.id == old.id);
            if editor.index.is_none() {
                editor.remove_armed = Armed::default();
            }
        }
        let Some(whispering) = self.whispering.clone() else {
            return;
        };
        // The reply and what was picked from a menu are no list's.
        let Some(Key::List(at)) = whispering.key else {
            return;
        };
        let Some(old) = before.lists.get(at) else {
            return;
        };
        let lists = &self.whisper.lists;
        let Some(now) = lists.iter().position(|list| list.id == old.id) else {
            return self.whisper_to(Whispering {
                server: None,
                key: None,
                target: Arc::new(Target::Nobody),
                trouble: Some("This list was deleted".into()),
                held: false,
                ..whispering
            });
        };
        let list = &lists[now];
        if (now, list) == (at, old) {
            return;
        }
        // Letting go of another key than the one held ends nothing, so Stop has to.
        let same_key = list.key.trim() == old.key.trim() && !list.toggle;
        self.start_whisper(Key::List(now), whispering.held && same_key);
    }

    /// Who whispers to you on a server right now, and who started last.
    pub(crate) fn whispered(
        &mut self,
        server: hub::SessionId,
        from: BTreeSet<u16>,
        last: Option<u16>,
    ) {
        let Some(session) = self.session_mut(server) else {
            return;
        };
        let last = last.filter(|last| from.contains(last)).and_then(|last| {
            let mut members = session.state.channels.iter().flat_map(|c| &c.members);
            members.find(|member| member.id == last)
        });
        let last = last.map(|member| Whisperer {
            server,
            id: member.id,
            uid: member.uid.clone(),
            name: member.name.clone(),
        });
        session.whisperers = from;
        self.last_whisper = last.or(self.last_whisper.take());
    }
}
