//! People: their menus, volume and groups, friends and blocked ones, and pokes.

use std::time::{Duration, Instant};

use super::super::settings::Fold;
use super::account::monster_leaderboard;
use super::cans::monster_unboxed;
use super::chat::chat_talk;
use super::connected::connected;
use super::evening::evening_watching;
use super::servers::four_servers;
use super::settings_pages::{settings_at, settings_sounds, unfold};
use super::tree::channel_tree_large;
use crate::{App, SettingsPage, chat, client, settings};

scenes! {
    member_menu, member_menu_auto_join, member_menu_restricted, member_menu_friend,
    member_menu_blocked, contacts_tree, contacts_tree_hackerman, contacts_chat, settings_extras,
    settings_extras_share_failed, settings_extras_new, settings_extras_search, connected_no_extras,
    settings_contacts, settings_contacts_nobody, settings_contacts_hackerman,
    settings_contacts_many, settings_contacts_removing, settings_contacts_import,
    settings_contacts_import_many, settings_contacts_sounds, member_menu_manage,
    member_menu_changed, member_menu_self, member_menu_self_away, member_menu_join,
    member_menu_elsewhere, member_menu_elsewhere_denied, member_menu_several, member_stats,
    member_stats_loading, member_stats_flexspeak, member_stats_refused, member_stats_failed,
    member_stats_away, member_groups, member_groups_selection, member_groups_refused,
    member_channel_group, member_groups_guest, member_groups_hidden, member_kick,
    member_kick_several, member_ban, member_ban_forever, servers_menu, member_volume, member_muted,
    member_selection, member_move_large, member_drag, poke, poke_several, poked, poked_twice,
    poked_bbcode, poked_watching, poked_reply, poked_many, poked_left, poked_left_writing,
    poked_settings, away,
}

pub fn member_menu(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
}

/// The person is picked to have their streams joined by themselves.
pub fn member_menu_auto_join(s: &mut App) {
    member_menu(s);
    s.auto_watch.insert("uid-2".into());
}

pub fn mark(s: &mut App, uid: &str, name: &str, standing: crate::contacts::Standing) {
    s.contacts.on = true;
    s.contacts.people.insert(
        uid.into(),
        crate::contacts::Contact {
            standing,
            name: name.into(),
        },
    );
    if standing == crate::contacts::Standing::Blocked {
        s.user_audio.entry(uid.into()).or_default().muted = true;
    }
}

/// Mara is a friend and Theo is blocked, which mutes him.
pub fn contacts_tree(s: &mut App) {
    use crate::contacts::Standing;
    connected(s);
    mark(s, "uid-2", "Mara", Standing::Friend);
    mark(s, "uid-3", "Theo", Standing::Blocked);
}

/// Their names in the chat are in the same colours.
pub fn contacts_chat(s: &mut App) {
    contacts_tree(s);
    chat_talk(s);
}

/// In a theme whose own red is a green.
pub fn contacts_tree_hackerman(s: &mut App) {
    contacts_tree(s);
    hackerman(s);
}

pub fn settings_contacts_hackerman(s: &mut App) {
    settings_contacts(s);
    hackerman(s);
}

fn hackerman(s: &mut App) {
    let theme = s.theme_library.find("omarchy-hackerman");
    s.omarchy = theme
        .and_then(|t| t.dark)
        .map(|colors| crate::omarchy::Current {
            name: "Hackerman".into(),
            dark: true,
            colors,
        });
}

pub fn member_menu_friend(s: &mut App) {
    contacts_tree(s);
    s.ui.member_menu = Some((2, rune::PointerPress { x: 150.0, y: 200.0 }));
}

pub fn member_menu_blocked(s: &mut App) {
    contacts_tree(s);
    s.ui.member_menu = Some((3, rune::PointerPress { x: 150.0, y: 220.0 }));
}

/// Settings › Extras of somebody who uses everything and is on LiveYourLife's server.
pub fn settings_extras(s: &mut App) {
    monster_leaderboard(s);
    s.contacts.on = true;
    s.servers.push(settings::Server::new("ts.lyl.gg"));
    s.open_settings(SettingsPage::Extras);
}

/// The switch for sharing went back, as the server didn't take it.
pub fn settings_extras_share_failed(s: &mut App) {
    settings_extras(s);
    s.monster.hiding_problem =
        Some("Can't reach the Flexspeak server. Check your connection.".into());
}

