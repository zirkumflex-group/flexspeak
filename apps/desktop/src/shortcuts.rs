use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, anyhow, bail};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use rune::{Key, KeyEvent, PhysicalInput, PhysicalKeyCode, PointerButton};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{keyboard, whisper::Key as WhisperKey};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Keybinds {
    pub toggle_mute: String,
    pub toggle_deafen: String,
    // Older two-key profiles retain their bindings without claiming a new global key.
    #[serde(default)]
    pub push_to_talk: String,
    /// The shortcuts also work while Shift, Ctrl or Alt is held for something else.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub extra_modifiers: bool,
}

impl Default for Keybinds {
    fn default() -> Self {
        Self {
            toggle_mute: "Ctrl+Shift+M".into(),
            toggle_deafen: "Ctrl+Shift+D".into(),
            push_to_talk: "Ctrl+Shift+Space".into(),
            extra_modifiers: false,
        }
    }
}

impl Keybinds {
    /// As they are saved.
    pub fn trimmed(&self) -> Self {
        Self {
            toggle_mute: self.toggle_mute.trim().into(),
            toggle_deafen: self.toggle_deafen.trim().into(),
            push_to_talk: self.push_to_talk.trim().into(),
            extra_modifiers: self.extra_modifiers,
        }
    }

    /// Whether Shift can't be held along with one of the hotkeys: Windows then reports the digits
    /// of the number pad as Insert, the arrows and so on, with no Shift held.
    pub fn shift_renames_one(&self, whisper: &crate::whisper::Settings) -> bool {
        use Code::*;
        cfg!(windows)
            && self.parse_with(whisper).is_ok_and(|keys| {
                hotkeys(&keys).iter().any(|(binding, key)| {
                    *binding != Binding::PushToTalk
                        && matches!(
                            key.key,
                            Numpad0
                                | Numpad1
                                | Numpad2
                                | Numpad3
                                | Numpad4
                                | Numpad5
                                | Numpad6
                                | Numpad7
                                | Numpad8
                                | Numpad9
                                | NumpadDecimal
                        )
                })
            })
    }

    /// The keys that are set, each with its action. Any of them may be left empty.
    #[cfg(test)]
    pub fn parse(&self) -> Result<Vec<(Binding, Trigger)>> {
        self.parse_with(&crate::whisper::Settings::default())
    }

    /// These keys and those that whisper, each with its action.
    pub fn parse_with(
        &self,
        whisper: &crate::whisper::Settings,
    ) -> Result<Vec<(Binding, Trigger)>> {
        let mut keys: Vec<(Binding, Trigger)> = Vec::new();
        for (binding, what) in [
            (Binding::Mute, "mute"),
            (Binding::Deafen, "deafen"),
            (Binding::PushToTalk, "push-to-talk"),
        ] {
            let shortcut = self.get(binding).trim();
            if shortcut.is_empty() {
                continue;
            }
            let mut key =
                Trigger::parse(shortcut).with_context(|| format!("Invalid {what} shortcut"))?;
            if binding == Binding::PushToTalk {
                key = key.or_modifier();
            }
            if keys.iter().any(|(_, other)| *other == key) {
                bail!("Mute, deafen and push-to-talk must use different shortcuts.");
            }
            keys.push((binding, key));
        }
        let lists = whisper.lists.iter().enumerate();
        let whispers = std::iter::once((WhisperKey::Reply, &whisper.reply_key))
            .chain(lists.map(|(index, list)| (WhisperKey::List(index), &list.key)));
        for (whisper_key, shortcut) in whispers {
            let shortcut = shortcut.trim();
            if shortcut.is_empty() {
                continue;
            }
            let key = Trigger::parse(shortcut).with_context(|| match whisper_key {
                WhisperKey::Reply => "Invalid shortcut to whisper back".to_owned(),
                WhisperKey::List(index) => {
                    format!("Invalid shortcut for “{}”", whisper.lists[index].name)
                }
            })?;
            if let Some((other, _)) = keys.iter().find(|(_, other)| *other == key) {
                let other = match other {
                    Binding::Mute => "mute".to_owned(),
                    Binding::Deafen => "deafen".to_owned(),
                    Binding::PushToTalk => "push-to-talk".to_owned(),
                    Binding::Whisper(WhisperKey::Reply) => "whispering back".to_owned(),
                    Binding::Whisper(WhisperKey::List(index)) => {
                        format!("“{}”", whisper.lists[*index].name)
                    }
                };
                bail!(
                    "{} is already the shortcut for {other}.",
                    keyboard::in_words(shortcut)
                );
            }
            keys.push((Binding::Whisper(whisper_key), key));
        }
        Ok(keys)
    }
}

/// The mouse buttons a shortcut can be on, named as in most games' settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    /// The wheel.
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub const ALL: [Self; 3] = [Self::Middle, Self::Back, Self::Forward];

    fn name(self) -> &'static str {
        match self {
            Self::Middle => "Mouse3",
            Self::Back => "Mouse4",
            Self::Forward => "Mouse5",
        }
    }
}

/// What a shortcut is pressed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Key(HotKey),
    /// Heard only on Windows, by listening for it: the system has no hotkeys for it. In the
    /// settings file it is written like a key, as in `Shift+Mouse4`. Builds before it refuse a
    /// file that has one.
    Mouse(MouseButton, Modifiers),
    /// Shift, Ctrl or Alt by itself, the left or the right one, as in `ControlLeft`. Only for
    /// push-to-talk, and heard as a mouse button is.
    Modifier(Code),
}

impl Trigger {
    pub fn parse(shortcut: &str) -> Result<Self> {
        let (mods, last) = shortcut
            .rsplit_once('+')
            .map_or((None, shortcut), |(mods, last)| (Some(mods), last.trim()));
        let Some(button) = MouseButton::ALL
            .into_iter()
            .find(|button| button.name().eq_ignore_ascii_case(last))
        else {
            let key: HotKey = shortcut.parse()?;
            // So that a key has one name here, whichever the settings file has.
            let name = keyboard::one_name(key.key);
            return Ok(Self::Key(HotKey::new(Some(key.mods), name)));
        };
        // Any key in the button's place has the modifiers read as every other shortcut's are.
        let mods = match mods {
            None => Modifiers::empty(),
            Some(mods) => format!("{mods}+A").parse::<HotKey>()?.mods,
        };
        Ok(Self::Mouse(button, mods))
    }

    /// The same for push-to-talk, which can also be Shift, Ctrl or Alt by itself.
    fn or_modifier(self) -> Self {
        match self {
            Self::Key(key) if key.mods.is_empty() && keyboard::modifier(key.key).is_some() => {
                Self::Modifier(key.key)
            }
            other => other,
        }
    }

    /// What a [`GlobalHotKeyEvent`] calls it: its hotkey's own id, or one no hotkey has.
    pub fn id(self) -> u32 {
        match self {
            Self::Key(key) => key.id(),
            // Below the modifiers a hotkey's id is the number of its key, of a few hundred.
            Self::Mouse(button, mods) => (mods.bits() << 16) | 0xff00 | button as u32,
            Self::Modifier(key) => HotKey::new(None, key).id(),
        }
    }

    fn mods(self) -> Modifiers {
        match self {
            Self::Key(key) => key.mods,
            Self::Mouse(_, mods) => mods,
            Self::Modifier(_) => Modifiers::empty(),
        }
    }

    /// The same key or button with these held.
    fn with_mods(self, mods: Modifiers) -> Self {
        match self {
            Self::Key(key) => Self::Key(HotKey::new(Some(mods), key.key)),
            Self::Mouse(button, _) => Self::Mouse(button, mods),
            Self::Modifier(_) => self,
        }
    }
}

/// Which shortcut a setting or recording is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    Mute,
    Deafen,
    PushToTalk,
    Whisper(WhisperKey),
}

