//! Bringing settings over from the TeamSpeak on this computer, on the app's side: everything it
//! has in setup, and server bookmarks to pick from in Settings.
//!
//! What is read is `ts6_import.rs`; identities and contacts come over beside it, each on their
//! own. Reading waits for the disk, and up to a second for TeamSpeak, on worker threads.

use std::collections::BTreeSet;

use crate::audio::DeviceChoice;
use crate::onboarding::address_key;
use crate::transmission::{self, Mode};
use crate::ts6_import::{self, Bookmark, Device, Imported, Program, Talk};
use crate::{App, Message, Tab, Task, audio_processing, identities, settings, ui};

#[derive(Debug, Clone)]
pub enum Msg {
    /// Setup: takes over what TeamSpeak has.
    TakeOver,
    TookOver(Imported, Vec<Program>),
    /// Setup: leaves the bookmark with this address out of the servers it adds.
    LeaveOut(String),
    /// Reads the bookmarks, to pick from: in Settings, on a start page without a server, or in
    /// place of adding one by hand.
    Import,
    Found(Imported, Vec<Program>),
    Pick(usize, bool),
    Confirm,
    /// These were picked, and the identities they use are kept now, or couldn't be.
    Add(
        Vec<Bookmark>,
        Result<identities::Imported, String>,
        Vec<identities::Kept>,
    ),
    Cancel,
}

/// Where the interface is with it.
#[derive(Debug, Default)]
pub struct State {
    /// What setup took over, once it was asked to and could read something.
    pub taken: Option<Imported>,
    pub reading: bool,
    /// The programs whose settings couldn't be read for setup.
    pub unread: Vec<Program>,
    /// How the identities came over with the rest. An import asked for beside the picker of
    /// one says so there.
    pub identities: Option<Result<String, String>>,
    /// The bookmarks to pick from, while that dialog is open.
    pub import: Option<Import>,
    /// How the last import of bookmarks went, or why it didn't work.
    pub note: Option<Result<String, String>>,
}

impl State {
    /// The bookmarks setup is going to add.
    pub fn bookmarks(&self) -> &[(Program, Bookmark)] {
        self.taken.as_ref().map_or(&[], |taken| &taken.bookmarks)
    }
}

/// The dialog with the bookmarks to pick from.
#[derive(Debug, Clone, Default)]
pub struct Import {
    /// The ones that aren't saved here yet.
    pub found: Vec<Candidate>,
    /// How many are.
    pub saved: usize,
    /// The programs whose bookmarks couldn't be read.
    pub unread: Vec<Program>,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub bookmark: Bookmark,
    pub picked: bool,
}

impl Import {
    pub fn picked(&self) -> usize {
        self.found.iter().filter(|found| found.picked).count()
    }
}

/// "1 server" or "3 servers".
pub fn servers(count: usize) -> String {
    match count {
        1 => "1 server".into(),
        n => format!("{n} servers"),
    }
}

/// That these programs' settings couldn't be read, if there are any.
pub fn unread_problem(unread: &[Program]) -> Option<String> {
    match unread {
        [] => None,
        [one] => Some(format!("{}'s settings couldn't be read.", one.name())),
        _ => Some("TeamSpeak's settings couldn't be read.".into()),
    }
}

/// What to choose for the device TeamSpeak names, which is nothing where it uses the system's
/// default. `None` if it isn't connected.
pub fn device_here(wanted: &Device, devices: &[DeviceChoice]) -> Option<Option<DeviceChoice>> {
    match wanted {
        Device::Default => Some(None),
        Device::Named(name) => devices
            .iter()
            .find(|device| device.name == *name)
            .map(|device| Some(device.clone())),
    }
}

/// These settings with TeamSpeak's way of talking.
pub fn talking_as(talk: Talk, settings: transmission::Settings) -> transmission::Settings {
    let release_ms = match talk.mode {
        Mode::PushToTalk => talk.release_ms,
        _ => settings.ptt_release_ms,
    };
    transmission::Settings {
        mode: talk.mode,
        ptt_release_ms: release_ms,
        ..settings
    }
}

/// How you talk in TeamSpeak, where this app can do the same on this system.
pub fn talk_here(found: &Imported) -> Option<(Program, Talk)> {
    found
        .talk
        .filter(|(_, talk)| talk.mode != Mode::VoiceActivation || audio_processing::AVAILABLE)
}

fn read(
    databases: Vec<std::path::PathBuf>,
    done: impl FnOnce(Imported, Vec<Program>) -> Msg + Send + 'static,
) -> Task {
    Task::Perform(Box::new(move || {
        let (found, unread) = ts6_import::read(&databases);
        Message::TeamSpeak(done(found, unread))
    }))
}

