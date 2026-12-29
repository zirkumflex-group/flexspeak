//! What a message does out of view: the way to the newest line, the folded chat's button, and
//! the message's pop-up.

use std::time::Instant;

use rune::{Color, El, Link, Span, Transition, Tx, col, el, icon, rich, row, text};

use super::super::dispatch::{dispatch, send};
use super::super::state::ChatToast;
use super::super::theme::{Theme, radius, shadow, ty};
use super::super::widgets::{Variant, button, icon_button};
use super::super::{icons, notices};
use super::head::KEYS;
use super::lines::{avatar, badge, channel_label, linked, tag, tint};
use super::{on_a_server, view, width};
use crate::chat::{self, Action, Entry, Layout, Scope};
use crate::chat_preview::Shared;
use crate::{App, Message};

/// While you read back: how many lines came in since, as a control that jumps to the newest.
pub(super) fn fresh(s: &App, t: &Theme, layout: Layout) -> Option<El> {
    let count = s.server().chat.unread_shown(layout);
    if !s.ui.chat_back || count == 0 || s.chat_finding() {
        return None;
    }
    let label = if count == 1 {
        "1 new message".to_owned()
    } else {
        format!("{count} new messages")
    };
    let view = view(s);
    Some(
        row()
            .pin(Some(0.0), None, Some(0.0), Some(8.0))
            .justify_center()
            .child(
                row()
                    .key("chat-fresh")
                    .role("button")
                    .label(label.clone())
                    .help("Jump to the newest message")
                    .h(24.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(12.0)
                    .fill(t.raised)
                    .border(1.0, t.hairline)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.06))
                    .press(t.wash(0.10))
                    .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                    .on_press(move |_: &mut App, tx: &mut Tx| tx.scroll_to_bottom(view.clone()))
                    .child(
                        icon(&icons::CHEVRON_DOWN, 12.0)
                            .color(t.muted)
                            .a11y_hidden(),
                    )
                    .child(text(label).font(ty::SMALL_STRONG).color(t.text)),
            ),
    )
}

/// How far the chat's button and an arriving message stand in from the stage's corner.
const INSET: f32 = 12.0;

/// The button's frame on the stage's corner, as tall as a stream's bar beside it.
pub const BUTTON: f32 = 38.0;

/// The chat's name with what waits unread in it, for its button.
fn waiting_label(s: &App) -> String {
    let chat = &s.server().chat;
    match chat.unread_private() {
        1 => format!("1 private message · {KEYS}"),
        private @ 2.. => format!("{private} private messages · {KEYS}"),
        0 if chat.unread_public() > 0 => format!("New messages · {KEYS}"),
        0 => format!("Chat · {KEYS}"),
    }
}

/// The button that opens the chat, or folds it, wearing what waits unread while it is folded: a
/// count for private messages, a dot for the rest.
pub fn opener(s: &App, t: &Theme, plain: Variant) -> El {
    let chat = &s.server().chat;
    let private = chat.unread_private();
    let open = !s.chat_options.hidden;
    let there = on_a_server(s);
    let button = icon_button(
        t,
        "chat-button",
        &icons::MESSAGE,
        if open {
            format!("Fold the chat away · {KEYS}")
        } else {
            waiting_label(s)
        },
        if open { Variant::Active } else { plain },
        there.then_some(Message::ChatOpen(!open)),
    );
    let button = if there && !open {
        button.on_press(|s: &mut App, tx: &mut Tx| {
            s.ui.chat_opened = Some(Instant::now());
            dispatch(s, tx, Message::ChatOpen(true));
        })
    } else {
        button
    };
    if open || (private == 0 && chat.unread_public() == 0) {
        return button;
    }
    button.child(if private > 0 {
        badge(t, private, t.private)
            .key("chat-waiting")
            .absolute(15.0, -3.0)
            .border(1.5, t.canvas)
            .a11y_hidden()
    } else {
        el().key("chat-waiting")
            .absolute(18.0, 3.0)
            .size(9.0, 9.0)
            .radius(4.5)
            .fill(t.accent)
            .border(1.5, t.canvas)
            .a11y_hidden()
    })
}

