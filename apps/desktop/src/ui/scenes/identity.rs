//! A server that has you as a guest, and coming back to it as who you were in TeamSpeak
//! (`crate::identity_app`).

use std::time::{Duration, Instant};

use super::connected::connected;
use super::server_list::{identities, server_edit_connected};
use super::servers::drop_connection;
use crate::App;
use crate::client::{Cause, Group};
use crate::identity_app::Card;

scenes! {
    alert_identity_gone, identity_guest, identity_reading, identity_failed, identity_failed_others,
    identity_other, identity_changing, identity_known, identity_stranger, identity_change,
}

/// Connected as a guest: in no group but the ones everybody is in.
fn guest(s: &mut App) {
    connected(s);
    s.identities.teamspeak = vec!["settings.db".into()];
    let state = &mut s.server_mut().state;
    let group = |id, name: &str, default| Group {
        id,
        name: name.into(),
        default,
        ..Group::default()
    };
    state.server_groups = vec![
        group(6, "Server Admin", false),
        group(7, "Member", false),
        group(8, "Guest", true),
    ];
    state.channel_groups = vec![group(5, "Channel Admin", false), group(8, "Guest", true)];
    for channel in &mut state.channels {
        for member in channel.members.iter_mut().filter(|member| member.is_self) {
            member.server_groups = vec![8];
            member.channel_group = 8;
        }
    }
    card(s, Card::Guest);
}

fn card(s: &mut App, card: Card) {
    s.server_mut().recognition.card = card;
}

pub fn identity_guest(s: &mut App) {
    guest(s);
}

/// TeamSpeak's settings are being read.
pub fn identity_reading(s: &mut App) {
    guest(s);
    card(s, Card::Reading);
}

pub fn identity_failed(s: &mut App) {
    guest(s);
    card(
        s,
        Card::Failed("Can't read TeamSpeak's settings file: another program is using it.".into()),
    );
}

/// Under one of TeamSpeak's identities already, with others to choose from.
pub fn identity_other(s: &mut App) {
    guest(s);
    identities(s);
    s.server_mut().identity = Some(tsclientlib::Identity::create().key().to_pub());
}

/// Reading it failed, with others here from an earlier import.
pub fn identity_failed_others(s: &mut App) {
    identity_failed(s);
    identities(s);
}

/// On the way back in with it.
pub fn identity_changing(s: &mut App) {
    identity_other(s);
    drop_connection(s, Cause::Requested, Duration::ZERO);
    card(s, Card::Changing);
}

/// The server has you in your groups again.
pub fn identity_known(s: &mut App) {
    guest(s);
    for channel in &mut s.server_mut().state.channels {
        for member in channel.members.iter_mut().filter(|member| member.is_self) {
            member.server_groups = vec![6, 7];
        }
    }
    card(s, Card::Known(Instant::now() + Duration::from_secs(60)));
}

/// It has none for the identity that was brought over either.
pub fn identity_stranger(s: &mut App) {
    guest(s);
    identities(s);
    card(s, Card::Stranger);
}

/// Edit Server for the one you are on: another identity takes a new connection.
pub fn identity_change(s: &mut App) {
    server_edit_connected(s);
    identities(s);
    let _ = s.update(crate::Message::ServerIdentity("b".repeat(40)));
    s.sync_fields();
}

/// The identity a server connects with isn't on this computer.
pub fn alert_identity_gone(s: &mut App) {
    super::connected::home(s);
    s.servers[0].identity = "f".repeat(40);
    s.alerts.raise_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        crate::alerts::Source::Connection,
        "The identity chosen for this server isn't on this computer.",
    );
}