/// The same page as somebody new finds it.
pub fn settings_extras_new(s: &mut App) {
    settings_at(s, SettingsPage::Extras);
    s.extras = Default::default();
}

/// An extra that is off is found where its switch is.
pub fn settings_extras_search(s: &mut App) {
    settings_extras_new(s);
    s.settings_query = "whisper".into();
}

/// A server as somebody without extras sees it: a card opened by somebody else is a line like
/// any other, and no row lights up.
pub fn connected_no_extras(s: &mut App) {
    monster_unboxed(s);
    s.extras = Default::default();
    s.server_mut().unboxed.clear();
}

pub fn settings_contacts_nobody(s: &mut App) {
    settings_at(s, SettingsPage::Friends);
    s.contacts.on = true;
    s.identities.teamspeak = vec!["TS3Client/settings.db".into()];
}

pub fn settings_contacts(s: &mut App) {
    use crate::contacts::Standing;
    settings_contacts_nobody(s);
    mark(s, "uid-2", "Mara", Standing::Friend);
    mark(s, "uid-3", "Theo", Standing::Blocked);
    mark(s, "uid-4", "Ines", Standing::Blocked);
    s.user_audio.remove("uid-4");
    s.contacts_note = Some(Ok("1 friend and 2 blocked people added.".into()));
}

pub fn settings_contacts_many(s: &mut App) {
    settings_contacts(s);
    s.contacts_note = None;
    for n in 0..20 {
        mark(
            s,
            &format!("uid-more-{n}"),
            &format!("Squad member {}", n + 1),
            crate::contacts::Standing::Friend,
        );
    }
}

/// The long list opened, with one person's X pressed once: the second press removes them.
pub fn settings_contacts_removing(s: &mut App) {
    settings_contacts_many(s);
    unfold(s, Fold::Contacts(crate::contacts::Standing::Friend));
    let _ = s.update(crate::Message::Contacts(crate::contacts_app::Msg::Forget(
        "uid-2".into(),
    )));
}

pub fn settings_contacts_import(s: &mut App) {
    use crate::contacts::{Found, Import, Standing};
    settings_contacts_nobody(s);
    let found = |name: &str, standing| Found {
        uids: [name.to_owned()].into(),
        name: name.into(),
        standing,
        muted: standing == Standing::Blocked,
    };
    s.contacts.people.insert(
        "Raid Leader".into(),
        crate::contacts::Contact {
            standing: Standing::Friend,
            name: "Raid Leader".into(),
        },
    );
    let found = vec![
        found("Mara", Standing::Friend),
        found("Low Cortisol | Idle", Standing::Friend),
        found("Theo", Standing::Blocked),
        found("Raid Leader", Standing::Blocked),
    ];
    s.contacts_import = Some(Import::new(found, &s.contacts));
}

/// More people than the window has room for: the list scrolls, its buttons stay.
pub fn settings_contacts_import_many(s: &mut App) {
    use crate::contacts::{Candidate, Found, Standing};
    settings_contacts_import(s);
    let import = s.contacts_import.as_mut().unwrap();
    import.found.extend((1..=40).map(|n| Candidate {
        found: Found {
            uids: [format!("squad-{n}")].into(),
            name: format!("Squad member {n}"),
            standing: Standing::Friend,
            muted: false,
        },
        picked: true,
        here: None,
    }));
}

/// The sounds they come and go with, listed only while they are marked.
pub fn settings_contacts_sounds(s: &mut App) {
    settings_sounds(s);
    s.contacts.on = true;
    unfold(s, Fold::Events);
    unfold(s, Fold::Sounds(crate::sounds::Group::Contacts));
}

pub fn member_menu_restricted(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((3, rune::PointerPress { x: 150.0, y: 220.0 }));
}

/// What the people who run a server do with someone, a step away from the menu itself.
pub fn member_menu_manage(s: &mut App) {
    member_menu(s);
    s.ui.manage_menu = true;
}

/// Someone muted, at a volume of their own and always watched: the menu says so.
pub fn member_menu_changed(s: &mut App) {
    member_menu_auto_join(s);
    s.user_audio.insert(
        "uid-2".into(),
        settings::UserAudio {
            volume_percent: 65,
            muted: true,
            ..settings::UserAudio::default()
        },
    );
}