/// The chat's button on the stage's corner, while the chat is folded. `up` is whether it shows
/// anyway: on an empty stage, and over a picture along with the stream's bar. Otherwise only
/// something unread keeps it there, and in full screen only what was written to you.
pub fn corner_button(s: &App, t: &Theme, up: bool) -> Option<El> {
    let chat = &s.server().chat;
    let waits = chat.unread_private() > 0
        || (chat.unread_public() > 0 && !super::super::streams::fullscreen(s));
    // A message that just arrived stands in its place.
    let shown = s.chat_options.hidden && on_a_server(s) && !peeking(s) && (up || waits);
    shown.then(|| {
        super::super::streams::frosted(
            t,
            super::super::streams::holds_overlays(
                "chat",
                row().center().child(opener(s, t, Variant::Floating)),
            ),
        )
        .key("chat-corner")
        .pin(None, None, Some(INSET), Some(INSET))
        .size(BUTTON, BUTTON)
        .radius(radius::CARD)
        .transition(Transition::opacity())
    })
}

/// Whether a message that just arrived stands on the stage's corner.
fn peeking(s: &App) -> bool {
    s.chat_folded() && s.ui.chat_toast.is_some() && in_view(s)
}

/// A message that just arrived while the chat is folded away, on the corner where the chat will
/// open: pressed, it is answered there. It goes again by itself.
pub(super) fn peek(s: &App, t: &Theme, stage: f32) -> Option<El> {
    if !peeking(s) {
        return None;
    }
    let toast = s.ui.chat_toast.as_ref()?;
    let wide = width(stage);
    // Beside a lone stream's bar where there is room, otherwise above it.
    let up = if stage / 2.0 > wide + INSET + 320.0 {
        INSET
    } else {
        2.0 * INSET + BUTTON
    };
    let mut line = super::super::streams::frosted(t, arrived(t, &toast.entry))
        .key("chat-peek")
        .pin(None, None, Some(INSET), Some(up))
        .w(wide)
        .radius(radius::CARD)
        .box_shadow(shadow(0.0, 6.0, 20.0, Color::BLACK.alpha(0.30)))
        .transition(Transition::opacity().combined(Transition::offset(0.0, 8.0)));
    // A private one wears a violet edge.
    if toast.entry.scope.is_private() {
        line = line.outline(1.0, 0.0, t.private.alpha(0.5));
    }
    Some(line)
}

/// What a line says where there is no room for a card: a file as its name and size, and an
/// opened card as what it was. Their cards are the open chat's.
fn in_words(entry: &Entry) -> String {
    if let Some(unboxed) = crate::monster::Unboxed::parse(&entry.text) {
        let rarity = unboxed.rarity.name();
        let article = if rarity.starts_with(['A', 'E', 'I', 'O', 'U']) {
            "an"
        } else {
            "a"
        };
        format!(
            "opened {article} {rarity} card: {} · #{}",
            unboxed.flavour, unboxed.number
        )
    } else if let Some(shared) = Shared::parse(&entry.text) {
        format!("{} · {}", shared.name, shared.size)
    } else {
        entry.text.clone()
    }
}

/// A line [`in_words`], after `lead`, the name of whoever wrote it where that isn't said
/// elsewhere. A file's name is its link.
fn spoken(t: &Theme, entry: &Entry, lead: &str) -> El {
    let ink = if entry.scope.is_private() {
        t.private
    } else if entry.own {
        t.muted
    } else {
        t.text
    };
    let mut spans = Vec::new();
    let mut words = String::new();
    if !lead.is_empty() {
        spans.push(Span::new(0, lead.len()).color(ink).weight(640.0));
        words = format!("{lead}  ");
    }
    let start = words.len();
    words.push_str(&in_words(entry));
    let words = if let Some(shared) = Shared::parse(&entry.text) {
        let file = start..start + shared.name.len();
        let link = Span::new(file.start, file.end)
            .color(t.accent)
            .underline(t.accent.alpha(0.45));
        spans.push(link);
        rich(words, spans)
            .link(Link::new(file, shared.link))
            .on_link(super::super::tasks::open_link)
    } else {
        let found = chat::links(&words);
        linked(t, words, found, spans)
    };
    words.color(t.text).wrap().wrap_anywhere().w_full()
}

