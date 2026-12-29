//! Your list of servers: adding, naming and changing them, with their identities and nicknames.

use super::*;

fn add_server(app: &mut App, name: &str, address: &str, password: &str) {
    // From Settings, so the dialog is Add Server rather than Add and Connect.
    if app.settings_page.is_none() {
        app.open_settings(SettingsPage::Servers);
    }
    let _ = app.update(Message::AddServer);
    let _ = app.update(Message::ServerName(name.into()));
    let _ = app.update(Message::ServerAddress(address.into()));
    let _ = app.update(Message::ServerPassword(password.into()));
    let _ = app.update(Message::SubmitServer);
}

/// An app that keeps identities in its own folder, with a TeamSpeak export of each of these
/// to import.
fn with_exports(name: &str, exports: &[(&str, u8)]) -> (App, PathBuf, Vec<PathBuf>) {
    let (mut app, root) = saved_fixture(name);
    app.identities.folder = Some(root.join("identities"));
    let files = exports
        .iter()
        .map(|(name, number)| {
            let path = root.join(format!("{name}.ini"));
            let key = identities::tests::scrambled(&identities::tests::made(*number, 0));
            std::fs::write(&path, format!("id={name}\nidentity=\"{key}\"\n")).unwrap();
            path
        })
        .collect();
    (app, root, files)
}

/// Imports these files and waits for it.
pub(super) fn import(app: &mut App, files: &[PathBuf]) {
    let Task::Perform(work) = app.update(Message::IdentityFiles(files.to_vec())) else {
        panic!("nothing is read")
    };
    assert!(app.identities.importing);
    let done = work();
    let shown = format!("{done:?}");
    assert!(
        !shown.contains("0V") && !shown.contains("MG"),
        "no key: {shown}"
    );
    let _ = app.update(done);
    assert!(!app.identities.importing);
}

