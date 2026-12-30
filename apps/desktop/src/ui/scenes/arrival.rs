//! Setup from its first page on, with and without TeamSpeak on the computer, and the servers
//! brought over from it in Settings.

use crate::audio::DeviceChoice;
use crate::identities::Kept;
use crate::monster::{FoundIdentity, Gate, TEAMSPEAK_SOURCE};
use crate::onboarding::Step;
use crate::onboarding_app::FromAccount;
use crate::teamspeak_app::Msg;
use crate::transmission::Mode;
use crate::ts6_import::{Bookmark, Device, Imported, Program, Talk};
use crate::{App, Message, settings};

use super::settings_pages::settings_page;
use super::setup::setup;
use Program::{Six, Three};

scenes! {
    setup_name, setup_name_missing, setup_address_wrong, setup_invitation, setup_ts6_offer,
    setup_ts3_offer, setup_teamspeak_offer, setup_teamspeak_importing, setup_teamspeak_unread,
    setup_teamspeak_nothing, setup_ts3_done, setup_ts3_problem, setup_ts6_done,
    setup_teamspeak_servers, setup_teamspeak_twelve, setup_ts6_audio, setup_again, setup_sign_in,
    setup_sign_in_reading, setup_sign_in_done, setup_sign_in_empty, setup_sign_in_failed,
    setup_from_account, settings_servers_import, settings_servers_import_many,
    settings_servers_imported, setup_account_identities,
}

/// Bookmarks as TeamSpeak has them: a name, which may be empty, and an address.
type Bookmarks<'a> = &'a [(&'a str, &'a str)];

const THREE_SERVERS: Bookmarks = &[
    ("Zirkumflex", "ts.zirkumflex.io"),
    ("Friday Squad", "voice.friday.gg:9988"),
    ("", "198.51.100.7:9103"),
];

fn bookmarks(program: Program, servers: Bookmarks) -> Vec<(Program, Bookmark)> {
    let bookmark = |(name, address): &(&str, &str)| Bookmark {
        address: (*address).into(),
        name: (*name).into(),
        identity: String::new(),
    };
    servers
        .iter()
        .map(|server| (program, bookmark(server)))
        .collect()
}

/// What this program has: a name, these servers, the devices in use here and push to talk.
fn found(s: &App, program: Program, servers: Bookmarks) -> Imported {
    let named = |device: &Option<DeviceChoice>| {
        (device.as_ref()).map(|device| (program, Device::Named(device.name.clone())))
    };
    Imported {
        nickname: Some((program, "Jan".into())),
        bookmarks: bookmarks(program, servers),
        input: named(&s.devices.input),
        output: named(&s.devices.output),
        talk: Some((
            program,
            Talk {
                mode: Mode::PushToTalk,
                release_ms: 200,
            },
        )),
    }
}

/// Two microphones and two outputs, whatever the computer that draws this has.
fn plug_in(s: &mut App) {
    let device = |name: &str| DeviceChoice {
        id: name.into(),
        name: name.into(),
    };
    s.devices.inputs = vec![
        device("Microphone (Yeti X)"),
        device("Headset (WH-1000XM5)"),
    ];
    s.devices.outputs = vec![
        device("Headphones (WH-1000XM5)"),
        device("Speakers (Realtek High Definition Audio)"),
    ];
    s.devices.input = s.devices.inputs.first().cloned();
    s.devices.output = s.devices.outputs.first().cloned();
    s.input.clone_from(&s.devices.input);
    s.output.clone_from(&s.devices.output);
}

/// The first step of setup on a computer with these programs. None of them was asked yet.
fn begin(s: &mut App, programs: &[Program]) {
    setup(s);
    plug_in(s);
    s.nickname.clear();
    s.address.clear();
    s.identities.teamspeak = programs
        .iter()
        .map(|program| match program {
            Six => "TeamSpeak/Default/settings.db".into(),
            Three => "TS3Client/settings.db".into(),
        })
        .collect();
    s.onboarding = Some(Step::Start);
    s.sync_fields();
}

/// Has setup take over what was found, as after the button.
fn take(s: &mut App, found: Imported, unread: Vec<Program>) {
    s.teamspeak.reading = true;
    let _ = s.update(Message::TeamSpeak(Msg::TookOver(found, unread)));
    s.sync_fields();
}

