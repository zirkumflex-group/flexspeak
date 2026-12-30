//! Keys pressed in the window.

use rune::Tx;

use super::dispatch::dispatch;
use super::monster;
use super::rail::{self};
use super::streams::{self};
use super::style::step_interface_size;
use crate::{App, Message, Tab, shortcuts};

/// Whether AltGr is held, which a key's own modifiers leave out.
pub(super) fn alt_gr(tx: &Tx) -> bool {
    tx.key_modifier_state().alt_graph()
}

/// On Windows the push-to-talk key reaches the window as well, where it does nothing but talk:
/// it doesn't press the button you used last, as Space would, nor act as a stream's shortcut.
/// In a text field it types.
pub(super) fn on_key_capture(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let talks = cfg!(windows)
        && s.transmission.mode == crate::transmission::Mode::PushToTalk
        && s.sessions.iter().any(|session| session.connected)
        && s.key_capture.is_none()
        && !tx.text_focused()
        && s.keybinds.talks(key, tx.physical_key(), alt_gr(tx));
    if talks {
        tx.live_only();
    }
    talks
}

/// Whether a dialog is open that keeps this key from what is under it. Escape gets past the
/// small ones, which have had it before the window does.
fn any_dialog_open(s: &App, key: &rune::KeyEvent) -> bool {
    let server = s.server();
    let small = s.close_prompt
        || s.disconnect_prompt.is_some()
        || !s.server_password_prompts.is_empty()
        || s.ui.user_volume.is_some()
        || server.poke.is_some()
        || server.away_draft.is_some()
        || server.moderation.is_some()
        || server.group_edit.is_some()
        || server.password_channel.is_some();
    s.server_editor.is_some()
        || s.whisper_editor.is_some()
        || (small && key.key != rune::Key::Escape)
}

