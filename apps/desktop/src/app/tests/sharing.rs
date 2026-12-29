//! Sharing your screen as the whole app plays it through: what the dialog holds and keeps, what is
//! asked of the client, and what you are told when a share doesn't start or ends.

use super::connection;
use super::*;
use client::ActivityKind;
use streaming::publishing::{
    Access, Ending, Options, Preset, ShareDefaults, ShareSource, SourceGroup, SourceKind, Status,
};

/// Connected to a server that carries streams, in its Lobby (channel 1) with another room (4), on
/// a computer with speakers and a headset.
struct Desk {
    app: App,
    id: hub::SessionId,
    commands: mpsc::Receiver<client::Command>,
}

const LOBBY: u64 = 1;
const RAID: u64 = 4;

fn output(id: &str) -> audio::DeviceChoice {
    audio::DeviceChoice {
        id: id.into(),
        name: id.into(),
    }
}

fn source(kind: SourceKind, name: &str) -> ShareSource {
    ShareSource {
        kind,
        name: name.into(),
    }
}

fn screen() -> ShareSource {
    source(SourceKind::Screen(Some(0)), "Main screen")
}

fn second_screen() -> ShareSource {
    source(SourceKind::Screen(Some(1)), "Screen 2")
}

fn factorio() -> ShareSource {
    source(SourceKind::Window(7), "Factorio")
}

fn camera() -> ShareSource {
    source(SourceKind::Camera("desk".into()), "Camera · Desk")
}

/// A share as it runs, with your PC's sound from `sound` or without any.
fn live(key: u64, source: &ShareSource, sound: Option<&str>) -> Status {
    Status {
        key,
        active: true,
        live: true,
        source: source.name.clone(),
        kind: Some(source.kind.clone()),
        access: Access::Public,
        output: sound.map(output),
        system_audio: sound.is_some(),
        stop: Some(streaming::ended_share()),
        ..Status::default()
    }
}

/// The last there is of it.
fn over(mut share: Status, ending: Option<Ending>) -> Status {
    (share.active, share.live) = (false, false);
    share.ending = ending;
    share
}

impl Desk {
    fn new() -> Self {
        let devices = audio::Devices {
            outputs: vec![output("speakers"), output("headset")],
            output: Some(output("speakers")),
            ..audio::Devices::default()
        };
        let mut app = App::with_devices(devices, None);
        app.tab = Tab::Home;
        app.screen_allowed = || true;
        app.window_state = |_| streaming::WindowState::Shown;
        app.monitor = |place| Some(format!("monitor {place}"));
        let (id, commands) = connection(&mut app);
        app.server_mut().connected = true;
        let mut desk = Self { app, id, commands };
        desk.enter(LOBBY);
        desk
    }

    fn does(&mut self, message: Message) {
        let _ = self.app.update(message);
    }

    fn tell(&mut self, event: client::Event) {
        self.does(Message::Backend(self.id, event));
    }