/// An arrived message as a screen reader says it.
fn announced(entry: &Entry) -> String {
    format!("{}: {}", entry.from, in_words(entry))
}

/// Whether a message that arrives has the stage's corner to show on.
pub fn in_view(s: &App) -> bool {
    super::super::home::stage_showing(s)
}

/// Under the pointer a message that just arrived stays; let go of, it stays a moment longer
/// rather than vanish under the pointer.
fn hold_toast(s: &mut App, inside: bool, tx: &mut Tx) {
    s.ui.chat_toast_hover = inside;
    if !inside && let Some(toast) = &mut s.ui.chat_toast {
        toast.until = toast.until.max(Instant::now() + ChatToast::AFTER_HOVER);
        tx.wake_after(ChatToast::AFTER_HOVER);
    }
}

/// A message that just arrived, as one line: where it was sent, who, and what it says. Pressed,
/// it is answered there.
fn arrived(t: &Theme, entry: &Entry) -> El {
    let place = match &entry.scope {
        Scope::Channel | Scope::Past(_) => channel_label(&entry.place),
        Scope::Server => "Server".to_owned(),
        Scope::Private(_) => "to you".to_owned(),
    };
    let answer = col()
        .key("chat-peek-answer")
        .role("button")
        .label(format!("Answer {}", entry.from))
        .help("Answer here")
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 4.0, t.accent.alpha(0.7))
        .on_press(send(Message::Chat(Action::Open(entry.scope.clone()))))
        .child(text(place).font(ty::CAPTION).color(tint(t, &entry.scope)))
        .child(spoken(t, entry, &entry.from).font(ty::CHAT).max_lines(3));
    row()
        .role("status")
        .label(announced(entry))
        .live_region(rune::LiveRegion::Polite)
        .pl(12.0)
        .pr(4.0)
        .py(8.0)
        .gap(4.0)
        .items_start()
        .on_hover_change(hold_toast)
        .child(answer)
        .child(
            icon_button(
                t,
                "chat-peek-dismiss",
                &icons::CLOSE,
                "Close",
                Variant::Ghost,
                Some(Message::Chat(Action::DismissToast)),
            )
            .mt(-5.0),
        )
}

/// A message that arrived while the stage was out of view (behind Settings, or on a page of
/// its own), on a notice card: who, where it was sent, and what it says. Pressed anywhere, as
/// on Reply, it opens the chat there. A private one wears the violet edge. With the stage in
/// view it shows there instead.
pub fn toast(s: &App, t: &Theme) -> Option<El> {
    if in_view(s) {
        return None;
    }
    let entry = &s.ui.chat_toast.as_ref()?.entry;
    let color = tint(t, &entry.scope);
    let (label, glyph) = match &entry.scope {
        Scope::Channel | Scope::Past(_) => (channel_label(&entry.place), None),
        Scope::Server => ("Server".to_owned(), Some(&icons::GLOBE)),
        Scope::Private(_) => ("to you".to_owned(), Some(&icons::USER)),
    };
    let top = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(avatar(&entry.from, 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text(entry.from.clone())
                                .font(ty::BODY_STRONG)
                                .color(t.text)
                                .truncate_fade()
                                .min_w(0.0),
                        )
                        .child(tag(label, glyph, color)),
                )
                .child(spoken(t, entry, "").font(ty::BODY).max_lines(4)),
        )
        .child(
            icon_button(
                t,
                "chat-toast-close",
                &icons::CLOSE,
                "Close",
                Variant::Ghost,
                Some(Message::Chat(Action::DismissToast)),
            )
            .mt(-4.0)
            .mr(-6.0),
        );
    let open = Message::Chat(Action::Open(entry.scope.clone()));
    let actions = row().w_full().justify_end().child(button(
        t,
        "chat-toast-reply",
        "Reply",
        None,
        Variant::Secondary,
        Some(open.clone()),
    ));
    let mut card = notices::card(t, "chat-toast", announced(entry))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .on_background_press(send(open))
        .on_hover_change(hold_toast)
        .child(top)
        .child(actions);
    if entry.scope.is_private() {
        card = card.outline(1.0, 0.0, t.private.alpha(0.5));
    }
    Some(card)
}
