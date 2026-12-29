mod arrival;
mod cans;
mod chat_drafts;
mod chat_lines;
mod chat_records;
mod chat_uploads;
mod connection_health;
mod connections;
mod extra_switches;
mod identity;
mod leaving;
mod microphones;
mod notifications;
mod people;
mod reshares;
mod saving;
mod server_list;
mod servers;
mod settings_file;
mod setup;
mod several_servers;
mod share_options;
mod shared_history;
mod sharing;
mod stream_controls;
mod streams_again;
mod whisper_keys;
mod whisper_lists;
mod whispering;

use super::*;
use tokio::sync::mpsc;

use super::microphone::{MicBack, spoken_list};
use super::notices::{Toast, activity_sound};
use super::resharing::{EndedShares, RESHARE_LOOK, RESHARE_WAIT};
use super::session::{Again, REWATCH_WAIT, REWATCH_WAIT_LOST, WatchRetry};
use super::watching::{ALREADY_LIVE, WATCH_RETRIES, WATCH_RETRY_RESET, retry_watch};
use crate::icons::Icon;
use crate::{
    Task, backend_api, chat, chat_files, contacts_app, secret, server_log, tray, ts3_import,
    ts6_import,
};

/// Starts a pretend connection on `sender` and shows it, as `start` would.
fn live(app: &mut App, sender: mpsc::Sender<client::Command>) -> hub::SessionId {
    let id = hub::SessionId(app.next_session);
    app.next_session += 1;
    let mut session = ServerSession::new(
        id,
        String::new(),
        app.address.trim().to_owned(),
        app.password.clone(),
        app.home.streaming.surfaces.clone(),
        app.home.streaming.visible.clone(),
    );
    session.session = Some(sender);
    app.sessions.push(session);
    app.activate(Some(id));
    id
}

/// A pretend connection with its commands to read.
pub(crate) fn connection(app: &mut App) -> (hub::SessionId, mpsc::Receiver<client::Command>) {
    let (sender, commands) = mpsc::channel(32);
    (live(app, sender), commands)
}

/// TeamSpeak's bookmarks of these servers, and nothing else of it.
fn bookmarked(servers: &[&str]) -> ts6_import::Imported {
    let bookmark = |server: &&str| ts6_import::Bookmark {
        address: (*server).into(),
        ..ts6_import::Bookmark::default()
    };
    ts6_import::Imported {
        bookmarks: servers
            .iter()
            .map(|server| (ts6_import::Program::Six, bookmark(server)))
            .collect(),
        ..ts6_import::Imported::default()
    }
}

pub(super) fn setup_fixture(name: &str) -> (App, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "flexspeak-setup-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let input = audio::DeviceChoice {
        id: "mic-a".into(),
        name: "Microphone A".into(),
    };
    let other = audio::DeviceChoice {
        id: "mic-b".into(),
        name: "Microphone B".into(),
    };
    let output = audio::DeviceChoice {
        id: "speaker".into(),
        name: "Speakers".into(),
    };
    let mut app = App::with_devices(
        audio::Devices {
            inputs: vec![input.clone(), other],
            outputs: vec![output.clone()],
            input: Some(input),
            output: Some(output),
        },
        None,
    );
    app.load_settings(root.join("settings.json"));
    (app, root)
}

/// A saved profile with one server, written to a fresh file.
pub(crate) fn saved_fixture(name: &str) -> (App, PathBuf) {
    let (mut app, root) = setup_fixture(name);
    let path = root.join("settings.json");
    settings::save(
        &path,
        &settings::Settings {
            servers: vec![settings::Server::new("one.example")],
            nickname: "Alex".into(),
            ..settings::Settings::default()
        },
    )
    .unwrap();
    app.load_settings(path);
    assert!(app.onboarding.is_none());
    (app, root)
}

/// The name a server was just asked to call you by.
fn renamed(commands: &mut mpsc::Receiver<client::Command>) -> Option<String> {
    match commands.try_recv() {
        Ok(client::Command::Rename(name)) => Some(name),
        Ok(other) => panic!("{other:?}"),
        Err(_) => None,
    }
}

type Connection = (hub::SessionId, mpsc::Receiver<client::Command>);

fn two_servers() -> (App, Connection, Connection) {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let first = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().name = "First".into();
    let second = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().name = "Second".into();
    let _ = app.update(Message::SwitchServer(first.0));
    assert_eq!(app.active, Some(first.0));
    (app, first, second)
}

/// Muted on each of these, in turn.
fn muted(app: &App, ids: [hub::SessionId; 2]) -> [bool; 2] {
    ids.map(|id| app.session(id).unwrap().muted)
}

fn streaming(app: &mut App, id: hub::SessionId, event: streaming::Event) {
    let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
}

/// One share running on the shown server, key 1, as its publisher reports it.
pub(super) fn share_running(app: &mut App) {
    app.server_mut()
        .streaming
        .update(streaming::Event::Publishing(
            streaming::publishing::Status {
                key: 1,
                active: true,
                ..Default::default()
            },
        ));
}