    fn enter(&mut self, channel: u64) {
        let room = |id| client::Channel {
            id,
            name: if id == LOBBY { "Lobby" } else { "Raid night" }.into(),
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        self.tell(client::Event::State(client::Snapshot {
            server_version: "6.0.0".into(),
            channels: vec![room(LOBBY), room(RAID)],
            current: Some(room(channel)),
            ..client::Snapshot::default()
        }));
    }

    /// What the server says of you as you turn up in another channel.
    fn went(&mut self, kind: ActivityKind) {
        self.tell(client::Event::Activity(vec![client::Activity {
            kind,
            name: "Me".into(),
            uid: String::new(),
            by: client::By::default(),
            channel: "Raid night".into(),
            is_self: true,
            entered_yours: false,
            left_yours: false,
        }]));
    }

    fn publish(&mut self, status: Status) {
        let event = streaming::Event::Publishing(status);
        self.tell(client::Event::Streaming(event));
    }

    fn sharing(&mut self) -> &mut streaming::publishing::Ui {
        let session = self.app.session_mut(self.id).unwrap();
        &mut session.streaming.sharing
    }

    /// The dialog for the next share, with what there is to choose from.
    fn choose_from(&mut self, sources: &[ShareSource]) {
        self.does(Message::OpenShare(None));
        self.does(Message::ShareSources(Ok(sources.to_vec())));
    }

    fn dialog_open(&self) -> bool {
        self.app.server().streaming.share_open
    }

    /// What was started since the last look.
    fn started(&mut self) -> Vec<Options> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                client::Command::StartSharing(options) => Some(options),
                _ => None,
            })
            .collect()
    }

    /// Where the sound of share `key` was last asked from, if it was asked for anything.
    fn configured(&mut self, key: u64) -> Option<Option<audio::DeviceChoice>> {
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                client::Command::ConfigureSharing(share, live) if share == key => Some(live.audio),
                _ => None,
            })
            .last()
    }

    /// Every notice on screen, by its source, with what it says.
    fn told(&self) -> Vec<(Source, String)> {
        let visible = self.app.alerts.visible();
        let alerts = visible.iter();
        alerts
            .map(|alert| (alert.source, alert.detail.clone()))
            .collect()
    }

    fn ended(&self) -> Option<&EndedShares> {
        self.app.session(self.id)?.ended_shares.as_ref()
    }

    /// Presses Share Again, and gives it what is there now. What goes live again, and where.
    fn share_again(&mut self, found: &[ShareSource]) -> Vec<(u64, Options)> {
        self.does(Message::EndedShares(self.id, true));
        let found = Shareable {
            sources: found.to_vec(),
            outputs: self.app.devices.outputs.clone(),
        };
        self.does(Message::ShareAgain(self.id, Ok(found)));
        std::iter::from_fn(|| self.commands.try_recv().ok())
            .filter_map(|command| match command {
                client::Command::ResumeSharing(channel, options) => Some((channel, options)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn looking_at_a_camera_leaves_the_sound_as_you_had_it() {
    let mut desk = Desk::new();
    assert!(desk.app.share_defaults.audio, "on until you say otherwise");
    desk.choose_from(&[screen(), factorio(), camera()]);
    assert_eq!(desk.sharing().selected, Some(screen()));
    desk.does(Message::ShareGroup(SourceGroup::Camera));
    assert_eq!(desk.sharing().selected, Some(camera()));
    assert!(!desk.sharing().audio, "a camera starts without");
    // On the way back it is on again, by whichever way.
    desk.does(Message::ShareGroup(SourceGroup::Screen));
    assert!(desk.sharing().audio);
    desk.does(Message::ShareSource(camera()));
    desk.does(Message::ShareSource(factorio()));
    assert!(desk.sharing().audio);
    desk.does(Message::StartSharing);
    assert_eq!(desk.started()[0].audio, Some(output("speakers")));

    // Closed instead, on the camera or back on a screen, the next share still has it.
    for back in [false, true] {
        desk.choose_from(&[screen(), camera()]);
        desk.does(Message::ShareSource(camera()));
        if back {
            desk.does(Message::ShareSource(screen()));
        }
        desk.does(Message::CloseShare);
        assert!(desk.app.share_defaults.audio);
        assert!(desk.app.edited_settings().share.audio);
    }

    // The camera is unplugged while it is chosen: the dialog goes back to the screen by itself.
    desk.choose_from(&[screen(), camera()]);
    desk.does(Message::ShareSource(camera()));
    desk.does(Message::ShareSources(Ok(vec![screen()])));
    assert_eq!(desk.sharing().selected, Some(screen()));
    assert!(desk.sharing().audio);
}

#[test]
fn only_switching_the_sound_changes_what_the_next_share_starts_with() {
    let mut desk = Desk::new();
    desk.choose_from(&[screen(), camera()]);
    desk.does(Message::ShareAudio(false));
    assert!(!desk.app.share_defaults.audio, "kept at once, as it is one");
    desk.does(Message::ShareSource(camera()));
    desk.does(Message::ShareAudio(true));
    assert!(!desk.app.share_defaults.audio, "for the camera only");
    desk.does(Message::ShareSource(screen()));
    assert!(!desk.sharing().audio, "off, as you left it");
    desk.does(Message::ShareAudio(true));
    desk.does(Message::CloseShare);
    assert!(desk.app.share_defaults.audio);
}

/// One-click shares are public, whatever the dialog says.
#[test]
fn closing_a_running_shares_options_keeps_nothing_of_it_but_a_quality_you_picked() {
    let mut desk = Desk::new();
    let before = desk.app.share_defaults;
    assert_eq!(before.access, Access::Private);
    let quality = Preset::Performance.quality();
    desk.publish(Status {
        quality,
        ..live(1, &screen(), None)
    });
    desk.does(Message::OpenShare(Some(1)));
    assert_eq!(desk.sharing().access, Access::Public);
    desk.does(Message::CloseShare);
    assert_eq!(desk.app.share_defaults, before);

    // A second share beside one with sound is silent for that reason alone.
    desk.publish(live(1, &screen(), Some("speakers")));
    desk.publish(live(2, &factorio(), None));
    desk.does(Message::OpenShare(Some(2)));
    desk.publish(over(live(1, &screen(), None), None));
    desk.does(Message::CloseShare);
    assert_eq!(desk.app.share_defaults, before);

    // What you do change there counts, and only that.
    desk.does(Message::OpenShare(Some(2)));
    desk.does(Message::ShareQuality(quality));
    desk.does(Message::CloseShare);
    let kept = ShareDefaults { quality, ..before };
    assert_eq!(desk.app.share_defaults, kept);
}

/// Without its share it would turn into an empty dialog for the next one.
#[test]
fn a_running_shares_options_close_with_it() {
    for ending in [None, Some(Ending::LeftChannel), Some(Ending::ByServer)] {
        let mut desk = Desk::new();
        let before = desk.app.share_defaults;
        for (key, source) in [(1, screen()), (2, factorio())] {
            desk.publish(live(key, &source, None));
        }
        desk.does(Message::OpenShare(Some(2)));
        desk.app.ui.open = Some("share-resolution");
        desk.publish(over(live(1, &screen(), None), ending));
        assert!(desk.dialog_open(), "it shows the other one");
        desk.publish(over(live(2, &factorio(), None), ending));
        assert!(!desk.dialog_open());
        assert_eq!((desk.sharing().editing, desk.app.ui.open), (None, None));
        assert_eq!(desk.app.share_defaults, before);
    }
    // The dialog for the next share stays, whatever ends meanwhile.
    let mut desk = Desk::new();
    desk.publish(live(1, &screen(), None));
    desk.does(Message::OpenShare(None));
    desk.publish(over(live(1, &screen(), None), None));
    assert!(desk.dialog_open());
}

#[test]
fn every_opening_looks_for_what_there_is_now() {
    let mut desk = Desk::new();
    desk.choose_from(&[screen(), factorio()]);
    desk.does(Message::ShareSource(factorio()));
    desk.does(Message::CloseShare);
    // It looks again, and shows what it knows until it has the answer.
    desk.does(Message::OpenShare(None));
    assert!(desk.sharing().loading);
    assert_eq!(desk.sharing().sources, [screen(), factorio()]);
    let notes = source(SourceKind::Window(9), "Notes");
    let renamed = source(SourceKind::Window(7), "Factorio - Nauvis");
    let now = [screen(), notes, renamed.clone()];
    desk.does(Message::ShareSources(Ok(now.to_vec())));
    assert_eq!(desk.sharing().sources, now);
    assert_eq!(desk.sharing().selected, Some(renamed), "still the same one");
    desk.does(Message::CloseShare);

    // Going live doesn't wait for the answer either, and closes the dialog.
    desk.does(Message::OpenShare(None));
    desk.does(Message::StartSharing);
    let started = desk.started();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].source.kind, SourceKind::Window(7));
    assert!(!desk.dialog_open());
}

/// A headset plugged in since shows among the outputs without a trip to Settings.
#[test]
fn the_dialog_looks_which_outputs_there_are_by_now() {
    let mut desk = Desk::new();
    let looks = |desk: &mut Desk, message| {
        desk.does(message);
        std::mem::take(&mut desk.app.ui.reading_devices)
    };
    assert!(looks(&mut desk, Message::OpenShare(None)));
    desk.does(Message::ShareSources(Ok(vec![screen()])));
    assert!(looks(&mut desk, Message::RefreshShareSources));
    desk.does(Message::CloseShare);
    // Also for a share that runs.
    desk.publish(live(1, &screen(), Some("speakers")));
    assert!(looks(&mut desk, Message::OpenShare(Some(1))));
}

#[test]
fn a_share_that_cant_start_is_never_called_one_that_stopped() {
    let mut desk = Desk::new();
    desk.does(Message::OpenShare(None));
    let error = "EnumDisplayMonitors: Zugriff verweigert (os error 5)";
    desk.does(Message::ShareSources(Err(error.into())));
    let words = "Your screens and windows couldn't be listed. Try again.";
    assert_eq!(desk.told(), [(Source::StreamStart, words.into())]);
    // Another try takes it away.
    desk.does(Message::RefreshShareSources);
    assert!(desk.told().is_empty());

    // So does a share that starts, and the notice about the last one goes as well.
    for source in [Source::StreamStart, Source::StreamPublish] {
        desk.tell(client::Event::Warning {
            source,
            detail: "The window was closed.".into(),
        });
    }
    assert_eq!(desk.told().len(), 2);
    desk.does(Message::QuickShare(screen()));
    assert!(desk.told().is_empty());
}

#[test]
fn without_a_sound_output_a_share_starts_silent_and_says_so() {
    let mut desk = Desk::new();
    desk.app.devices = audio::Devices::default();
    let silent = || [(Source::StreamAudio, NO_SYSTEM_AUDIO_DEVICE.to_owned())];
    desk.does(Message::QuickShare(screen()));
    assert_eq!(desk.started()[0].audio, None);
    assert_eq!(desk.told(), silent());
    // From the dialog, too, and after the notice was closed. The sound is still wanted.
    let notice = desk.app.alerts.visible()[0].id;
    desk.does(Message::DismissAlert(notice));
    desk.choose_from(&[screen()]);
    desk.does(Message::StartSharing);
    assert_eq!(desk.started()[0].audio, None);
    assert_eq!(desk.told(), silent());
    assert!(desk.app.share_defaults.audio);

    // A share that goes without by your own choice has nothing to say.
    desk.app.alerts = Alerts::default();
    desk.does(Message::ShareSound(false));
    desk.does(Message::QuickShare(screen()));
    assert_eq!(desk.started().len(), 1);
    assert!(desk.told().is_empty());
}

/// The card says that the share goes on, so it goes with the last one.
#[test]
fn what_is_said_of_a_shares_sound_goes_with_the_share() {
    let mut desk = Desk::new();
    let silent = client::Event::Warning {
        source: Source::StreamAudio,
        detail: "It can't be recorded right now.".into(),
    };
    desk.publish(live(1, &screen(), Some("speakers")));
    desk.publish(live(2, &factorio(), None));
    desk.tell(silent);
    assert_eq!(desk.told().len(), 1);
    desk.publish(over(live(2, &factorio(), None), None));
    assert_eq!(desk.told().len(), 1, "the other one goes on");
    desk.publish(over(live(1, &screen(), Some("speakers")), None));
    assert!(desk.told().is_empty());
}

/// With none picked, a share takes the sound of the output the system uses by now, which is
/// where a game plays, and not of the one it used as Flexspeak started.
#[test]
fn a_share_follows_the_systems_default_output_until_one_is_picked() {
    let mut desk = Desk::new();
    desk.app.list_devices = || {
        Ok(audio::Devices {
            outputs: vec![output("speakers"), output("headset")],
            output: Some(output("headset")),
            ..audio::Devices::default()
        })
    };
    desk.does(Message::QuickShare(screen()));
    assert_eq!(desk.started()[0].audio, Some(output("headset")));
    desk.does(Message::OpenShare(None));
    desk.does(Message::ShareAudioOutput(output("speakers")));
    desk.does(Message::CloseShare);
    desk.does(Message::QuickShare(screen()));
    assert_eq!(desk.started()[0].audio, Some(output("speakers")));
}

/// The output of a share's sound is its own: what is picked for one leaves the others alone.
#[test]
fn each_share_keeps_the_output_its_sound_comes_from() {
    let mut desk = Desk::new();
    desk.publish(live(1, &screen(), Some("headset")));
    // Another one is picked for the next share, which is remembered on this computer.
    desk.choose_from(&[factorio()]);
    desk.does(Message::ShareAudioOutput(output("usb")));
    assert_eq!(desk.app.share_sound_output(), Some(output("usb")));
    assert_eq!(desk.app.edited_settings().share_output, Some(output("usb")));
    desk.does(Message::CloseShare);

    desk.does(Message::OpenShare(Some(1)));
    desk.does(Message::ShareFrameRate(24));
    assert_eq!(desk.configured(1), Some(Some(output("headset"))));
    desk.does(Message::CloseShare);
    // Off and on again, from the button and from the dialog, it is the same one.
    for dialog in [false, true] {
        let switch = |on| match dialog {
            true => Message::ShareAudio(on),
            false => Message::ShareSystemAudio(1, on),
        };
        if dialog {
            desk.does(Message::OpenShare(Some(1)));
        }
        desk.does(switch(false));
        assert_eq!(desk.configured(1), Some(None));
        desk.publish(Status {
            system_audio: false,
            ..live(1, &screen(), Some("headset"))
        });
        desk.does(switch(true));
        assert_eq!(desk.configured(1), Some(Some(output("headset"))));
        desk.publish(live(1, &screen(), Some("headset")));
        desk.does(Message::CloseShare);
    }
    assert_eq!(desk.app.edited_settings().share_output, Some(output("usb")));

    // The next one takes what was picked last, plugged in or not; the system's default isn't kept,
    // so a share goes on following that.
    desk.publish(over(live(1, &screen(), None), None));
    desk.does(Message::QuickShare(screen()));
    assert_eq!(desk.started()[0].audio, Some(output("usb")));
    desk.does(Message::OpenShare(None));
    desk.does(Message::ShareAudioOutput(output("speakers")));
    assert_eq!(desk.app.edited_settings().share_output, None);
    assert_eq!(desk.app.share_sound_output(), Some(output("speakers")));
}

#[test]
fn a_share_left_behind_goes_on_in_the_new_channel_as_it_was() {
    let mut desk = Desk::new();
    let share = Status {
        access: Access::Private,
        quality: Preset::Performance.quality(),
        ..live(1, &factorio(), Some("headset"))
    };
    desk.publish(share.clone());
    desk.went(ActivityKind::Switched);
    desk.enter(RAID);
    assert!(desk.ended().is_none(), "it hasn't ended yet");
    desk.publish(over(share, Some(Ending::LeftChannel)));
    let ended = desk.ended().unwrap();
    assert_eq!(ended.by, ShareEnd::ChangedChannels);
    assert_eq!(ended.names, ["Factorio"]);
    assert!(desk.told().is_empty(), "the card says it all");

    let again = desk.share_again(&[screen(), factorio()]);
    let [(channel, options)] = again.as_slice() else {
        panic!("{again:?}");
    };
    assert_eq!((*channel, &options.source), (RAID, &factorio()));
    assert_eq!(options.audio, Some(output("headset")));
    assert_eq!(options.access, Access::Private);
    assert_eq!(options.quality, Preset::Performance.quality());
    assert!(desk.ended().is_none() && desk.told().is_empty());

    // What ends that one is another matter, however soon.
    desk.publish(live(2, &factorio(), None));
    desk.publish(over(live(2, &factorio(), None), Some(Ending::ByServer)));
    assert_eq!(desk.ended().unwrap().by, ShareEnd::ByServer);
}

#[test]
fn the_card_names_who_ended_a_share_and_goes_when_it_should() {
    let left = |how: Option<ActivityKind>, first: bool, ending| {
        let mut desk = Desk::new();
        desk.publish(live(1, &screen(), None));
        let share = over(live(1, &screen(), None), Some(ending));
        // The server's word on the share may come before the one on you.
        if first {
            desk.publish(share.clone());
        }
        if let Some(how) = how {
            desk.went(how);
            desk.enter(RAID);
        }
        if !first {
            desk.publish(share);
        }
        desk
    };
    for first in [false, true] {
        for (how, by) in [
            (ActivityKind::Switched, ShareEnd::ChangedChannels),
            (ActivityKind::Moved, ShareEnd::Moved),
            (ActivityKind::KickedFromChannel, ShareEnd::Kicked),
        ] {
            let desk = left(Some(how), first, Ending::ByServer);
            assert_eq!(desk.ended().unwrap().by, by, "{first}");
        }
    }
    let ended = || left(None, true, Ending::ByServer);
    assert_eq!(ended().ended().unwrap().by, ShareEnd::ByServer);
    assert_eq!(ended().ended().unwrap().names, ["your screen"]);

    type Over = fn(&mut Desk);
    let overs: [(&str, Over); 3] = [
        ("closed", |desk| {
            desk.does(Message::EndedShares(desk.id, false));
        }),
        ("another share", |desk| {
            desk.does(Message::QuickShare(screen()));
        }),
        ("the connection", |desk| {
            desk.tell(client::Event::Status(client::CONNECTION_LOST.into()));
        }),
    ];
    for (what, over) in overs {
        let mut desk = ended();
        over(&mut desk);
        assert!(desk.ended().is_none(), "{what}");
    }

    // One you stopped yourself needs no card, not even when you leave right after.
    let mut desk = Desk::new();
    desk.publish(live(1, &screen(), None));
    desk.publish(over(live(1, &screen(), None), None));
    assert!(desk.ended().is_none());
    let stopping = Status {
        stop: Some(streaming::stopped_share()),
        ..live(1, &screen(), None)
    };
    desk.publish(stopping.clone());
    desk.publish(over(stopping, Some(Ending::LeftChannel)));
    assert!(desk.ended().is_none());
}

#[test]
fn shares_that_end_together_are_one_card_and_come_back_together() {
    let mut desk = Desk::new();
    let shares = [
        live(1, &screen(), Some("speakers")),
        live(2, &second_screen(), None),
        live(3, &factorio(), None),
    ];
    for share in &shares {
        desk.publish(share.clone());
    }
    desk.went(ActivityKind::Moved);
    desk.enter(RAID);
    for share in shares {
        desk.publish(over(share, Some(Ending::LeftChannel)));
    }
    let ended = desk.ended().unwrap();
    assert_eq!(ended.names, ["your screen", "your screen", "Factorio"]);
    // One of the screens was unplugged since: the others go on, and it is said.
    let again = desk.share_again(&[screen(), factorio()]);
    let kinds: Vec<_> = again.iter().map(|(_, share)| &share.source.kind).collect();
    assert_eq!(kinds, [&screen().kind, &factorio().kind]);
    let told = desk.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, Source::StreamResume);
}

/// A Mac's own picker asks anew each time, so there is nothing to start by itself.
#[test]
fn a_share_without_anything_to_go_by_opens_the_dialog_where_it_ran() {
    let mut desk = Desk::new();
    let picked = source(SourceKind::Screen(None), "Screen or window");
    desk.publish(live(1, &picked, None));
    desk.publish(over(live(1, &picked, None), Some(Ending::ByServer)));
    assert!(desk.ended().unwrap().shares.is_empty());
    // By now you look at another server.
    let _other = connection(&mut desk.app);
    desk.app.server_mut().connected = true;
    assert_ne!(desk.app.active, Some(desk.id));
    assert!(desk.share_again(&[]).is_empty());
    assert_eq!(desk.app.active, Some(desk.id));
    assert!(desk.dialog_open() && desk.sharing().editing.is_none());
}

#[test]
fn the_dialog_asks_for_what_cant_come_back_by_itself() {
    let mut desk = Desk::new();
    let picked = source(SourceKind::Screen(None), "Screen or window");
    let shares = [live(1, &picked, None), live(2, &camera(), None)];
    for share in &shares {
        desk.publish(share.clone());
    }
    for share in shares {
        desk.publish(over(share, Some(Ending::ByServer)));
    }
    let ended = desk.ended().unwrap();
    assert!(ended.asks() && ended.shares.len() == 1);
    let again = desk.share_again(&[camera()]);
    assert_eq!(again.len(), 1, "the camera goes on");
    assert_eq!(again[0].1.source.kind, camera().kind);
    assert!(desk.dialog_open() && desk.sharing().editing.is_none());
}

/// A list asked for before can come once the options of a running share are open.
#[test]
fn a_late_list_changes_nothing_in_a_running_shares_options() {
    let mut desk = Desk::new();
    desk.does(Message::OpenShare(None));
    desk.publish(live(1, &camera(), Some("speakers")));
    desk.does(Message::OpenShare(Some(1)));
    assert!(desk.sharing().editing.is_some());
    let was = (desk.sharing().selected.clone(), desk.sharing().audio);
    desk.does(Message::ShareSources(Ok(vec![screen(), factorio()])));
    assert_eq!((desk.sharing().selected.clone(), desk.sharing().audio), was);
    assert_eq!(desk.sharing().sources, [screen(), factorio()]);
    // Neither is anything asked of the share.
    assert_eq!(desk.configured(1), None);
}

#[test]
fn what_happens_on_another_server_leaves_the_dialog_on_this_one_alone() {
    let mut desk = Desk::new();
    desk.publish(live(1, &screen(), None));
    let (other, _commands) = connection(&mut desk.app);
    let session = desk.app.session_mut(other).unwrap();
    session.connected = true;
    session.state.server_version = "6.0.0".into();
    let here = streaming::Event::Publishing(live(1, &factorio(), None));
    desk.does(Message::Backend(other, client::Event::Streaming(here)));
    desk.does(Message::OpenShare(Some(1)));
    assert!(desk.dialog_open());
    // The share over there has the same number.
    desk.publish(over(live(1, &screen(), None), Some(Ending::ByServer)));
    assert!(desk.dialog_open());
    // Shared again, it goes on over there, and you stay here.
    let again = desk.share_again(&[screen()]);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].0, LOBBY);
    assert_eq!(desk.app.active, Some(other));
}

