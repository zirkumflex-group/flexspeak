//! Other people: their volume, friends and blocked people, kicks, groups, and picking several.

use super::*;

#[test]
fn each_person_has_their_own_volume_and_mute_for_you_alone() {
    let (mut app, _commands) = session_fixture();
    let other = app
        .server()
        .state
        .current_members()
        .iter()
        .find(|member| !member.is_self)
        .unwrap()
        .clone();
    let person = |app: &App| {
        app.listening
            .people
            .lock()
            .unwrap()
            .get(&other.uid)
            .copied()
    };
    let gain = |app: &App| person(app).map(|person| person.gain());
    assert_eq!(gain(&app), None, "full volume by default");

    let _ = app.update(Message::OpenUserVolume(other.id));
    let _ = app.update(Message::UserVolume(40));
    assert_eq!(gain(&app), Some(0.4));
    let _ = app.update(Message::CloseUserVolume);
    assert!(app.ui.user_volume.is_none());

    let _ = app.update(Message::ToggleUserMute(other.id));
    assert_eq!(gain(&app), Some(0.0));
    assert_eq!(
        app.user_audio(&other.uid).volume_percent,
        40,
        "kept while muted"
    );
    let _ = app.update(Message::ToggleUserMute(other.id));
    assert_eq!(gain(&app), Some(0.4));

    let _ = app.update(Message::OpenUserVolume(other.id));
    let _ = app.update(Message::UserVolume(100));
    assert_eq!(gain(&app), None, "back to normal is forgotten");
    assert!(app.edited_settings().user_audio.is_empty());

    // Leaving one person out of evening out, which itself starts off.
    assert!(!app.listening.even_out.load(Ordering::Relaxed));
    let _ = app.update(Message::EvenOutVoices(true));
    assert!(app.listening.even_out.load(Ordering::Relaxed));
    assert!(app.edited_settings().even_out_voices);
    assert!(
        !app.edited_settings().even_out_streams,
        "streams are their own switch"
    );
    let _ = app.update(Message::OpenUserVolume(other.id));
    let _ = app.update(Message::UserEvenOut(false));
    assert_eq!(person(&app).map(|person| person.even_out), Some(false));
    assert_eq!(gain(&app), Some(1.0));
    let _ = app.update(Message::UserEvenOut(true));
    assert_eq!(person(&app), None);
}

#[test]
fn friends_and_blocked_people_come_and_go_with_their_own_sounds() {
    use client::{Activity, ActivityKind};
    use contacts::Standing;
    use sounds::Sound;
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    for (uid, standing) in [("a", Standing::Friend), ("b", Standing::Blocked)] {
        app.contacts.people.insert(
            uid.into(),
            contacts::Contact {
                standing,
                name: String::new(),
            },
        );
    }
    let came = |uid: &str, kind| Activity {
        kind,
        name: "Someone".into(),
        uid: uid.into(),
        by: client::By::default(),
        channel: "Lobby".into(),
        is_self: false,
        entered_yours: true,
        left_yours: false,
    };
    let play = |app: &mut App| {
        app.played_sounds.clear();
        let list = vec![
            came("a", ActivityKind::Switched),
            came("b", ActivityKind::Connected),
            came("c", ActivityKind::Switched),
        ];
        let _ = app.update(Message::Backend(id, client::Event::Activity(list)));
        app.played_sounds.clone()
    };
    assert_eq!(
        play(&mut app),
        [
            Sound::PersonJoinedChannel,
            Sound::PersonConnected,
            Sound::PersonJoinedChannel
        ],
        "marks are off"
    );
    let _ = app.update(Message::Contacts(contacts_app::Msg::On(true)));
    assert_eq!(
        play(&mut app),
        [
            Sound::FriendJoinedChannel,
            Sound::BlockedJoinedChannel,
            Sound::PersonJoinedChannel
        ]
    );
    // Each has a switch of its own.
    app.sounds.set_sound(Sound::BlockedJoinedChannel, false);
    assert_eq!(
        play(&mut app),
        [Sound::FriendJoinedChannel, Sound::PersonJoinedChannel]
    );
}