impl Keybinds {
    /// The key for one of these three; the whisper keys live in the whisper settings.
    pub fn get(&self, binding: Binding) -> &str {
        match binding {
            Binding::Mute => &self.toggle_mute,
            Binding::Deafen => &self.toggle_deafen,
            Binding::PushToTalk => &self.push_to_talk,
            Binding::Whisper(_) => "",
        }
    }

    /// Whether this key press in the window is the push-to-talk key, held with other modifiers
    /// or not.
    pub fn talks(&self, key: &KeyEvent, physical: Option<PhysicalKeyCode>, alt_gr: bool) -> bool {
        let Recorded::Shortcut(pressed) = record(key, physical, alt_gr) else {
            return false;
        };
        let (Ok(Trigger::Key(wanted)), Ok(Trigger::Key(pressed))) = (
            Trigger::parse(self.push_to_talk.trim()),
            Trigger::parse(&pressed),
        ) else {
            return false;
        };
        pressed.key == wanted.key && pressed.mods.contains(wanted.mods)
    }

    pub fn with(&self, binding: Binding, shortcut: String) -> Self {
        let mut next = self.clone();
        match binding {
            Binding::Mute => next.toggle_mute = shortcut,
            Binding::Deafen => next.toggle_deafen = shortcut,
            Binding::PushToTalk => next.push_to_talk = shortcut,
            Binding::Whisper(_) => {}
        }
        next
    }
}

/// What a key press means while a shortcut is being recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Nothing to act on yet, such as a key with no name.
    Ignored,
    /// A key no shortcut can have, which is worth saying.
    Unusable,
    Cancel,
    Clear,
    Shortcut(String),
}

/// Turns one key press into a shortcut like `Ctrl+Shift+M`. `alt_gr` says whether AltGr is held,
/// which `key` leaves out.
pub fn record(key: &KeyEvent, physical: Option<PhysicalKeyCode>, alt_gr: bool) -> Recorded {
    let mods = key.mods;
    let plain = held(mods, alt_gr).is_empty();
    match key.key {
        Key::Modifier { .. } => return Recorded::Ignored,
        Key::Escape if plain => return Recorded::Cancel,
        Key::Backspace | Key::Delete if plain => return Recorded::Clear,
        _ => {}
    }
    // The physical key is the same whichever modifiers are held, unlike the character it typed.
    if let Some(physical) = physical {
        return record_position(physical, mods, alt_gr);
    }
    match typed_name(&key.key) {
        Some(name) => shortcut(mods, alt_gr, &name),
        None => Recorded::Ignored,
    }
}

/// The same for a press as the keyboard reports it, before anything is made of it, if it's of a
/// key whose meaning the layout decides. Only this hears a dead key, such as `^` on a German
/// keyboard, which types nothing until the next letter.
pub fn record_physical(input: &PhysicalInput, alt_gr: bool) -> Option<Recorded> {
    match input {
        PhysicalInput::Key {
            key,
            mods,
            pressed: true,
            ..
        } if hotkey_code(*key).is_some_and(keyboard::varies) => {
            Some(record_position(*key, *mods, alt_gr))
        }
        _ => None,
    }
}

/// A shortcut with the key at this position, as the keyboard layout has it.
fn record_position(position: PhysicalKeyCode, mods: rune::Mods, alt_gr: bool) -> Recorded {
    match hotkey_code(position).and_then(keyboard::key_at) {
        Some(key) => shortcut(mods, alt_gr, &keyboard::name(key)),
        None => Recorded::Unusable,
    }
}

/// The key in the shortcut grammar, if a hotkey can have it.
fn hotkey_code(key: PhysicalKeyCode) -> Option<Code> {
    let key = format!("{key:?}").parse::<HotKey>().ok()?.key;
    #[cfg(windows)]
    crate::push_to_talk::virtual_key(key, Modifiers::empty())?;
    Some(key)
}

/// The name of a key pressed without a position, as by a program.
fn typed_name(key: &Key) -> Option<String> {
    let character = match key {
        Key::Function(number) => return Some(format!("F{number}")),
        Key::Enter => return Some("Enter".into()),
        Key::Tab => return Some("Tab".into()),
        Key::Command(character) => *character,
        Key::Text(text) => text.chars().next()?,
        _ => return None,
    };
    match character {
        ' ' => Some("Space".into()),
        character if character.is_ascii_alphanumeric() => {
            Some(character.to_ascii_uppercase().to_string())
        }
        _ => None,
    }
}

fn shortcut(mods: rune::Mods, alt_gr: bool, key: &str) -> Recorded {
    let mut parts = held(mods, alt_gr);
    parts.push(key);
    Recorded::Shortcut(parts.join("+"))
}

/// Turns a press of a mouse button into a shortcut. The left and right ones stay what they are:
/// they press buttons and open menus.
pub fn record_button(button: PointerButton, mods: rune::Mods, alt_gr: bool) -> Recorded {
    let button = match button {
        PointerButton::Middle => MouseButton::Middle,
        PointerButton::Back => MouseButton::Back,
        PointerButton::Forward => MouseButton::Forward,
        _ => return Recorded::Ignored,
    };
    shortcut(mods, alt_gr, button.name())
}

/// The held modifiers' names, in the order shortcuts are written. To Windows' hotkeys AltGr is
/// Ctrl and Alt.
fn held(mods: rune::Mods, alt_gr: bool) -> Vec<&'static str> {
    let alt_gr = alt_gr && cfg!(windows);
    let control = mods.ctrl || alt_gr || (mods.cmd && !cfg!(target_os = "macos"));
    let command = mods.logo || (mods.cmd && cfg!(target_os = "macos"));
    let mut parts = Vec::new();
    if control {
        parts.push("Ctrl");
    }
    if mods.alt || alt_gr {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if command {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Super"
        });
    }
    parts
}

/// What is held while a shortcut is being recorded, before a key completes it.
#[derive(Debug, Default)]
pub struct Held {
    /// Shift, Ctrl, Alt and the like, as the shortcut would name them.
    mods: Vec<&'static str>,
    /// The only one of them held, if nothing else was pressed meanwhile: what push-to-talk is
    /// set to if it's let go now.
    alone: Option<Code>,
}

impl Held {
    /// Follows a key as the keyboard reports it. `None` leaves it to [`record`]. `lone` says
    /// whether Shift, Ctrl or Alt by itself can be the shortcut: only letting go tells that from
    /// the start of a combination.
    pub fn follow(&mut self, input: &PhysicalInput, alt_gr: bool, lone: bool) -> Option<Recorded> {
        match input {
            PhysicalInput::Modifiers(mods) => self.mods = held(*mods, alt_gr),
            PhysicalInput::FocusLost => {
                *self = Self::default();
                return None;
            }
            PhysicalInput::Key { repeat: true, .. } => return None,
            PhysicalInput::Key {
                key,
                mods,
                pressed: true,
                ..
            } => {
                let modifier = modifier_code(*key);
                // `mods` has the pressed one in it already, but never AltGr.
                let named = held(*mods, false).len();
                let single = if alt_gr {
                    named == 0 && modifier == Some(Code::AltRight)
                } else {
                    named == 1
                };
                self.alone = modifier.filter(|_| lone && single);
                self.mods = held(*mods, alt_gr);
                modifier?;
            }
            PhysicalInput::Key { key, .. } => {
                let modifier = modifier_code(*key)?;
                if self.alone.take_if(|alone| *alone == modifier).is_some() {
                    return Some(Recorded::Shortcut(keyboard::name(modifier)));
                }
            }
        }
        Some(Recorded::Ignored)
    }

    /// A key or button was pressed along with them, so none of them is the shortcut by itself.
    pub fn used(&mut self) {
        self.alone = None;
    }

    /// `Ctrl + …` while a key is still missing, or the one that letting go now records.
    pub fn shown(&self) -> Option<String> {
        if let Some(alone) = self.alone {
            return Some(keyboard::label(&keyboard::name(alone)));
        }
        (!self.mods.is_empty()).then(|| format!("{} + …", self.mods.join(" + ")))
    }
}

