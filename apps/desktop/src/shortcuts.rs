//! Shortcuts: what can be pressed, what each one does, recording one, and handing them to the
//! system.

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
    /// Lets viewers draw on what you share, or stops them. It is here only while drawing is on:
    /// `settings::Drawing::key` keeps it.
    #[serde(skip)]
    pub toggle_drawing: String,
}

impl Default for Keybinds {
    fn default() -> Self {
        Self {
            toggle_mute: "Ctrl+Shift+M".into(),
            toggle_deafen: "Ctrl+Shift+D".into(),
            push_to_talk: "Ctrl+Shift+Space".into(),
            extra_modifiers: false,
            toggle_drawing: String::new(),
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
            toggle_drawing: self.toggle_drawing.trim().into(),
        }
    }

    /// These with this shortcut for drawing, unless something else took it while drawing was off.
    pub fn with_drawing(&self, key: &str, whisper: &crate::whisper::Settings) -> Self {
        let with = self.with(Binding::Drawing, key.trim().into());
        if key.is_empty() || with.parse_with(whisper).is_ok() {
            return with;
        }
        self.with(Binding::Drawing, String::new())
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
            (Binding::Drawing, "drawing"),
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
                if binding == Binding::Drawing {
                    let key = keyboard::in_words(shortcut);
                    bail!("{key} can't be the shortcut for drawing and for something else.");
                }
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
                    Binding::Drawing => "drawing".to_owned(),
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
    /// Whether viewers can draw on what you share.
    Drawing,
    Whisper(WhisperKey),
}

impl Keybinds {
    /// The key for one of these; the whisper keys live in the whisper settings.
    pub fn get(&self, binding: Binding) -> &str {
        match binding {
            Binding::Mute => &self.toggle_mute,
            Binding::Deafen => &self.toggle_deafen,
            Binding::PushToTalk => &self.push_to_talk,
            Binding::Drawing => &self.toggle_drawing,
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
            Binding::Drawing => next.toggle_drawing = shortcut,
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
    /// Lets viewers draw on what you share, or stops them.
    Drawing,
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
            Binding::Mute | Binding::Deafen | Binding::Drawing => None,
        };
        if held.is_some() {
            return held.filter(|_| pressed != was_down || (cfg!(windows) && pressed));
        }
        // Windows uses MOD_NOREPEAT; its synthetic release can arrive after a fast second tap.
        (pressed && (cfg!(windows) || !was_down)).then_some(match binding {
            Binding::Mute => Action::Mute,
            Binding::Drawing => Action::Drawing,
            _ => Action::Deafen,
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
mod tests;