/// The menu on your own name.
pub fn member_menu_self(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((1, rune::PointerPress { x: 150.0, y: 90.0 }));
}

/// While you are away: it brings you back.
pub fn member_menu_self_away(s: &mut App) {
    member_menu_self(s);
    go_away(s, 1, "back at 8");
    s.server_mut().away = Some("back at 8".into());
}

/// Has someone be away, with a message or none.
pub fn go_away(s: &mut App, id: u16, message: &str) {
    let channels = s.server_mut().state.channels.iter_mut();
    for member in channels.flat_map(|channel| &mut channel.members) {
        if member.id == id {
            member.away = Some(client::Typed(message.into()));
        }
    }
}

/// Where you can go yourself: a channel you can't join is greyed out.
pub fn member_menu_join(s: &mut App) {
    member_menu_self(s);
    s.ui.move_menu = true;
}

/// Someone in another channel: one press brings them into yours.
pub fn member_menu_elsewhere(s: &mut App) {
    connected(s);
    s.ui.member_menu = Some((4, rune::PointerPress { x: 150.0, y: 240.0 }));
}

/// The same where the server has said that you may neither poke nor move them.
pub fn member_menu_elsewhere_denied(s: &mut App) {
    member_menu_elsewhere(s);
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            (member.can_poke, member.can_move) = (Some(false), Some(false));
        }
    }
}

/// The menu on several people at once.
pub fn member_menu_several(s: &mut App) {
    connected(s);
    s.server_mut().selected_members = [2, 4].into();
    s.ui.member_menu = Some((4, rune::PointerPress { x: 150.0, y: 240.0 }));
}

/// The member menu switched to its Stats page, with what the server said about them.
pub fn member_stats(s: &mut App) {
    member_stats_loading(s);
    let now = crate::clock::timestamp();
    s.server_mut().member_stats.insert(
        2,
        (
            Instant::now(),
            client::MemberStats {
                online: Some(Duration::from_secs(2 * 3600 + 14 * 60)),
                idle: Some(Duration::from_secs(12 * 60)),
                first_seen: Some(1_710_403_200),
                last_connected: Some(now - (2 * 3600 + 14 * 60)),
                connections: Some(1284),
                version: Some("6.0.0-beta3".into()),
                platform: Some("Windows".into()),
                country: Some("de".into()),
                month_down: Some(5_153_960_755),
                month_up: Some(1_288_490_188),
                complete: true,
                unanswered: false,
            },
        ),
    );
}

/// The Stats page for someone on Flexspeak, whose build came from their metadata.
pub fn member_stats_flexspeak(s: &mut App) {
    member_stats(s);
    if let Some((_, stats)) = s.server_mut().member_stats.get_mut(&2) {
        stats.version = Some("Flexspeak build 412".into());
    }
}

/// The Stats page on a server that keeps it all to itself.
pub fn member_stats_refused(s: &mut App) {
    member_stats_loading(s);
    let stats = client::MemberStats {
        complete: true,
        ..Default::default()
    };
    s.server_mut()
        .member_stats
        .insert(2, (Instant::now(), stats));
}

/// The Stats page where no answer came, which says nothing about the server.
pub fn member_stats_failed(s: &mut App) {
    member_stats_refused(s);
    if let Some((_, stats)) = s.server_mut().member_stats.get_mut(&2) {
        stats.unanswered = true;
    }
}

/// The Stats page of someone away, whose message takes more than a line.
pub fn member_stats_away(s: &mut App) {
    member_stats(s);
    go_away(
        s,
        2,
        "Dinner, then the gym. Poke me if the raid starts early",
    );
}

/// The Stats page before the server has answered.
pub fn member_stats_loading(s: &mut App) {
    member_menu(s);
    s.ui.member_stats = true;
}

fn with_groups(s: &mut App) {
    let group = |id: u64, name: &str| client::Group {
        id,
        name: name.into(),
        default: id == 12,
        ..Default::default()
    };
    s.server_mut().state.server_groups = vec![
        group(12, "Guest"),
        group(6, "Server Admin"),
        group(7, "Moderator"),
        group(8, "Member"),
        group(9, "Streamer"),
        group(10, "Trusted"),
    ];
    s.server_mut().state.channel_groups = vec![
        group(5, "Channel Admin"),
        group(6, "Operator"),
        group(7, "Guest"),
    ];
}