#[test]
fn an_answer_to_a_viewer_goes_to_the_server_they_asked_on() {
    let mut desk = Desk::new();
    let asked = |viewers: &[u16]| Status {
        requests: viewers.iter().map(|id| (*id, format!("V{id}"))).collect(),
        ..live(1, &screen(), None)
    };
    desk.publish(asked(&[]));
    let (_, mut other) = connection(&mut desk.app);
    while desk.commands.try_recv().is_ok() {}
    // The window shows it itself while it is in front, whichever server is on screen.
    desk.publish(asked(&[5]));
    assert!(desk.app.shown_toasts.is_empty());
    desk.does(Message::DecideViewer(desk.id, 1, 5, true));
    assert!(matches!(
        desk.commands.try_recv(),
        Ok(client::Command::DecideViewer(1, 5, true))
    ));
    assert!(!matches!(
        other.try_recv(),
        Ok(client::Command::DecideViewer(..))
    ));
    desk.does(Message::WindowFocus(false));
    desk.publish(asked(&[5, 6]));
    assert_eq!(desk.app.shown_toasts.len(), 1);
}

#[test]
fn switching_the_dialog_to_a_kind_picks_one_that_is_not_live() {
    let mut desk = Desk::new();
    desk.app.ui.quick_sources = vec![screen()];
    desk.publish(live(1, &screen(), None));
    let all = [screen(), second_screen(), factorio(), camera()];
    desk.choose_from(&all);
    assert_eq!(desk.sharing().selected, Some(camera()), "the usual pair");
    desk.does(Message::ShareGroup(SourceGroup::Screen));
    assert_eq!(desk.sharing().selected, Some(second_screen()));
    // Looking again leaves the kind, though the screen chosen first was unplugged.
    desk.does(Message::ShareSources(Ok(vec![screen(), camera()])));
    assert_eq!(desk.sharing().selected, None);
    desk.does(Message::ShareSources(Ok(all.to_vec())));
    assert_eq!(desk.sharing().selected, Some(second_screen()));
    // A window still waits for you, unless it is a game.
    desk.does(Message::ShareGroup(SourceGroup::Window));
    assert_eq!(desk.sharing().selected, None);
    desk.does(Message::ShareSources(Ok(all.to_vec())));
    assert_eq!(desk.sharing().selected, None);
}

