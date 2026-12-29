//! The box you write in: who gets the message, its field and Send.

use rune::{Color, El, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::{dispatch, send};
use super::super::file_lists::Look;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{Variant, icon_button};
use super::FIELD;
use super::files::{attach, has_folder, paste, tray};
use super::head::{Head, List};
use super::lines::{avatar, tint};
use super::place::NAMED;
use super::tabs::hover_list;
use crate::chat::{self, Action, Layout, Scope};
use crate::{App, Message};

/// What the message box says while empty, and whether it can send.
fn prompt(s: &App, head: &Head) -> (String, bool) {
    match head.target {
        Scope::Channel => (format!("Message #{}", head.channel_name()), true),
        Scope::Server => ("Message the whole server".to_owned(), true),
        Scope::Private(key) if s.private_target(key).is_some() => {
            (format!("Message {}", head.peer_name(key)), true)
        }
        Scope::Private(key) => (
            format!("{} isn't on the server", head.peer_name(key)),
            false,
        ),
        Scope::Past(_) => ("You left this channel".to_owned(), false),
    }
}

/// The line above the message box that says who gets what is written: a glyph or the person's
/// initial, the name in the place's colour, and who reads it.
fn recipient(t: &Theme, head: &Head) -> El {
    let color = tint(t, head.target);
    let (lead, name, note) = match head.target {
        Scope::Channel => (
            icon(&icons::HASH, 13.0).color(color).a11y_hidden(),
            head.channel_name(),
            "everyone here",
        ),
        Scope::Server => (
            icon(&icons::GLOBE, 13.0).color(color).a11y_hidden(),
            "Server",
            "everyone on it",
        ),
        Scope::Private(key) => (
            avatar(head.peer_name(key), 16.0),
            head.peer_name(key),
            "privately",
        ),
        Scope::Past(id) => (
            icon(&icons::HASH, 13.0).color(t.faint).a11y_hidden(),
            head.past_name(*id),
            "history",
        ),
    };
    let ink = if matches!(head.target, Scope::Past(_)) {
        t.muted
    } else {
        color
    };
    row()
        .key(List::SendTo.key())
        .w_full()
        .h(NAMED)
        .pl(10.0)
        .pr(6.0)
        .gap(6.0)
        .center_y()
        // A channel you left is there to read: nothing goes to it.
        .children(
            (!matches!(head.target, Scope::Past(_)))
                .then(|| text("To").font(ty::CAPTION).color(t.faint)),
        )
        .child(lead)
        .child(
            text(name.to_owned())
                .font(ty::SMALL_STRONG)
                .color(ink)
                .max_w(150.0)
                .truncate_fade(),
        )
        .child(
            text(format!("· {note}"))
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The message box's frame: who it goes to above when that needs saying, the files waiting to go
/// with the message, and the field below.
pub(super) fn send_box(t: &Theme, to: Option<El>, tray: Option<El>, field: El, edge: Color) -> El {
    el().key("chat-composer")
        .w_full()
        .px(size::EDGE - 2.0)
        .pt(4.0)
        .pb(10.0)
        .child(
            col()
                .w_full()
                .radius(8.0)
                .fill(t.recess)
                .border(1.0, edge)
                .motion(motion::QUICK)
                // One field: the recipient heads it, with no rule splitting it in two.
                .children(to)
                .children(tray)
                .child(field),
        )
}

/// At the start of One Feed's message box while it writes to the channel: the channel's mark,
/// which opens the list of who else can get it.
pub(super) fn channel_mark(t: &Theme) -> El {
    row()
        .key(List::SendTo.key())
        .h(24.0)
        .px(5.0)
        .gap(2.0)
        .center_y()
        .radius(radius::ROW)
        .child(icon(&icons::HASH, 14.0).color(t.accent).a11y_hidden())
        .child(icon(&icons::CHEVRON_UP, 11.0).color(t.faint).a11y_hidden())
}

/// A small text button inside the recipient line.
pub(super) fn inline_button(t: &Theme, key: &str, label: &str, help: &str, message: Message) -> El {
    el().key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .help(help.to_owned())
        .h(20.0)
        .px(8.0)
        .center()
        .radius(radius::CONTROL)
        .fill(t.wash(0.06))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(send(message))
        .child(text(label.to_owned()).font(ty::SMALL_STRONG).color(t.text))
}

/// Whether the message box names who gets what is written over its field. Almost everything goes
/// to the channel, which the empty field names, so in One Feed only the mark at the field's
/// start stands for it, unless the feed is narrowed to lines the message won't be among, or what
/// is in the box was begun in another channel. Anyone else is named for as long as the message
/// goes to them.
pub(super) fn names_target(s: &App, head: &Head) -> bool {
    let narrowed = s.chat_options.layout == Layout::Feed && !head.filter.shows(head.target);
    match head.target {
        Scope::Past(_) => true,
        Scope::Channel => narrowed || head.moved,
        Scope::Server | Scope::Private(_) => head.feed,
    }
}

/// The message box. Who gets the message is `named` above the field; in One Feed that line also
/// chooses it, listing the places when pointed at or pressed. The field grows to `most_lines`,
/// and `waiting` is how the files in the box stand.
pub(super) fn composer(
    s: &App,
    t: &Theme,
    k: &Kit,
    head: &Head,
    named: bool,
    most_lines: usize,
    waiting: Look,
) -> El {
    let feed = head.feed;
    let (mut placeholder, enabled) = prompt(s, head);
    let chat = &s.server().chat;
    let files = chat.attached.len();
    let folders = has_folder(s);
    // With files waiting, the text is optional: they can go on their own.
    if files > 0 && enabled {
        placeholder = "Add a message".to_owned();
    }
    let ready = enabled && (!chat.draft.trim().is_empty() || files > 0);
    // Enter sends, Shift+Enter starts a new line.
    let mut editor = rune::text_input(&s.ui.chat_input, ty::CHAT)
        .key("input")
        .w_full()
        .color(t.text)
        // Why nothing can be written here has to be read, unlike what the empty box invites to.
        .placeholder(placeholder.clone(), if enabled { t.faint } else { t.muted })
        .caret(t.text, k.selection())
        .label(placeholder.clone())
        .disabled(!enabled);
    if enabled {
        editor = editor
            .on_edit(|s: &mut App| &mut s.ui.chat_input)
            .on_input_change(|s: &mut App, tx: &mut Tx| {
                // Pasted tabs show here as the spaces they are sent as.
                if s.ui.chat_input.text.contains('\t') {
                    let spaced = chat::untabbed(&s.ui.chat_input.text).into_owned();
                    s.ui.chat_input.amend_text(spaced);
                }
                let value = s.ui.chat_input.text.clone();
                dispatch(s, tx, Message::Chat(Action::Draft(value)));
            })
            .on_input_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
                if key.key == rune::Key::Enter && !key.mods.shift {
                    dispatch(s, tx, Message::Chat(Action::Send));
                    return true;
                }
                // Up in the empty box brings your last message here back.
                if key.key == rune::Key::Up
                    && !key.mods.shift
                    && s.server().chat.draft.is_empty()
                    && s.server().chat.last_own().is_some()
                {
                    dispatch(s, tx, Message::Chat(Action::Recall));
                    return true;
                }
                // In the feed, Escape lets go of a private or server target.
                let elsewhere = s.server().chat.target != Scope::Channel;
                if key.key == rune::Key::Escape && feed && elsewhere {
                    dispatch(s, tx, Message::Chat(Action::BackToChannel));
                    return true;
                }
                // Then Escape folds the chat away, or leaves the large one's message box.
                if key.key == rune::Key::Escape {
                    dispatch(s, tx, Message::ChatOpen(false));
                    return true;
                }
                false
            })
            .on_input_paste(paste);
    }
    let left = chat::MAX_BYTES.saturating_sub(chat.draft.len());
    let note = if chat.draft_cut {
        Some(format!("Cut to fit, {left} left"))
    } else {
        (left <= 100).then(|| left.to_string())
    };
    let mut side = row().key("trailing").self_end().center_y().gap(4.0).pb(3.0);
    if let Some(note) = note {
        side = side.child(
            text(note)
                .key("chat-left")
                .font(ty::CAPTION.features("'tnum' 1"))
                .color(if left == 0 || chat.draft_cut {
                    t.fair
                } else {
                    t.faint
                })
                .help(format!(
                    "Messages hold up to {} bytes; long letters and emoji take more than one",
                    chat::MAX_BYTES
                )),
        );
    }
    // Opens the list of who can get this, from the line above the field or from its start.
    let choose = |e: El| {
        let list = List::SendTo;
        e.role("button")
            .label("Choose who gets this")
            .help("Choose who gets this")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                hover_list(s, tx, list, inside)
            })
            .on_press(move |s: &mut App| s.ui.chat_lists[list as usize].press())
    };
    let mark = feed && !named;
    let field = row()
        .key(FIELD)
        .role("textbox")
        .w_full()
        .pl(if mark { 4.0 } else { 10.0 })
        .pr(3.0)
        .gap(6.0)
        .children(mark.then(|| choose(channel_mark(t)).self_end().mb(5.0)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pt(if named { 4.0 } else { 8.0 })
                .pb(9.0)
                .child(rune::auto_grow(editor, 1, most_lines)),
        )
        .child(
            side.children(attach(s, t, enabled))
                .child(send_button(t, files, folders, ready)),
        );
    let mut to = recipient(t, head);
    if feed {
        to = choose(to).child(icon(&icons::CHEVRON_UP, 12.0).color(t.faint).a11y_hidden());
        if *head.target != Scope::Channel {
            to = to.child(
                el().key("chat-to-clear")
                    .role("button")
                    .label("Back to the channel")
                    .help("Back to the channel · Esc")
                    .size(20.0, 20.0)
                    .center()
                    .radius(4.0)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.10))
                    .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
                    .child(icon(&icons::X, 12.0).color(t.muted).a11y_hidden())
                    .on_press(send(Message::Chat(Action::BackToChannel))),
            );
        }
    }
    // A channel you left can be joined again from here.
    if let Scope::Past(id) = head.target
        && s.server().can_request_join(s.loopback, *id)
    {
        to = to.child(inline_button(
            t,
            "chat-join",
            "Join",
            "Join this channel again",
            Message::Join(*id),
        ));
    }
    let edge = if s.ui.chat_input.focused && enabled {
        tint(t, head.target).alpha(0.55)
    } else if head.target.is_private() {
        t.private.alpha(0.3)
    } else {
        t.hairline
    };
    let tray = tray(s, t, k, waiting);
    send_box(t, named.then_some(to), tray, field, edge)
}

/// The send arrow. It stands about where the button that opens the chat was, so the second half
/// of a double-click there doesn't send what was left in the box.
fn send_button(t: &Theme, files: usize, folders: bool, ready: bool) -> El {
    let button = icon_button(
        t,
        "chat-send",
        &icons::SEND,
        send_help(files, folders),
        Variant::Ghost,
        ready.then_some(Message::Chat(Action::Send)),
    );
    if !ready {
        return button;
    }
    button.on_press(|s: &mut App, tx: &mut Tx| {
        if s.ui
            .chat_opened
            .is_none_or(|at| at.elapsed() >= super::super::streams::DOUBLE_CLICK)
        {
            dispatch(s, tx, Message::Chat(Action::Send));
        }
    })
}

/// The send arrow's tooltip and name, which counts the files it sends.
fn send_help(files: usize, folders: bool) -> String {
    let key = if cfg!(target_os = "macos") {
        "Return"
    } else {
        "Enter"
    };
    match files {
        0 => format!("Send · {key}"),
        1 if folders => format!("Send with 1 folder · {key}"),
        1 => format!("Send with 1 file · {key}"),
        n if folders => format!("Send with {n} items · {key}"),
        n => format!("Send with {n} files · {key}"),
    }
}