/// People of the server on screen, as a dialog about them keeps them.
pub fn people(s: &App, ids: &[u16]) -> Vec<crate::Person> {
    let members = ids.iter().filter_map(|id| s.find_member(*id));
    members.map(crate::Person::of).collect()
}

/// The dialog with these people's groups.
pub fn groups(s: &mut App, ids: &[u16]) {
    connected(s);
    with_groups(s);
    let _ = s.update(crate::Message::OpenGroups(ids.to_vec()));
}

pub fn member_groups(s: &mut App) {
    groups(s, &[2]);
    let _ = s.update(crate::Message::ToggleServerGroup(7));
    let _ = s.update(crate::Message::ToggleServerGroup(10));
}

/// Someone with only the server's default group, which can't be changed.
pub fn member_groups_guest(s: &mut App) {
    groups(s, &[3]);
}

pub fn member_channel_group(s: &mut App) {
    groups(s, &[2]);
    let _ = s.update(crate::Message::GroupsTab(super::super::GroupsTab::Channel));
    let _ = s.update(crate::Message::PickChannelGroup(6));
}

/// On a server that keeps its groups to itself.
pub fn member_groups_hidden(s: &mut App) {
    connected(s);
    let _ = s.update(crate::Message::OpenGroups(vec![2]));
    s.server_mut().groups_hidden = true;
}

pub fn member_groups_selection(s: &mut App) {
    groups(s, &[2, 4]);
}

/// The server said no, which is told in the dialog.
pub fn member_groups_refused(s: &mut App) {
    member_groups(s);
    let id = s.active.expect("a server");
    let _ = s.update(crate::Message::Backend(
        id,
        client::Event::Warning {
            source: crate::alerts::Source::Groups,
            detail: "You don't have permission to change these groups".into(),
        },
    ));
}

fn moderation_draft(s: &mut App, action: client::Moderation, reason: &str) {
    connected(s);
    let people = people(s, &[2]);
    s.server_mut().moderation = Some(crate::ModerationDraft {
        people,
        action,
        reason: reason.into(),
    });
    s.sync_fields();
}

pub fn member_kick(s: &mut App) {
    moderation_draft(s, client::Moderation::KickServer, "Please read the rules");
}

/// Kicking several people at once names each of them.
pub fn member_kick_several(s: &mut App) {
    moderation_draft(s, client::Moderation::KickChannel, "");
    let people = people(s, &[2, 3, 4]);
    if let Some(draft) = &mut s.server_mut().moderation {
        draft.people = people;
    }
}

pub fn member_ban(s: &mut App) {
    moderation_draft(s, client::Moderation::Ban(Some(604_800)), "Repeated spam");
}

pub fn member_ban_forever(s: &mut App) {
    moderation_draft(s, client::Moderation::Ban(None), "Repeated spam");
}

pub fn member_selection(s: &mut App) {
    connected(s);
    s.server_mut().selected_members = [2, 4].into();
    s.ui.member_menu = Some((4, rune::PointerPress { x: 150.0, y: 240.0 }));
    s.ui.move_menu = true;
}

/// Moving someone on a server of a hundred channels: they stand under the labels of its tree.
pub fn member_move_large(s: &mut App) {
    channel_tree_large(s);
    let everyone = s.server_mut().state.channels.iter_mut();
    let mut everyone = everyone.flat_map(|channel| &mut channel.members);
    let mara = everyone.find(|member| member.name == "Mara").expect("Mara");
    mara.can_move = None;
    let id = mara.id;
    s.ui.member_menu = Some((id, rune::PointerPress { x: 150.0, y: 250.0 }));
    s.ui.move_menu = true;
}

pub fn member_volume(s: &mut App) {
    connected(s);
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 65,
            ..settings::UserAudio::default()
        },
    );
    s.ui.user_volume = Some(super::super::UserVolumeTarget {
        uid: "uid-3".into(),
        name: "Theo".into(),
    });
}

pub fn member_muted(s: &mut App) {
    connected(s);
    s.user_audio.insert(
        "uid-2".into(),
        settings::UserAudio {
            muted: true,
            ..settings::UserAudio::default()
        },
    );
}