#[test]
fn blocking_mutes_and_the_mute_can_be_taken_back_by_itself() {
    use contacts::Standing::{Blocked, Friend};
    use contacts_app::Msg;
    let (mut app, _commands) = moderation_app();
    let (saver, root) = saved_app("contacts-block");
    app.settings_path = saver.settings_path.clone();
    app.saved = saver.saved.clone();
    for member in &mut app.server_mut().state.channels[0].members {
        member.uid = format!("uid-{}", member.id);
    }
    let mark = |app: &mut App, id, standing| {
        let _ = app.update(Message::Contacts(Msg::Mark(id, standing)));
    };
    let _ = app.update(Message::Contacts(Msg::On(true)));
    mark(&mut app, 2, Some(Blocked));
    assert_eq!(app.contacts.standing("uid-2"), Some(Blocked));
    assert_eq!(app.contacts.people["uid-2"].name, "Person 2");
    assert!(app.user_audio("uid-2").muted);
    assert_eq!(
        app.listening.people.lock().unwrap()["uid-2"].gain(),
        0.0,
        "the voice threads know at once"
    );
    let saved = app.saved.clone().unwrap();
    assert!(saved.user_audio["uid-2"].muted);
    assert_eq!(saved.contacts, app.contacts);

    // Unmuted by hand they are still blocked, and stay unmuted.
    let _ = app.update(Message::ToggleUserMute(2));
    assert_eq!(app.contacts.standing("uid-2"), Some(Blocked));
    mark(&mut app, 2, Some(Blocked));
    assert!(!app.user_audio("uid-2").muted);

    // Unblocking unmutes, whether it leaves them unmarked or makes them a friend.
    mark(&mut app, 3, Some(Blocked));
    mark(&mut app, 3, Some(Friend));
    assert_eq!(app.contacts.standing("uid-3"), Some(Friend));
    assert!(!app.user_audio("uid-3").muted);
    mark(&mut app, 3, Some(Blocked));
    // From the list in Settings only a second press does it, and going elsewhere takes back the
    // first.
    let forget = |app: &mut App, uid: &str| {
        let _ = app.update(Message::Contacts(Msg::Forget(uid.into())));
    };
    forget(&mut app, "uid-3");
    app.open_settings(SettingsPage::Friends);
    forget(&mut app, "uid-3");
    forget(&mut app, "uid-2");
    forget(&mut app, "uid-3");
    assert_eq!(app.contacts.standing("uid-3"), Some(Blocked));
    assert!(app.user_audio("uid-3").muted);
    // The second half of a double-click is no answer either.
    forget(&mut app, "uid-3");
    assert_eq!(app.contacts.standing("uid-3"), Some(Blocked));
    app.contacts_removing = Some(("uid-3".into(), crate::armed::Armed::asked()));
    forget(&mut app, "uid-3");
    assert_eq!(app.contacts.standing("uid-3"), None);
    assert!(app.contacts_removing.is_none());
    assert!(app.user_audio.is_empty());

    // A friend you muted stays muted when they stop being one.
    mark(&mut app, 3, Some(Friend));
    let _ = app.update(Message::ToggleUserMute(3));
    mark(&mut app, 3, None);
    assert!(app.user_audio("uid-3").muted);

    // You can't mark yourself.
    mark(&mut app, 1, Some(Friend));
    assert_eq!(app.contacts.standing("uid-1"), None);
    // Off, the marks are kept.
    let _ = app.update(Message::Contacts(Msg::On(false)));
    assert_eq!(app.contacts.standing("uid-2"), None);
    let saved = app.saved.as_ref().unwrap();
    assert!(saved.contacts.people.contains_key("uid-2"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn teamspeak_contacts_are_picked_from_and_turn_marks_on() {
    use contacts::{Found, Standing};
    use contacts_app::Msg;
    let (mut app, root) = saved_app("contacts-import");
    let person = |name: &str, standing, muted| Found {
        uids: [format!("uid-{name}")].into(),
        name: name.into(),
        standing,
        muted,
    };
    let found = vec![
        person("Mara", Standing::Friend, false),
        person("Theo", Standing::Blocked, true),
        person("Ines", Standing::Blocked, false),
        person("Jan", Standing::Friend, false),
    ];
    let read = |app: &mut App, found: &[Found]| {
        let _ = app.update(Message::Contacts(Msg::Found(Ok(found.to_vec()))));
    };
    read(&mut app, &found);
    assert_eq!(app.contacts_import.as_ref().unwrap().picked(), 4);
    assert!(!app.contacts.on, "nothing changes until it is confirmed");
    let _ = app.update(Message::Contacts(Msg::Cancel));
    assert!(app.contacts_import.is_none() && app.contacts.people.is_empty());

    read(&mut app, &found);
    for (all, picked) in [(false, 0), (true, 4)] {
        let _ = app.update(Message::Contacts(Msg::PickAll(all)));
        assert_eq!(app.contacts_import.as_ref().unwrap().picked(), picked);
    }
    let _ = app.update(Message::Contacts(Msg::Pick(3, false)));
    let _ = app.update(Message::Contacts(Msg::Confirm));
    assert!(app.contacts.on);
    assert_eq!(app.contacts.people.len(), 3);
    assert!(app.user_audio("uid-Theo").muted);
    assert!(!app.user_audio("uid-Ines").muted, "unmuted in TeamSpeak");
    assert_eq!(
        app.contacts_note,
        Some(Ok("1 friend and 2 blocked people added.".into()))
    );
    assert_eq!(app.saved.as_ref().unwrap().contacts, app.contacts);

    // Again there is nothing to pick, but marks turned off come back on.
    let _ = app.update(Message::Contacts(Msg::On(false)));
    read(&mut app, &found[..3]);
    assert!(app.contacts_import.is_none() && app.contacts.on);
    read(&mut app, &[]);
    assert!(app.contacts_note.as_ref().unwrap().is_err());

    // In setup they come over with the rest.
    app.begin_setup();
    app.contacts = contacts::Settings::default();
    read(&mut app, &found);
    assert!(app.contacts_import.is_none() && app.contacts.on);
    assert_eq!(app.edited_settings().contacts.people.len(), 4);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_kick_waits_for_confirmation_and_skips_yourself() {
    let (mut app, mut commands) = moderation_app();
    let action = client::Moderation::KickServer;
    assert!(matches!(
        app.update(Message::OpenModeration(vec![1, 2, 3], action)),
        Task::Focus(ui::Field::ModerationReason)
    ));
    let people = &app.server().moderation.as_ref().unwrap().people;
    assert!(matches!(&people[..], [two, three] if two.id == 2 && three.id == 3));
    assert!(commands.try_recv().is_err(), "Opening sends nothing");
    let _ = app.update(Message::ModerationReason("x".repeat(100)));
    assert_eq!(app.server().moderation.as_ref().unwrap().reason.len(), 80);
    let _ = app.update(Message::ModerationReason("Spam".into()));
    let _ = app.update(Message::SubmitModeration);
    match commands.try_recv().unwrap() {
        client::Command::Moderate(ids, sent, reason) => {
            assert_eq!((ids, sent, reason.as_str()), (vec![2, 3], action, "Spam"));
        }
        other => panic!("Unexpected command: {other:?}"),
    }
}

#[test]
fn a_ban_length_only_changes_a_ban() {
    let (mut app, _commands) = moderation_app();
    let _ = app.update(Message::OpenModeration(
        vec![2],
        client::Moderation::KickChannel,
    ));
    let _ = app.update(Message::ModerationBan(None));
    assert_eq!(
        app.server().moderation.as_ref().unwrap().action,
        client::Moderation::KickChannel
    );
    let _ = app.update(Message::OpenModeration(
        vec![2],
        client::Moderation::Ban(Some(60)),
    ));
    let _ = app.update(Message::ModerationBan(None));
    assert_eq!(
        app.server().moderation.as_ref().unwrap().action,
        client::Moderation::Ban(None)
    );
}

fn sent_edit(commands: &mut mpsc::Receiver<client::Command>) -> client::GroupEdit {
    match commands.try_recv().unwrap() {
        client::Command::SetGroups(ids, edit) => {
            assert_eq!(ids, vec![2, 3]);
            edit
        }
        other => panic!("Unexpected command: {other:?}"),
    }
}

#[test]
fn each_group_tick_applies_to_everyone_right_away() {
    let (mut app, mut commands) = moderation_app();
    let _ = app.update(Message::OpenGroups(vec![2, 3]));
    assert!(commands.try_recv().is_ok(), "Asks for the missing lists");
    assert_eq!(app.server_group_mark(&[2, 3], 8), GroupMark::On);
    assert_eq!(app.server_group_mark(&[2, 3], 7), GroupMark::Mixed);
    assert_eq!(app.server_group_mark(&[2, 3], 9), GroupMark::Off);
    assert_eq!(app.shared_channel_group(&[2, 3]), None);

    let _ = app.update(Message::ToggleServerGroup(9));
    assert_eq!(sent_edit(&mut commands).add, vec![9]);
    let _ = app.update(Message::GroupsTab(ui::GroupsTab::Channel));
    assert_eq!(
        app.server().group_edit.as_ref().unwrap().wanted.len(),
        1,
        "Looking at the channel groups keeps your ticks"
    );
    let _ = app.update(Message::ToggleServerGroup(8));
    assert_eq!(sent_edit(&mut commands).remove, vec![8]);
    let _ = app.update(Message::ToggleServerGroup(7));
    assert_eq!(sent_edit(&mut commands).add, vec![7], "Mixed adds to all");
    let _ = app.update(Message::PickChannelGroup(6));
    assert_eq!(sent_edit(&mut commands).channel_group, Some(6));
    assert!(app.server().group_edit.is_some(), "The dialog stays open");
}

#[test]
fn a_group_waits_for_the_server_before_it_can_flip_back() {
    let (mut app, mut commands) = moderation_app();
    let _ = app.update(Message::OpenGroups(vec![2, 3]));
    let _ = commands.try_recv();
    let _ = app.update(Message::ToggleServerGroup(9));
    let _ = sent_edit(&mut commands);
    let _ = app.update(Message::ToggleServerGroup(9));
    assert!(commands.try_recv().is_err(), "Still waiting for the server");

    for member in &mut app.server_mut().state.channels[0].members {
        member.server_groups.push(9);
    }
    let _ = app.update(Message::ToggleServerGroup(9));
    assert_eq!(sent_edit(&mut commands).remove, vec![9]);
}

#[test]
fn a_refused_group_change_stops_showing_as_ticked() {
    let (mut app, mut commands) = moderation_app();
    let _ = app.update(Message::OpenGroups(vec![2, 3]));
    let _ = commands.try_recv();
    let _ = app.update(Message::ToggleServerGroup(9));
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(
        id,
        client::Event::Warning {
            source: Source::Groups,
            detail: "Denied".into(),
        },
    ));
    let draft = app.server().group_edit.as_ref().unwrap();
    assert!(draft.wanted.is_empty());
    assert_eq!(
        draft.problem.as_deref(),
        Some("Denied"),
        "said where you look"
    );
    assert!(app.alerts.visible().is_empty(), "and only there");
    let logged = app.alerts.history().next().expect("in the Error Log");
    assert_eq!(logged.detail, "Denied");
    let _ = app.update(Message::ToggleServerGroup(9));
    let draft = app.server().group_edit.as_ref().unwrap();
    assert_eq!(draft.problem, None, "the next one may go through");
    // Closed by the time the answer comes, a card says it.
    let _ = app.update(Message::CloseGroups);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Warning {
            source: Source::Groups,
            detail: "Denied".into(),
        },
    ));
    assert_eq!(app.alerts.visible().len(), 1);
}

/// Once the server has made a change, the tick is the group's own again.
#[test]
fn a_confirmed_group_follows_what_others_change() {
    let (mut app, mut commands) = moderation_app();
    let _ = app.update(Message::OpenGroups(vec![2, 3]));
    let _ = commands.try_recv();
    let _ = app.update(Message::ToggleServerGroup(9));
    let _ = app.update(Message::PickChannelGroup(6));
    let id = app.active.unwrap();
    let mut state = app.server().state.clone();
    let mut tell = |app: &mut App, change: &mut dyn FnMut(&mut client::Member)| {
        state.channels[0].members.iter_mut().for_each(change);
        let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
        let draft = app.server().group_edit.as_ref().unwrap();
        (draft.wanted.clone(), draft.channel_group)
    };
    let waiting = tell(&mut app, &mut |m| {
        if m.id == 2 {
            m.server_groups.push(9);
        }
    });
    assert_eq!(waiting, ([(9, true)].into(), Some(6)), "one of the two");
    let settled = tell(&mut app, &mut |m| {
        if m.id == 3 {
            m.server_groups.push(9);
        }
        m.channel_group = 6;
    });
    assert_eq!(settled, (BTreeMap::new(), None));
    // Somebody else takes it from both.
    let _ = tell(&mut app, &mut |m| {
        m.server_groups.retain(|group| *group != 9)
    });
    assert_eq!(app.server_group_mark(&[2, 3], 9), GroupMark::Off);
    while commands.try_recv().is_ok() {}
    let _ = app.update(Message::ToggleServerGroup(9));
    assert_eq!(
        sent_edit(&mut commands).add,
        vec![9],
        "it can be given again"
    );
}

#[test]
fn the_default_group_cant_be_given_or_taken() {
    let (mut app, mut commands) = moderation_app();
    app.server_mut().state.server_groups = vec![client::Group {
        id: 8,
        name: "Guest".into(),
        default: true,
        ..Default::default()
    }];
    let _ = app.update(Message::OpenGroups(vec![2, 3]));
    while commands.try_recv().is_ok() {}
    let _ = app.update(Message::ToggleServerGroup(8));
    assert!(commands.try_recv().is_err());
    assert!(app.server().group_edit.as_ref().unwrap().wanted.is_empty());
}

#[test]
fn someone_leaving_drops_them_from_open_dialogs() {
    let (mut app, _commands) = moderation_app();
    let _ = app.update(Message::OpenGroups(vec![2]));
    let _ = app.update(Message::OpenModeration(
        vec![2],
        client::Moderation::KickChannel,
    ));
    let id = app.active.unwrap();
    let mut state = app.server().state.clone();
    state.channels[0].members.retain(|member| member.id != 2);
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(app.server().moderation.is_none());
    assert!(app.server().group_edit.is_none());
}

/// Everything that can be open about people and channels, on the server on screen: a kick of
/// Mara (2) and Theo (3), a poke for Mara, her groups, her menu and that of Games (2).
fn open_about_people(app: &mut App) {
    let point = rune::PointerPress { x: 0.0, y: 0.0 };
    let _ = app.update(Message::SelectMember(3, Pick::Only));
    let kick = client::Moderation::KickServer;
    for message in [
        Message::OpenGroups(vec![2]),
        Message::OpenModeration(vec![2, 3], kick),
        Message::OpenPoke(2),
    ] {
        let _ = app.update(message);
    }
    app.ui.member_menu = Some((2, point));
    app.ui.member_stats = true;
    app.ui.channel_menu = Some((2, point));
    app.ui.drag = Some(ui::MemberDrag {
        ids: vec![2],
        at: (0.0, 0.0),
        target: None,
    });
    let session = app.server();
    assert!(session.poke.is_some() && session.moderation.is_some());
    assert!(session.group_edit.is_some() && !session.selected_members.is_empty());
}

fn nothing_about_people(session: &ServerSession) -> bool {
    session.poke.is_none()
        && session.moderation.is_none()
        && session.group_edit.is_none()
        && session.selected_members.is_empty()
}

#[test]
fn a_menu_closes_with_the_person_or_channel_it_is_about() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    open_about_people(&mut app);
    let mut state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    assert!(app.ui.member_menu.is_some() && app.ui.drag.is_some());
    // Mara leaves, and Theo stays with the kick he shared with her.
    state.channels[0].members.retain(|member| member.id != 2);
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    assert!(app.ui.member_menu.is_none() && !app.ui.member_stats && app.ui.drag.is_none());
    let session = app.server();
    assert!(session.poke.is_none() && session.group_edit.is_none());
    let people = &session.moderation.as_ref().expect("Theo's").people;
    assert!(matches!(&people[..], [theo] if theo.name == "Theo"));
    assert_eq!(session.selected_members, BTreeSet::from([3]));
    assert!(app.ui.channel_menu.is_some(), "Games is still there");
    state.channels.truncate(1);
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(app.ui.channel_menu.is_none());
}