fn output(id: &str) -> audio::DeviceChoice {
    audio::DeviceChoice {
        id: id.into(),
        name: id.into(),
    }
}

fn shared_source(
    kind: streaming::publishing::SourceKind,
    name: &str,
) -> streaming::publishing::ShareSource {
    streaming::publishing::ShareSource {
        kind,
        name: name.into(),
    }
}

/// Back on a server after an update's restart, with what was shared there. The server isn't
/// the one on screen.
struct Back {
    app: App,
    id: hub::SessionId,
    commands: mpsc::Receiver<client::Command>,
    _other: mpsc::Receiver<client::Command>,
    /// The outputs there now.
    outputs: Vec<audio::DeviceChoice>,
    screen: streaming::publishing::ShareSource,
    second: streaming::publishing::ShareSource,
    game: streaming::publishing::ShareSource,
    notes: streaming::publishing::ShareSource,
}

impl Back {
    fn quality() -> streaming::publishing::Quality {
        streaming::publishing::Quality {
            video_kbps: 7000,
            ..streaming::publishing::Preset::Quality.quality()
        }
    }

    /// In the channel of the shares, `(source, output of its sound)`: 0 is the main screen,
    /// 1 the second one, 7 a game and 8 the notes.
    fn with(shares: &[(u64, Option<&str>)]) -> Self {
        let mut back = Self::in_the_lobby(shares);
        back.enter(4);
        back
    }

    fn in_the_lobby(shares: &[(u64, Option<&str>)]) -> Self {
        use streaming::publishing::SourceKind::{Screen, Window};
        let screen = shared_source(Screen(Some(0)), "Main screen");
        let second = shared_source(Screen(Some(1)), "Screen 2");
        let game = shared_source(Window(7), "Game");
        let notes = shared_source(Window(8), "Notes");
        let mut app = App::with_devices(audio::Devices::default(), None);
        // As at launch: what is there by the time a share goes live counts.
        app.devices.output = Some(output("speakers"));
        app.devices.outputs = vec![output("speakers"), output("headset")];
        app.window_state = |_| streaming::WindowState::Hidden;
        app.monitor = |place| Some(format!("monitor {place}"));
        app.screen_allowed = || true;
        let (id, commands) = connection(&mut app);
        let saved = resume::Server {
            channel: Some(4),
            shares: shares
                .iter()
                .map(|(source, sound)| resume::Share {
                    source: match source {
                        0 => &screen,
                        1 => &second,
                        7 => &game,
                        _ => &notes,
                    }
                    .clone(),
                    monitor: (*source < 2).then(|| format!("monitor {source}")),
                    access: streaming::publishing::Access::Private,
                    quality: Self::quality(),
                    sound: sound.map(output),
                    game: *source == 7,
                })
                .collect(),
            ..resume::Server::default()
        };
        app.server_mut().reshare = Reshare::new(&saved, SystemTime::now());
        app.server_mut().connected = true;
        let (_, other) = connection(&mut app);
        let mut back = Self {
            app,
            id,
            commands,
            _other: other,
            outputs: vec![output("speakers"), output("headset")],
            screen,
            second,
            game,
            notes,
        };
        back.enter(1);
        back
    }