/// The left or right Shift, Ctrl or Alt.
fn modifier_code(key: PhysicalKeyCode) -> Option<Code> {
    let key = format!("{key:?}").parse::<HotKey>().ok()?.key;
    keyboard::modifier(key).map(|_| key)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Mute,
    Deafen,
    PushToTalk(bool),
    /// Pressed or released.
    Whisper(WhisperKey, bool),
}

#[derive(Default)]
struct Edges {
    keys: Vec<(Binding, Trigger)>,
    down: Vec<bool>,
}

impl Edges {
    fn bind(&mut self, keys: Vec<(Binding, Trigger)>) {
        let down = keys
            .iter()
            .map(|(_, key)| {
                self.keys
                    .iter()
                    .position(|(_, old)| old == key)
                    .is_some_and(|old| self.down[old])
            })
            .collect();
        self.keys = keys;
        self.down = down;
    }

    /// The same for a key or mouse button heard without a hotkey. Held since its hotkey fired, a
    /// key only repeats.
    #[cfg(windows)]
    fn heard(&mut self, event: GlobalHotKeyEvent) -> Option<Action> {
        let index = (self.keys.iter()).position(|(_, key)| key.id() == event.id)?;
        if event.state == HotKeyState::Pressed && self.down[index] {
            return None;
        }
        self.event(event)
    }

    fn event(&mut self, event: GlobalHotKeyEvent) -> Option<Action> {
        let index = (self.keys.iter()).position(|(_, key)| key.id() == event.id)?;
        let (binding, key) = self.keys[index];
        let pressed = event.state == HotKeyState::Pressed;
        // A held key repeats, and once Shift is let go or added the repeats are another hotkey's.
        // MOD_NOREPEAT doesn't stop those. It's still the one press.
        let held_already = || {
            let mut others = self.keys.iter().zip(&self.down);
            others.any(|((_, other), down)| {
                *down && *other != key && other.with_mods(key.mods()) == key
            })
        };
        if pressed && held_already() {
            return None;
        }
        let was_down = std::mem::replace(&mut self.down[index], pressed);
        let held = match binding {
            Binding::PushToTalk => Some(Action::PushToTalk(pressed)),
            Binding::Whisper(key) => Some(Action::Whisper(key, pressed)),
            Binding::Mute | Binding::Deafen => None,
        };
        if held.is_some() {
            return held.filter(|_| pressed != was_down || (cfg!(windows) && pressed));
        }
        // Windows uses MOD_NOREPEAT; its synthetic release can arrive after a fast second tap.
        (pressed && (cfg!(windows) || !was_down)).then_some(if binding == Binding::Mute {
            Action::Mute
        } else {
            Action::Deafen
        })
    }
}

pub struct Shortcuts {
    manager: Option<GlobalHotKeyManager>,
    /// The keys asked for, each with its action; one left empty has none.
    bindings: Vec<(Binding, Trigger)>,
    /// What sets them off: keys, which the system watches for us as hotkeys, and mouse buttons,
    /// which are only listened for.
    watched: Vec<(Binding, Trigger)>,
    /// The hotkeys another app holds. The rest work, and these are tried again until free.
    taken: Vec<HotKey>,
    edges: Arc<Mutex<Edges>>,
    /// `Keybinds::extra_modifiers`, as last asked for.
    extra_modifiers: bool,
    ptt: Arc<AtomicBool>,
    /// How you talk is push-to-talk, so its key matters.
    ptt_used: bool,
    /// Listens for the push-to-talk key and for mouse buttons on Windows, and for the hotkeys
    /// while a game has those turned off. Started the first time it's needed. Without it the
    /// push-to-talk key is a hotkey like the others, and nothing hears mouse buttons.
    #[cfg(windows)]
    listener: Option<crate::push_to_talk::Listener>,
    /// It couldn't listen, so it isn't tried again before the next launch.
    #[cfg(windows)]
    listener_failed: bool,
    /// What the listener tells of the shortcuts it hears.
    #[cfg(windows)]
    heard: crate::push_to_talk::Heard,
}

pub fn supported() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none()
}

impl Shortcuts {
    /// Called once on the native event-loop thread, before registering any keys.
    pub fn new(
        ptt: Arc<AtomicBool>,
        whisper: Arc<crate::whisper::Shared>,
    ) -> (Self, mpsc::UnboundedReceiver<Action>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        let edges = Arc::new(Mutex::new(Edges::default()));
        let callback_edges = edges.clone();
        let callback_ptt = ptt.clone();
        type Take = fn(&mut Edges, GlobalHotKeyEvent) -> Option<Action>;
        let act = Arc::new(move |event, take: Take| {
            if let Ok(mut edges) = callback_edges.lock()
                && let Some(action) = take(&mut edges, event)
            {
                // Releases reach the audio worker even if the UI is busy or its queue is backed up.
                if let Action::PushToTalk(pressed) = action {
                    callback_ptt.store(pressed, Ordering::Release);
                }
                if let Action::Whisper(key, false) = action {
                    whisper.released(key);
                }
                // Human key presses wake the UI directly; no idle polling or repeat messages.
                let _ = sender.send(action);
            }
        });
        #[cfg(windows)]
        let heard = {
            let act = act.clone();
            Arc::new(move |event| act(event, Edges::heard))
        };
        GlobalHotKeyEvent::set_event_handler(Some(move |event| act(event, Edges::event)));
        (
            Self {
                manager: None,
                bindings: Vec::new(),
                watched: Vec::new(),
                taken: Vec::new(),
                edges,
                extra_modifiers: false,
                ptt,
                ptt_used: false,
                #[cfg(windows)]
                listener: None,
                #[cfg(windows)]
                listener_failed: false,
                #[cfg(windows)]
                heard,
            },
            receiver,
        )
    }

    pub fn configure(&mut self, keys: &Keybinds, whisper: &crate::whisper::Settings) -> Result<()> {
        let next = keys.parse_with(whisper)?;
        if !supported() {
            bail!("Global shortcuts need X11; native Wayland is not supported.");
        }
        let same_modifiers = self.extra_modifiers == keys.extra_modifiers;
        if self.bindings == next && same_modifiers {
            return Ok(());
        }
        self.extra_modifiers = keys.extra_modifiers;
        self.bind(next)
    }

    /// Whether push-to-talk is how you talk. Its key is listened for only then. True when that
    /// is news.
    pub fn set_ptt_used(&mut self, used: bool) -> Result<bool> {
        if std::mem::replace(&mut self.ptt_used, used) == used {
            return Ok(false);
        }
        if !self.bindings.is_empty() {
            self.bind(self.bindings.clone())?;
        }
        Ok(true)
    }