#[test]
fn a_lost_connection_closes_what_was_open_about_people() {
    let (mut app, _commands) = session_fixture();
    let first = app.active.unwrap();
    open_about_people(&mut app);
    app.server_mut().groups_hidden = true;
    let lost = |id| Message::Backend(id, client::Event::Status("Reconnecting…".into()));
    // Another server on screen, with a menu of its own open.
    let (sender, _others) = mpsc::channel(16);
    let second = live(&mut app, sender);
    app.server_mut().connected = true;
    app.server_mut().state = app.session(first).unwrap().state.clone();
    open_about_people(&mut app);
    let _ = app.update(lost(first));
    let session = app.session(first).unwrap();
    assert!(nothing_about_people(session), "also in the background");
    assert!(!session.groups_hidden, "the next connection may show them");
    assert!(!nothing_about_people(app.server()) && app.ui.member_menu.is_some());
    let _ = app.update(lost(second));
    assert!(nothing_about_people(app.server()));
    assert!(app.ui.member_menu.is_none() && app.ui.channel_menu.is_none());
    assert!(app.ui.drag.is_none());
}

/// A server that restarts gives its client numbers out from the start again.
#[test]
fn a_dialog_never_reaches_whoever_got_the_number_since() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let kick = client::Moderation::KickServer;
    let _ = app.update(Message::OpenPoke(2));
    let _ = app.update(Message::OpenModeration(vec![2, 3], kick));
    app.server_mut().state.channels[0].members[1].uid = "uid-9".into();
    let _ = app.update(Message::SubmitPoke);
    assert!(commands.try_recv().is_err(), "2 isn't Mara any more");
    assert_eq!(
        app.alerts.current().map(|alert| alert.detail.as_str()),
        Some("They're no longer on the server.")
    );
    let _ = app.update(Message::SubmitModeration);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Moderate(ids, _, _)) if ids == [3]
    ));
    // The next tree says so by itself.
    let _ = app.update(Message::OpenModeration(vec![2], kick));
    let mut state = app.server().state.clone();
    state.channels[0].members[1].uid = "uid-10".into();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(app.server().moderation.is_none());
}

