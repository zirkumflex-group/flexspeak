//! Setup as the whole app plays it through: what it brings over from TeamSpeak, what it saves and
//! what Cancel puts back. And the servers Settings brings over from there.

use super::*;
use super::{connection, on_disk, saved_fixture, setup_fixture};
use client::Event;
use contacts::tests::{record as person, uid};
use identities::tests::{found, made, record_with, scrambled};
use onboarding::Step;
use onboarding_app::FromAccount;
use shortcuts::{Binding, Recorded};
use std::path::Path;
use std::time::Duration;
use teamspeak_app::Msg;
use transmission::Mode;
use ts6_import::Program::{self, Six, Three};
use ts6_import::tests::{bookmark_of, database, field};

/// Made-up settings of TeamSpeak 3: two identities, the second for one of the three servers, push
/// to talk into the second microphone, a friend and somebody blocked.
fn teamspeak_3(root: &Path) -> PathBuf {
    let key = |number| scrambled(&made(number, 0));
    let person = |name, friend, byte| person(name, friend, false, &uid(&[byte; 20])).into_bytes();
    database(
        root,
        Three,
        &[
            (
                "ProtobufItems",
                "1",
                record_with("usual-id", &key(1), "", "Marlow", true),
            ),
            (
                "ProtobufItems",
                "2",
                record_with("clan-id", &key(2), "Clan", "Marlow [NVR]", false),
            ),
            (
                "ProtobufItems",
                "3",
                bookmark_of("Night Raiders", "Raiders.Example.org", 9987, "clan-id"),
            ),
            (
                "ProtobufItems",
                "4",
                bookmark_of("Weekend Racing", "racing.example.org", 9988, ""),
            ),
            (
                "ProtobufItems",
                "5",
                bookmark_of("", "127.0.0.1", 19987, ""),
            ),
            ("Connecting", "LastUsedServerNickName", b"Marlow".to_vec()),
            (
                "Profiles",
                "Capture/Default",
                b"Device={1}\nDeviceDisplayName=Microphone B\n".to_vec(),
            ),
            (
                "Profiles",
                "Capture/Default/PreProcessing",
                b"vad=false\nvad_over_ptt=false\ncontinous_transmission=false\n\
                  delay_ptt=true\ndelay_ptt_msecs=300\n"
                    .to_vec(),
            ),
            ("Contacts", "1", person("Mara", 0, 7)),
            ("Contacts", "2", person("Theo", 1, 9)),
        ],
    )
}

/// TeamSpeak 6 with a name of its own, the first microphone, one server more and one that is in
/// TeamSpeak 3 as well.
fn teamspeak_6(root: &Path) -> PathBuf {
    let audio = r#"{"1": {"device": {"id": "y", "name": "Microphone A"},
                          "ptt": {"active": false}}}"#;
    database(
        root,
        Six,
        &[
            ("json_blobs", "audio_settings", audio.into()),
            ("AccountData", "Account", field(4, b"Marlow Six")),
            (
                "ProtobufItems",
                "1",
                bookmark_of("New Server", "six.example.org", 9987, ""),
            ),
            (
                "ProtobufItems",
                "2",
                bookmark_of("", "raiders.example.org", 9987, ""),
            ),
        ],
    )
}

/// Lets this app find these programs, and gives it a folder to keep identities in.
pub(super) fn install(app: &mut App, root: &Path, programs: &[Program]) {
    app.identities.folder = Some(root.join("identities"));
    app.identities.teamspeak = programs
        .iter()
        .map(|program| match program {
            Six => teamspeak_6(root),
            Three => teamspeak_3(root),
        })
        .collect();
}

/// Setup as it begins on a computer with these programs, where the system has nothing to ask.
fn arriving(name: &str, programs: &[Program]) -> (App, PathBuf) {
    use permissions::Status;
    let (mut app, root) = setup_fixture(name);
    install(&mut app, &root, programs);
    app.permissions.status = [Status::NotRequired; 3];
    app.setup.permissions = false;
    (app, root)
}

/// Does what a task has for the worker threads, and what that leads to. Only for what reads
/// TeamSpeak's settings: other tasks would reach for a server.
pub(super) fn run(app: &mut App, task: Task) {
    match task {
        Task::Perform(work) => {
            let next = app.update(work());
            run(app, next);
        }
        Task::Batch(tasks) => tasks.into_iter().for_each(|task| run(app, task)),
        _ => {}
    }
}

fn teamspeak(app: &mut App, msg: Msg) {
    let task = app.update(Message::TeamSpeak(msg));
    run(app, task);
}

/// Goes on to this step, or out of setup, and says which steps came on the way.
fn go_on(app: &mut App, to: Option<Step>) -> Vec<Step> {
    let mut seen = Vec::new();
    while app.onboarding != to {
        let step = app.onboarding.expect("setup is over");
        assert!(
            !seen.contains(&step),
            "stuck on {step:?}: {:?}, {:?}",
            app.onboarding_error,
            app.alerts.current().map(|alert| &alert.detail)
        );
        seen.push(step);
        let _ = app.update(Message::SetupNext);
    }
    seen
}

fn go_back(app: &mut App, to: Step) {
    while app.onboarding != Some(to) {
        assert_ne!(app.onboarding, Some(Step::Start), "{to:?} never came");
        let _ = app.update(Message::SetupBack);
    }
}

/// A backend to sign in to, so that setup has its last step. Nothing here asks it anything.
fn with_accounts(app: &mut App) {
    app.monster
        .set_server(Some("https://collection.example".into()));
}

fn addresses(servers: &[settings::Server]) -> Vec<&str> {
    let addresses = servers.iter().map(|server| server.address.as_str());
    addresses.collect()
}