#[test]
fn private_counts_for_one_press_once_you_picked_it_and_until_you_pick_public() {
    let mut desk = Desk::new();
    let access = |desk: &mut Desk| {
        desk.does(Message::QuickShare(screen()));
        desk.started()[0].access
    };
    // The dialog starts on Private, which nobody picked; closing it keeps that.
    desk.does(Message::OpenShare(None));
    assert_eq!(desk.sharing().access, Access::Private);
    desk.does(Message::CloseShare);
    assert_eq!(access(&mut desk), Access::Public);

    desk.does(Message::OpenShare(None));
    desk.does(Message::ShareAccess(Access::Private));
    desk.does(Message::CloseShare);
    assert_eq!(access(&mut desk), Access::Private);
    let saved = desk.app.edited_settings();
    let mut later = Desk::new();
    later.app.apply_settings(saved);
    assert_eq!(access(&mut later), Access::Private, "after a restart too");

    // What a running share has isn't a choice for the next one.
    later.publish(live(1, &screen(), None));
    later.does(Message::OpenShare(Some(1)));
    later.does(Message::ShareAccess(Access::Public));
    later.does(Message::CloseShare);
    later.publish(over(live(1, &screen(), None), None));
    assert_eq!(access(&mut later), Access::Private);

    later.does(Message::OpenShare(None));
    later.does(Message::ShareAccess(Access::Public));
    later.does(Message::CloseShare);
    assert_eq!(access(&mut later), Access::Public);
}