/// What you ask for one after the other is under way at once, so that one of them worked
/// says nothing about another.
#[test]
fn a_refusal_stays_on_its_card_when_something_else_works() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::MoveMembers(vec![2, 3], 2));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Move(ids, 2)) if ids == [2, 3]
    ));
    let refused = "Theo couldn't be moved: you don't have permission.";
    let _ = app.update(Message::Backend(
        id,
        client::Event::Warning {
            source: Source::Move,
            detail: refused.into(),
        },
    ));
    let _ = app.update(Message::Backend(id, client::Event::Done(Source::Move)));
    let card = app.alerts.current().expect("the refusal");
    assert_eq!((card.source, card.detail.as_str()), (Source::Move, refused));
    // Trying again sets it aside.
    let _ = app.update(Message::MoveMembers(vec![2], 2));
    assert!(app.alerts.current().is_none());
}

#[test]
fn several_people_are_poked_and_muted_together() {
    let (mut app, mut commands) = session_fixture();
    let _ = app.update(Message::PokePeople(vec![1, 2, 3]));
    let draft = app.server().poke.as_ref().unwrap();
    assert_eq!(draft.names(), "Mara and Theo", "and not yourself");
    let _ = app.update(Message::SubmitPoke);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Poke(ids, _)) if ids == [2, 3]
    ));
    let muted = |app: &App| ["uid-1", "uid-2", "uid-3"].map(|uid| app.user_audio(uid).muted);
    let _ = app.update(Message::ToggleUserMute(3));
    let _ = app.update(Message::MutePeople(vec![1, 2, 3], true));
    assert_eq!(muted(&app), [false, true, true], "Theo stays muted");
    let _ = app.update(Message::MutePeople(vec![1, 2, 3], false));
    assert_eq!(muted(&app), [false; 3]);
}

