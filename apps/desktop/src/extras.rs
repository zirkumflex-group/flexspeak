//! The parts of Flexspeak not everyone wants, each with a switch on Settings > Extras. One that
//! is off leaves no trace: no button, menu entry, notice, sound or page of settings, and nothing
//! asked of the server for it. What it has saved stays, for when it is switched on again.
//!
//! Whoever never touched a switch gets what suits them: an extra they use is on, one they never
//! used is off. Only what somebody chose is saved ([`Chosen`]).
//!
//! A new extra gets a variant of [`Extra`], a row in `ui/settings/extras_page.rs`, and a look at
//! its switch wherever it shows.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::{
    App, Message, ServerSession, SettingsPage, Tab, Task, contacts_app, lyl, role_icons,
    server_icons, settings, shortcuts::Keybinds, whisper,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// Whispering to others. Whispers to you play either way, unless Settings > Audio says not.
    Whisper,
    /// Friends and blocked people. The switch itself is `contacts::Settings::on`, from before
    /// there was a page for all of them.
    Friends,
    /// Drawing on streams: viewers on what you share, and you on what you watch.
    Drawing,
    /// The Monster page and everything the cans do elsewhere.
    Monster,
    /// LiveYourLife's ranks beside names, its people in their order, and its channels in one. Its Groups dialog knows the
    /// server's headings either way: they are no groups.
    Lyl,
}

impl Extra {
    /// The extra this page of settings is about, which is there only while that is on.
    pub fn with_page(page: SettingsPage) -> Option<Self> {
        match page {
            SettingsPage::Whisper => Some(Self::Whisper),
            SettingsPage::Friends => Some(Self::Friends),
            _ => None,
        }
    }
}

/// What somebody chose; `None` where they never did.
///
/// It travels with the account, and a version from before an extra was added has to read a copy
/// from one after it, so a name it doesn't know is no error here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whisper: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monster: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyl: Option<bool>,
}

impl Chosen {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Takes the choices made in `other`, and keeps this one's where it has none.
    pub fn take(&mut self, other: Self) {
        self.whisper = other.whisper.or(self.whisper);
        self.drawing = other.drawing.or(self.drawing);
        self.monster = other.monster.or(self.monster);
        self.lyl = other.lyl.or(self.lyl);
    }

    /// Whether drawing on streams is on, which it is only for whoever chose it.
    pub fn drawing(&self) -> bool {
        self.drawing == Some(true)
    }

    /// Whether whispering is on. Without a choice it is for whoever has a list or a key for it.
    pub fn whisper(&self, saved: &whisper::Settings) -> bool {
        self.whisper
            .unwrap_or(!saved.lists.is_empty() || !saved.reply_key.trim().is_empty())
    }

    /// The whisper settings that count: while whispering is off, its shortcuts do nothing and are
    /// free for something else. What happens to whispers to you stays.
    pub fn whisper_in_use<'a>(&self, saved: &'a whisper::Settings) -> Cow<'a, whisper::Settings> {
        if self.whisper(saved) {
            Cow::Borrowed(saved)
        } else {
            Cow::Owned(whisper::Settings {
                lists: Vec::new(),
                reply_key: String::new(),
                ..*saved
            })
        }
    }

    /// Switched on or off, or `None` for the one kept elsewhere.
    fn of(&mut self, extra: Extra) -> Option<&mut Option<bool>> {
        match extra {
            Extra::Whisper => Some(&mut self.whisper),
            Extra::Friends => None,
            Extra::Drawing => Some(&mut self.drawing),
            Extra::Monster => Some(&mut self.monster),
            Extra::Lyl => Some(&mut self.lyl),
        }
    }
}

/// `saved` without the shortcuts that something else took while whispering was off. The lists
/// stay, to be given others.
pub fn without_taken_keys(saved: &whisper::Settings, keys: &Keybinds) -> whisper::Settings {
    let mut free = saved.clone();
    if keys.parse_with(&free).is_ok() {
        return free;
    }
    let lists = std::mem::take(&mut free.lists);
    if keys.parse_with(&free).is_err() {
        free.reply_key.clear();
    }
    for list in lists {
        free.lists.push(list);
        if keys.parse_with(&free).is_err()
            && let Some(list) = free.lists.last_mut()
        {
            list.key.clear();
        }
    }
    free
}

impl settings::Settings {
    /// The whisper settings that count (`Chosen::whisper_in_use`).
    pub fn whisper_in_use(&self) -> Cow<'_, whisper::Settings> {
        self.extras.whisper_in_use(&self.whisper)
    }
}

