//! Settings > Chat: how the chat is laid out, and what it keeps. What a new message does while you
//! don't see the chat is on Settings > Notifications.

use rune_kit::Kit;

use super::super::theme::Theme;
use super::super::widgets::{Variant, button, choice, form_row, group_note};
use super::super::{chat, icons};
use super::{Row, Section, advanced, item, switch};
use crate::chat::{Action, TabBar};
use crate::settings::Chat;
use crate::{App, Message, SettingsPage};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit) -> Vec<Section> {
    vec![
        Section::open(
            "chat-layout",
            "Layout",
            "chat messages text tabs feed layout conversation private channel server",
            vec![item("", "tabs one feed", chat::layout_choice(s, t, k))],
        )
        .note(group_note(
            t,
            match (s.large_chat(), cfg!(target_os = "macos")) {
                (false, true) => "⇧⌘C opens and folds the chat.",
                (false, false) => "Ctrl+Shift+C opens and folds the chat.",
                // The large chat is always open.
                (true, true) => "⇧⌘C goes to the message box and back.",
                (true, false) => "Ctrl+Shift+C goes to the message box and back.",
            },
        )),
        history(s, t, k),
        advanced(s, t, SettingsPage::Chat, vec![bar_row(s, t)]),
    ]
}

fn with(options: Chat) -> Message {
    Message::Chat(Action::Options(options))
}

/// How the bar over the chat holds many conversations.
fn bar_row(s: &App, t: &Theme) -> Row {
    let name = "Conversations in the bar";
    let options = s.chat_options;
    let bar = |tab_bar| with(Chat { tab_bar, ..options });
    item(
        name,
        "conversations in the bar side by side grouped tabs scroll group channels people history",
        form_row(
            t,
            name,
            Some("Grouped, channels and people each have one place with a list."),
            choice(
                t,
                "chat-tab-bar",
                name,
                vec![
                    (&icons::MOVE, "Side by Side", bar(TabBar::Scroll)),
                    (&icons::LAYOUT_GRID, "Grouped", bar(TabBar::Grouped)),
                ],
                Some(match options.tab_bar {
                    TabBar::Scroll => 0,
                    TabBar::Grouped => 1,
                }),
            ),
        ),
    )
}

/// How long messages are kept, and where.
fn history(s: &App, t: &Theme, k: &Kit) -> Section {
    let options = s.chat_options;
    let rows = vec![
        item(
            "Keep chat history",
            "keep chat history save messages restart",
            form_row(
                t,
                "Keep chat history",
                Some("Messages and pokes come back after a restart."),
                switch(
                    "chat-history-keep",
                    "Keep chat history",
                    options.history,
                    true,
                    k,
                    |s, history| {
                        with(Chat {
                            history,
                            ..s.chat_options
                        })
                    },
                ),
            ),
        ),
        item(
            "Share channel history",
            "share shared channel history account server joined before earlier",
            form_row(
                t,
                "Share channel history",
                Some(
                    "Only on your account's own server: channels keep 30 days for everyone who \
                     joins.",
                ),
                switch(
                    "chat-history-share",
                    "Share channel history",
                    options.shared_history,
                    // Signed out, nothing is shared either way.
                    s.monster.session.is_some(),
                    k,
                    |s, shared_history| {
                        with(Chat {
                            shared_history,
                            ..s.chat_options
                        })
                    },
                ),
            ),
        ),
        item(
            "Saved conversations",
            "clear chat history delete forget messages",
            form_row(
                t,
                "Saved conversations",
                Some("From every server, on this computer."),
                button(
                    t,
                    "chat-history-clear",
                    "Clear History…",
                    Some(&icons::TRASH),
                    Variant::Secondary,
                    Some(Message::ChatClearAsk(true)),
                ),
            ),
        ),
    ];
    Section::boxed(
        "chat-history",
        "History",
        "chat history keep save store saved messages restart clear delete forget private database share shared account",
        rows,
    )
    .note(group_note(
        t,
        "Private messages and pokes stay on this computer, as plain text in chat.db.",
    ))
}