#[test]
fn a_server_may_keep_its_groups_to_itself() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    assert!(!app.server().groups_hidden);
    let _ = app.update(Message::Backend(id, client::Event::GroupsHidden));
    assert!(app.server().groups_hidden);
}

#[test]
fn clicks_select_one_member_and_command_clicks_add_to_the_selection() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::SelectMember(2, Pick::Only));
    assert_eq!(app.server().selected_members, BTreeSet::from([2]));
    let _ = app.update(Message::SelectMember(3, Pick::Toggle));
    assert_eq!(app.server().selected_members, BTreeSet::from([2, 3]));
    let _ = app.update(Message::SelectMember(3, Pick::Only));
    assert_eq!(app.server().selected_members, BTreeSet::from([3]));
    let _ = app.update(Message::SelectMember(3, Pick::Only));
    assert!(
        app.server().selected_members.is_empty(),
        "A second click unselects"
    );
    let _ = app.update(Message::SelectMember(2, Pick::Toggle));
    let mut state = app.server().state.clone();
    state.channels[0].members.retain(|member| member.id != 2);
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(
        app.server().selected_members.is_empty(),
        "Leavers drop out of the selection"
    );
}

#[test]
fn moving_sends_others_to_the_server_and_joins_for_yourself() {
    let (mut app, mut commands) = session_fixture();
    assert!(app.can_move(&[2]));
    assert!(!app.can_move(&[2, 3]), "The server denied moving Theo");
    assert!(app.can_move(&[1]), "You can always try to join");
    app.server_mut().selected_members = BTreeSet::from([1, 2]);
    let _ = app.update(Message::MoveMembers(vec![1, 2], 2));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Move(ids, 2)) if ids == vec![2]
    ));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Join(2, password)) if password.is_empty()
    ));
    assert!(app.server().selected_members.is_empty());
    // Nobody to move when everyone is already there.
    let _ = app.update(Message::MoveMembers(vec![2], 1));
    assert!(commands.try_recv().is_err());
}

