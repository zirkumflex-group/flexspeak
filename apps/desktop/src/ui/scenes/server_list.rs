//! Your list of servers: adding and editing one, its identity, and connecting from the list.

use std::time::{Duration, Instant};

use super::account::{identity_step, own_identity};
use super::connected::{add_session, home};
use super::settings_pages::{settings_at, settings_page};
use super::tree::channel_tree_large;
use crate::{App, SettingsPage, client, settings};

scenes! {
    settings_auto_connect, settings_default_channel, server_add, server_add_connect, server_edit,
    server_edit_connected, server_edit_remove, server_edit_identity, server_edit_identities,
    server_edit_nickname, settings_server_nickname, home_server_nickname, home_identities,
    home_many_servers, server_add_import, settings_identities, settings_identities_none,
    account_identities, account_identities_unlinking, home_connecting, server_edit_connecting,
    server_add_saved, home_no_servers, home_connecting_waiting, home_connecting_several,
    home_microphone_test,
}

/// Adding a server, from the home card's + or Settings.
pub fn settings_auto_connect(s: &mut App) {
    settings_page(s);
    // A capture must never really connect.
    s.auto_connect_checked = true;
    s.servers[0].auto_connect = true;
}

/// A saved server with a channel to join on connecting, named under its address.
pub fn settings_default_channel(s: &mut App) {
    settings_auto_connect(s);
    s.servers[0].default_channel = Some(settings::DefaultChannel {
        id: 3,
        name: "Raid night".into(),
    });
}

pub fn server_add(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::AddServer);
    let _ = s.update(crate::Message::ServerAddress("eu.voicehub.net".into()));
    let _ = s.update(crate::Message::ServerName("Voice Hub EU".into()));
    s.sync_fields();
}

/// Add Server from Home: saving connects too.
pub fn server_add_connect(s: &mut App) {
    home(s);
    let _ = s.update(crate::Message::AddServer);
    let _ = s.update(crate::Message::ServerAddress("eu.voicehub.net".into()));
    s.sync_fields();
}

pub fn server_edit(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::EditServer(1));
    s.sync_fields();
}

/// Edit Server for one you are on, with a name of your own over the one it has: how it looks here
/// can change, the rest waits until you leave.
pub fn server_edit_connected(s: &mut App) {
    channel_tree_large(s);
    s.servers = vec![
        settings::Server::new("ts.zirkumflex.io"),
        settings::Server {
            name: "Roleplay".into(),
            own_name: "LiveYourLife".into(),
            icon: "ab.png".into(),
            ..settings::Server::new("ts.lyl.gg")
        },
    ];
    let _ = s.update(crate::Message::EditServer(1));
    s.sync_fields();
}

/// Three identities brought over from TeamSpeak, the first server connecting with one of them.
pub fn identities(s: &mut App) {
    let kept = |id: &str, name: &str, uid: &str, level| crate::identities::Kept {
        id: id.repeat(40),
        name: name.into(),
        uid: uid.into(),
        level,
    };
    s.identities.teamspeak = vec!["settings.db".into()];
    s.identities.kept = vec![
        kept("a", "Default", "q0Fz7mGQyV1oBk2sW8xTnLrHd4E=", 29),
        kept("b", "Raid Night", "Zt3pXc9LhUuK5wSaRj0vMyNbQe8=", 24),
        kept("c", "Work", "8mVdYqT1gJkCfPz6oXrIw2LsHbA=", 21),
    ];
    s.servers[0].identity = "a".repeat(40);
}

/// Edit Server with identities to choose from, one of them chosen.
pub fn server_edit_identity(s: &mut App) {
    settings_page(s);
    identities(s);
    let _ = s.update(crate::Message::EditServer(0));
    s.sync_fields();
}

/// Edit Server for one where you go by another name than usual.
pub fn server_edit_nickname(s: &mut App) {
    server_edit_identity(s);
    let _ = s.update(crate::Message::ServerNickname("Jan Petersen".into()));
    s.sync_fields();
}

/// The saved servers in Settings, one with a nickname and an identity of its own.
pub fn settings_server_nickname(s: &mut App) {
    settings_page(s);
    identities(s);
    s.servers[0].nickname = "Jan Petersen".into();
}

/// The same server on the home screen, whose heading says who you are on the others.
pub fn home_server_nickname(s: &mut App) {
    home(s);
    s.servers[1].nickname = "Jan Petersen".into();
}

/// Servers that know you by identities from TeamSpeak, one at an address too long for its row.
pub fn home_identities(s: &mut App) {
    home(s);
    identities(s);
    s.servers[1].identity = "b".repeat(40);
    s.servers[1].address = "a-rather-long-host-name.community.example.org:9988".into();
}

/// The start page before there is a server, on a computer with a TeamSpeak.
pub fn home_no_servers(s: &mut App) {
    home(s);
    s.servers.clear();
    s.identities.teamspeak = vec!["settings.db".into()];
}