impl ServerSession {
    /// Whether this is LiveYourLife's server, to be shown as such.
    pub fn as_lyl(&self) -> bool {
        !self.lyl_off && lyl::is(&self.state)
    }
}

impl App {
    pub(crate) fn extra_on(&self, extra: Extra) -> bool {
        match extra {
            Extra::Whisper => self.extras.whisper(&self.whisper),
            Extra::Friends => self.contacts.on,
            Extra::Drawing => self.extras.drawing(),
            Extra::Monster => self
                .extras
                .monster
                .or(self.monster_used)
                .unwrap_or(self.monster.used_before),
            // The server's own identity decides where it shows, so nobody else ever sees it.
            Extra::Lyl => self.extras.lyl.unwrap_or(true),
        }
    }

    pub(crate) fn monster_on(&self) -> bool {
        self.extra_on(Extra::Monster)
    }

    /// Whether LiveYourLife's row has a place on the page: for whoever has been there or is
    /// about to go.
    pub(crate) fn lyl_known(&self) -> bool {
        self.extras.lyl.is_some()
            || (self.servers.iter()).any(|server| server_icons::is_lyl(&server.address))
            || self.sessions.iter().any(|session| lyl::is(&session.state))
    }

    /// The whisper settings that count (`Chosen::whisper_in_use`).
    pub(crate) fn whisper_in_use(&self) -> whisper::Settings {
        self.extras.whisper_in_use(&self.whisper).into_owned()
    }

    /// Settings > Extras: a switch.
    pub(crate) fn switch_extra(&mut self, extra: Extra, on: bool) -> Task {
        tracing::info!(target: "flexspeak::extras", ?extra, on, "switched");
        let Some(chosen) = self.extras.of(extra) else {
            return self.update(Message::Contacts(contacts_app::Msg::On(on)));
        };
        *chosen = Some(on);
        let extras = self.extras;
        if extra == Extra::Whisper && on {
            self.whisper = without_taken_keys(&self.whisper, &self.keybinds);
        }
        let whisper = self.whisper.clone();
        self.save_preference(
            |saved| {
                saved.extras = extras;
                saved.whisper = whisper;
            },
            "The switch applies for now but was not saved",
        );
        self.extras_changed();
        if extra == Extra::Drawing {
            let key = if on { self.drawing.key.as_str() } else { "" };
            self.keybinds = self.keybinds.with_drawing(key, &self.whisper_in_use());
            self.keybind_draft = self.keybinds.clone();
        }
        let keyed = matches!(extra, Extra::Whisper | Extra::Drawing);
        if keyed && self.onboarding.is_none() && self.key_capture.is_none() {
            self.give_back_shortcuts();
        }
        if extra == Extra::Lyl && on {
            // Everyone's rank is read anew, which sorts them, and its picture fetched.
            let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
            return Task::batch(ids.into_iter().filter_map(|id| self.role_icons_due(id)));
        }
        Task::none()
    }

    /// To an extra's settings, or to its page.
    pub(crate) fn open_extra(&mut self, extra: Extra) -> Task {
        let to = match extra {
            Extra::Whisper => Message::OpenSettings(SettingsPage::Whisper),
            Extra::Friends => Message::OpenSettings(SettingsPage::Friends),
            Extra::Monster => {
                self.close_settings();
                Message::ShowTab(Tab::Monster)
            }
            Extra::Drawing | Extra::Lyl => return Task::none(),
        };
        self.update(to)
    }

    /// Clears away what an extra that is off had going, after its switch or the settings changed.
    /// Its shortcuts are the caller's.
    pub(crate) fn extras_changed(&mut self) {
        let monster_off = self.extras.monster == Some(false);
        if std::mem::replace(&mut self.monster.off, monster_off) && !monster_off {
            // As at launch: the cans are asked for, and with them the caffeine.
            self.monster_warmed = false;
        }
        if !self.monster_on() {
            self.leave_monster();
        }
        if !self.extra_on(Extra::Whisper) {
            self.stop_whisper();
            (self.whisper_editor, self.whisper_import) = (None, None);
        }
        self.drawing_changed();
        let lyl_off = !self.extra_on(Extra::Lyl);
        self.home.lyl_off = lyl_off;
        for session in &mut self.sessions {
            session.lyl_off = lyl_off;
            if lyl_off {
                session.role_icons = role_icons::RoleIcons::default();
                session.state.by_name();
            }
        }
        // A page that is gone leaves you where its switch is.
        let gone = |page| Extra::with_page(page).is_some_and(|extra| !self.extra_on(extra));
        let (open, recent) = (self.settings_page, self.settings_recent);
        let (open_gone, recent_gone) = (open.is_some_and(gone), gone(recent));
        if open_gone {
            self.settings_page = Some(SettingsPage::Extras);
        }
        if recent_gone {
            self.settings_recent = SettingsPage::Extras;
        }
    }