/// Where nothing shows that a channel is full, as when you drop yourself on it, the server is
/// asked again.
#[test]
fn a_full_channel_is_asked_for_again_where_it_is_not_greyed() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    app.server_mut().state.channels[1].join_access = client::JoinAccess::Full;
    let session = app.server();
    assert!(!session.can_request_join_channel(false, &session.state.channels[1]));
    let _ = app.update(Message::MoveMembers(vec![1], 2));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Join(2, _))
    ));

    app.server_mut().state.channels[1].has_password = true;
    let _ = app.update(Message::MoveMembers(vec![1], 2));
    // The prompt stays while the tree changes around it.
    let state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(app.server().password_channel, Some(2));
    let _ = app.update(Message::ChannelPassword("secret".into()));
    let _ = app.update(Message::SubmitChannelPassword);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Join(2, password)) if password == "secret"
    ));
}

#[test]
fn stats_ask_the_server_and_show_what_comes_back() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let stale = client::MemberStats {
        connections: Some(3),
        ..Default::default()
    };
    app.server_mut()
        .member_stats
        .insert(2, (Instant::now(), stale));
    let _ = app.update(Message::MemberStats(2));
    assert!(app.ui.member_stats);
    assert!(
        app.server().member_stats.is_empty(),
        "a client number can pass to someone else"
    );
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::MemberStats(2))
    ));
    let stats = client::MemberStats {
        online: Some(std::time::Duration::from_secs(60)),
        ..Default::default()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::MemberStats {
            id: 2,
            stats: stats.clone(),
        },
    ));
    assert_eq!(app.server().member_stats[&2].1, stats);
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert!(app.server().member_stats.is_empty());
}