/// Edit Server for one that is still being connected to.
pub fn server_edit_connecting(s: &mut App) {
    home_connecting(s);
    identities(s);
    let _ = s.update(crate::Message::EditServer(1));
    s.sync_fields();
}

/// Add Server from Home, with a nickname for a server that is in the list already.
pub fn server_add_saved(s: &mut App) {
    home(s);
    let _ = s.update(crate::Message::AddServer);
    let address = s.servers[1].address.clone();
    let _ = s.update(crate::Message::ServerAddress(address));
    if let Some(editor) = &mut s.server_editor {
        editor.more = true;
    }
    let _ = s.update(crate::Message::ServerNickname("Jan Petersen".into()));
    let _ = s.update(crate::Message::SubmitServer);
    s.sync_fields();
}

/// More saved servers than the window has room for.
pub fn home_many_servers(s: &mut App) {
    home(s);
    for (index, name) in [
        "Weekend Racing",
        "Night Raiders",
        "Chess and Tea",
        "Old Friends",
        "Milsim North",
        "Radio Club",
        "Sunday League",
        "Test Server",
        "Board Games",
        "Harbour",
        "Lantern",
    ]
    .into_iter()
    .enumerate()
    {
        s.servers.push(crate::settings::Server {
            name: name.into(),
            address: format!("server{index}.example.org"),
            ..s.servers[0].clone()
        });
    }
}

/// Edit Server with its list of identities open.
pub fn server_edit_identities(s: &mut App) {
    server_edit_identity(s);
    s.ui.open = Some("server-identity");
}

/// Add Server on a computer that has TeamSpeak, before anything was imported.
pub fn server_add_import(s: &mut App) {
    settings_page(s);
    s.identities.teamspeak = vec!["settings.db".into()];
    let _ = s.update(crate::Message::AddServer);
    s.sync_fields();
}

/// Settings > Profile right after importing.
pub fn settings_identities(s: &mut App) {
    settings_at(s, SettingsPage::Profile);
    identities(s);
    s.identities.note = Some(Ok("3 identities added.".into()));
}

/// An import that found nothing.
pub fn settings_identities_none(s: &mut App) {
    settings_at(s, SettingsPage::Profile);
    s.identities.teamspeak = vec!["settings.db".into()];
    s.identities.note = Some(Err("TeamSpeak has no identity on this computer.".into()));
}

/// Identities opened from the account: one linked at sign-in, the rest brought over since.
pub fn account_identities(s: &mut App) {
    identity_step(s, true);
    let brought = |name: &str, uid: &str| crate::monster::FoundIdentity {
        source: crate::monster::TEAMSPEAK_SOURCE,
        name: name.into(),
        uid: uid.into(),
        linked: false,
        here: true,
    };
    s.monster.gate = Some(crate::monster::Gate::Identity(vec![
        own_identity(true),
        brought("Default", "q0Fz7mGQyV1oBk2sW8xTnLrHd4E="),
        brought("Raid Night", "Zt3pXc9LhUuK5wSaRj0vMyNbQe8="),
        crate::monster::FoundIdentity {
            linked: true,
            here: false,
            ..brought("", "u7Hd2kPaVx9sTgLmEw3qRzYfBc0=")
        },
    ]));
    s.monster.identities_asked = true;
}

/// Unlink pressed on the linked one, and the server not heard from yet.
pub fn account_identities_unlinking(s: &mut App) {
    account_identities(s);
    let _ = s.update(crate::Message::Monster(crate::monster::Action::Unlink(0)));
}

/// Remove pressed once in Edit Server: the second press removes the server.
pub fn server_edit_remove(s: &mut App) {
    server_edit(s);
    let _ = s.update(crate::Message::RemoveServer);
}

/// Connecting to the second server: its row says so in the address's place.
pub fn home_connecting(s: &mut App) {
    home(s);
    let id = add_session(s, "Friday Squad", "voice.friday.gg:9988");
    s.activate(Some(id));
    s.server_mut().status = "Connecting…".into();
}

/// Signed in before the internet was up: the server set to connect at sign-in keeps trying.
pub fn home_connecting_waiting(s: &mut App) {
    home_connecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::Lookup,
        next_try: Instant::now() + Duration::from_millis(4_500),
    });
}

/// Two of them at sign-in: each row says how its own server is doing, with its own way to try at
/// once and to cancel.
pub fn home_connecting_several(s: &mut App) {
    home_connecting_waiting(s);
    let id = add_session(s, "Zirkumflex", "ts.zirkumflex.io");
    let session = s.session_mut(id).expect("just added");
    session.outage = Some(crate::Outage {
        cause: client::Cause::ServerStopped,
        next_try: Instant::now(),
    });
}

/// The microphone test runs beside no server: Home says so under its list.
pub fn home_microphone_test(s: &mut App) {
    home(s);
    let id = add_session(s, "", "");
    s.activate(Some(id));
    s.loopback = true;
    let session = s.server_mut();
    session.connected = true;
    session.status = "Microphone test · only you hear this".into();
}