/// The one identity most people have comes over with the rest.
fn with_identity(s: &mut App) {
    let id = "a".repeat(40);
    s.identities.kept = vec![Kept {
        id: id.clone(),
        name: "Default".into(),
        uid: "q0Fz7mGQyV1oBk2sW8xTnLrHd4E=".into(),
        level: 29,
    }];
    s.teamspeak.identities = Some(Ok("1 identity added.".into()));
    s.setup.usual = Some(id);
}

/// The first page there is, with no TeamSpeak here.
pub fn setup_name(s: &mut App) {
    begin(s, &[]);
}

/// Continue without a name.
pub fn setup_name_missing(s: &mut App) {
    begin(s, &[]);
    let _ = s.setup_next();
}

/// An address that can't be one.
pub fn setup_address_wrong(s: &mut App) {
    begin(s, &[]);
    s.nickname = "Jan".into();
    s.address = "my server".into();
    s.sync_fields();
    let _ = s.setup_next();
}

/// An invitation pasted as the address, which had the password in it.
pub fn setup_invitation(s: &mut App) {
    begin(s, &[]);
    s.nickname = "Jan".into();
    s.enter_setup_address("ts3server://voice.friday.gg?port=9988&password=friday".into());
    s.sync_fields();
}

pub fn setup_ts6_offer(s: &mut App) {
    begin(s, &[Six]);
}

pub fn setup_ts3_offer(s: &mut App) {
    begin(s, &[Three]);
}

pub fn setup_teamspeak_offer(s: &mut App) {
    begin(s, &[Six, Three]);
}

pub fn setup_teamspeak_importing(s: &mut App) {
    begin(s, &[Six, Three]);
    s.teamspeak.reading = true;
}

/// Neither its settings nor its contacts could be read.
pub fn setup_teamspeak_unread(s: &mut App) {
    begin(s, &[Three]);
    take(s, Imported::default(), vec![Three]);
    s.teamspeak.identities = Some(Err(
        "Can't read TeamSpeak's settings file: another program is using it.".into(),
    ));
    s.contacts_note = Some(Err(
        "Can't read TeamSpeak's settings file: another program is using it.".into(),
    ));
}

pub fn setup_teamspeak_nothing(s: &mut App) {
    begin(s, &[Six]);
    take(s, Imported::default(), Vec::new());
    s.teamspeak.identities = Some(Err(crate::identities::NONE_THERE.into()));
}

pub fn setup_ts3_done(s: &mut App) {
    begin(s, &[Three]);
    let found = found(s, Three, THREE_SERVERS);
    take(s, found, Vec::new());
    with_identity(s);
    s.contacts_note = Some(Ok("2 friends added.".into()));
}

/// All of it came over but the friends and blocked people.
pub fn setup_ts3_problem(s: &mut App) {
    setup_ts3_done(s);
    s.contacts_note = Some(Err(
        "Can't read TeamSpeak's settings file: another program is using it.".into(),
    ));
}

pub fn setup_ts6_done(s: &mut App) {
    begin(s, &[Six]);
    let found = found(s, Six, THREE_SERVERS);
    take(s, found, Vec::new());
    with_identity(s);
}

/// Bookmarks of both programs, the two they share once.
pub fn setup_teamspeak_servers(s: &mut App) {
    begin(s, &[Six, Three]);
    let mut found = found(s, Six, THREE_SERVERS);
    found.bookmarks.extend(bookmarks(
        Three,
        &[
            ("Raid Night", "raid.example.net"),
            (
                "Die Freitagsrunde von 2009 und alle, die noch dabei sind",
                "a-rather-long-host-name.of-a-hosting-company.example.com:10087",
            ),
        ],
    ));
    take(s, found, Vec::new());
    with_identity(s);
}

/// More of them than the window has room for.
pub fn setup_teamspeak_twelve(s: &mut App) {
    setup_ts6_done(s);
    if let Some(taken) = &mut s.teamspeak.taken {
        let more: Vec<(String, String)> = (4..=12)
            .map(|n| (format!("Clan server {n}"), format!("clan-{n}.example.org")))
            .collect();
        let more: Vec<(&str, &str)> = (more.iter())
            .map(|(name, address)| (name.as_str(), address.as_str()))
            .collect();
        taken.bookmarks.extend(bookmarks(Six, &more));
    }
}

/// Push to talk came over from TeamSpeak, and its key can't.
pub fn setup_ts6_audio(s: &mut App) {
    setup_ts6_done(s);
    s.onboarding = Some(Step::Audio);
}