    /// Off the Monster page, and without what the cans do elsewhere.
    fn leave_monster(&mut self) {
        if self.tab == Tab::Monster {
            let _ = self.update(Message::ShowTab(Tab::Home));
        }
        self.monster.reveal = None;
        self.monster.confirming = None;
        self.reveal_sound = None;
        self.unbox_sound = None;
        self.announce = None;
        self.levels.clear();
        for session in &mut self.sessions {
            session.unboxed.clear();
        }
        self.watch_caffeine();
    }

    /// Learns from the account whether somebody who never chose has cans, which switches the page
    /// on: for a new computer, or a can added on the phone. That they have some is never unlearnt.
    pub(crate) fn note_monster_use(&mut self) {
        if self.extras.monster.is_some()
            || self.monster_used == Some(true)
            || !self.monster.cans_known()
        {
            return;
        }
        let used = Some(!self.monster.cans.is_empty() || self.tab == Tab::Monster);
        if self.monster_used == used {
            return;
        }
        self.monster_used = used;
        self.save_preference(
            |saved| saved.monster_used = used,
            "Whether you use the Monster page was not saved",
        );
        self.extras_changed();
        self.watch_caffeine();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whisper::List;

    fn list(name: &str, key: &str) -> List {
        List {
            key: key.into(),
            ..List::new(name.into(), name.into())
        }
    }

    #[test]
    fn whispering_is_on_for_who_uses_it_until_they_choose() {
        let mut saved = whisper::Settings::default();
        let mut chosen = Chosen::default();
        assert!(!chosen.whisper(&saved));
        saved.reply_key = "F20".into();
        assert!(chosen.whisper(&saved));
        saved.reply_key.clear();
        saved.lists.push(list("Raid", ""));
        assert!(chosen.whisper(&saved));
        chosen.whisper = Some(false);
        assert!(!chosen.whisper(&saved));
        chosen.whisper = Some(true);
        assert!(chosen.whisper(&whisper::Settings::default()));
    }

    #[test]
    fn whispering_that_is_off_gives_its_shortcuts_away_and_keeps_the_rest() {
        let saved = whisper::Settings {
            lists: vec![list("Raid", "F20")],
            reply_key: "F21".into(),
            accept: false,
            duck: true,
        };
        let off = Chosen {
            whisper: Some(false),
            ..Chosen::default()
        };
        let used = off.whisper_in_use(&saved);
        assert!(used.lists.is_empty() && used.reply_key.is_empty());
        assert!(!used.accept && used.duck);
        assert_eq!(*Chosen::default().whisper_in_use(&saved), saved);
    }

    #[test]
    fn a_shortcut_taken_meanwhile_stays_with_who_took_it() {
        let saved = whisper::Settings {
            lists: vec![
                list("Raid", "F20"),
                list("Staff", "F21"),
                list("Taxi", "F22"),
            ],
            reply_key: "F23".into(),
            ..whisper::Settings::default()
        };
        let keys = Keybinds {
            toggle_mute: "F21".into(),
            toggle_deafen: "F23".into(),
            ..Keybinds::default()
        };
        let free = without_taken_keys(&saved, &keys);
        assert!(keys.parse_with(&free).is_ok());
        assert_eq!(free.reply_key, "");
        let left: Vec<(&str, &str)> = (free.lists.iter())
            .map(|list| (list.name.as_str(), list.key.as_str()))
            .collect();
        assert_eq!(left, [("Raid", "F20"), ("Staff", ""), ("Taxi", "F22")]);
        // Nothing in the way, nothing taken.
        assert_eq!(without_taken_keys(&saved, &Keybinds::default()), saved);
    }

    #[test]
    fn a_choice_from_a_later_version_is_read_past() {
        let read: Chosen =
            serde_json::from_value(serde_json::json!({"monster": true, "nicotine": false}))
                .unwrap();
        assert_eq!(
            read,
            Chosen {
                monster: Some(true),
                ..Chosen::default()
            }
        );
        let mut here = Chosen {
            whisper: Some(false),
            monster: Some(false),
            ..Chosen::default()
        };
        here.take(read);
        assert_eq!(
            here,
            Chosen {
                whisper: Some(false),
                monster: Some(true),
                ..Chosen::default()
            }
        );
    }
}