    fn bind(&mut self, bindings: Vec<(Binding, Trigger)>) -> Result<()> {
        if self.manager.is_none() {
            let manager = GlobalHotKeyManager::new().map_err(|error| {
                tracing::warn!(%error, "no global shortcuts");
                anyhow!("Global shortcuts don't work now. Restart Flexspeak to try again.")
            })?;
            self.manager = Some(manager);
        }
        let next = self.watched_for(&bindings);
        let manager = self.manager.as_ref().unwrap();
        let held = self.registered();
        // Release old keys first, so a key moving to another action is free to take again.
        let wanted: Vec<HotKey> = hotkeys(&next).into_iter().map(|(_, key)| key).collect();
        for key in held.iter().filter(|key| !wanted.contains(key)) {
            if let Err(error) = manager.unregister(*key) {
                tracing::warn!(%key, %error, "an old shortcut stays taken");
                self.disable();
                bail!(
                    "An old shortcut couldn't be released, so none works now. Restart Flexspeak to try again."
                );
            }
        }
        // A key another app holds doesn't stop the others: it's tried again until it's free.
        let mut taken = Vec::new();
        for key in wanted.iter().filter(|key| !held.contains(key)) {
            if let Err(error) = manager.register(*key) {
                tracing::info!(%key, %error, "Global shortcut is taken");
                taken.push(*key);
            }
        }
        self.edges.lock().unwrap().bind(next.clone());
        self.ptt.store(false, Ordering::Release);
        self.bindings = bindings;
        self.watched = next;
        self.taken = taken;
        #[cfg(windows)]
        if let Err(error) = self.hear() {
            self.stop_listening(&error);
            // Once more, with push-to-talk as a hotkey if it is a key.
            return self.bind(self.bindings.clone());
        }
        #[cfg(windows)]
        if self.listener_failed {
            let in_use = |binding| binding != Binding::PushToTalk || self.ptt_used;
            for (binding, trigger) in &self.bindings {
                match trigger {
                    Trigger::Mouse(..) if in_use(*binding) => bail!(
                        "Windows doesn't tell Flexspeak about mouse buttons right now. Choose a key instead."
                    ),
                    Trigger::Modifier(_) if in_use(*binding) => bail!(
                        "Windows doesn't tell Flexspeak about Shift, Ctrl and Alt by themselves right now. Choose another key for push-to-talk."
                    ),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// What sets off these shortcuts. Push-to-talk isn't among them where it is listened for.
    #[cfg(windows)]
    fn watched_for(&mut self, bindings: &[(Binding, Trigger)]) -> Vec<(Binding, Trigger)> {
        use crate::push_to_talk::{Listener, Want};
        let mut watched = self.combinations(bindings);
        let others: Vec<Trigger> = watched
            .iter()
            .filter(|(binding, _)| *binding != Binding::PushToTalk)
            .map(|(_, trigger)| *trigger)
            .collect();
        let want = bindings
            .iter()
            .find(|(binding, _)| *binding == Binding::PushToTalk)
            .and_then(|(_, trigger)| Want::new(*trigger, &others));
        let listened = want.is_some();
        let want = want.filter(|_| self.ptt_used);
        if !self.listener_failed
            && self.listener.is_none()
            && (want.is_some() || !others.is_empty())
        {
            match Listener::start(self.ptt.clone(), self.heard.clone()) {
                Ok(listener) => self.listener = Some(listener),
                Err(error) => self.stop_listening(&error),
            }
        }
        if let Some(listener) = &self.listener
            && let Err(error) = listener.listen(want)
        {
            self.stop_listening(&error);
        }
        if self.listener_failed {
            watched.retain(|(_, trigger)| matches!(trigger, Trigger::Key(_)));
        } else if listened {
            watched.retain(|(binding, _)| *binding != Binding::PushToTalk);
        }
        watched
    }

    /// Has the listener hear the mouse buttons, and the hotkeys that are ours for games that turn
    /// hotkeys off.
    #[cfg(windows)]
    fn hear(&self) -> Result<()> {
        let Some(listener) = &self.listener else {
            return Ok(());
        };
        let taken =
            |trigger: &Trigger| matches!(trigger, Trigger::Key(key) if self.taken.contains(key));
        let ours: Vec<Trigger> = self
            .watched
            .iter()
            .map(|(_, trigger)| *trigger)
            .filter(|trigger| !taken(trigger))
            .collect();
        listener.hear(&ours)
    }

    /// Goes back to a hotkey for push-to-talk, until the next launch.
    #[cfg(windows)]
    fn stop_listening(&mut self, error: &anyhow::Error) {
        tracing::warn!(
            error = %format!("{error:#}"),
            "can't listen for push-to-talk and shortcuts; they are only hotkeys for now"
        );
        self.listener = None;
        self.listener_failed = true;
    }

    #[cfg(not(windows))]
    fn watched_for(&mut self, bindings: &[(Binding, Trigger)]) -> Vec<(Binding, Trigger)> {
        let mut watched = self.combinations(bindings);
        watched.retain(|(_, trigger)| matches!(trigger, Trigger::Key(_)));
        watched
    }

    /// The hotkeys the system watches for us: all but those another app holds.
    fn registered(&self) -> Vec<HotKey> {
        hotkeys(&self.watched)
            .into_iter()
            .map(|(_, key)| key)
            .filter(|key| !self.taken.contains(key))
            .collect()
    }

    /// The bindings, with extra modifiers as well if that is chosen.
    fn combinations(&self, bindings: &[(Binding, Trigger)]) -> Vec<(Binding, Trigger)> {
        let mut keys = bindings.to_vec();
        if self.extra_modifiers {
            // Listened for, the push-to-talk key works with any modifiers, so those are its own.
            // While it isn't how you talk, it stands in no other shortcut's way.
            #[cfg(windows)]
            let idle = !self.ptt_used && !self.listener_failed;
            #[cfg(not(windows))]
            let idle = false;
            keys.retain(|(binding, _)| !idle || *binding != Binding::PushToTalk);
            keys = with_extra_modifiers(keys);
        }
        keys
    }

    /// Tries again for the keys another app held. True when one was freed.
    pub fn retry(&mut self) -> bool {
        #[cfg(windows)]
        if self
            .listener
            .as_ref()
            .is_some_and(|listener| !listener.check())
        {
            self.stop_listening(&anyhow::anyhow!("Its thread has ended"));
            if let Err(error) = self.bind(self.bindings.clone()) {
                tracing::warn!(error = %format!("{error:#}"), "push-to-talk has no key left");
            }
            return true;
        }
        let Some(manager) = &self.manager else {
            return false;
        };
        let before = self.taken.len();
        self.taken.retain(|key| manager.register(*key).is_err());
        let freed = self.taken.len() != before;
        #[cfg(windows)]
        if freed && let Err(error) = self.hear() {
            // The next look, a second from now, tries again and gives up properly.
            tracing::warn!(error = %format!("{error:#}"), "can't listen for a freed shortcut");
        }
        freed
    }

    /// The actions whose keys another app holds. One that only misses a combination with extra
    /// modifiers works, so it isn't among them.
    pub fn taken(&self) -> Vec<Binding> {
        hotkeys(&self.watched)
            .into_iter()
            .filter(|(_, key)| self.taken.contains(key))
            .filter(|(binding, key)| self.bindings.contains(&(*binding, Trigger::Key(*key))))
            .map(|(binding, _)| binding)
            .collect()
    }

    /// Releases every shortcut until the next `configure`, so that pressing one while recording
    /// reaches the window instead of being taken by the system.
    pub fn suspend(&mut self) {
        #[cfg(windows)]
        if let Some(listener) = &self.listener {
            let _ = listener.hear(&[]);
            let _ = listener.listen(None);
        }
        let released = self.manager.as_ref().is_none_or(|manager| {
            let mut registered = self.registered().into_iter();
            registered.all(|key| manager.unregister(key).is_ok())
        });
        if !released {
            self.disable();
            return;
        }
        self.ptt.store(false, Ordering::Release);
        self.edges.lock().unwrap().bind(Vec::new());
        self.bindings.clear();
        self.watched.clear();
        self.taken.clear();
    }

    /// Whether the shortcuts are registered, as far as any are set.
    pub fn is_active(&self) -> bool {
        self.manager.is_some()
    }

    /// Whether push-to-talk has something to hold that is heard here.
    pub fn has_ptt(&self) -> bool {
        // Without it only keys are heard.
        #[cfg(windows)]
        let listening = !self.listener_failed;
        #[cfg(not(windows))]
        let listening = false;
        self.bindings.iter().any(|(binding, trigger)| {
            *binding == Binding::PushToTalk && (listening || matches!(trigger, Trigger::Key(_)))
        })
    }

    fn disable(&mut self) {
        self.ptt.store(false, Ordering::Release);
        *self.edges.lock().unwrap() = Edges::default();
        #[cfg(windows)]
        {
            self.listener = None;
        }
        self.bindings.clear();
        self.watched.clear();
        self.taken.clear();
        self.manager = None;
    }
}

/// The bindings that are keys.
fn hotkeys(bindings: &[(Binding, Trigger)]) -> Vec<(Binding, HotKey)> {
    bindings
        .iter()
        .filter_map(|(binding, trigger)| match trigger {
            Trigger::Key(key) => Some((*binding, *key)),
            Trigger::Mouse(..) | Trigger::Modifier(_) => None,
        })
        .collect()
}

/// The same keys and buttons, and each of them with Shift, Ctrl and Alt held along as well. A
/// combination someone set stays with its own action, and one that could be two shortcuts' goes to
/// the one that names more of it. The Windows and Command keys are the system's and are left out.
fn with_extra_modifiers(keys: Vec<(Binding, Trigger)>) -> Vec<(Binding, Trigger)> {
    const EXTRA: [Modifiers; 3] = [Modifiers::SHIFT, Modifiers::CONTROL, Modifiers::ALT];
    let mut closest = keys.clone();
    closest.sort_by_key(|(_, key)| std::cmp::Reverse(key.mods().bits().count_ones()));
    let mut all = keys;
    for (binding, key) in closest {
        for chosen in 1..1 << EXTRA.len() {
            let mods = EXTRA
                .iter()
                .enumerate()
                .filter(|(bit, _)| chosen & (1 << bit) != 0)
                .fold(key.mods(), |mods, (_, extra)| mods | *extra);
            // Alt+F4 goes on closing windows.
            if matches!(key, Trigger::Key(HotKey { key: Code::F4, .. }))
                && (mods - key.mods()).contains(Modifiers::ALT)
            {
                continue;
            }
            let more = key.with_mods(mods);
            if !all.iter().any(|(_, other)| *other == more) {
                all.push((binding, more));
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(key: Key, mods: rune::Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    #[test]
    fn recording_names_the_physical_key_with_its_modifiers() {
        let ctrl_shift = rune::Mods {
            ctrl: true,
            shift: true,
            ..rune::Mods::default()
        };
        let shortcut = |key, physical, mods| record(&pressed(key, mods), Some(physical), false);
        assert_eq!(
            shortcut(Key::Text("f".into()), PhysicalKeyCode::KeyF, ctrl_shift),
            Recorded::Shortcut("Ctrl+Shift+F".into()),
        );
        // Shift+7 types "/" on a German layout; the shortcut is still the 7 key.
        assert_eq!(
            shortcut(Key::Text("/".into()), PhysicalKeyCode::Digit7, ctrl_shift),
            Recorded::Shortcut("Ctrl+Shift+7".into()),
        );
        let Recorded::Shortcut(spoken) =
            shortcut(Key::Text(" ".into()), PhysicalKeyCode::Space, ctrl_shift)
        else {
            panic!("Space is a key");
        };
        assert_eq!(spoken, "Ctrl+Shift+Space");
        assert!(spoken.parse::<HotKey>().is_ok());
    }

    #[test]
    fn recording_takes_a_single_key_and_keeps_its_ways_out() {
        let plain = rune::Mods::default();
        let single = |key, physical| record(&pressed(key, plain), Some(physical), false);
        assert_eq!(
            single(Key::Text("f".into()), PhysicalKeyCode::KeyF),
            Recorded::Shortcut("F".into()),
        );
        assert_eq!(
            single(Key::Function(8), PhysicalKeyCode::F8),
            Recorded::Shortcut("F8".into()),
        );
        assert_eq!(
            single(Key::Text(" ".into()), PhysicalKeyCode::Space),
            Recorded::Shortcut("Space".into()),
        );
        for shortcut in ["F", "F8", "Space"] {
            assert!(shortcut.parse::<HotKey>().is_ok());
        }
        assert_eq!(
            single(Key::Escape, PhysicalKeyCode::Escape),
            Recorded::Cancel
        );
        assert_eq!(
            single(Key::Backspace, PhysicalKeyCode::Backspace),
            Recorded::Clear,
        );
    }

    fn down(key: PhysicalKeyCode) -> PhysicalInput {
        PhysicalInput::Key {
            key,
            mods: rune::Mods::default(),
            pressed: true,
            repeat: false,
            text: None,
            consumed_mods: rune::Mods::default(),
        }
    }

    #[test]
    fn a_key_is_recorded_before_it_types_only_where_the_layout_decides_what_it_is() {
        // A dead key arrives this way alone.
        for key in [PhysicalKeyCode::Backquote, PhysicalKeyCode::Equal] {
            let recorded = record_physical(&down(key), false).unwrap();
            assert_ne!(recorded, Recorded::Ignored, "{key:?}");
            let same = record(
                &pressed(Key::Text("x".into()), rune::Mods::default()),
                Some(key),
                false,
            );
            assert_eq!(recorded, same, "both ways agree");
        }
        // Escape, Backspace and modifiers have a meaning of their own while recording.
        for key in [
            PhysicalKeyCode::Escape,
            PhysicalKeyCode::Backspace,
            PhysicalKeyCode::ShiftLeft,
            PhysicalKeyCode::AltRight,
            PhysicalKeyCode::Space,
            PhysicalKeyCode::F8,
        ] {
            assert_eq!(record_physical(&down(key), false), None, "{key:?}");
        }
        let mut release = down(PhysicalKeyCode::Backquote);
        if let PhysicalInput::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        assert_eq!(record_physical(&release, false), None);
        assert_eq!(record_physical(&PhysicalInput::FocusLost, false), None);
    }

    /// Older builds saved the number pad's Enter by a name of its own, and to Windows' hotkeys it
    /// is the other one.
    #[cfg(windows)]
    #[test]
    fn a_key_with_two_names_is_one_key() {
        let enter = pressed(Key::Enter, rune::Mods::default());
        let pad = Some(PhysicalKeyCode::NumpadEnter);
        let old = Keybinds {
            push_to_talk: "NumpadEnter".into(),
            ..Keybinds::default()
        };
        assert!(old.talks(&enter, pad, false), "it still only talks");
        let Recorded::Shortcut(again) = record(&enter, pad, false) else {
            panic!("Enter is a key");
        };
        let refused = old.with(Binding::Mute, again).parse().unwrap_err();
        assert!(refused.to_string().contains("different"), "{refused}");
        for (old, new) in [
            ("Ctrl+IntlRo", "Ctrl+IntlBackslash"),
            ("IntlYen", "Backslash"),
        ] {
            assert_eq!(Trigger::parse(old).unwrap(), Trigger::parse(new).unwrap());
        }
    }

    #[test]
    fn a_key_no_hotkey_can_have_says_so() {
        let key = pressed(Key::Text("x".into()), rune::Mods::default());
        let lang = record(&key, Some(PhysicalKeyCode::Lang1), false);
        #[cfg(windows)]
        assert_eq!(lang, Recorded::Unusable);
        #[cfg(not(windows))]
        assert_ne!(lang, Recorded::Ignored);
    }

    /// AltGr+E types € on a German keyboard, and to Windows' hotkeys it is Ctrl+Alt+E. It was
    /// recorded as a plain E.
    #[cfg(windows)]
    #[test]
    fn alt_gr_is_recorded_as_the_ctrl_and_alt_windows_hears() {
        let plain = rune::Mods::default();
        let euro = pressed(Key::Text("€".into()), plain);
        let recorded = record(&euro, Some(PhysicalKeyCode::F8), true);
        assert_eq!(recorded, Recorded::Shortcut("Ctrl+Alt+F8".into()));
        assert_eq!(
            record_button(PointerButton::Back, plain, true),
            Recorded::Shortcut("Ctrl+Alt+Mouse4".into()),
        );
        // With AltGr held, Escape is no way out but a key like any other.
        let escape = pressed(Key::Escape, plain);
        assert_eq!(
            record(&escape, Some(PhysicalKeyCode::Escape), true),
            Recorded::Shortcut("Ctrl+Alt+Escape".into()),
        );
        let keys = Keybinds {
            push_to_talk: "Ctrl+Alt+F8".into(),
            ..Keybinds::default()
        };
        assert!(keys.talks(&euro, Some(PhysicalKeyCode::F8), true));
        assert!(!keys.talks(&euro, Some(PhysicalKeyCode::F8), false));
    }

    /// Presses every key whose meaning the layout decides, the way a keyboard does, and hears
    /// each one as the shortcut recorded for it. All of them are taken as hotkeys first, so
    /// nothing is typed anywhere, and it stops at the first that isn't heard.
    #[cfg(windows)]
    #[test]
    #[ignore = "takes and presses most keys on this computer for about a second"]
    fn every_key_sets_off_the_shortcut_recorded_for_it() {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };

        fn press(scan: u16, up: bool) {
            // SAFETY: one zeroed keyboard event with its fields filled in.
            unsafe {
                let mut input: INPUT = std::mem::zeroed();
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki.wScan = scan;
                input.Anonymous.ki.dwFlags =
                    KEYEVENTF_SCANCODE | if up { KEYEVENTF_KEYUP } else { 0 };
                assert_eq!(SendInput(1, &input, size_of::<INPUT>() as i32), 1);
            }
        }

        let (sender, heard) = std::sync::mpsc::channel();
        GlobalHotKeyEvent::set_event_handler(Some(move |event| {
            let _ = sender.send(event);
        }));
        let manager = GlobalHotKeyManager::new().unwrap();
        let keys: Vec<(u16, HotKey)> = (0x02..=0x56)
            .filter_map(|scan| Some((scan, keyboard::key_with_scan_code(scan)?)))
            .map(|(scan, key)| (scan, keyboard::name(key).parse().unwrap()))
            .collect();
        assert!(keys.len() > 40, "only {} keys", keys.len());
        for (_, key) in &keys {
            manager.register(*key).unwrap();
        }
        for (scan, key) in &keys {
            press(*scan, false);
            press(*scan, true);
            let start = Instant::now();
            let pressed = loop {
                // SAFETY: reads and dispatches this thread's own messages, where hotkeys arrive.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&message);
                    }
                }
                let mut presses = heard
                    .try_iter()
                    .filter(|event: &GlobalHotKeyEvent| event.state == HotKeyState::Pressed);
                if let Some(event) = presses.next() {
                    break Some(event.id);
                }
                if start.elapsed() > Duration::from_millis(300) {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(pressed, Some(key.id()), "{key} for scan code {scan:#x}");
        }
    }

    #[test]
    fn a_mouse_button_is_recorded_saved_and_read_back_for_every_shortcut() {
        let shift = rune::Mods {
            shift: true,
            ..rune::Mods::default()
        };
        let plain = rune::Mods::default();
        for (button, mods, shortcut) in [
            (PointerButton::Middle, plain, "Mouse3"),
            (PointerButton::Back, plain, "Mouse4"),
            (PointerButton::Forward, shift, "Shift+Mouse5"),
        ] {
            let recorded = record_button(button, mods, false);
            assert_eq!(recorded, Recorded::Shortcut(shortcut.into()));
            let expected = if mods.shift {
                Modifiers::SHIFT
            } else {
                Modifiers::empty()
            };
            for binding in [Binding::Mute, Binding::Deafen, Binding::PushToTalk] {
                let keys = Keybinds::default().with(binding, shortcut.into());
                let read = keys.parse().unwrap();
                assert!(read.iter().any(|read| matches!(
                    read,
                    (on, Trigger::Mouse(_, mods)) if *on == binding && *mods == expected
                )));
                assert_eq!(hotkeys(&read).len(), 2, "never registered as a hotkey");
            }
            let mut whisper = whispering_on(shortcut);
            let read = Keybinds::default().parse_with(&whisper).unwrap();
            let list = Binding::Whisper(WhisperKey::List(0));
            assert!(matches!(read[3], (binding, Trigger::Mouse(..)) if binding == list));
            // One button is one shortcut's, as one key is.
            whisper.reply_key = shortcut.into();
            assert!(Keybinds::default().parse_with(&whisper).is_err());
        }
        // The buttons that work the window stay out of it.
        for button in [PointerButton::Primary, PointerButton::Secondary] {
            assert_eq!(record_button(button, plain, false), Recorded::Ignored);
        }
        for broken in ["Mouse1", "Mouse6", "Nonsense+Mouse4", "+Mouse4"] {
            assert!(Trigger::parse(broken).is_err(), "{broken}");
        }
    }

    /// The settings with one whisper list on this key.
    fn whispering_on(key: &str) -> crate::whisper::Settings {
        let mut list = crate::whisper::List::new("list".into(), "Officers".into());
        list.key = key.into();
        crate::whisper::Settings {
            lists: vec![list],
            ..Default::default()
        }
    }

    #[test]
    fn mouse_buttons_have_ids_no_hotkey_has() {
        let mut ids = Vec::new();
        for shortcut in ["Mouse3", "Mouse4", "Mouse5", "Shift+Mouse4", "M", "Shift+M"] {
            ids.push(trigger(shortcut).id());
        }
        for (at, id) in ids.iter().enumerate() {
            assert!(!ids[..at].contains(id));
        }
        assert_eq!(trigger("Shift+M").id(), hotkey("Shift+M").id());
        // Far from the number of any key.
        assert!((Code::F35 as u32) < 0xff00);
    }

    /// Only push-to-talk is ever set to one. Written into the file for another by hand, it stays
    /// what it was: a hotkey the system doesn't have, and no reason to refuse the file.
    #[test]
    fn a_modifier_by_itself_is_push_to_talks_alone() {
        for (saved, key) in [
            ("ControlLeft", Code::ControlLeft),
            ("ShiftRight", Code::ShiftRight),
            ("AltRight", Code::AltRight),
        ] {
            let keys = Keybinds::default().with(Binding::PushToTalk, saved.into());
            let read = keys.parse().unwrap();
            assert_eq!(read[2], (Binding::PushToTalk, Trigger::Modifier(key)));
            assert_eq!(hotkeys(&read).len(), 2, "never registered as a hotkey");
            assert_eq!(
                with_extra_modifiers(vec![read[2]]),
                [read[2]],
                "it is no combination"
            );
            let mute = Keybinds::default().with(Binding::Mute, saved.into());
            let read = mute.parse().unwrap();
            assert!(matches!(read[0], (Binding::Mute, Trigger::Key(_))));
        }
        let with_shift = Keybinds::default().with(Binding::PushToTalk, "Shift+ControlLeft".into());
        assert!(matches!(
            with_shift.parse().unwrap()[2],
            (_, Trigger::Key(_))
        ));
    }

    fn key_input(key: PhysicalKeyCode, mods: rune::Mods, pressed: bool) -> PhysicalInput {
        PhysicalInput::Key {
            key,
            mods,
            pressed,
            repeat: false,
            text: None,
            consumed_mods: rune::Mods::default(),
        }
    }

    #[test]
    fn a_modifier_let_go_by_itself_is_recorded_where_it_can_be_the_shortcut() {
        use PhysicalKeyCode::*;
        let none = rune::Mods::default();
        let ctrl = rune::Mods { ctrl: true, ..none };
        let ctrl_shift = rune::Mods {
            shift: true,
            ..ctrl
        };
        let mut held = Held::default();
        let went = Some(Recorded::Ignored);
        assert_eq!(held.shown(), None);
        // The modifiers are news before the key is.
        assert_eq!(
            held.follow(&PhysicalInput::Modifiers(ctrl), false, true),
            went
        );
        let down = key_input(ControlRight, ctrl, true);
        assert_eq!(held.follow(&down, false, true), went);
        assert_eq!(held.shown().as_deref(), Some("Right Ctrl"));
        assert_eq!(
            held.follow(&PhysicalInput::Modifiers(none), false, true),
            went
        );
        let up = key_input(ControlRight, none, false);
        assert_eq!(
            held.follow(&up, false, true),
            Some(Recorded::Shortcut("ControlRight".into()))
        );
        assert_eq!(held.shown(), None);

        // For the other shortcuts a key is still missing.
        assert_eq!(held.follow(&down, false, false), went);
        assert_eq!(held.shown().as_deref(), Some("Ctrl + …"));
        assert_eq!(held.follow(&up, false, false), went);

        // Two of them are the start of a combination, whichever is let go first.
        held.follow(&down, false, true);
        held.follow(&key_input(ShiftLeft, ctrl_shift, true), false, true);
        assert_eq!(held.shown().as_deref(), Some("Ctrl + Shift + …"));
        held.follow(&key_input(ShiftLeft, ctrl, false), false, true);
        assert_eq!(held.follow(&up, false, true), went);

        // So is one with a key or a button pressed along with it, which is recorded elsewhere.
        held.follow(&down, false, true);
        let key = key_input(KeyM, ctrl, true);
        assert_eq!(held.follow(&key, false, true), None, "left to `record`");
        assert_eq!(held.follow(&up, false, true), went);
        held.follow(&down, false, true);
        held.used();
        assert_eq!(held.follow(&up, false, true), went);
        assert_eq!(held.follow(&PhysicalInput::FocusLost, false, true), None);
        assert_eq!(held.shown(), None);
    }

    /// AltGr is one key and two modifiers, and Windows sometimes shows its Ctrl as a key as well.
    #[cfg(windows)]
    #[test]
    fn alt_gr_by_itself_is_the_right_alt() {
        use PhysicalKeyCode::*;
        let none = rune::Mods::default();
        let ctrl = rune::Mods { ctrl: true, ..none };
        let mut held = Held::default();
        held.follow(&key_input(ControlLeft, ctrl, true), false, true);
        held.follow(&key_input(AltRight, none, true), true, true);
        assert_eq!(held.shown().as_deref(), Some("Right Alt"));
        held.follow(&key_input(ControlLeft, none, false), true, true);
        assert_eq!(
            held.follow(&key_input(AltRight, none, false), false, true),
            Some(Recorded::Shortcut("AltRight".into()))
        );
        held.follow(&key_input(AltRight, none, true), true, false);
        assert_eq!(held.shown().as_deref(), Some("Ctrl + Alt + …"));
    }

    #[test]
    fn rejects_invalid_or_equivalent_shortcuts() {
        assert!(Keybinds::default().parse().is_ok());
        assert!(
            Keybinds {
                push_to_talk: "Ctrl+Shift+M".into(),
                ..Keybinds::default()
            }
            .parse()
            .is_err()
        );
        let old: Keybinds =
            serde_json::from_str(r#"{"toggle_mute":"Ctrl+Shift+Space","toggle_deafen":"F9"}"#)
                .unwrap();
        assert!(old.push_to_talk.is_empty());
        assert_eq!(old.parse().unwrap().len(), 2);
        assert!(
            Keybinds {
                toggle_mute: "Ctrl++M".into(),
                ..Keybinds::default()
            }
            .parse()
            .is_err()
        );
        assert!(
            Keybinds {
                toggle_deafen: "Shift+Control+KeyM".into(),
                ..Keybinds::default()
            }
            .parse()
            .is_err()
        );
        assert!(
            Keybinds {
                toggle_mute: "F8".into(),
                toggle_deafen: "F9".into(),
                ..Keybinds::default()
            }
            .parse()
            .is_ok()
        );
        // Any shortcut may be left empty.
        let cleared = Keybinds {
            toggle_mute: String::new(),
            ..Keybinds::default()
        }
        .parse()
        .unwrap();
        assert_eq!(
            cleared
                .iter()
                .map(|(binding, _)| *binding)
                .collect::<Vec<_>>(),
            [Binding::Deafen, Binding::PushToTalk]
        );
    }

    fn hotkey(shortcut: &str) -> HotKey {
        shortcut.parse().unwrap()
    }

    fn trigger(shortcut: &str) -> Trigger {
        Trigger::parse(shortcut).unwrap()
    }

    /// Keys for mute, deafen and push-to-talk, in that order.
    fn bound(keys: &[&str]) -> Vec<(Binding, Trigger)> {
        [Binding::Mute, Binding::Deafen, Binding::PushToTalk]
            .into_iter()
            .zip(keys.iter().map(|key| trigger(key)))
            .collect()
    }

    fn event(shortcut: &str, state: HotKeyState) -> GlobalHotKeyEvent {
        let id = trigger(shortcut).id();
        GlobalHotKeyEvent { id, state }
    }

    #[test]
    fn a_held_key_toggles_once_and_unrelated_keys_are_ignored() {
        let mut edges = Edges::default();
        edges.bind(bound(&["F8", "F9", "F10"]));
        assert_eq!(
            edges.event(event("F8", HotKeyState::Pressed)),
            Some(Action::Mute)
        );
        #[cfg(not(windows))]
        for _ in 0..20 {
            assert_eq!(edges.event(event("F8", HotKeyState::Pressed)), None);
        }
        assert_eq!(edges.event(event("F12", HotKeyState::Pressed)), None);
        assert_eq!(edges.event(event("F8", HotKeyState::Released)), None);
        assert_eq!(
            edges.event(event("F8", HotKeyState::Pressed)),
            Some(Action::Mute)
        );
        assert_eq!(
            edges.event(event("F9", HotKeyState::Pressed)),
            Some(Action::Deafen)
        );
        edges.bind(bound(&["F9", "F8", "F10"]));
        #[cfg(not(windows))]
        assert_eq!(edges.event(event("F8", HotKeyState::Pressed)), None);
        assert_eq!(edges.event(event("F8", HotKeyState::Released)), None);
        assert_eq!(
            edges.event(event("F8", HotKeyState::Pressed)),
            Some(Action::Deafen)
        );
    }

    #[test]
    fn push_to_talk_emits_both_edges_without_repeated_releases() {
        let mut edges = Edges::default();
        edges.bind(bound(&["F8", "F9", "F10"]));
        let event = |state| event("F10", state);
        assert_eq!(edges.event(event(HotKeyState::Released)), None);
        assert_eq!(
            edges.event(event(HotKeyState::Pressed)),
            Some(Action::PushToTalk(true))
        );
        #[cfg(not(windows))]
        assert_eq!(edges.event(event(HotKeyState::Pressed)), None);
        assert_eq!(
            edges.event(event(HotKeyState::Released)),
            Some(Action::PushToTalk(false))
        );
        assert_eq!(edges.event(event(HotKeyState::Released)), None);
        assert_eq!(
            edges.event(event(HotKeyState::Pressed)),
            Some(Action::PushToTalk(true))
        );
        edges.bind(bound(&["F8", "F9"]));
        assert_eq!(edges.event(event(HotKeyState::Released)), None);
    }

    #[test]
    fn letting_go_of_shift_while_the_key_repeats_is_not_a_second_press() {
        let mut edges = Edges::default();
        edges.bind(with_extra_modifiers(bound(&["Slash", "F9", "Ctrl+F10"])));
        let press = |key| event(key, HotKeyState::Pressed);
        let release = |key| event(key, HotKeyState::Released);
        assert_eq!(edges.event(press("Shift+Slash")), Some(Action::Mute));
        assert_eq!(edges.event(press("Slash")), None, "muted once");
        // Another key is another press, whatever is held.
        assert_eq!(edges.event(press("Shift+F9")), Some(Action::Deafen));
        assert_eq!(edges.event(release("Shift+Slash")), None);
        assert_eq!(edges.event(release("Slash")), None);
        assert_eq!(edges.event(press("Slash")), Some(Action::Mute));
        // Held keys go on until the key itself is let go.
        let talk = |on| Some(Action::PushToTalk(on));
        assert_eq!(edges.event(press("Ctrl+Shift+F10")), talk(true));
        assert_eq!(edges.event(press("Ctrl+F10")), None);
        assert_eq!(edges.event(release("Ctrl+Shift+F10")), talk(false));
        assert_eq!(edges.event(release("Ctrl+F10")), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_mouse_button_sets_off_whatever_it_is_set_to() {
        let press = |key| event(key, HotKeyState::Pressed);
        let release = |key| event(key, HotKeyState::Released);
        let list = WhisperKey::List(0);
        let mut keys = bound(&["Mouse4", "Ctrl+Mouse4"]);
        keys.push((Binding::Whisper(list), trigger("Mouse5")));
        let mut edges = Edges::default();
        edges.bind(with_extra_modifiers(keys));
        assert_eq!(edges.heard(press("Mouse4")), Some(Action::Mute));
        assert_eq!(edges.heard(press("Mouse4")), None);
        assert_eq!(edges.heard(release("Mouse4")), None);
        // Shift held for something else, as extra modifiers allow.
        assert_eq!(edges.heard(press("Shift+Mouse4")), Some(Action::Mute));
        assert_eq!(edges.heard(release("Shift+Mouse4")), None);
        assert_eq!(edges.heard(press("Ctrl+Mouse4")), Some(Action::Deafen));
        assert_eq!(edges.heard(release("Ctrl+Mouse4")), None);
        let whisper = |on| Some(Action::Whisper(list, on));
        assert_eq!(edges.heard(press("Mouse5")), whisper(true));
        assert_eq!(edges.heard(release("Mouse5")), whisper(false));
    }

    /// The whole way from a press to the action, as Windows has it: Shift held, the key repeating
    /// as it does when held, and Shift let go first.
    #[cfg(windows)]
    #[test]
    #[ignore = "takes and presses F22 on this computer"]
    fn a_real_press_with_shift_held_mutes_once() {
        use std::time::Duration;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, SendInput, VK_F22, VK_SHIFT,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };

        let press = |vk: u16, up: bool| {
            // SAFETY: one zeroed keyboard event with its fields filled in.
            unsafe {
                let mut input: INPUT = std::mem::zeroed();
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki.wVk = vk;
                input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
                assert_eq!(SendInput(1, &input, size_of::<INPUT>() as i32), 1);
            }
        };
        let (mut shortcuts, mut heard) = Shortcuts::new(Arc::default(), Arc::default());
        let mut actions = || {
            for _ in 0..60 {
                // SAFETY: reads and dispatches this thread's own messages, where hotkeys arrive.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&message);
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
        };
        let mut keys = Keybinds {
            toggle_mute: "F22".into(),
            toggle_deafen: String::new(),
            push_to_talk: String::new(),
            extra_modifiers: true,
        };
        let whisper = crate::whisper::Settings::default();
        shortcuts.configure(&keys, &whisper).unwrap();
        assert!(shortcuts.taken.is_empty(), "another app uses F22");
        for _ in 0..3 {
            press(VK_SHIFT, false);
            press(VK_F22, false);
            press(VK_F22, false);
            assert_eq!(actions(), [Action::Mute]);
            press(VK_SHIFT, true);
            press(VK_F22, false);
            press(VK_F22, false);
            assert_eq!(actions(), [], "still the same press");
            press(VK_F22, true);
            assert_eq!(actions(), []);
        }
        press(VK_F22, false);
        press(VK_F22, true);
        assert_eq!(actions(), [Action::Mute], "without Shift as before");
        // Off again, only the key by itself is left. Shift+F22 isn't pressed then, as it would
        // reach the window in front.
        keys.extra_modifiers = false;
        shortcuts.configure(&keys, &whisper).unwrap();
        assert_eq!(shortcuts.watched, [(Binding::Mute, trigger("F22"))]);
        press(VK_F22, false);
        press(VK_F22, true);
        assert_eq!(actions(), [Action::Mute]);
    }

    /// Push-to-talk is heard with any modifiers on Windows, so a mute shortcut on the same key
    /// leaves it those with its own in them, but only while it is how you talk.
    #[cfg(windows)]
    #[test]
    fn extra_modifiers_leave_push_to_talk_its_combinations_while_it_is_used() {
        let keys = Keybinds {
            toggle_mute: "F21".into(),
            toggle_deafen: String::new(),
            push_to_talk: "Shift+F21".into(),
            extra_modifiers: true,
        };
        let bindings = keys.parse().unwrap();
        let (mut shortcuts, _heard) = Shortcuts::new(Arc::default(), Arc::default());
        shortcuts.extra_modifiers = true;
        let mutes = |shortcuts: &Shortcuts, key| {
            let keys = shortcuts.combinations(&bindings);
            keys.contains(&(Binding::Mute, trigger(key)))
        };
        assert!(mutes(&shortcuts, "Shift+F21"));
        shortcuts.ptt_used = true;
        assert!(!mutes(&shortcuts, "Shift+F21"));
        assert!(!mutes(&shortcuts, "Ctrl+Shift+F21"));
        assert!(mutes(&shortcuts, "Ctrl+F21"));
    }

    /// Another app that holds one of the extra combinations doesn't make the shortcut a taken one.
    #[test]
    fn only_the_shortcut_as_it_was_set_can_be_in_use_by_another_app() {
        let (mut shortcuts, _heard) = Shortcuts::new(Arc::default(), Arc::default());
        let set = bound(&["F8", "F9"]);
        shortcuts.bindings = set.clone();
        shortcuts.watched = with_extra_modifiers(set);
        shortcuts.taken = vec![hotkey("Shift+F8")];
        assert_eq!(shortcuts.taken(), []);
        shortcuts.taken.push(hotkey("F9"));
        assert_eq!(shortcuts.taken(), [Binding::Deafen]);
    }

    #[test]
    fn extra_modifiers_leave_every_combination_that_was_set_to_its_own_action() {
        let whose = |keys: &[&str], shortcut: &str| {
            let all = with_extra_modifiers(bound(keys));
            let found: Vec<Binding> = all
                .iter()
                .filter(|(_, key)| *key == trigger(shortcut))
                .map(|(binding, _)| *binding)
                .collect();
            assert!(found.len() < 2, "{shortcut} is registered twice");
            found.first().copied()
        };
        let one = ["Slash"];
        for shortcut in ["Slash", "Shift+Slash", "Ctrl+Slash", "Ctrl+Alt+Shift+Slash"] {
            assert_eq!(whose(&one, shortcut), Some(Binding::Mute), "{shortcut}");
        }
        for system in ["Super+Slash", "Super+Shift+Slash"] {
            assert_eq!(whose(&one, system), None, "{system}");
        }
        // Its own modifiers are still needed.
        let default = ["Ctrl+Shift+M"];
        assert_eq!(whose(&default, "Shift+M"), None);
        assert_eq!(whose(&default, "Ctrl+Alt+Shift+M"), Some(Binding::Mute));
        // The same key twice: the closer one gets what neither was set to.
        let both = ["M", "Ctrl+M"];
        assert_eq!(whose(&both, "Ctrl+M"), Some(Binding::Deafen));
        assert_eq!(whose(&both, "Ctrl+Shift+M"), Some(Binding::Deafen));
        assert_eq!(whose(&both, "Shift+M"), Some(Binding::Mute));
        // Alt+F4 closes windows, unless it was asked for.
        assert_eq!(whose(&["F4"], "Shift+F4"), Some(Binding::Mute));
        assert_eq!(whose(&["F4"], "Alt+F4"), None);
        assert_eq!(whose(&["Alt+F4"], "Alt+F4"), Some(Binding::Mute));
        assert_eq!(whose(&["Alt+F4"], "Alt+Shift+F4"), Some(Binding::Mute));
    }

    #[test]
    fn extra_modifiers_are_off_and_unwritten_until_chosen() {
        let plain = serde_json::to_string(&Keybinds::default()).unwrap();
        // A build from before it refuses a file that names it.
        assert!(!plain.contains("extra_modifiers"), "{plain}");
        let chosen = Keybinds {
            extra_modifiers: true,
            ..Keybinds::default()
        };
        let written = serde_json::to_string(&chosen).unwrap();
        assert_eq!(serde_json::from_str::<Keybinds>(&written).unwrap(), chosen);
        assert!(chosen.trimmed().extra_modifiers);
    }
}
