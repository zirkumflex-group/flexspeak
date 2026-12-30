//! Friends and blocked people on the app's side: marking somebody, and bringing over the marks
//! TeamSpeak 3 has.
//!
//! Blocking somebody mutes them and unblocking unmutes them, but the mute stays its own setting:
//! somebody blocked can be unmuted and is still blocked.

use crate::contacts::{self, Contact, Found, Import, Standing};
use crate::{App, Message, Task, file_words};

#[derive(Debug, Clone)]
pub enum Msg {
    /// Settings: whether marks show, sound and can be made.
    On(bool),
    /// From a person's menu: marks them, or with `None` takes their mark away.
    Mark(u16, Option<Standing>),
    /// From the list in Settings, by identity, with a second press.
    Forget(String),
    /// Reads TeamSpeak 3's contacts, to pick from.
    Import,
    Found(Result<Vec<Found>, String>),
    Pick(usize, bool),
    PickAll(bool),
    Confirm,
    Cancel,
}

/// "1 friend and 3 blocked people", leaving out what there is none of.
fn counted(friends: usize, blocked: usize) -> String {
    let friends = match friends {
        0 => None,
        1 => Some("1 friend".to_owned()),
        n => Some(format!("{n} friends")),
    };
    let blocked = match blocked {
        0 => None,
        1 => Some("1 blocked person".to_owned()),
        n => Some(format!("{n} blocked people")),
    };
    friends
        .into_iter()
        .chain(blocked)
        .collect::<Vec<_>>()
        .join(" and ")
}

impl App {
    pub(crate) fn update_contacts(&mut self, msg: Msg) -> Task {
        match msg {
            Msg::On(on) => {
                self.contacts.on = on;
                self.contacts_note = None;
                self.save_contacts();
            }
            Msg::Mark(id, standing) => {
                let Some((uid, name)) = self
                    .find_member(id)
                    .filter(|member| !member.uid.is_empty() && !member.is_self)
                    .map(|member| (member.uid.clone(), member.name.clone()))
                else {
                    return Task::none();
                };
                self.mark(uid, &name, standing, true);
                self.save_contacts();
            }
            Msg::Forget(uid) => {
                // The first press only asks: nobody offline could be marked again.
                let now = std::time::Instant::now();
                if !crate::armed::press_for(&mut self.contacts_removing, &uid, now) {
                    return Task::none();
                }
                self.contacts_removing = None;
                self.mark(uid, "", None, true);
                self.save_contacts();
            }
            Msg::Import => return self.read_contacts(),
            Msg::Found(result) => self.contacts_found(result),
            Msg::Pick(index, picked) => {
                if let Some(candidate) = self
                    .contacts_import
                    .as_mut()
                    .and_then(|import| import.found.get_mut(index))
                {
                    candidate.picked = picked;
                }
            }
            Msg::PickAll(picked) => {
                if let Some(import) = &mut self.contacts_import {
                    for candidate in &mut import.found {
                        candidate.picked = picked;
                    }
                }
            }
            Msg::Confirm => {
                if let Some(import) = self.contacts_import.take() {
                    self.import_contacts(import);
                }
            }
            Msg::Cancel => self.contacts_import = None,
        }
        Task::none()
    }

    /// Reads TeamSpeak 3's contacts on a worker thread: it waits for the disk, and up to a second
    /// for TeamSpeak.
    pub(crate) fn read_contacts(&mut self) -> Task {
        let Some(path) = contacts::teamspeak3(&self.identities.teamspeak).cloned() else {
            return Task::none();
        };
        if std::mem::replace(&mut self.contacts_reading, true) {
            return Task::none();
        }
        self.contacts_note = None;
        Task::Perform(Box::new(move || {
            Message::Contacts(Msg::Found(
                contacts::read(&path).map_err(|error| file_words::sentence(&error)),
            ))
        }))
    }

    /// Offers what was found to pick from. Setup has said what comes over before its button was
    /// pressed, so there it is taken as it is.
    fn contacts_found(&mut self, result: Result<Vec<Found>, String>) {
        self.contacts_reading = false;
        let found = match result {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("TeamSpeak's contacts can't be read: {error}");
                self.contacts_note = Some(Err(error));
                return;
            }
        };
        let all = found.len();
        let import = Import::new(found, &self.contacts);
        tracing::info!(all, new = import.found.len(), "TeamSpeak contacts read");
        if self.onboarding.is_some() {
            if import.picked() > 0 {
                self.import_contacts(import);
            }
        } else if all == 0 {
            self.contacts_note = Some(Err(
                "TeamSpeak 3 has no friends or blocked people on this computer.".into(),
            ));
        } else if import.found.is_empty() {
            // They are all marked here, so the import has only to turn the marks on.
            self.contacts.on = true;
            self.save_contacts();
            self.contacts_note = Some(Ok("Nothing new. They are all marked here already.".into()));
        } else {
            self.contacts_import = Some(import);
        }
    }

    /// Marks everyone picked and turns marks on.
    fn import_contacts(&mut self, import: Import) {
        let mut counts = [0, 0];
        for candidate in import.found {
            if !candidate.picked {
                continue;
            }
            let found = candidate.found;
            counts[usize::from(found.standing == Standing::Blocked)] += 1;
            for uid in found.uids {
                self.mark(uid, &found.name, Some(found.standing), found.muted);
            }
        }
        if counts == [0, 0] {
            return;
        }
        tracing::info!(
            friends = counts[0],
            blocked = counts[1],
            "TeamSpeak contacts imported"
        );
        self.contacts.on = true;
        self.save_contacts();
        self.contacts_note = Some(Ok(format!("{} added.", counted(counts[0], counts[1]))));
    }

    /// Marks an identity, or takes its mark away. Becoming blocked mutes them, unless `mute` is
    /// off, and no longer being blocked unmutes them. A mark that stays as it was changes nothing
    /// about how they are heard, since that may have been set since.
    fn mark(&mut self, uid: String, name: &str, standing: Option<Standing>, mute: bool) {
        let name = contacts::tidy(name);
        let before = match standing {
            Some(standing) => self
                .contacts
                .people
                .insert(uid.clone(), Contact { standing, name }),
            None => self.contacts.people.remove(&uid),
        }
        .map(|contact| contact.standing);
        let blocked = |standing| standing == Some(Standing::Blocked);
        match (blocked(before), blocked(standing)) {
            (false, true) if mute => self.change_user_audio(uid, |audio| audio.muted = true),
            (true, false) => self.change_user_audio(uid, |audio| audio.muted = false),
            _ => {}
        }
    }

    /// Saves the marks, and the mutes that came with them, in one go.
    fn save_contacts(&mut self) {
        let contacts = self.contacts.clone();
        let audio = self.user_audio.clone();
        self.save_preference(
            |saved| {
                saved.contacts = contacts;
                saved.user_audio = audio;
            },
            "Your friends and blocked people apply for now but were not saved",
        );
        self.bar_blocked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_over_is_counted_in_words() {
        assert_eq!(counted(1, 0), "1 friend");
        assert_eq!(counted(2, 1), "2 friends and 1 blocked person");
        assert_eq!(counted(0, 3), "3 blocked people");
    }
}