/// Right-clicked a server in the rail.
pub fn servers_menu(s: &mut App) {
    let [_, raid, _] = four_servers(s);
    s.ui.rail_menu = Some((raid, rune::PointerPress { x: 60.0, y: 180.0 }));
}

pub fn member_drag(s: &mut App) {
    connected(s);
    s.server_mut().selected_members = [2, 4].into();
    s.ui.drag = Some(super::super::MemberDrag {
        ids: vec![2, 4],
        at: (150.0, 250.0),
        target: Some(4),
    });
}

pub fn poke(s: &mut App) {
    connected(s);
    let people = people(s, &[2]);
    s.server_mut().poke = Some(crate::PokeDraft {
        people,
        message: "Raid starts in 5".into(),
    });
    s.sync_fields();
}

/// Poking everybody picked: the title says whom.
pub fn poke_several(s: &mut App) {
    poke(s);
    let people = people(s, &[2, 3, 4]);
    if let Some(draft) = &mut s.server_mut().poke {
        draft.people = people;
    }
}

pub fn poked(s: &mut App) {
    connected(s);
    s.server_mut().pokes.push(crate::pokes::Poke {
        from: "Theo".into(),
        key: "uid-3".into(),
        message: "Can you hear me?".into(),
    });
}

/// Poked again before the first is answered.
pub fn poked_twice(s: &mut App) {
    poked(s);
    s.server_mut().pokes.push(crate::pokes::Poke {
        from: "Mara".into(),
        key: "uid-2".into(),
        message: String::new(),
    });
}

/// Pokes from several people while you watch a stream: Mara's share a card.
pub fn poked_watching(s: &mut App) {
    evening_watching(s);
    for (from, key, message) in [
        ("Mara", "uid-2", "Can you hear me?"),
        (
            "Mara",
            "uid-2",
            "Raid starts in 5, we still need a healer. Are you coming?",
        ),
        ("Ines", "uid-4", ""),
    ] {
        s.server_mut().pokes.push(crate::pokes::Poke {
            from: from.into(),
            key: key.into(),
            message: message.into(),
        });
    }
}

/// Writing back to the second of them.
pub fn poked_reply(s: &mut App) {
    poked_twice(s);
    let _ = s.update(crate::Message::PokeReplyTo("uid-2".into()));
    let _ = s.update(crate::Message::PokeReply("two minutes".into()));
    s.sync_fields();
}

/// More people than there is room for cards.
pub fn poked_many(s: &mut App) {
    poked_twice(s);
    for (from, key) in [("Ines", "uid-4"), ("Noor", "uid-5"), ("Jukebox", "uid-6")] {
        s.server_mut().pokes.push(crate::pokes::Poke {
            from: from.into(),
            key: key.into(),
            message: "Are you there?".into(),
        });
    }
}

/// Whoever poked you has left since, so there is nobody to answer.
pub fn poked_left(s: &mut App) {
    connected(s);
    s.server_mut().pokes.push(crate::pokes::Poke {
        from: "Kai".into(),
        key: "uid-77".into(),
        message: "Can you hear me?".into(),
    });
}

/// They left while you were writing back: your words are still there to copy.
pub fn poked_left_writing(s: &mut App) {
    poked_left(s);
    let _ = s.update(crate::Message::PokeReply("Yes, give me two minutes".into()));
    s.sync_fields();
}

/// A poke over Settings, in the bottom corner with the other notices.
pub fn poked_settings(s: &mut App) {
    poked(s);
    s.settings_page = Some(SettingsPage::Notifications);
}

/// A poke whose message has BBCode in it, kept as the chat shows it: its words, with the
/// address a link.
pub fn poked_bbcode(s: &mut App) {
    connected(s);
    s.server_mut().pokes.push(crate::pokes::Poke {
        from: "Theo".into(),
        key: "uid-3".into(),
        message: chat::plain(
            "[b]Raid[/b] starts now, the route is on [URL]https://raid.zirkumflex.io/tonight[/URL]",
        ),
    });
}

/// Going away, with the message the others get to see.
pub fn away(s: &mut App) {
    connected(s);
    s.server_mut().away_draft = Some("Dinner, back at 8".into());
    s.sync_fields();
}
