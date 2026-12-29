//! The menu on a channel.

use rune::{El, Tx};
use rune_kit::{Kit, MenuItem};

use super::super::dispatch::dispatch;
use super::super::theme::Theme;
use super::super::{channel_info, icons, members, menus, streams};
use crate::extras::Extra;
use crate::whisper_app::{self, Msg};
use crate::{App, Message, batches};

/// Right-clicking a channel: join it, fold it, read about it, or make it the one you join on
/// connecting.
pub(super) fn channel_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.channel_menu else {
        return;
    };
    let channels = &s.server().state.channels;
    let Some(index) = channels.iter().position(|channel| channel.id == id) else {
        return;
    };
    let channel = &channels[index];
    if s.ui.channel_about {
        channel_info::about(s, t, &menus::kit(t, k), layer, channel, point);
        return;
    }
    let current = s
        .server()
        .state
        .current
        .as_ref()
        .is_some_and(|value| value.id == id);
    let foldable = !channel.members.is_empty()
        || channels
            .get(index + 1)
            .is_some_and(|next| next.depth > channel.depth);
    let collapsed = s.server().collapsed_channels.contains(&id);
    let default = s.default_channel() == Some(id);
    let k = &menus::kit(t, k);
    let title = channel.title().to_owned();
    let refused = channel.join_access.refusal().is_some() || channel.spacer().is_some();
    let join_here = s.server().can_request_join_channel(s.loopback, channel);
    let mut join = MenuItem::new("Join")
        .key("channel-join")
        .lead(menus::glyph(t, &icons::MOVE_IN))
        .disabled(current || !join_here)
        .on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.close_channel_menu();
            dispatch(s, tx, Message::Join(id));
        });
    if current {
        join = join.description("You're in this channel");
    } else if refused {
        join = join.description(channel_info::hint(channel, false));
    }
    let everyone = (!current && channel.spacer().is_none())
        .then(|| everyone_item(s, t, id, join_here))
        .flatten();
    let mut menu = menus::at_pointer(s, "channel-menu", point, layer)
        .label(title.clone())
        .min_width(200.0)
        .on_close(|s: &mut App| s.ui.close_channel_menu())
        .custom(menus::heading(t, "channel-menu-title", title))
        .separator()
        .item(join);
    if let Some(everyone) = everyone {
        menu = menu.item(everyone);
    }
    menu = menu.item(
        MenuItem::new(if collapsed { "Expand" } else { "Collapse" })
            .key("channel-fold")
            .lead(menus::glyph(
                t,
                if collapsed {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
            ))
            .disabled(!foldable)
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.close_channel_menu();
                dispatch(s, tx, Message::ToggleChannel(id));
            }),
    );
    if s.extra_on(Extra::Whisper) {
        let who = whisper_app::channel_entry(&whisper_app::channel_nodes(channels), id);
        let who = who.into_iter().collect();
        let heard = current.then_some("Your own channel hears you anyway");
        let key = "channel-whisper";
        menu = menu.item(members::whisper_item(
            s,
            t,
            key,
            who,
            Msg::ToChannel(id),
            heard,
        ));
    }
    // Streams are announced by themselves; this is for the rare one that went unnoticed.
    if current && !streams::too_old(s) {
        menu = menu.item(
            MenuItem::new("Look for Streams Again")
                .key("channel-streams")
                .lead(menus::glyph(t, &icons::REFRESH))
                .on_select_tx(|s: &mut App, tx: &mut Tx| {
                    s.ui.close_channel_menu();
                    dispatch(s, tx, Message::RefreshStreams);
                }),
        );
    }
    menu = menu.separator().item(
        MenuItem::new("About Channel")
            .key("channel-about")
            .lead(menus::glyph(t, &icons::INFO))
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                dispatch(s, tx, Message::AboutChannel(id));
            }),
    );
    // Only a saved server remembers where to go.
    if s.server_saved() {
        menu = menu.item(
            MenuItem::new("Join on Connect")
                .key("channel-default")
                .lead(menus::glyph(t, &icons::HISTORY))
                .checked(default)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.close_channel_menu();
                    dispatch(s, tx, Message::DefaultChannel((!default).then_some(id)));
                }),
        );
    }
    let _ = menu.build(k, layer);
}

/// Taking everybody in your channel to this one, yourself included. Alone in it, Join is that. Off
/// where you can't go along: Join over it says why.
fn everyone_item(s: &App, t: &Theme, channel: u64, join: bool) -> Option<MenuItem> {
    let yours = s.server().state.current.as_ref()?;
    let (go, stay) = s.your_channel_moves();
    if go.len() + stay.len() < 2 {
        return None;
    }
    let item = MenuItem::new("Move Everyone Here")
        .key("channel-everyone")
        .lead(menus::glyph(t, &icons::USERS));
    if go.len() < 2 {
        return Some(item.disabled(true).description(members::DENIED));
    }
    let names: Vec<&str> = stay.iter().map(|member| member.name.as_str()).collect();
    let whom = if names.is_empty() {
        format!("{} people from {}, with you", go.len(), yours.title())
    } else {
        format!("Without {}: you can't move them", batches::named(&names))
    };
    Some(
        item.description(whom)
            .disabled(!join)
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.close_channel_menu();
                dispatch(s, tx, Message::MoveYourChannel(channel));
            }),
    )
}