#[test]
fn what_you_wrote_for_a_refused_poke_or_ban_comes_back() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let warn = |app: &mut App, source| {
        let detail = "Mara couldn't be reached: the server didn't answer.".into();
        let event = client::Event::Warning { source, detail };
        let _ = app.update(Message::Backend(id, event));
    };
    let poked = |app: &App| app.server().poke.as_ref().unwrap().message.clone();
    let _ = app.update(Message::OpenPoke(2));
    let _ = app.update(Message::PokeText("raid?".into()));
    let _ = app.update(Message::SubmitPoke);
    assert!(app.server().poke.is_none());
    warn(&mut app, Source::Poke);
    let _ = app.update(Message::OpenPoke(3));
    assert_eq!(poked(&app), "", "that was for Mara");
    let _ = app.update(Message::CancelPoke);
    let _ = app.update(Message::OpenPoke(2));
    assert_eq!(poked(&app), "raid?");
    // Once the server has taken it, it is gone.
    let _ = app.update(Message::SubmitPoke);
    let _ = app.update(Message::Backend(id, client::Event::Done(Source::Poke)));
    let _ = app.update(Message::OpenPoke(2));
    assert_eq!(poked(&app), "");
    let _ = app.update(Message::CancelPoke);

    // A ban has its length back too, and a kick doesn't take a ban's reason.
    let ban = client::Moderation::Ban(Some(3600));
    app.server_mut().selected_members = [2].into();
    let _ = app.update(Message::OpenModeration(vec![2], ban));
    app.server_mut().moderation.as_mut().unwrap().action = client::Moderation::Ban(None);
    let _ = app.update(Message::ModerationReason("spam".into()));
    let _ = app.update(Message::SubmitModeration);
    assert!(app.server().selected_members.is_empty());
    warn(&mut app, Source::Moderate);
    let kick = client::Moderation::KickServer;
    let _ = app.update(Message::OpenModeration(vec![2], kick));
    assert_eq!(app.server().moderation.as_ref().unwrap().reason, "");
    let _ = app.update(Message::CancelModeration);
    let _ = app.update(Message::OpenModeration(vec![2], ban));
    let draft = app.server().moderation.as_ref().unwrap();
    assert_eq!(draft.reason, "spam");
    assert_eq!(draft.action, client::Moderation::Ban(None));
}

/// Refused for one of several, it comes back for that one: the others need nothing more.
#[test]
fn what_was_refused_for_one_of_several_comes_back_for_that_one() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let refuse = |app: &mut App, source| {
        let detail = "Theo couldn't be reached.".into();
        let event = client::Event::Warning { source, detail };
        let _ = app.update(Message::Backend(id, event));
    };
    let _ = app.poke_people(vec![2, 3]);
    let _ = app.update(Message::PokeText("raid?".into()));
    let _ = app.update(Message::SubmitPoke);
    refuse(&mut app, Source::Poke);
    let _ = app.poke_people(vec![3]);
    assert_eq!(app.server().poke.as_ref().unwrap().message, "raid?");

    let kick = client::Moderation::KickServer;
    let _ = app.update(Message::OpenModeration(vec![2], kick));
    let _ = app.update(Message::ModerationReason("spam".into()));
    let _ = app.update(Message::SubmitModeration);
    refuse(&mut app, Source::Moderate);
    // Somebody it wasn't for doesn't get it.
    let reason = |app: &App| app.server().moderation.as_ref().unwrap().reason.clone();
    let _ = app.update(Message::OpenModeration(vec![2, 3], kick));
    assert_eq!(reason(&app), "");
}