#[test]
fn a_share_that_broke_off_can_be_shared_again_as_it_was() {
    let mut desk = Desk::new();
    let share = Status {
        access: Access::Private,
        ..live(1, &factorio(), Some("headset"))
    };
    desk.publish(share.clone());
    // However recently you came here: that isn't what ended it.
    desk.went(ActivityKind::Switched);
    desk.publish(over(share, Some(Ending::Failed)));
    let ended = desk.ended().unwrap();
    assert_eq!((ended.by, ended.shares.len()), (ShareEnd::Failed, 1));
    desk.tell(client::Event::Warning {
        source: Source::StreamPublish,
        detail: "The capture stopped working. You can share it again.".into(),
    });
    assert_eq!(desk.told().len(), 1);
    let again = desk.share_again(&[factorio()]);
    let [(channel, options)] = again.as_slice() else {
        panic!("{again:?}");
    };
    assert_eq!((*channel, &options.source), (LOBBY, &factorio()));
    assert_eq!(options.access, Access::Private);
    assert_eq!(options.audio, Some(output("headset")));
    assert!(desk.ended().is_none() && desk.told().is_empty());
}

/// The notice about a share is the latest one's, so what it offers has to be as well.
#[test]
fn share_again_never_brings_back_another_share_than_the_notice_is_about() {
    let mut desk = Desk::new();
    let share = live(1, &factorio(), None);
    desk.publish(share.clone());
    desk.publish(live(2, &camera(), None));
    desk.publish(over(share, Some(Ending::Failed)));
    assert!(desk.ended().is_some());
    // The second ends for a reason of its own, such as its window being closed.
    desk.publish(over(live(2, &camera(), None), None));
    assert!(desk.ended().is_none());

    // One you stop says nothing, so the notice about the first stays with its button.
    let share = live(3, &factorio(), None);
    desk.publish(share.clone());
    let other = live(4, &camera(), None);
    desk.publish(other.clone());
    desk.publish(over(share, Some(Ending::Failed)));
    desk.does(Message::StopSharing(Some(4)));
    desk.publish(over(other, None));
    assert!(desk.ended().is_some());
}