impl App {
    pub(crate) fn update_teamspeak(&mut self, msg: Msg) -> Task {
        match msg {
            Msg::TakeOver => {
                let databases = self.identities.teamspeak.clone();
                if self.onboarding.is_none() || self.taking_over() || databases.is_empty() {
                    return Task::none();
                }
                self.teamspeak.reading = true;
                self.teamspeak.unread.clear();
                self.teamspeak.identities = None;
                // What can't be read doesn't hold up the rest.
                return Task::batch([
                    read(databases, Msg::TookOver),
                    self.import_identities(None),
                    self.read_contacts(),
                ]);
            }
            Msg::TookOver(found, unread) => {
                if std::mem::take(&mut self.teamspeak.reading) && self.onboarding.is_some() {
                    self.took_over(found, unread);
                }
            }
            Msg::LeaveOut(address) => {
                if let Some(taken) = &mut self.teamspeak.taken {
                    let keep = |(_, bookmark): &(Program, Bookmark)| bookmark.address != address;
                    taken.bookmarks.retain(keep);
                }
            }
            Msg::Import => {
                let databases = self.identities.teamspeak.clone();
                if self.teamspeak.reading || databases.is_empty() {
                    return Task::none();
                }
                self.teamspeak.reading = true;
                self.teamspeak.note = None;
                return read(databases, Msg::Found);
            }
            Msg::Found(found, unread) => {
                // Settings or the dialog closed meanwhile: nobody waits for it any more.
                let waiting = self.settings_page.is_some()
                    || self.adding_server()
                    || self.asks_for_first_server();
                if std::mem::take(&mut self.teamspeak.reading) && waiting {
                    self.bookmarks_found(found, unread);
                }
            }
            Msg::Pick(index, picked) => {
                let import = self.teamspeak.import.as_mut();
                if let Some(found) = import.and_then(|import| import.found.get_mut(index)) {
                    found.picked = picked;
                }
            }
            Msg::Confirm => {
                let Some(import) = self.teamspeak.import.take() else {
                    return Task::none();
                };
                let picked = import.found.into_iter().filter(|found| found.picked);
                return self.keep_for(picked.map(|found| found.bookmark).collect());
            }
            Msg::Add(bookmarks, kept, all) => {
                self.identities.kept = all;
                match kept {
                    Ok(kept) => self.identities.items.extend(kept.items),
                    Err(error) => {
                        tracing::warn!("TeamSpeak identities can't be imported: {error}");
                    }
                }
                self.relink();
                self.add_bookmarks(bookmarks);
            }
            Msg::Cancel => self.teamspeak.import = None,
        }
        Task::none()
    }

    /// Looks for the TeamSpeak on this computer, whose settings can be offered. Nothing of them
    /// is read before that is asked for. Tests and tooling runs never see this computer's.
    pub(crate) fn find_teamspeak(&mut self) {
        if !cfg!(test) && !ui::tooling() {
            self.identities.teamspeak = identities::databases();
        }
    }

    /// Setup says how its own import went, not one from before, and nobody else says how
    /// setup's went.
    pub(crate) fn forget_teamspeak(&mut self) {
        self.teamspeak = State::default();
        (self.identities.note, self.contacts_note) = (None, None);
    }

    /// Something is still on its way from TeamSpeak into setup.
    pub(crate) fn taking_over(&self) -> bool {
        self.teamspeak.reading || self.identities.importing || self.contacts_reading
    }

    fn took_over(&mut self, mut found: Imported, unread: Vec<Program>) {
        tracing::info!(
            nickname = found.nickname.is_some(),
            bookmarks = found.bookmarks.len(),
            microphone = found.input.is_some(),
            speakers = found.output.is_some(),
            talk = ?found.talk.map(|(_, talk)| talk.mode),
            unread = unread.len(),
            "TeamSpeak's settings read for setup"
        );
        if unread.len() < self.identities.teamspeak.len() {
            self.apply_teamspeak(&mut found);
            self.teamspeak.taken = Some(found);
            self.onboarding_error = None;
        }
        self.teamspeak.unread = unread;
    }

    /// Fills in setup with what TeamSpeak has. Every value stays editable on its step; its
    /// servers are listed there.
    fn apply_teamspeak(&mut self, found: &mut Imported) {
        let typed = self.nickname.trim();
        match &found.nickname {
            Some((_, name)) if typed.is_empty() => self.nickname.clone_from(name),
            // The name you typed stays, so TeamSpeak's isn't among what came over.
            Some((_, name)) if typed != name => found.nickname = None,
            _ => {}
        }
        if let Some((_, wanted)) = &found.input
            && let Some(device) = device_here(wanted, &self.devices.inputs)
        {
            self.input = device;
        }
        if let Some((_, wanted)) = &found.output
            && let Some(device) = device_here(wanted, &self.devices.outputs)
        {
            self.output = device;
        }
        if let Some((_, talk)) = talk_here(found) {
            self.transmission = talking_as(talk, self.transmission);
        }
    }