#[test]
fn an_earlier_answer_leaves_what_was_sent_after_it() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let poke = |app: &mut App, who: u16, text: &str| {
        let _ = app.update(Message::OpenPoke(who));
        let _ = app.update(Message::PokeText(text.into()));
        let _ = app.update(Message::SubmitPoke);
    };
    let refused = |source| client::Event::Warning {
        source,
        detail: "No answer.".into(),
    };
    let kick = client::Moderation::KickServer;
    let kicked = |app: &mut App, who: u16, why: &str| {
        let _ = app.update(Message::OpenModeration(vec![who], kick));
        let _ = app.update(Message::ModerationReason(why.into()));
        let _ = app.update(Message::SubmitModeration);
    };
    poke(&mut app, 2, "one");
    poke(&mut app, 3, "two");
    kicked(&mut app, 2, "spam");
    kicked(&mut app, 3, "noise");
    for source in [Source::Poke, Source::Moderate] {
        let _ = app.update(Message::Backend(id, client::Event::Done(source)));
        let _ = app.update(Message::Backend(id, refused(source)));
    }
    assert_eq!(app.server().pokes_unanswered, 0);
    assert_eq!(app.server().poke_sent.as_ref().unwrap().message, "two");
    let sent = app.server().moderation_sent.as_ref().unwrap();
    assert_eq!(sent.reason, "noise");
    // With all of them done, it is gone, and a lost connection forgets what it was owed.
    poke(&mut app, 2, "three");
    let _ = app.update(Message::Backend(id, client::Event::Done(Source::Poke)));
    assert!(app.server().poke_sent.is_none());
    poke(&mut app, 2, "four");
    app.server_mut().drop_people();
    assert_eq!(app.server().pokes_unanswered, 0);
    // The later one refused first: the earlier one's success leaves its words alone.
    poke(&mut app, 2, "five");
    poke(&mut app, 3, "six");
    let _ = app.update(Message::Backend(id, refused(Source::Poke)));
    let _ = app.update(Message::Backend(id, client::Event::Done(Source::Poke)));
    assert_eq!(app.server().poke_sent.as_ref().unwrap().message, "six");
}

/// With nobody left to reach, the dialog and whoever is picked stay as they are.
#[test]
fn a_dialog_nobody_can_be_reached_from_stays_open() {
    let (mut app, mut commands) = session_fixture();
    app.server_mut().selected_members = [2].into();
    let kick = client::Moderation::KickServer;
    let _ = app.update(Message::OpenModeration(vec![2], kick));
    let _ = app.update(Message::ModerationReason("spam".into()));
    app.server_mut().state.channels[0].members[1].uid = "uid-9".into();
    let _ = app.update(Message::SubmitModeration);
    assert!(commands.try_recv().is_err());
    assert_eq!(app.server().moderation.as_ref().unwrap().reason, "spam");
    assert_eq!(app.server().selected_members, [2].into());
}

/// Refused, coming back leaves you away, as everyone still sees you.
#[test]
fn a_refused_return_leaves_you_away() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    app.server_mut().away = Some("lunch".into());
    let mut state = app.server().state.clone();
    let mut members = state.channels.iter_mut().flat_map(|c| &mut c.members);
    let me = members.find(|member| member.is_self).unwrap();
    me.away = Some(client::Typed("lunch".into()));
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let _ = app.update(Message::ComeBack);
    assert_eq!(app.server().away, None);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Warning {
            source: Source::Away,
            detail: "No.".into(),
        },
    ));
    assert_eq!(app.server().away.as_deref(), Some("lunch"));
}

/// A name for now is asked of this server alone and kept nowhere. Leaving the field empty is the
/// saved one again, and so is a new saved one.
#[test]
fn a_name_for_now_ends_with_the_connection() {
    let (mut app, mut commands) = session_fixture();
    app.nickname = "Me".into();
    let rename = |app: &mut App, name: &str| {
        let _ = app.update(Message::OpenPassingName);
        let _ = app.update(Message::PassingName(name.into()));
        let _ = app.update(Message::SubmitPassingName);
    };
    rename(&mut app, "  Me, eating ");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Rename(name)) if name == "Me, eating"
    ));
    assert_eq!(app.server().nickname, "Me, eating");
    assert_eq!(
        app.name_for(app.server()),
        "Me",
        "what the next connection has"
    );
    app.server_mut().state.channels[0].members[0].name = "Me, eating".into();
    app.nickname = "Myself".into();
    rename(&mut app, " ");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Rename(name)) if name == "Myself"
    ));
    let _ = app.update(Message::OpenPassingName);
    let _ = app.update(Message::PassingName("x".repeat(60)));
    let typed = &app.server().passing_name.as_ref().unwrap().name;
    assert_eq!(typed.len(), 30);
    app.server_mut().drop_people();
    assert!(app.server().passing_name.is_none());
}