#[test]
fn going_live_with_private_lit_counts_as_picking_it() {
    let mut desk = Desk::new();
    desk.choose_from(&[screen()]);
    assert_eq!(desk.sharing().access, Access::Private);
    assert_eq!(desk.app.share_private, None);
    desk.does(Message::StartSharing);
    assert_eq!(desk.started()[0].access, Access::Private);
    assert_eq!(desk.app.share_private, Some(true));
    desk.does(Message::QuickShare(second_screen()));
    assert_eq!(desk.started()[0].access, Access::Private);
}

/// Settings arrive from another computer while the dialog is open, and it is closed by a switch to
/// another server.
#[test]
fn who_may_watch_is_kept_as_it_is_picked() {
    let mut desk = Desk::new();
    desk.does(Message::OpenShare(None));
    desk.does(Message::ShareAccess(Access::Public));
    let (other, _commands) = connection(&mut desk.app);
    desk.does(Message::ShareAccess(Access::Private));
    let saved = desk.app.edited_settings();
    assert_eq!(saved.share.access, Access::Private);
    assert_eq!(saved.share_private, Some(true));
    for id in [desk.id, other] {
        let session = desk.app.session(id).unwrap();
        assert_eq!(session.streaming.sharing.access, Access::Private);
    }
    desk.app.apply_settings(saved);
    assert_eq!(desk.app.server().streaming.sharing.access, Access::Private);
}

#[test]
fn the_dialog_starts_afresh_on_another_server() {
    let mut desk = Desk::new();
    desk.choose_from(&[screen(), camera()]);
    desk.does(Message::ShareGroup(SourceGroup::Camera));
    let (other, _commands) = connection(&mut desk.app);
    desk.does(Message::SwitchServer(desk.id));
    desk.does(Message::OpenShare(None));
    desk.does(Message::ShareGroup(SourceGroup::Camera));
    desk.does(Message::SwitchServer(other));
    assert_eq!(desk.app.ui.share_group, None);
}