    /// What didn't come over although it should have, for under the offer in setup.
    pub(crate) fn takeover_problems(&self) -> Vec<String> {
        let State {
            taken,
            unread,
            identities,
            ..
        } = &self.teamspeak;
        let mut problems: Vec<String> = unread_problem(unread).into_iter().collect();
        if taken.is_none() && !unread.is_empty() {
            problems.push("Close TeamSpeak and try again, or set things up here instead.".into());
        }
        // A program whose settings can't be read has said so already.
        if unread.is_empty()
            && let Some(Err(problem)) = identities
            && problem != identities::NONE_THERE
        {
            problems.push("Your identities couldn't be brought over.".into());
        }
        if !unread.contains(&Program::Three) && matches!(self.contacts_note, Some(Err(_))) {
            problems.push("Your friends and blocked people couldn't be read.".into());
        }
        problems
    }

    /// Whether the dialog that adds a server is open.
    fn adding_server(&self) -> bool {
        let editor = self.server_editor.as_ref();
        editor.is_some_and(|editor| editor.index.is_none())
    }

    /// Whether the start page is up with no server on it, where it offers this import itself.
    fn asks_for_first_server(&self) -> bool {
        self.onboarding.is_none() && self.tab == Tab::Home && self.servers.is_empty()
    }

    /// Offers the bookmarks that aren't saved here yet, or says why there are none.
    fn bookmarks_found(&mut self, found: Imported, unread: Vec<Program>) {
        let all = found.bookmarks.len();
        let new: Vec<Candidate> = found
            .bookmarks
            .into_iter()
            .filter(|(_, bookmark)| self.saved_at(&bookmark.address).is_none())
            .map(|(_, bookmark)| Candidate {
                bookmark,
                picked: true,
            })
            .collect();
        tracing::info!(all, new = new.len(), "TeamSpeak bookmarks read");
        if !new.is_empty() {
            // They take the place of the one that was to be added by hand.
            if self.adding_server() {
                self.server_editor = None;
            }
            self.teamspeak.import = Some(Import {
                saved: all - new.len(),
                found: new,
                unread,
            });
        } else if let Some(problem) = unread_problem(&unread) {
            self.teamspeak.note = Some(Err(format!("{problem} Close TeamSpeak and try again.")));
        } else if all == 0 {
            self.teamspeak.note = Some(Err("TeamSpeak has no bookmarks on this computer.".into()));
        } else {
            self.teamspeak.note = Some(Ok("Nothing new. They are all saved here already.".into()));
        }
    }

    /// Brings over the identities these bookmarks use, so that each server goes on knowing you,
    /// and then adds them.
    fn keep_for(&mut self, bookmarks: Vec<Bookmark>) -> Task {
        let wanted: BTreeSet<String> = bookmarks
            .iter()
            .map(|bookmark| bookmark.identity.clone())
            .filter(|identity| !identity.is_empty())
            .collect();
        let folder = self.identities.folder.clone();
        let (Some(folder), false) = (folder, wanted.is_empty()) else {
            self.add_bookmarks(bookmarks);
            return Task::none();
        };
        let databases = self.identities.teamspeak.clone();
        Task::Perform(Box::new(move || {
            let kept = identities::from_databases(&databases)
                .map(|found| identities::with_items(found, &wanted))
                .and_then(|found| identities::keep(&folder, found));
            Message::TeamSpeak(Msg::Add(
                bookmarks,
                kept.map_err(|error| format!("{error:#}")),
                identities::list(&folder),
            ))
        }))
    }

    /// Saves these bookmarks as servers, each with the identity TeamSpeak uses there.
    fn add_bookmarks(&mut self, bookmarks: Vec<Bookmark>) {
        let usual = self.usual_identity();
        let mut list = self.servers.clone();
        let (mut added, mut strangers) = (0, 0);
        for bookmark in bookmarks {
            // It may have been added by hand, or from another computer, in the meantime.
            if (list.iter()).any(|server| address_key(&server.address) == bookmark.address) {
                continue;
            }
            let own = self.identities.of_bookmark(&bookmark.identity).cloned();
            if own.is_none() && !bookmark.identity.is_empty() {
                strangers += 1;
            }
            list.push(settings::Server {
                name: bookmark.name,
                identity: own.unwrap_or_else(|| usual.clone()),
                ..settings::Server::new(bookmark.address)
            });
            added += 1;
        }
        if added == 0 {
            return;
        }
        tracing::info!(added, strangers, "TeamSpeak bookmarks imported");
        self.set_servers(list);
        let added = servers(added);
        self.teamspeak.note = Some(if strangers == 0 {
            Ok(format!("{added} added."))
        } else {
            Err(format!(
                "{added} added, but not every identity you use there could be brought over."
            ))
        });
    }
}