#[test]
fn an_identity_is_imported_and_chosen_for_one_server_and_stays_with_it() {
    let (mut app, root, files) = with_exports("identity-choice", &[("Work", 1), ("Friends", 2)]);
    add_server(&mut app, "Two", "two.example", "");
    import(&mut app, &files);
    assert_eq!(
        app.identities.note,
        Some(Ok("2 identities added.".to_owned()))
    );
    let ids: Vec<_> = app
        .identities
        .kept
        .iter()
        .map(|kept| (kept.name.clone(), kept.id.clone()))
        .collect();
    let work = &ids.iter().find(|(name, _)| name == "Work").unwrap().1;
    // Nothing changes for a server until it is chosen there.
    assert!(app.servers.iter().all(|server| server.identity.is_empty()));
    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerIdentity(work.clone()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[1].identity, *work);
    assert!(app.servers[0].identity.is_empty());
    let saved = settings::load(app.settings_path.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(saved.servers[1].identity, *work);
    // It outlives another edit of the server.
    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerName("Renamed".into()));
    let _ = app.update(Message::ServerAutoConnect(true));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[1].identity, *work);
    // Importing them again finds nothing new.
    import(&mut app, &files);
    assert_eq!(
        app.identities.note,
        Some(Ok("Nothing new. 2 identities already here.".to_owned()))
    );
    // While a server uses it, it stays; the other goes on the second press.
    let friends = ids.iter().find(|(name, _)| name == "Friends").unwrap();
    for _ in 0..2 {
        let _ = app.update(Message::RemoveIdentity(work.clone()));
    }
    assert_eq!(app.identities.kept.len(), 2);
    let _ = app.update(Message::RemoveIdentity(friends.1.clone()));
    assert_eq!(app.identities.kept.len(), 2, "the first press only asks");
    let _ = app.update(Message::RemoveIdentity(friends.1.clone()));
    assert_eq!(app.identities.kept.len(), 2, "nor is a double-click");
    app.identities.removing = Some((friends.1.clone(), crate::armed::Armed::asked()));
    let _ = app.update(Message::RemoveIdentity(friends.1.clone()));
    assert_eq!(app.identities.kept.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn importing_while_adding_a_server_chooses_what_teamspeak_would_and_more_servers_follow() {
    let (mut app, root, files) = with_exports("identity-adding", &[("Work", 1)]);
    app.open_settings(SettingsPage::Servers);
    let _ = app.update(Message::EditServer(0));
    import(&mut app, &files);
    let work = app.identities.kept[0].id.clone();
    assert_eq!(app.server_editor.as_ref().unwrap().identity, work);
    let _ = app.update(Message::SubmitServer);
    // Every server uses it now, so the next one starts with it too.
    let _ = app.update(Message::AddServer);
    assert_eq!(app.server_editor.as_ref().unwrap().identity, work);
    // A choice made is not changed by another import.
    let _ = app.update(Message::ServerIdentity(String::new()));
    let _ = app.update(Message::ServerAddress("two.example".into()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.servers[1].identity.is_empty());
    let _ = app.update(Message::AddServer);
    assert!(
        app.server_editor.as_ref().unwrap().identity.is_empty(),
        "neither is the usual one, so it starts with Flexspeak's own"
    );
    // Once more than half use one, that is the usual one.
    let _ = app.update(Message::ServerIdentity(work.clone()));
    let _ = app.update(Message::ServerAddress("three.example".into()));
    let _ = app.update(Message::SubmitServer);
    let _ = app.update(Message::AddServer);
    assert_eq!(app.server_editor.as_ref().unwrap().identity, work);
    // A file that isn't one is named, and what is here stays.
    let _ = app.update(Message::CancelServer);
    let wrong = root.join("notes.txt");
    std::fs::write(&wrong, "nothing").unwrap();
    import(&mut app, &[wrong]);
    assert_eq!(
        app.identities.note,
        Some(Err(
            "notes.txt isn't an identity TeamSpeak exported.".to_owned()
        ))
    );
    assert_eq!(app.identities.kept.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn setup_run_again_leaves_who_you_are_on_every_server_as_it_is() {
    let (mut app, root, files) = with_exports("identity-again", &[("Work", 1), ("Fun", 2)]);
    import(&mut app, &files);
    let [fun, work] = [0, 1].map(|n: usize| app.identities.kept[n].id.clone());
    app.servers[0].identity = work.clone();
    app.servers.push(settings::Server {
        identity: fun.clone(),
        ..settings::Server::new("two.example")
    });
    let _ = app.update(Message::RedoSetup);
    assert_eq!(app.address, "", "the field is for one more server");
    // One there is already stays that one, however it is spelled.
    let first = app.servers[0].address.clone();
    let _ = app.update(Message::Address(first));
    assert_eq!(app.identity_in_setup(), work);
    let _ = app.update(Message::Address("TWO.example".into()));
    assert_eq!(app.identity_in_setup(), fun);
    let _ = app.update(Message::Password("secret".into()));
    // What TeamSpeak brings along starts with the one TeamSpeak uses, and changes no other,
    // also when setup saves again.
    app.setup.usual = Some("ab".repeat(20));
    app.teamspeak.taken = Some(bookmarked(&["three.example", "two.example"]));
    for _ in 0..2 {
        assert!(app.save_setup());
        let identities: Vec<_> = app.servers.iter().map(|s| s.identity.as_str()).collect();
        assert_eq!(identities, [&work, &fun, &"ab".repeat(20)]);
    }
    assert_eq!(app.server_passwords["two.example"], "secret");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn edit_server_follows_its_server_when_another_computer_changes_the_list() {
    let (mut app, root) = saved_fixture("editor-follows");
    add_server(&mut app, "Two", "two.example", "");
    let _ = app.update(Message::EditServer(1));
    let mut next = app.saved.clone().unwrap();
    next.servers.reverse();
    app.apply_settings(next);
    let _ = app.update(Message::ServerName("Second".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers.len(), 2);
    assert_eq!(app.servers[0].name, "Second");
    // Gone from the list, saving adds it again and changes no other.
    let _ = app.update(Message::EditServer(0));
    let mut next = app.saved.clone().unwrap();
    next.servers.remove(0);
    let left = next.servers.clone();
    app.apply_settings(next);
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers, left);
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers.len(), 2);
    assert_eq!(app.servers[0], left[0]);
    std::fs::remove_dir_all(root).unwrap();
}

/// Going there as someone else would lose your groups and your name, or take someone's.
#[test]
fn a_server_whose_identity_is_gone_isnt_connected_to_as_someone_else() {
    let (mut app, root, files) = with_exports("identity-gone", &[("Work", 1)]);
    import(&mut app, &files);
    let work = app.identities.kept[0].id.clone();
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerIdentity(work.clone()));
    let _ = app.update(Message::SubmitServer);
    std::fs::remove_dir_all(root.join("identities")).unwrap();
    let _ = app.update(Message::Connect(0));
    assert!(app.sessions.is_empty(), "no connection starts");
    let alert = app.alerts.current().unwrap();
    assert_eq!(alert.source, Source::Connection);
    let why = "The identity chosen for this server isn't on this computer.";
    assert_eq!(alert.detail, why);
    // The card leads to where another is chosen.
    let _ = app.update(Message::EditIdentity(0));
    assert_eq!(app.server_editor.as_ref().unwrap().index, Some(0));
    let _ = app.update(Message::ServerIdentity(String::new()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.servers[0].identity.is_empty());
    assert_eq!(app.identities.name(&work).as_deref(), Some("Work"));
    app.identities.kept.clear();
    assert_eq!(app.identities.name(&work), None);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn setup_gives_the_servers_it_adds_the_identity_teamspeak_uses() {
    let (mut app, root) = setup_fixture("identity");
    app.nickname = "Alex".into();
    app.address = "one.example".into();
    app.setup.usual = Some("ab".repeat(20));
    app.teamspeak.taken = Some(bookmarked(&["two.example"]));
    assert!(app.save_setup());
    assert_eq!(app.servers.len(), 2);
    assert!(
        app.servers
            .iter()
            .all(|server| server.identity == "ab".repeat(20))
    );
    // Run again later, it leaves those servers alone.
    app.close_setup();
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Address("three.example".into()));
    assert_eq!(app.identity_in_setup(), "ab".repeat(20), "as on the others");
    app.setup.usual = Some("cd".repeat(20));
    assert!(app.save_setup());
    let chosen: Vec<_> = app
        .servers
        .iter()
        .map(|server| (server.address.as_str(), &server.identity[..2]))
        .collect();
    assert_eq!(
        chosen,
        [
            ("three.example", "cd"),
            ("one.example", "ab"),
            ("two.example", "ab")
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn servers_are_added_edited_and_removed_and_save_at_once() {
    let (mut app, root) = saved_fixture("servers");
    let path = root.join("settings.json");
    add_server(&mut app, "Friends", " two.example:9988 ", "secret");
    assert!(app.server_editor.is_none());
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(
        stored.servers,
        [
            settings::Server::new("one.example"),
            settings::Server {
                name: "Friends".into(),
                address: "two.example:9988".into(),
                ..Default::default()
            },
        ]
    );
    assert_eq!(stored.nickname, "Alex", "the rest of the file is untouched");
    assert!(!std::fs::read_to_string(&path).unwrap().contains("secret"));
    // Empty and repeated addresses keep the dialog open with a reason.
    add_server(&mut app, "", "  ", "");
    assert!(app.server_editor.as_ref().unwrap().error.is_some());
    let _ = app.update(Message::CancelServer);
    add_server(&mut app, "Again", "two.example:9988", "");
    assert!(app.server_editor.as_ref().unwrap().error.is_some());
    let _ = app.update(Message::CancelServer);
    // Editing keeps the place in the list and the session password.
    let _ = app.update(Message::EditServer(1));
    assert_eq!(app.server_editor.as_ref().unwrap().password, "secret");
    let _ = app.update(Message::ServerName("Squad".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[1].name, "Squad");
    assert_eq!(
        settings::load(&path).unwrap().unwrap().servers[1].name,
        "Squad"
    );
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers.len(), 2, "the first press only asks");
    assert!(app.server_editor.as_ref().unwrap().remove_armed.on());
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers.len(), 2, "nor does a double-click answer");
    app.server_editor.as_mut().unwrap().remove_armed = crate::armed::Armed::asked();
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers.len(), 1);
    assert_eq!(app.servers[0].address, "two.example:9988");
    // The last server stays.
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers.len(), 1);
    assert_eq!(settings::load(&path).unwrap().unwrap().servers.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_remembered_password_is_sealed_in_the_file_and_opens_at_the_next_launch() {
    let (mut app, root) = saved_fixture("remember");
    let path = root.join("settings.json");
    app.open_settings(SettingsPage::Servers);
    let _ = app.update(Message::AddServer);
    let _ = app.update(Message::ServerAddress("Two.Example:9987".into()));
    let _ = app.update(Message::ServerPassword("two-password".into()));
    let _ = app.update(Message::ServerRemember(true));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(
        app.servers[1].address, "two.example",
        "saved in its plain form"
    );
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("two-password")
    );
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(!stored.servers[1].password.is_empty(), secret::AVAILABLE);

    let (mut again, _other) = setup_fixture("remember-again");
    again.load_settings(path.clone());
    assert_eq!(
        again
            .server_passwords
            .get("two.example")
            .map(String::as_str),
        secret::AVAILABLE.then_some("two-password"),
    );
    let _ = again.update(Message::EditServer(1));
    assert_eq!(
        again.server_editor.as_ref().unwrap().remember,
        secret::AVAILABLE
    );
    let _ = again.update(Message::ServerRemember(false));
    let _ = again.update(Message::SubmitServer);
    assert!(
        settings::load(&path).unwrap().unwrap().servers[1]
            .password
            .is_empty(),
        "forgetting takes it out of the file"
    );
    assert_eq!(
        again
            .server_passwords
            .get("two.example")
            .map(String::as_str),
        secret::AVAILABLE.then_some("two-password"),
        "but keeps it for this session"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn auto_connect_is_set_per_server_and_survives_editing_it() {
    let (mut app, _root) = saved_fixture("auto-connect");
    add_server(&mut app, "", "two.example", "");
    assert!(app.auto_connect_servers().is_empty());
    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerAutoConnect(true));
    assert!(app.auto_connect_servers().is_empty(), "it isn't saved yet");
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.auto_connect_servers(), [1]);
    let saved = settings::load(app.settings_path.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert!(saved.servers[1].auto_connect && !saved.servers[0].auto_connect);

    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerName("Two".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.auto_connect_servers(), [1], "editing keeps it");

    // Without a microphone nothing starts, but the field shows which server was tried.
    app.input = None;
    let _ = app.update(Message::AutoConnect);
    assert_eq!(app.address, "two.example");

    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerAutoConnect(false));
    let _ = app.update(Message::SubmitServer);
    assert!(app.auto_connect_servers().is_empty());
}

#[test]
fn a_server_is_known_by_its_own_name_until_you_name_it_and_by_the_picture_you_choose() {
    let (mut app, root) = saved_fixture("server-looks");
    let icons = server_icons::folder(app.settings_path.as_deref().unwrap());
    app.server_icons.folder = Some(icons.clone());
    let stored = |app: &App| {
        let path = app.settings_path.as_deref().unwrap();
        settings::load(path).unwrap().unwrap().servers
    };
    app.address = "one.example".into();
    let (id, _commands) = connection(&mut app);
    let state = client::Snapshot {
        server: "The One".into(),
        ..client::Snapshot::default()
    };
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(app.servers[0].title(), "The One");
    assert_eq!(stored(&app)[0].own_name, "The One");

    // On it, you can still change how it looks, and nothing else.
    let source = root.join("photo.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([1, 2, 3, 255]))
        .save(&source)
        .unwrap();
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerName("Mine".into()));
    let _ = app.update(Message::ServerPassword("other".into()));
    // Closing the picker without a file leaves everything as it was, and it opens again.
    assert!(matches!(
        app.update(Message::PickServerIcon),
        Task::PickServerIcon(1)
    ));
    let _ = app.update(Message::ServerIconFile(1, None));
    let pick = |app: &mut App| {
        let Task::PickServerIcon(pick) = app.update(Message::PickServerIcon) else {
            panic!("the system's file picker opens");
        };
        // The second half of a double click changes nothing: the first one's answer counts.
        assert!(matches!(app.update(Message::PickServerIcon), Task::None));
        let file = Some(source.clone());
        let Task::Perform(work) = app.update(Message::ServerIconFile(pick, file)) else {
            panic!("the picture is read on a worker");
        };
        work
    };
    let work = pick(&mut app);
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_some(), "it waits for the picture");
    let _ = app.update(work());
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_none());
    let server = &app.servers[0];
    assert_eq!(
        (server.title(), server.also_called()),
        ("Mine", Some("The One"))
    );
    assert_eq!(server.subtitle().unwrap(), "The One · one.example");
    assert_eq!(app.session(id).unwrap().title(), "Mine");
    assert!(!app.server_passwords.contains_key("one.example"));
    let icon = server.icon.clone();
    assert!(icons.join(&icon).exists());
    assert_eq!(stored(&app)[0].icon, icon);

    // A cancelled dialog changes nothing, and what it was still reading isn't the next one's.
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ClearServerIcon);
    let late = pick(&mut app);
    let _ = app.update(Message::CancelServer);
    assert_eq!(app.servers[0].icon, icon);
    let _ = app.update(Message::AddServer);
    let _ = app.update(late());
    assert!(app.server_editor.as_ref().unwrap().picture.is_none());
    let _ = app.update(Message::CancelServer);
    // Back to the usual one. The file goes at the next start, once that is surely saved.
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ClearServerIcon);
    let _ = app.update(Message::ServerName(String::new()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.servers[0].icon.is_empty());
    assert!(icons.join(&icon).exists());
    assert_eq!(app.servers[0].title(), "The One");
    assert_eq!(app.session(id).unwrap().title(), "The One");

    // A name given on another computer shows here at once.
    let mut settings = app.saved.clone().unwrap();
    settings.servers[0].name = "Ours".into();
    app.apply_settings(settings);
    assert_eq!(app.session(id).unwrap().title(), "Ours");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_nickname_of_its_own_is_checked_saved_and_used_on_that_server_alone() {
    let (mut app, root) = saved_fixture("server-nickname");
    add_server(&mut app, "Two", "two.example", "");
    let set = |app: &mut App, nickname: &str| {
        let _ = app.update(Message::EditServer(1));
        let _ = app.update(Message::ServerNickname(nickname.into()));
        let _ = app.update(Message::SubmitServer);
    };
    set(&mut app, "Al");
    let error = app
        .server_editor
        .as_ref()
        .and_then(|open| open.error.clone());
    assert_eq!(
        error.as_deref(),
        Some("A nickname needs at least 3 characters.")
    );
    set(&mut app, " Alexander ");
    assert!(app.server_editor.is_none());
    let called = |app: &App| {
        let servers = app.servers.iter();
        servers
            .map(|server| app.nickname_on(server).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(called(&app), ["Alex", "Alexander"]);
    let path = app.settings_path.clone().unwrap();
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(stored.servers[1].nickname, "Alexander");
    assert_eq!(
        (stored.nickname.as_str(), app.nickname.as_str()),
        ("Alex", "Alex")
    );

    // While you are on it, the server hears of a new one at once, and only of that.
    app.address = "two.example".into();
    let (id, mut commands) = connection(&mut app);
    app.session_mut(id).unwrap().nickname = "Alexander".into();
    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerName("Renamed".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[1].name, "Renamed");
    set(&mut app, "Al");
    assert!(app.server_editor.take().unwrap().error.is_some());
    assert!(commands.try_recv().is_err());
    set(&mut app, "Other");
    assert_eq!(called(&app), ["Alex", "Other"]);
    assert_eq!(renamed(&mut commands).as_deref(), Some("Other"));
    // Emptied, it is the usual one again.
    set(&mut app, "  ");
    assert_eq!(called(&app), ["Alex", "Alex"]);
    assert_eq!(renamed(&mut commands).as_deref(), Some("Alex"));
    assert!(commands.try_recv().is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_new_nickname_is_asked_for_wherever_you_have_no_other() {
    let (mut app, root) = saved_fixture("nickname-live");
    add_server(&mut app, "Two", "two.example", "");
    add_server(&mut app, "Three", "three.example", "");
    app.servers[1].nickname = "Alexander".into();
    app.close_settings();
    let on = |app: &mut App, address: &str, called: &str| {
        app.address = address.into();
        let (id, commands) = connection(app);
        app.session_mut(id).unwrap().nickname = called.into();
        (id, commands)
    };
    let (_, mut one) = on(&mut app, "one.example", "Alex");
    let (_, mut two) = on(&mut app, "two.example", "Alexander");
    // Joined by a link, so it isn't in the list.
    let (_, mut link) = on(&mut app, "link.example", "Alex");
    let (leaving, mut gone) = on(&mut app, "three.example", "Alex");
    app.session_mut(leaving).unwrap().stopping = true;

    app.open_settings(SettingsPage::Servers);
    app.ui.nickname.focused = true;
    let _ = app.update(Message::Nickname("Lexi".into()));
    assert_eq!(renamed(&mut one), None, "it is still being typed");
    assert_eq!(app.nickname_on(&app.servers[2]), "Alex");
    let _ = app.update(Message::CommitNickname);
    assert_eq!(app.nickname_on(&app.servers[2]), "Lexi");
    assert_eq!(on_disk(&app).nickname, "Lexi");
    assert_eq!(renamed(&mut one).as_deref(), Some("Lexi"));
    assert_eq!(renamed(&mut link).as_deref(), Some("Lexi"));
    assert_eq!(renamed(&mut two), None, "it has one of its own");
    assert_eq!(renamed(&mut gone), None);
    // Once, whatever else is saved.
    let _ = app.update(Message::CommitNickname);
    app.close_settings();
    // One that can't be is asked for nowhere, and nobody comes in with it.
    let _ = app.update(Message::Nickname("Al".into()));
    let _ = app.update(Message::CommitNickname);
    assert!(app.nickname_error.is_some());
    assert_eq!(app.nickname_on(&app.servers[2]), "Lexi");
    assert_eq!((renamed(&mut one), renamed(&mut link)), (None, None));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_name_a_server_refuses_leaves_you_with_the_old_one_there() {
    let (mut app, (first, mut to_first), (second, _to_second)) = two_servers();
    for id in [first, second] {
        app.session_mut(id).unwrap().nickname = "Ada".into();
    }
    app.rename_on(first, "Grace");
    assert_eq!(renamed(&mut to_first).as_deref(), Some("Grace"));
    let refused = |taken| client::Event::NameRefused {
        wanted: "Grace".into(),
        still: "Ada".into(),
        taken,
    };
    let _ = app.update(Message::Backend(first, refused(true)));
    let shown = |app: &App| {
        let alert = app.alerts.current().unwrap();
        assert_eq!(alert.source, Source::Nickname);
        assert_eq!(app.alerts.visible().len(), 1);
        (alert.server.clone().unwrap(), alert.detail.clone())
    };
    let (server, detail) = shown(&app);
    assert_eq!(server, "First");
    assert_eq!(
        detail,
        "Someone there is already called Grace. You're still Ada."
    );
    assert_eq!(app.session(first).unwrap().nickname, "Ada");
    // Trying again asks again, and the card goes with it.
    app.rename_on(first, "Grace");
    assert_eq!(renamed(&mut to_first).as_deref(), Some("Grace"));
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::Backend(first, refused(false)));
    assert_eq!(
        shown(&app).1,
        "The server didn't take the name Grace. You're still Ada."
    );
    // Settings from elsewhere don't ask for it again, unless they have another name.
    app.nickname = "Grace".into();
    let mut next = app.edited_settings();
    app.saved = Some(next.clone());
    next.sound_cues = false;
    app.go_by(next.clone(), |_| {});
    assert_eq!(renamed(&mut to_first), None);
    assert_eq!(shown(&app).0, "First");
    next.nickname = "Kit".into();
    app.go_by(next, |_| {});
    assert_eq!(renamed(&mut to_first).as_deref(), Some("Kit"));
    // An answer that comes after you chose another one doesn't undo that.
    app.rename_on(first, "Hopper");
    let _ = app.update(Message::Backend(first, refused(true)));
    assert_eq!(app.session(first).unwrap().nickname, "Hopper");
}

/// Setup saves TeamSpeak's bookmarks as they are written there.
#[test]
fn a_server_saved_under_another_spelling_can_be_named_while_you_are_on_it() {
    let (mut app, root) = saved_fixture("server-spelling");
    app.servers[0].address = "One.Example:9987".into();
    app.servers[0].own_name = "The One".into();
    app.server_passwords
        .insert("One.Example:9987".into(), "kept".into());
    app.address = "One.Example:9987".into();
    let (id, _commands) = connection(&mut app);
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerName("Mine".into()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_none(), "nothing about it is refused");
    assert_eq!(app.servers[0].name, "Mine");
    assert_eq!(app.session(id).unwrap().title(), "Mine");
    assert_eq!(app.server_passwords["One.Example:9987"], "kept");
    // Renamed on another computer while nobody was on it there, it comes back respelt.
    let mut settings = app.saved.clone().unwrap();
    settings.servers[0].address = "one.example".into();
    settings.servers[0].name = "Ours".into();
    app.apply_settings(settings);
    assert_eq!(app.session(id).unwrap().title(), "Ours");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn each_server_connects_once_and_the_ones_in_use_are_locked() {
    let (mut app, root) = saved_fixture("connect");
    add_server(&mut app, "", "two.example", "two-password");
    // Without a microphone the connection can't start, so the fields say what it would use.
    app.input = None;
    let _ = app.update(Message::Connect(1));
    assert_eq!(app.address, "two.example");
    assert_eq!(app.password, "two-password");
    let _ = app.update(Message::Connect(0));
    assert_eq!(app.nickname, "Alex");
    assert_eq!(app.address, "one.example");
    assert!(app.password.is_empty());
    // With a session on the second server, it can't be connected again or edited.
    app.address = "two.example".into();
    let (_id, mut commands) = connection(&mut app);
    let _ = app.update(Message::Connect(1));
    assert_eq!(app.sessions.len(), 1, "one session per server");
    assert!(app.server_in_use(1) && !app.server_in_use(0));
    let _ = app.update(Message::EditServer(1));
    let _ = app.update(Message::ServerAddress("elsewhere.example".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[1].address, "two.example");
    let _ = app.update(Message::RemoveServer);
    assert_eq!(app.servers.len(), 2);
    let _ = app.update(Message::CancelServer);
    assert!(commands.try_recv().is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_nickname_saves_on_enter_and_an_empty_one_is_explained_under_its_field() {
    let (mut app, root) = saved_app("nickname");
    app.open_settings(SettingsPage::Servers);
    let _ = app.update(Message::Nickname("  ".into()));
    let _ = app.update(Message::CommitNickname);
    assert_eq!(app.nickname_error.as_deref(), Some("Enter a nickname."));
    assert!(app.alerts.current().is_none(), "no corner notice for it");
    assert_eq!(on_disk(&app).nickname, "Ada");
    // Closing Settings brings the saved name back.
    app.close_settings();
    assert_eq!(
        (app.nickname.as_str(), app.nickname_error.as_deref()),
        ("Ada", None)
    );

    app.open_settings(SettingsPage::Servers);
    let _ = app.update(Message::Nickname("Grace".into()));
    let _ = app.update(Message::CommitNickname);
    assert_eq!(on_disk(&app).nickname, "Grace");
    // An edit not yet committed is kept when Settings closes, too.
    let _ = app.update(Message::Nickname("Hopper".into()));
    app.close_settings();
    assert_eq!(on_disk(&app).nickname, "Hopper");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn connecting_keeps_an_edited_nickname() {
    let (mut app, root) = saved_app("nickname-connect");
    let _ = app.update(Message::Nickname("Grace".into()));
    let _ = app.update(Message::Connect(0));
    assert_eq!(app.nickname, "Grace");
    assert_eq!(on_disk(&app).nickname, "Grace");
    std::fs::remove_dir_all(root).unwrap();
}