pub(super) fn on_key(s: &mut App, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // Focus left the recorder, as a click elsewhere does: it's still listening.
    if s.key_capture.is_some() {
        let recorded = shortcuts::record(key, tx.physical_key(), alt_gr(tx));
        dispatch(s, tx, Message::Recorded(recorded));
        return true;
    }
    // Ctrl and + or − change the interface size, and Ctrl+0 resets it, as in a browser.
    let step = if key.is_command('=') || key.is_command('+') {
        Some(1)
    } else if key.is_command('-') {
        Some(-1)
    } else if key.is_command('0') {
        Some(0)
    } else {
        None
    };
    if let Some(step) = step
        && s.key_capture.is_none()
    {
        let size = step_interface_size(s.interface_size, step);
        dispatch(s, tx, Message::InterfaceSize(size));
        return true;
    }
    // Every other key means something to what is under an open dialog, which takes its own.
    if any_dialog_open(s, key) && s.settings_page.is_none() {
        return false;
    }
    // Ctrl and a number shows the server on that place of the rail, in full screen too.
    if s.onboarding.is_none()
        && s.settings_page.is_none()
        && let Some(server) = (0..rail::KEYS)
            .find(|place| key.is_command(char::from(b'1' + *place as u8)))
            .and_then(|place| rail::at(s, place))
    {
        dispatch(s, tx, Message::SwitchServer(server));
        tx.scroll_into_view_in("rail-scroll", format!("rail-{}", server.0));
        return true;
    }
    // ⌘, opens Settings, as in every Mac app.
    if key.is_command(',') && s.onboarding.is_none() && s.settings_page.is_none() {
        dispatch(s, tx, Message::OpenSettings(s.settings_recent));
        return true;
    }
    // Escape leaves the log's search, wherever the focus is.
    if key.key == rune::Key::Escape
        && s.server().log.searching
        && !s.log_pane.collapsed
        && s.ui.fullscreen.is_none()
        && s.settings_page.is_none()
    {
        dispatch(s, tx, Message::LogSearch(false));
        return true;
    }
    // Ctrl+F searches the chat, open or folded, and Escape leaves the search.
    if key.is_command('f')
        && s.settings_page.is_none()
        && s.onboarding.is_none()
        && s.live()
        && s.tab != Tab::Statistics
    {
        if s.chat_folded() {
            dispatch(s, tx, Message::ChatOpen(true));
        }
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(true)));
        return true;
    }
    if key.key == rune::Key::Escape
        && s.server().chat.searching
        && !s.chat_folded()
        && s.settings_page.is_none()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Search(false)));
        return true;
    }
    // Escape closes a list or the connection's card, however it was opened.
    if key.key == rune::Key::Escape
        && s.ui
            .chat_lists
            .iter_mut()
            .chain([&mut s.ui.connection_card])
            .fold(false, |any, list| list.put_away() | any)
    {
        return true;
    }
    // D takes out the tools to draw on a stream with, which have a few keys of their own, and
    // Escape puts them away before it does anything to the stream.
    if s.onboarding.is_none() && s.settings_page.is_none() && streams::drawing_key(s, key, tx) {
        return true;
    }
    // Escape brings a full-screen stream back into the window before anything else.
    if key.key == rune::Key::Escape && s.ui.fullscreen.is_some() && s.settings_page.is_none() {
        dispatch(s, tx, Message::LeaveFullscreen);
        return true;
    }
    // F takes the streams full screen as they are laid out, or brings them back, as video
    // players do.
    if matches!(&key.key, rune::Key::Text(typed) if typed.eq_ignore_ascii_case("f"))
        && !key.mods.cmd
        && !key.mods.alt
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && streams::fullscreen_allowed(s)
    {
        // Held down, it is still one press.
        if tx.key_repeat() {
            return true;
        }
        let message = if s.ui.fullscreen.is_none() {
            Message::StreamsFullscreen
        } else {
            Message::LeaveFullscreen
        };
        dispatch(s, tx, message);
        return true;
    }
    // Up, Down and M turn and mute the stream under the pointer, or the large one in full
    // screen, as video players do too.
    if s.onboarding.is_none() && s.settings_page.is_none() && streams::sound_key(s, key, tx) {
        return true;
    }
    // ⇧⌘C opens the chat or folds it away.
    if key.is_command('c')
        && key.mods.shift
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && s.live()
    {
        dispatch(s, tx, Message::Chat(crate::chat::Action::Toggle));
        return true;
    }
    // Escape drops a member selection first, unless a dialog about those people is open.
    if key.key == rune::Key::Escape
        && !s.server().selected_members.is_empty()
        && s.settings_page.is_none()
        && s.ui.member_menu.is_none()
        && s.server().moderation.is_none()
        && s.server().poke.is_none()
        && s.server().group_edit.is_none()
    {
        dispatch(s, tx, Message::ClearSelection);
        return true;
    }
    // The arrow keys turn to the card before or after the one open in the viewer.
    if s.tab == Tab::Monster && s.ui.monster.viewing.is_some() {
        let by = match key.key {
            rune::Key::Left => -1,
            rune::Key::Right => 1,
            _ => 0,
        };
        if by != 0 {
            dispatch(s, tx, Message::MonsterLook(monster::Look::Step(by)));
            return true;
        }
    }
    // Escape finishes a card being opened before it means anything else.
    if key.key == rune::Key::Escape && s.tab == Tab::Monster && s.monster.reveal.is_some() {
        dispatch(s, tx, Message::MonsterRevealSkip);
        return true;
    }
    // Then it puts away what was typed or tried on the Monster page, before it leaves it.
    if key.key == rune::Key::Escape
        && s.tab == Tab::Monster
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && monster::put_away(s, tx)
    {
        return true;
    }
    // Escape returns from a utility page to the server, as the back button does.
    if key.key == rune::Key::Escape
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && s.tab != Tab::Home
        && s.server().password_channel.is_none()
    {
        let back = s.back();
        dispatch(s, tx, back);
        return true;
    }
    // On the stage it climbs one level too: hidden streams come back, then the grid does.
    if key.key == rune::Key::Escape
        && s.onboarding.is_none()
        && s.settings_page.is_none()
        && !s.ui.chat_input.focused
        && let Some(message) = streams::step_back(s)
    {
        dispatch(s, tx, message);
        return true;
    }
    false
}