/// The way in for somebody who has an account: it is the first step then.
pub fn setup_sign_in(s: &mut App) {
    begin(s, &[]);
    s.monster.session_read = true;
    let _ = s.setup_sign_in();
}

/// Signed in there, with what came of the account's settings.
fn signed_in_first(s: &mut App, from_account: FromAccount) {
    setup_sign_in(s);
    s.monster.gate = None;
    s.monster.session = Some("scene".into());
    s.monster.me = Some(super::account::scene_me());
    s.setup.from_account = from_account;
}

pub fn setup_sign_in_reading(s: &mut App) {
    signed_in_first(s, FromAccount::Reading);
}

pub fn setup_sign_in_done(s: &mut App) {
    signed_in_first(s, FromAccount::Came(3));
}

/// Nothing was ever saved in the account.
pub fn setup_sign_in_empty(s: &mut App) {
    signed_in_first(s, FromAccount::Empty);
}

pub fn setup_sign_in_failed(s: &mut App) {
    signed_in_first(s, FromAccount::Failed);
}

/// The next step after that: the name and the servers are the account's.
pub fn setup_from_account(s: &mut App) {
    setup_sign_in_done(s);
    s.nickname = "Jan".into();
    s.setup.servers = THREE_SERVERS
        .iter()
        .map(|(name, address)| settings::Server {
            name: (*name).into(),
            ..settings::Server::new(*address)
        })
        .collect();
    s.onboarding = Some(Step::Start);
    s.sync_fields();
}

/// Setup run again with a server saved. Two of TeamSpeak's servers are new here.
pub fn setup_again(s: &mut App) {
    super::saved(s);
    super::account::use_scene_server(s);
    s.shortcuts = None;
    plug_in(s);
    s.redo_setup();
    s.setup.permissions = false;
    s.identities.teamspeak = vec!["TeamSpeak/Default/settings.db".into()];
    let mut found = found(s, Six, THREE_SERVERS);
    found.nickname = None;
    take(s, found, Vec::new());
    with_identity(s);
    s.sync_fields();
}

/// Signed in there, with the identity that came over from TeamSpeak to link as well.
pub fn setup_account_identities(s: &mut App) {
    super::setup::setup_account_signed_in(s);
    let teamspeaks = FoundIdentity {
        source: TEAMSPEAK_SOURCE,
        name: "Default".into(),
        uid: "q0Fz7mGQyV1oBk2sW8xTnLrHd4E=".into(),
        linked: false,
        here: true,
    };
    s.monster.gate = Some(Gate::Identity(vec![
        super::account::own_identity(false),
        teamspeaks,
    ]));
}

/// Settings > Servers, asking TeamSpeak for the servers that aren't saved yet.
pub fn settings_servers_import(s: &mut App) {
    settings_page(s);
    found_for_settings(s, THREE_SERVERS);
}

/// More servers than the window has room for: the list scrolls, its buttons stay.
pub fn settings_servers_import_many(s: &mut App) {
    settings_page(s);
    let servers: Vec<(String, String)> = (1..=40)
        .map(|n| (format!("Clan server {n}"), format!("clan-{n}.example.org")))
        .collect();
    let servers: Vec<(&str, &str)> = (servers.iter())
        .map(|(name, address)| (name.as_str(), address.as_str()))
        .collect();
    found_for_settings(s, &servers);
}

fn found_for_settings(s: &mut App, servers: Bookmarks) {
    s.identities.teamspeak = vec!["TS3Client/settings.db".into()];
    let mut found = Imported {
        bookmarks: bookmarks(Three, servers),
        ..Imported::default()
    };
    let long = &[(
        "Die Freitagsrunde von 2009 und alle, die noch dabei sind",
        "a-rather-long-host-name.of-a-hosting-company.example.com:10087",
    )];
    found.bookmarks.extend(bookmarks(Three, long));
    s.teamspeak.reading = true;
    let _ = s.update(Message::TeamSpeak(Msg::Found(found, Vec::new())));
    s.sync_fields();
}

/// The servers page right after that.
pub fn settings_servers_imported(s: &mut App) {
    settings_page(s);
    s.identities.teamspeak = vec!["TS3Client/settings.db".into()];
    s.servers.push(settings::Server {
        name: "Raid Night".into(),
        ..settings::Server::new("raid.example.net")
    });
    s.teamspeak.note = Some(Ok("1 server added.".into()));
}