/// The id of the identity kept under this name.
pub(super) fn kept(app: &App, name: &str) -> String {
    let mut kept = app.identities.kept.iter();
    kept.find(|kept| kept.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .id
        .clone()
}

#[test]
fn teamspeak_3_fills_in_setup_and_every_server_goes_on_knowing_you() {
    let (mut app, root) = arriving("ts3", &[Three]);
    let task = app.update(Message::TeamSpeak(Msg::TakeOver));
    // The next steps show what came over, so they wait for it.
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Start));
    assert!(app.onboarding_error.is_none());
    let again = app.update(Message::TeamSpeak(Msg::TakeOver));
    assert!(matches!(again, Task::None), "it is asked once");
    run(&mut app, task);
    assert!(!app.taking_over() && app.takeover_problems().is_empty());

    assert_eq!(app.nickname, "Marlow");
    assert_eq!(app.address, "", "its servers are listed instead");
    assert_eq!(app.input.as_ref().unwrap().name, "Microphone B");
    assert_eq!(app.transmission.mode, Mode::PushToTalk);
    assert_eq!(app.transmission.ptt_release_ms, 300);
    // One of them typed as well is still that one, with the identity TeamSpeak uses there.
    let (usual, clan) = (kept(&app, "Marlow"), kept(&app, "Clan"));
    let _ = app.update(Message::Address("racing.example.org:9988".into()));
    assert_eq!(app.identity_in_setup(), usual);
    let _ = app.update(Message::Address("Raiders.Example.ORG".into()));
    assert_eq!(app.identity_in_setup(), clan);
    let _ = app.update(Message::Address(String::new()));

    assert_eq!(go_on(&mut app, None), [Step::Start, Step::Audio]);
    let saved = on_disk(&app);
    let servers: Vec<_> = (saved.servers.iter())
        .map(|server| {
            let server = (&server.name, &server.address, &server.identity);
            (server.0.as_str(), server.1.as_str(), server.2.as_str())
        })
        .collect();
    assert_eq!(
        servers,
        [
            ("Night Raiders", "raiders.example.org", clan.as_str()),
            ("Weekend Racing", "racing.example.org:9988", &usual),
            ("", "127.0.0.1:19987", &usual),
        ]
    );
    assert_eq!(saved.nickname, "Marlow");
    assert_eq!(saved.input_device_name.as_deref(), Some("Microphone B"));
    assert_eq!(saved.transmission.mode, Mode::PushToTalk);
    assert!(saved.contacts.on && saved.contacts.people.len() == 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn with_both_programs_every_server_comes_once_unless_it_is_left_out() {
    let (mut app, root) = arriving("both", &[Three, Six]);
    teamspeak(&mut app, Msg::TakeOver);
    assert!(app.takeover_problems().is_empty());
    assert_eq!(app.nickname, "Marlow Six", "the newer one counts first");
    assert_eq!(app.input.as_ref().unwrap().name, "Microphone A");
    if audio_processing::AVAILABLE {
        assert_eq!(app.transmission.mode, Mode::VoiceActivation);
    }
    teamspeak(&mut app, Msg::LeaveOut("racing.example.org:9988".into()));
    go_on(&mut app, None);
    let saved = on_disk(&app);
    let (usual, clan) = (kept(&app, "Marlow"), kept(&app, "Clan"));
    let servers: Vec<_> = (saved.servers.iter())
        .map(|server| (server.address.as_str(), server.identity.as_str()))
        .collect();
    assert_eq!(
        servers,
        [
            ("six.example.org", usual.as_str()),
            ("raiders.example.org", &clan),
            ("127.0.0.1:19987", &usual),
        ]
    );
    assert_eq!(saved.servers[1].name, "Night Raiders");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_you_have_typed_comes_before_what_teamspeak_has() {
    let (mut app, root) = arriving("typed", &[Three]);
    let _ = app.update(Message::Nickname("Jules".into()));
    let _ = app.update(Message::Address("Mine.Example".into()));
    teamspeak(&mut app, Msg::TakeOver);
    assert_eq!(app.nickname, "Jules");
    assert_eq!(app.address, "Mine.Example");
    let taken = app.teamspeak.taken.as_ref().unwrap();
    assert!(
        taken.nickname.is_none() && !taken.bookmarks.is_empty(),
        "it says what came over, and the name didn't"
    );
    go_on(&mut app, None);
    assert_eq!(
        addresses(&on_disk(&app).servers),
        [
            "mine.example",
            "raiders.example.org",
            "racing.example.org:9988",
            "127.0.0.1:19987"
        ]
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_couldnt_be_brought_over_is_named_and_the_rest_comes_anyway() {
    let (mut app, root) = arriving("part-unread", &[Three, Six]);
    let [three, six] = [0, 1].map(|at: usize| app.identities.teamspeak[at].clone());
    std::fs::write(&six, "not a database").unwrap();
    teamspeak(&mut app, Msg::TakeOver);
    assert_eq!(
        app.takeover_problems(),
        ["TeamSpeak 6's settings couldn't be read."]
    );
    assert_eq!(app.nickname, "Marlow");
    assert_eq!(app.identities.kept.len(), 2);
    assert_eq!(app.contacts.people.len(), 2);

    // The next try finds that one repaired, and TeamSpeak 3's contacts in a shape of their own.
    teamspeak_6(&root);
    let changed = rusqlite::Connection::open(&three).unwrap();
    changed
        .execute_batch("drop table Contacts; create table Contacts (other integer)")
        .unwrap();
    drop(changed);
    teamspeak(&mut app, Msg::TakeOver);
    assert_eq!(
        app.takeover_problems(),
        ["Your friends and blocked people couldn't be read."]
    );
    let taken = app.teamspeak.taken.as_ref().unwrap();
    assert!(taken.nickname.is_none(), "TeamSpeak 6's isn't the one here");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_teamspeak_that_cant_be_read_says_so_once_and_setup_goes_on_by_hand() {
    let (mut app, root) = arriving("unread", &[Three]);
    std::fs::write(&app.identities.teamspeak[0], "not a database").unwrap();
    teamspeak(&mut app, Msg::TakeOver);
    assert!(app.teamspeak.taken.is_none());
    // One file has it all, so its friends and identities aren't counted out as well.
    let problems = app.takeover_problems();
    assert_eq!(problems[0], "TeamSpeak 3's settings couldn't be read.");
    let all = problems.join(" ");
    assert!(
        !all.contains("friends") && !all.contains("identities"),
        "{all}"
    );
    assert_eq!(app.onboarding, Some(Step::Start));
    let _ = app.update(Message::Nickname("Jules".into()));
    let _ = app.update(Message::Address("mine.example".into()));
    go_on(&mut app, None);
    assert_eq!(addresses(&on_disk(&app).servers), ["mine.example"]);

    // One with nothing in it is no problem.
    let (mut app, empty) = arriving("empty", &[]);
    app.identities.teamspeak = vec![database(&empty, Three, &[])];
    teamspeak(&mut app, Msg::TakeOver);
    assert_eq!(
        app.teamspeak.identities,
        Some(Err(identities::NONE_THERE.into()))
    );
    assert_eq!(app.takeover_problems(), [""; 0]);
    for root in [root, empty] {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn setup_and_settings_each_say_only_how_their_own_import_went() {
    let (mut app, root) = saved_fixture("notes");
    let say = |app: &mut App| {
        app.identities.note = Some(Ok("1 identity added.".into()));
        app.contacts_note = Some(Ok("2 friends added.".into()));
    };
    let silent = |app: &App| app.identities.note.is_none() && app.contacts_note.is_none();
    say(&mut app);
    let _ = app.update(Message::RedoSetup);
    assert!(silent(&app), "not one from Settings");
    say(&mut app);
    let _ = app.update(Message::CancelSetup);
    assert!(app.onboarding.is_none() && silent(&app));
    let _ = app.update(Message::RedoSetup);
    say(&mut app);
    go_on(&mut app, None);
    assert!(silent(&app));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_microphone_test_in_setup_listens_for_the_key_chosen_there() {
    let (mut app, root) = saved_fixture("setup-key");
    let before = app.keybinds.clone();
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Transmission(transmission::Settings {
        mode: Mode::PushToTalk,
        ..app.transmission
    }));
    let _ = app.update(Message::RecordShortcut(Binding::PushToTalk));
    let _ = app.update(Message::Recorded(Recorded::Shortcut("F9".into())));
    assert_eq!(app.shortcuts_given.push_to_talk, "F9");
    assert_eq!(on_disk(&app).keybinds, before, "it is saved with the rest");
    // On a first run the test is the first to ask for any shortcut.
    app.shortcuts_given = shortcuts::Keybinds::default();
    let _ = app.update(Message::TestAudio);
    assert_eq!(app.shortcuts_given.push_to_talk, "F9");
    // No shortcut works in a test run, and Settings isn't there to go to.
    let alert = app.alerts.current().expect("it says why it didn't start");
    assert_eq!(alert.source, Source::Shortcuts);
    assert!(!alert.detail.contains("Settings"), "{}", alert.detail);
    let _ = app.update(Message::CancelSetup);
    assert_eq!(app.shortcuts_given, before);
    assert_eq!(app.keybind_draft, before);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_puts_back_everything_setup_has_saved_since() {
    let (mut app, root) = saved_fixture("cancel");
    install(&mut app, &root, &[Three]);
    with_accounts(&mut app);
    app.save_audio();
    let before = on_disk(&app);
    let _ = app.update(Message::RedoSetup);
    teamspeak(&mut app, Msg::TakeOver);
    let _ = app.update(Message::Nickname("Blake".into()));
    let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
    let _ = app.update(Message::Input(Some(app.devices.inputs[1].clone())));
    let _ = app.update(Message::Transmission(transmission::Settings {
        mode: Mode::PushToTalk,
        ..app.transmission
    }));
    let _ = app.update(Message::RecordShortcut(Binding::Mute));
    let _ = app.update(Message::Recorded(Recorded::Shortcut("F9".into())));
    assert_eq!(app.address, "", "the field is for one more");
    let _ = app.update(Message::Address("one.example".into()));
    let _ = app.update(Message::Password("new".into()));
    // Setup is saved in front of its last step, and there is a way back from that.
    go_on(&mut app, Some(Step::Account));
    let during = on_disk(&app);
    assert_eq!(during.nickname, "Blake");
    assert_eq!(during.servers.len(), 4);
    assert_eq!(during.input_device_name.as_deref(), Some("Microphone B"));
    assert_eq!(during.chat.layout, chat::Layout::Feed);
    assert_eq!(during.keybinds.toggle_mute, "F9");
    assert_eq!(during.contacts.people.len(), 2);
    // Signing in there isn't something setup asked to be undone.
    app.save_preference(|saved| saved.backend_session = Some("sealed".into()), "");
    let _ = app.update(Message::SetupBack);
    let _ = app.update(Message::CancelSetup);

    assert!(app.onboarding.is_none() && !app.redoing_setup);
    let after = on_disk(&app);
    assert_eq!(after.backend_session.as_deref(), Some("sealed"));
    let but_for_that = settings::Settings {
        backend_session: None,
        ..after
    };
    assert_eq!(but_for_that, before);
    // And what the app goes on with.
    assert_eq!(
        (app.nickname.as_str(), app.address.as_str()),
        ("Alex", "one.example")
    );
    assert_eq!(app.servers, before.servers);
    assert_eq!(app.input, None, "the system's default, as before");
    assert_eq!(app.transmission, before.transmission);
    assert_eq!(app.chat_options, before.chat);
    assert_eq!(
        (&app.keybinds, &app.keybind_draft),
        (&before.keybinds, &before.keybinds)
    );
    assert!(app.contacts.people.is_empty() && !app.contacts.on);
    assert!(app.server_passwords.is_empty() && app.password.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

/// They are copies: TeamSpeak has them still.
#[test]
fn cancel_takes_back_the_identities_setup_brought_over() {
    let (mut app, root) = saved_fixture("cancel-identities");
    install(&mut app, &root, &[Three]);
    with_accounts(&mut app);
    // One of the two was here before.
    let folder = app.identities.folder.clone().unwrap();
    identities::keep(&folder, vec![found("Mine", made(2, 0))]).unwrap();
    app.identities.kept = identities::list(&folder);
    let before = app.identities.kept.clone();
    let again = |app: &mut App| {
        let _ = app.update(Message::RedoSetup);
        teamspeak(app, Msg::TakeOver);
        assert_eq!(app.identities.kept.len(), 2);
        // Saved with the servers that use them, and taken back with those.
        go_on(app, Some(Step::Account));
        assert!(!app.servers_with_identity(&kept(app, "Marlow")).is_empty());
    };
    again(&mut app);
    let _ = app.update(Message::CancelSetup);
    assert!(app.onboarding.is_none());
    assert_eq!(app.identities.kept, before);
    assert_eq!(identities::list(&folder), before);
    // Signing in there asks which of them to link.
    again(&mut app);
    app.monster.session = Some("s1".into());
    let _ = app.update(Message::CancelSetup);
    assert_eq!(identities::list(&folder).len(), 2);
    let _ = std::fs::remove_dir_all(root);
}

/// The account's settings replaced this computer's while setup was open: going back to those
/// from before would undo a choice that was asked for.
#[test]
fn cancel_leaves_settings_that_came_from_the_account() {
    use settings_sync::{Answer, Choice};
    let (mut app, root) = saved_fixture("cancel-synced");
    with_accounts(&mut app);
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Blake".into()));
    go_on(&mut app, Some(Step::Account));
    let _ = app.update(Message::UsageTick);
    let theirs = settings::Settings {
        nickname: "Sam".into(),
        servers: ["two.example", "three.example"]
            .map(settings::Server::new)
            .into(),
        ..settings::Settings::default()
    };
    let copy = backend_api::SyncedSettings {
        version: 6,
        updated_at: 5,
        data: serde_json::to_value(settings::Synced::from_settings(&theirs)).unwrap(),
    };
    let answer = Answer::Fetched(app.settings_sync.generation(), Ok(Some(copy)));
    let _ = app.update(Message::SettingsSyncAnswer(answer));
    let _ = app.update(Message::SettingsSyncChoice(Choice::Account));
    assert_eq!(on_disk(&app).nickname, "Sam");
    go_back(&mut app, Step::Start);
    let _ = app.update(Message::Nickname("Jules".into()));
    let _ = app.update(Message::CancelSetup);
    let after = on_disk(&app);
    assert_eq!(after.nickname, "Sam");
    assert_eq!(addresses(&after.servers), ["two.example", "three.example"]);
    assert_eq!(after.settings_sync_version, 6);
    assert_eq!(app.nickname, "Sam");
    let _ = std::fs::remove_dir_all(root);
}

/// Another computer changed something while this one was in setup: the two are joined, and
/// Cancel takes back only what setup had put in.
#[test]
fn cancel_takes_back_its_own_part_of_settings_joined_with_the_accounts() {
    use settings_sync::Answer;
    let (mut app, root) = saved_fixture("cancel-joined");
    with_accounts(&mut app);
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    let fetched = |app: &mut App, version, settings: &settings::Settings| {
        let copy = backend_api::SyncedSettings {
            version,
            updated_at: 5,
            data: serde_json::to_value(settings::Synced::from_settings(settings)).unwrap(),
        };
        let answer = Answer::Fetched(app.settings_sync.generation(), Ok(Some(copy)));
        let _ = app.update(Message::SettingsSyncAnswer(answer));
    };
    let _ = app.update(Message::UsageTick);
    let was = on_disk(&app);
    fetched(&mut app, 6, &was);

    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Blake".into()));
    let _ = app.update(Message::Address("setup.example".into()));
    go_on(&mut app, Some(Step::Account));
    let _ = app.update(Message::UsageTick);
    let mut theirs = was.clone();
    theirs.sound_cues = false;
    theirs.servers.push(settings::Server::new("theirs.example"));
    fetched(&mut app, 7, &theirs);
    let joined = on_disk(&app);
    assert_eq!(
        (joined.nickname.as_str(), joined.sound_cues),
        ("Blake", false)
    );
    assert_eq!(joined.servers.len(), was.servers.len() + 2);

    go_back(&mut app, Step::Start);
    let _ = app.update(Message::CancelSetup);
    let after = on_disk(&app);
    assert_eq!(after.nickname, was.nickname);
    assert!(!after.sound_cues && !app.sound_cues);
    assert_eq!(addresses(&after.servers), addresses(&theirs.servers));
    let _ = std::fs::remove_dir_all(root);
}

/// The file changed by hand, or the text made larger, while setup is open.
#[test]
fn cancel_leaves_what_was_changed_beside_setup() {
    let (mut app, root) = saved_fixture("cancel-beside");
    with_accounts(&mut app);
    let writer = Arc::new(settings_writer::Writer::new(settings::save_over));
    app.settings_writer = Some(writer.clone());
    let path = root.join("settings.json");
    let edit = |change: &dyn Fn(&mut settings::Settings)| {
        writer.finish(Duration::from_secs(30));
        let mut file = settings::load(&path).unwrap().unwrap();
        change(&mut file);
        settings::save(&path, &file).unwrap();
    };
    app.save_preference(|saved| saved.muted_notice = true, "Kept for now");
    let was = app.saved.clone().unwrap();
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Blake".into()));
    let _ = app.update(Message::InterfaceSize(125));
    edit(&|file| file.sound_cues = false);
    let _ = app.update(Message::CancelSetup);
    writer.finish(Duration::from_secs(30));
    let expected = settings::Settings {
        interface_size: 125,
        sound_cues: false,
        ..was
    };
    assert_eq!(on_disk(&app), expected);
    assert_eq!(app.saved.as_ref(), Some(&expected));
    assert_eq!((app.interface_size, app.sound_cues), (125, false));

    // On its last step setup is saved already, and goes by the edit.
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Blake".into()));
    go_on(&mut app, Some(Step::Account));
    edit(&|file| file.muted_notice = false);
    app.take_edits();
    go_back(&mut app, Step::Start);
    let _ = app.update(Message::CancelSetup);
    writer.finish(Duration::from_secs(30));
    let expected = settings::Settings {
        muted_notice: false,
        ..expected
    };
    assert_eq!(on_disk(&app), expected);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn going_back_from_the_last_step_changes_what_was_saved_on_the_way_there() {
    let (mut app, root) = arriving("corrected", &[Three]);
    with_accounts(&mut app);
    teamspeak(&mut app, Msg::TakeOver);
    let _ = app.update(Message::Address("voice.exmaple".into()));
    go_on(&mut app, Some(Step::Account));
    let imported = [
        "raiders.example.org",
        "racing.example.org:9988",
        "127.0.0.1:19987",
    ];
    let saved = on_disk(&app).servers;
    assert_eq!(addresses(&saved)[0], "voice.exmaple");
    assert_eq!(addresses(&saved)[1..], imported);
    go_back(&mut app, Step::Start);
    let _ = app.update(Message::Address("voice.example".into()));
    teamspeak(&mut app, Msg::LeaveOut(imported[1].into()));
    go_on(&mut app, None);
    assert_eq!(
        addresses(&on_disk(&app).servers),
        ["voice.example", imported[0], imported[2]]
    );
    assert_eq!(app.address, "voice.example");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_password_typed_in_setup_is_remembered_if_you_want_it_to_be() {
    let (mut app, root) = setup_fixture("setup-password");
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::Address("voice.example".into()));
    let _ = app.update(Message::Password("hunter2".into()));
    assert!(!app.setup_remembers());
    let _ = app.update(Message::SetupRemember(true));
    go_on(&mut app, None);
    let sealed = on_disk(&app).servers[0].password.clone();
    assert_ne!(sealed, "hunter2");
    assert_eq!(!sealed.is_empty(), secret::AVAILABLE);
    assert_eq!(app.server_passwords["voice.example"], "hunter2");
    if !secret::AVAILABLE {
        let _ = std::fs::remove_dir_all(root);
        return;
    }
    let open = |app: &App| secret::unprotect(&on_disk(app).servers[0].password);
    assert_eq!(open(&app).as_deref(), Some("hunter2"));

    // Run again, setup leaves the servers there are alone.
    let _ = app.update(Message::RedoSetup);
    assert!(app.password.is_empty() && !app.setup_knows_password());
    go_on(&mut app, None);
    assert_eq!(on_disk(&app).servers[0].password, sealed);
    assert_eq!(app.server_passwords["voice.example"], "hunter2");
    // Typed again, one starts from what it has.
    let again = |app: &mut App| {
        let _ = app.update(Message::RedoSetup);
        let _ = app.update(Message::Address("voice.example".into()));
        assert!(app.setup_knows_password() && app.setup_remembers());
    };
    again(&mut app);
    assert_eq!(app.password, "hunter2");
    go_on(&mut app, None);
    assert_eq!(on_disk(&app).servers[0].password, sealed);
    // Another password takes its place, and lasts beyond this run too.
    again(&mut app);
    let _ = app.update(Message::Password("changed".into()));
    go_on(&mut app, None);
    assert_eq!(open(&app).as_deref(), Some("changed"));
    assert_eq!(app.server_passwords["voice.example"], "changed");
    // Not to be remembered any more, it still works until you quit.
    again(&mut app);
    let _ = app.update(Message::SetupRemember(false));
    go_on(&mut app, None);
    assert!(on_disk(&app).servers[0].password.is_empty());
    assert_eq!(app.server_passwords["voice.example"], "changed");
    let _ = std::fs::remove_dir_all(root);
}

/// The file may have come from another computer, and go back there.
#[test]
fn setup_keeps_a_password_that_cant_be_opened_here() {
    let (mut app, root) = saved_fixture("setup-foreign-password");
    app.servers[0].password = "sealed elsewhere".into();
    app.saved.as_mut().unwrap().servers = app.servers.clone();
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Address("one.example".into()));
    assert!(app.setup_remembers() && app.password.is_empty());
    go_on(&mut app, None);
    assert_eq!(on_disk(&app).servers[0].password, "sealed elsewhere");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn setup_counts_only_the_steps_it_has() {
    use permissions::Status::{Denied, Granted, NotRequired};
    let (mut app, root) = setup_fixture("steps");
    let fine = [Granted, NotRequired, NotRequired];
    app.permissions.status = fine;
    app.begin_setup();
    let mut steps = vec![Step::Start, Step::Audio];
    assert_eq!(
        app.setup_steps(),
        steps,
        "nothing to allow or to sign in to"
    );
    with_accounts(&mut app);
    steps.push(Step::Account);
    assert_eq!(app.setup_steps(), steps);
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::Address("voice.example".into()));
    // The microphone was refused meanwhile, so that step comes up after all.
    app.permissions.status = [Denied, NotRequired, NotRequired];
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Permissions));
    steps.insert(1, Step::Permissions);
    assert_eq!(app.setup_steps(), steps);
    // It has been seen, so it is there on the way back as well.
    app.permissions.status = fine;
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Audio));
    assert_eq!(app.setup_steps(), steps);
    let _ = app.update(Message::SetupBack);
    assert_eq!(app.onboarding, Some(Step::Permissions));
    let _ = std::fs::remove_dir_all(root);
}

/// Nobody hears you while the system refuses the microphone, and you may only find out once you
/// are on a server. The way to its settings is open there too.
#[test]
fn a_refused_microphone_can_be_allowed_while_connected() {
    use permissions::{Kind::Microphone, Status::Denied};
    let (mut app, root) = saved_fixture("refused");
    let (id, _commands) = connection(&mut app);
    let _ = app.update(Message::Backend(id, Event::Connected("One".into())));
    app.permissions.status[Microphone.index()] = Denied;
    // The task that opens them isn't run here.
    let _ = app.update(Message::OpenPermissionSettings(Microphone));
    assert_eq!(app.permissions.pending, Some(Microphone));
    let _ = app.update(Message::PermissionDone(Microphone, Ok("Opened.".into())));
    assert_eq!(app.permissions.pending, None);
    let _ = std::fs::remove_dir_all(root);
}

/// A name is all setup can't do without. Return goes from that to the server, and on from there.
#[test]
fn a_name_is_enough_and_return_leads_through_the_first_page() {
    let (mut app, root) = arriving("name-only", &[]);
    let _ = app.update(Message::SetupNameEntered);
    assert_eq!(app.onboarding, Some(Step::Start));
    assert!(app.setup_name_refused() && app.ui.nickname.focused);
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::SetupNameEntered);
    assert_eq!(app.onboarding, Some(Step::Start));
    assert!(app.ui.address.focused && !app.ui.nickname.focused);
    // What is wrong with the address is said where it is, and the name isn't blamed for it.
    let _ = app.update(Message::Address("two words".into()));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Start));
    assert!(app.onboarding_error.is_some() && !app.setup_name_refused());
    assert!(app.ui.address.focused);

    let _ = app.update(Message::Address(String::new()));
    go_on(&mut app, None);
    let saved = on_disk(&app);
    assert_eq!(saved.nickname, "Alex");
    assert!(saved.servers.is_empty() && app.servers.is_empty());
    // It is a settings file like any other to the next start.
    let (mut next, other) = setup_fixture("name-only-again");
    next.onboarding = None;
    next.load_settings(root.join("settings.json"));
    assert!(next.settings_damaged.is_none() && next.onboarding.is_none());
    assert_eq!(next.nickname, "Alex");

    // With a server there, Return in the name's field is the way on.
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Address("voice.example".into()));
    let _ = app.update(Message::SetupNameEntered);
    assert_eq!(app.onboarding, Some(Step::Audio));
    for root in [root, other] {
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The account's copy of some settings, at this version.
fn account_copy(settings: &settings::Settings) -> backend_api::SyncedSettings {
    backend_api::SyncedSettings {
        version: 6,
        updated_at: 5,
        data: serde_json::to_value(settings::Synced::from_settings(settings)).unwrap(),
    }
}

/// Signs in to an account that has been named, as after its code.
fn signed_in(app: &mut App) {
    app.monster.gate = Some(monster::Gate::Code {
        email: "sam@example.com".into(),
        wrong: false,
        tries_left: None,
        resent: false,
        spent: false,
    });
    app.monster.busy = true;
    let me = backend_api::Me {
        id: 1,
        email: "sam@example.com".into(),
        name: "Sam".into(),
        hidden: false,
        imported: true,
        identities: Vec::new(),
        needs_name: false,
    };
    let done = backend_api::LoginFinished::SignedIn {
        session: "s1".into(),
        me,
    };
    let answer = monster::Answer::LoginFinished(Ok(done));
    let _ = app.update(Message::MonsterAnswer(answer));
}

/// Somebody with an account signs in before anything else, and setup goes on from what is in it.
#[test]
fn setup_starts_from_an_account_there_is_already() {
    let (mut app, root) = arriving("account-first", &[Three]);
    with_accounts(&mut app);
    assert!(app.setup_offers_sign_in());
    let usual = [Step::Start, Step::Audio, Step::Account];
    assert_eq!(app.setup_steps(), usual);
    let _ = app.update(Message::SetupSignIn);
    assert_eq!(app.onboarding, Some(Step::Account));
    assert_eq!(app.monster.gate, Some(monster::Gate::Email));
    // Back is how it was.
    let _ = app.update(Message::SetupBack);
    assert_eq!(app.onboarding, Some(Step::Start));
    assert_eq!(app.setup_steps(), usual);

    let _ = app.update(Message::SetupSignIn);
    assert_eq!(app.setup_steps(), [Step::Account, Step::Start, Step::Audio]);
    signed_in(&mut app);
    assert_eq!(app.setup.from_account, FromAccount::Reading);
    let theirs = settings::Settings {
        nickname: "Sam".into(),
        servers: vec![
            settings::Server::new("raiders.example.org"),
            settings::Server::new("other.example"),
        ],
        sound_cues: false,
        ..settings::Settings::default()
    };
    let answer = settings_sync::Answer::Fetched(
        app.settings_sync.generation(),
        Ok(Some(account_copy(&theirs))),
    );
    let _ = app.update(Message::SettingsSyncAnswer(answer));
    assert_eq!(app.setup.from_account, FromAccount::Came(2));
    assert_eq!((app.nickname.as_str(), app.sound_cues), ("Sam", false));
    let saved = on_disk(&app);
    assert_eq!(saved.settings_sync_version, 6);
    assert_eq!(saved.backend_session.is_some(), secret::AVAILABLE);

    // The servers are listed, and TeamSpeak's identities are theirs too: none of them can know
    // the one Flexspeak has just made here.
    let _ = app.update(Message::Monster(monster::Action::Enter));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Start));
    teamspeak(&mut app, Msg::TakeOver);
    assert_eq!(app.nickname, "Sam", "the account's");
    teamspeak(&mut app, Msg::LeaveOut("racing.example.org:9988".into()));
    assert_eq!(go_on(&mut app, None), [Step::Start, Step::Audio]);
    let saved = on_disk(&app);
    let servers: Vec<_> = (saved.servers.iter())
        .map(|server| (server.address.as_str(), server.identity.clone()))
        .collect();
    let (usual, clan) = (kept(&app, "Marlow"), kept(&app, "Clan"));
    assert_eq!(
        servers,
        [
            ("raiders.example.org", clan),
            ("other.example", usual.clone()),
            ("127.0.0.1:19987", usual),
        ]
    );
    assert_eq!(saved.settings_sync_version, 6);
    assert_eq!(app.monster.session.as_deref(), Some("s1"));
    assert!(!app.setup_offers_sign_in(), "setup is over");
    let _ = std::fs::remove_dir_all(root);
}

/// The account has nothing to start from, or doesn't say: setup asks as it always does.
#[test]
fn an_account_without_settings_leaves_setup_to_ask() {
    use settings_sync::Answer;
    let (mut app, root) = setup_fixture("account-empty");
    with_accounts(&mut app);
    let _ = app.update(Message::SetupSignIn);
    signed_in(&mut app);
    let generation = app.settings_sync.generation();
    let offline = backend_api::Problem {
        error: backend_api::OFFLINE.into(),
        message: "Can't reach the server.".into(),
        tries_left: None,
    };
    let unnamed = settings::Settings {
        nickname: String::new(),
        ..settings::Settings::default()
    };
    for (copy, comes_to) in [
        (Ok(None), FromAccount::Empty),
        (Err(offline), FromAccount::Failed),
        // Saved without a name.
        (Ok(Some(account_copy(&unnamed))), FromAccount::Empty),
    ] {
        app.setup.from_account = FromAccount::Reading;
        let answer = Answer::Fetched(generation, copy);
        let _ = app.update(Message::SettingsSyncAnswer(answer));
        assert_eq!(app.setup.from_account, comes_to);
        assert!(app.saved.is_none() && app.nickname.is_empty());
        // What couldn't be read can be asked for again, and nothing else.
        let asked = app.settings_sync_sent.len();
        let _ = app.update(Message::SetupReadAccount);
        let again = usize::from(comes_to == FromAccount::Failed);
        assert_eq!(app.settings_sync_sent.len(), asked + again);
        assert_eq!(app.setup.from_account == FromAccount::Reading, again == 1);
    }
    let _ = app.update(Message::Monster(monster::Action::Enter));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(Step::Start));
    let _ = app.update(Message::Nickname("Sam".into()));
    let _ = app.update(Message::Address("voice.example".into()));
    go_on(&mut app, None);
    let saved = on_disk(&app);
    assert_eq!(addresses(&saved.servers), ["voice.example"]);
    assert_eq!(
        saved.backend_session.is_some(),
        secret::AVAILABLE,
        "still signed in at the next start"
    );
    let _ = std::fs::remove_dir_all(root);
}

const INVITATION: &str = "ts3server://Voice.Example?port=9988&password=p%40ss&nickname=Guest%20One\
                          &cid=7&channel=Raid%20Night";

#[test]
fn an_invitation_pasted_in_setup_fills_in_what_is_still_empty() {
    let (mut app, root) = setup_fixture("invited");
    let _ = app.update(Message::Address(INVITATION.into()));
    assert_eq!(app.address, "voice.example:9988");
    assert_eq!(app.password, "p@ss");
    assert_eq!(app.nickname, "Guest One");
    go_on(&mut app, None);
    let saved = on_disk(&app);
    assert_eq!(addresses(&saved.servers), ["voice.example:9988"]);
    let channel = saved.servers[0].default_channel.as_ref().unwrap();
    assert_eq!((channel.id, channel.name.as_str()), (7, "Raid Night"));
    assert_eq!(app.server_passwords["voice.example:9988"], "p@ss");

    // Typed, it is left alone until it is whole. What is filled in already stays.
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Alex".into()));
    for end in 1..=INVITATION.len() {
        let _ = app.update(Message::Address(INVITATION[..end].into()));
    }
    assert_eq!(app.address, INVITATION);
    assert_eq!(app.password, "p@ss", "known for this server");
    let _ = app.update(Message::Password("typed".into()));
    let _ = app.update(Message::SetupNext);
    assert_ne!(app.onboarding, Some(Step::Start));
    assert_eq!(app.address, "voice.example:9988");
    assert_eq!(
        (app.password.as_str(), app.nickname.as_str()),
        ("typed", "Alex")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_invitation_pasted_in_add_server_fills_in_what_is_still_empty() {
    let (mut app, root) = saved_fixture("invited-dialog");
    app.open_settings(SettingsPage::Servers);
    let _ = app.update(Message::AddServer);
    let _ = app.update(Message::ServerAddress(INVITATION.into()));
    let editor = app.server_editor.as_ref().unwrap();
    assert_eq!(editor.address, "voice.example:9988");
    assert_eq!(editor.password, "p@ss");
    assert_eq!(editor.nickname, "Guest One");
    // Another one takes the place of what the first filled in, and of nothing typed since.
    let _ = app.update(Message::ServerNickname("Jules".into()));
    let _ = app.update(Message::ServerAddress(
        "ts3server://two.example?password=other&nickname=Guest&channel=Lobby".into(),
    ));
    let editor = app.server_editor.as_ref().unwrap();
    assert_eq!(editor.address, "two.example");
    assert_eq!(editor.password, "other");
    assert_eq!(editor.nickname, "Jules");
    let _ = app.update(Message::SubmitServer);
    let added = &on_disk(&app).servers[1];
    assert_eq!(
        (added.address.as_str(), added.nickname.as_str()),
        ("two.example", "Jules")
    );
    assert_eq!(added.default_channel, None, "it isn't said which one");
    assert_eq!(app.server_passwords["two.example"], "other");

    // It was for another server after all, which isn't sent this one's password. Another port
    // is still the same computer.
    let _ = app.update(Message::AddServer);
    let filled = |app: &App| {
        let editor = app.server_editor.as_ref().unwrap();
        (editor.password.clone(), editor.nickname.clone())
    };
    let _ = app.update(Message::ServerAddress(INVITATION.into()));
    let _ = app.update(Message::ServerAddress("voice.example:".into()));
    assert_eq!(filled(&app), ("p@ss".into(), "Guest One".into()));
    let _ = app.update(Message::ServerNickname("Jules".into()));
    let _ = app.update(Message::ServerAddress("other.example".into()));
    assert_eq!(filled(&app), (String::new(), "Jules".into()));

    // One typed letter by letter is taken apart as the dialog is saved, its channel with it.
    let _ = app.update(Message::AddServer);
    for end in 1..=INVITATION.len() {
        let _ = app.update(Message::ServerAddress(INVITATION[..end].into()));
    }
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_none());
    let added = &on_disk(&app).servers[2];
    assert_eq!(added.address, "voice.example:9988");
    assert_eq!(added.default_channel.as_ref().unwrap().id, 7);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn settings_offers_the_servers_that_arent_saved_yet_with_the_identities_they_use() {
    let (mut app, root) = saved_fixture("bookmarks");
    install(&mut app, &root, &[Three]);
    app.servers
        .push(settings::Server::new("racing.example.org:9988"));
    app.open_settings(SettingsPage::Servers);
    teamspeak(&mut app, Msg::Import);
    let import = app.teamspeak.import.as_ref().unwrap();
    let offered: Vec<_> = (import.found.iter())
        .map(|found| (found.bookmark.address.as_str(), found.picked))
        .collect();
    assert_eq!(
        offered,
        [("raiders.example.org", true), ("127.0.0.1:19987", true)]
    );
    assert_eq!(import.saved, 1);
    teamspeak(&mut app, Msg::Pick(1, false));
    teamspeak(&mut app, Msg::Confirm);
    assert!(app.teamspeak.import.is_none());
    assert_eq!(app.teamspeak.note, Some(Ok("1 server added.".into())));
    // Only the identity that server uses came along.
    assert_eq!(app.identities.kept.len(), 1);
    let saved = on_disk(&app).servers;
    assert_eq!(
        addresses(&saved),
        [
            "one.example",
            "racing.example.org:9988",
            "raiders.example.org"
        ]
    );
    assert_eq!(saved[2].name, "Night Raiders");
    assert_eq!(saved[2].identity, kept(&app, "Clan"));

    teamspeak(&mut app, Msg::Import);
    assert!(app.teamspeak.note.is_none(), "the last one's is gone");
    teamspeak(&mut app, Msg::Confirm);
    assert_eq!(on_disk(&app).servers.len(), 4);
    teamspeak(&mut app, Msg::Import);
    assert!(app.teamspeak.import.is_none());
    assert_eq!(
        app.teamspeak.note,
        Some(Ok("Nothing new. They are all saved here already.".into()))
    );
    let _ = app.update(Message::Connect(0));
    assert!(app.teamspeak.note.is_none(), "connecting is the next thing");
    teamspeak(&mut app, Msg::Import);
    assert!(app.teamspeak.note.is_some());
    app.close_settings();
    assert!(app.teamspeak.note.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn settings_says_why_there_are_no_servers_to_bring_over() {
    let (mut app, root) = saved_fixture("no-bookmarks");
    app.open_settings(SettingsPage::Servers);
    teamspeak(&mut app, Msg::Import);
    assert!(
        app.teamspeak.note.is_none() && !app.teamspeak.reading,
        "no TeamSpeak"
    );
    app.identities.teamspeak = vec![database(&root, Three, &[])];
    teamspeak(&mut app, Msg::Import);
    assert!(app.teamspeak.note.as_ref().unwrap().is_err());
    std::fs::write(&app.identities.teamspeak[0], "not a database").unwrap();
    teamspeak(&mut app, Msg::Import);
    let note = app.teamspeak.note.clone().unwrap().unwrap_err();
    assert!(
        note.starts_with("TeamSpeak 3's settings couldn't be read."),
        "{note}"
    );
    // The start page without a server says it too, as its button is the same.
    app.close_settings();
    let servers = std::mem::take(&mut app.servers);
    teamspeak(&mut app, Msg::Import);
    assert!(app.teamspeak.note.as_ref().unwrap().is_err());
    install(&mut app, &root, &[Three]);
    teamspeak(&mut app, Msg::Import);
    assert_eq!(app.teamspeak.import.take().unwrap().found.len(), 3);
    app.servers = servers;
    app.open_settings(SettingsPage::Servers);
    // Closed before the answer came, Settings doesn't open a dialog over the next page.
    let task = app.update(Message::TeamSpeak(Msg::Import));
    app.close_settings();
    run(&mut app, task);
    assert!(app.teamspeak.import.is_none() && !app.teamspeak.reading);
    assert_eq!(addresses(&app.servers), ["one.example"]);
    let _ = std::fs::remove_dir_all(root);
}

/// What the file holds may still be repaired by hand.
#[test]
fn setup_run_over_a_damaged_file_keeps_it_beside_the_new_one() {
    let (_, root) = saved_fixture("setup-damaged");
    let path = root.join("settings.json");
    std::fs::write(&path, "{ damaged").unwrap();
    let (mut app, other) = setup_fixture("setup-damaged-app");
    app.onboarding = None;
    app.load_settings(path.clone());
    assert!(app.settings_damaged.is_some());
    app.close_settings();
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::RecordShortcut(Binding::Mute));
    let _ = app.update(Message::Recorded(Recorded::Shortcut("F9".into())));
    let _ = app.update(Message::CancelSetup);
    assert!(app.onboarding.is_none());
    assert_eq!(app.keybind_draft, app.keybinds);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ damaged");

    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::Address("voice.example".into()));
    go_on(&mut app, None);
    assert_eq!(on_disk(&app).nickname, "Alex");
    assert!(app.settings_damaged.is_none());
    let kept = std::fs::read_to_string(root.join("settings.damaged.json")).unwrap();
    assert_eq!(kept, "{ damaged");
    for root in [root, other] {
        let _ = std::fs::remove_dir_all(root);
    }
}