    fn enter(&mut self, channel: u64) {
        let room = |id| client::Channel {
            id,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        let state = client::Snapshot {
            server_version: "6.0.0".into(),
            channels: vec![room(1), room(4)],
            current: Some(room(channel)),
            ..client::Snapshot::default()
        };
        let _ = self
            .app
            .update(Message::Backend(self.id, client::Event::State(state)));
    }

    fn session(&mut self) -> &mut ServerSession {
        self.app.session_mut(self.id).unwrap()
    }

    fn waits(&mut self) -> bool {
        self.session().reshare.is_some()
    }

    /// Whether the sources are looked through, this long from now.
    fn looks(&mut self, later: std::time::Duration) -> bool {
        !self.app.share_again(Instant::now() + later).is_empty()
    }

    /// What can be shared, as a look brings it back.
    fn find(&mut self, found: &[&streaming::publishing::ShareSource]) {
        let found = Shareable {
            sources: found.iter().map(|source| (*source).clone()).collect(),
            outputs: self.outputs.clone(),
        };
        let _ = self.app.update(Message::ShareAgain(self.id, Ok(found)));
    }

    /// What was put on air since the last call.
    fn started(&mut self) -> Vec<streaming::publishing::Options> {
        let mut started = Vec::new();
        while let Ok(command) = self.commands.try_recv() {
            match command {
                client::Command::ResumeSharing(4, options) => started.push(options),
                client::Command::ResumeSharing(..) => panic!("another channel"),
                client::Command::StartSharing(_) => panic!("not a share of your own"),
                _ => {}
            }
        }
        started
    }

    fn notice(&self, source: Source) -> Option<&str> {
        self.app
            .alerts
            .visible()
            .iter()
            .find(|alert| alert.source == source)
            .map(|alert| alert.detail.as_str())
    }

    fn told(&self) -> Option<&str> {
        self.notice(Source::StreamResume)
    }
}

/// Someone in a channel of its own on that server.
fn person(app: &mut App, server: hub::SessionId, id: u16, uid: &str) {
    let channels = &mut app.session_mut(server).unwrap().state.channels;
    channels.push(client::Channel {
        id: u64::from(id),
        members: vec![client::Member {
            id,
            uid: uid.into(),
            name: uid.to_uppercase(),
            ..Default::default()
        }],
        ..Default::default()
    });
}

fn moderation_app() -> (App, mpsc::Receiver<client::Command>) {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (_, commands) = connection(&mut app);
    let person = |id: u16, is_self: bool, groups: &[u64], channel_group: u64| client::Member {
        id,
        name: format!("Person {id}"),
        is_self,
        server_groups: groups.to_vec(),
        channel_group,
        ..Default::default()
    };
    app.server_mut().connected = true;
    app.server_mut().state.channels = vec![client::Channel {
        id: 1,
        members: vec![
            person(1, true, &[], 5),
            person(2, false, &[7, 8], 5),
            person(3, false, &[8], 6),
        ],
        ..Default::default()
    }];
    (app, commands)
}

/// The servers the notice names whose people hear you.
fn said(app: &App) -> Vec<hub::SessionId> {
    let on = app.ui.mic_open.as_ref();
    on.map_or(Vec::new(), |on| on.servers.clone())
}

/// A live session in Lobby with Mara and Theo, and an empty Games channel.
fn session_fixture() -> (App, mpsc::Receiver<client::Command>) {
    let mut app = App::with_devices(audio::Devices::default(), None);
    // It starts folded; most of what these tests check happens with it open.
    app.chat_options.hidden = false;
    let (sender, commands) = mpsc::channel(16);
    live(&mut app, sender);
    app.server_mut().connected = true;
    let person = |id: u16, name: &str, is_self: bool, can_move: Option<bool>| client::Member {
        id,
        uid: format!("uid-{id}"),
        name: name.into(),
        is_self,
        mic_muted: false,
        sound_muted: false,
        can_poke: Some(true),
        can_move,
        ..Default::default()
    };
    let lobby = client::Channel {
        id: 1,
        name: "Lobby".into(),
        join_access: client::JoinAccess::Allowed,
        members: vec![
            person(1, "Me", true, None),
            person(2, "Mara", false, Some(true)),
            person(3, "Theo", false, Some(false)),
        ],
        ..Default::default()
    };
    let games = client::Channel {
        id: 2,
        name: "Games".into(),
        join_access: client::JoinAccess::Allowed,
        ..Default::default()
    };
    app.server_mut().state.channels = vec![lobby.clone(), games];
    app.server_mut().state.current = Some(lobby);
    (app, commands)
}

/// An app with a valid saved profile written to a temporary settings file.
fn saved_app(name: &str) -> (App, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "flexspeak-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::with_devices(audio::Devices::default(), None);
    let saved = settings::Settings {
        servers: vec![settings::Server::new("ts.example")],
        nickname: "Ada".into(),
        ..settings::Settings::default()
    };
    app.settings_path = Some(root.join("settings.json"));
    settings::save(app.settings_path.as_deref().unwrap(), &saved).unwrap();
    app.apply_settings(saved);
    (app, root)
}

pub(super) fn on_disk(app: &App) -> settings::Settings {
    settings::load(app.settings_path.as_deref().unwrap())
        .unwrap()
        .unwrap()
}

/// The app of somebody with the Monster page on, which it isn't for new people.
fn monster_fan() -> App {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.extras.monster = Some(true);
    app
}

/// Connected as "Me" (uid `ab01ff10`), with the collection on this computer.
pub(crate) fn collecting(linked: bool) -> (App, mpsc::Receiver<client::Command>) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (mut app, commands) = session_fixture();
    for channel in &mut app.server_mut().state.channels {
        for member in &mut channel.members {
            if member.is_self {
                member.uid = "ab01ff10".into();
            }
        }
    }
    app.monster.open(None);
    app.monster.me = Some(monster::api::Me {
        id: 1,
        name: "me".into(),
        needs_name: false,
        email: "me@example.com".into(),
        hidden: false,
        imported: true,
        identities: if linked {
            vec![monster::api::LinkedIdentity {
                uid: STANDARD.encode([0xab_u8, 0x01, 0xff, 0x10]),
                source: "Flexspeak".into(),
                linked_at: 0,
            }]
        } else {
            Vec::new()
        },
    });
    (app, commands)
}

/// The lines sent to a channel since the last look.
fn told(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            // Never server chat, whatever the rarity: most people may not write there.
            // And nothing waits on it, since the chat didn't send it.
            client::Command::Chat(client::ChatTarget::Channel, text, None) => Some(text),
            client::Command::Chat(..) => panic!("told in the wrong place"),
            _ => None,
        })
        .collect()
}

pub(crate) fn chat_event(scope: chat::Scope, from: &str, text: &str, own: bool) -> client::Event {
    client::Event::Chat(chat::Incoming {
        scope,
        own,
        sender: 0,
        who: String::new(),
        uid: String::new(),
        channel: 1,
        from: from.into(),
        peer: "Mara".into(),
        text: text.into(),
    })
}
