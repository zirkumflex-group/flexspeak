mod drawing;

use super::super::Event;
use super::super::publish_media::{PeerKey, Plain};
use super::share::ASK_AGAIN;
use super::*;
use std::sync::atomic::Ordering;

fn options() -> Options {
    Options {
        source: ShareSource {
            kind: SourceKind::Screen(None),
            name: "Test screen".into(),
        },
        audio: None,
        voice_output: None,
        quality: Quality::default(),
        access: Access::default(),
        fast_capture: false,
        hardware_av1: false,
        drawing: Default::default(),
    }
}
fn camera() -> Options {
    Options {
        source: ShareSource {
            kind: SourceKind::Camera("camera".into()),
            name: "Camera".into(),
        },
        ..options()
    }
}
fn publisher() -> Publisher {
    let (events, _) = mpsc::channel(128);
    Publisher::new(
        events,
        Rc::new(RefCell::new(Flow::default())),
        Arc::new(Surfaces::default()),
    )
}
/// A share as `start` adds it, on a stand-in worker.
fn add(
    publisher: &mut Publisher,
    options: Options,
) -> (
    u64,
    mpsc::Receiver<publish_media::Input>,
    mpsc::Sender<publish_media::Output>,
) {
    let (worker, commands, output, _) = publish_media::test_worker();
    publisher.next_key += 1;
    let key = publisher.next_key;
    publisher.shares.push(Share::new(key, worker, options));
    (key, commands, output)
}
/// One live share, key 1, with one channel member who may watch.
fn fixture() -> (
    Publisher,
    mpsc::Receiver<publish_media::Input>,
    mpsc::Sender<publish_media::Output>,
) {
    let mut publisher = publisher();
    let (_, commands, output) = add(&mut publisher, options());
    publisher.shares[0].id = Some("ours".into());
    publisher.sync(ClientId(1), HashMap::from([(2, "Viewer".into())]));
    (publisher, commands, output)
}
fn share(publisher: &Publisher) -> &Share {
    &publisher.shares[0]
}
fn notify(publisher: &mut Publisher, name: &str, fields: &str) {
    let args = protocol::parse(name, &format!("{name} {fields}")).unwrap();
    publisher.notification(name, &args[0]);
}
#[test]
fn dialog_starts_on_the_main_screen() {
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    let sources = [
        source(SourceKind::Screen(Some(0)), "Screen 1"),
        source(SourceKind::Screen(Some(1)), "Main screen"),
        source(SourceKind::Window(7), "Game"),
    ];
    let quick = [source(SourceKind::Screen(Some(1)), "Main screen")];
    assert_eq!(default_source(&sources, &quick), Some(sources[1].clone()));
    // Before the quick sources are known, the first screen.
    assert_eq!(default_source(&sources, &[]), Some(sources[0].clone()));
    // No screen at all: a lone source is still the obvious one.
    let camera = [source(SourceKind::Camera("c".into()), "Camera")];
    assert_eq!(default_source(&camera, &quick), Some(camera[0].clone()));
    assert_eq!(default_source(&[], &quick), None);
}
#[test]
fn viewers_must_be_in_channel_and_explicitly_approved() {
    let (mut publisher, mut commands, _output) = fixture();
    notify(&mut publisher, "notifyjoinstreamrequest", "id=other clid=2");
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=3");
    assert!(share(&publisher).requests.is_empty());
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    assert!(commands.try_recv().is_err());
    assert!(share(&publisher).viewers.is_empty());
    publisher.decide(1, 2, true);
    let publish_media::Input::Add(key) = commands.try_recv().unwrap() else {
        panic!("Expected admitted viewer")
    };
    assert_eq!(key.client, 2);
    assert_eq!(share(&publisher).viewers.len(), 1);
    publisher.sync(ClientId(1), HashMap::new());
    assert!(share(&publisher).viewers.is_empty());
    assert!(
        matches!(commands.try_recv(),Ok(publish_media::Input::Remove(removed)) if removed == key)
    );
}
#[test]
fn public_shares_admit_channel_members_and_fill_vacancies_without_approval() {
    let (mut publisher, mut commands, _output) = fixture();
    publisher.shares[0].options.access = Access::Public;
    publisher.link.members = (1..=6).map(|id| (id, format!("Viewer {id}"))).collect();
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=1");
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=99");
    assert!(commands.try_recv().is_err());
    for id in 2..=6 {
        notify(
            &mut publisher,
            "notifyjoinstreamrequest",
            &format!("id=ours clid={id}"),
        );
    }
    assert_eq!(share(&publisher).viewers.len(), MAX_VIEWERS);
    assert_eq!(
        share(&publisher)
            .requests
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![6]
    );
    for _ in 0..MAX_VIEWERS {
        assert!(matches!(
            commands.try_recv(),
            Ok(publish_media::Input::Add(_))
        ));
    }
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    assert!(
        commands.try_recv().is_err(),
        "Repeated requests must not create duplicate peers"
    );
    notify(&mut publisher, "notifystreamclientleft", "id=ours clid=2");
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::Remove(_))
    ));
    assert!(matches!(commands.try_recv(), Ok(publish_media::Input::Add(key)) if key.client == 6));
    assert_eq!(share(&publisher).viewers.len(), MAX_VIEWERS);
    assert!(share(&publisher).requests.is_empty());
}

#[test]
fn quality_presets_are_valid_and_custom_settings_are_independent() {
    for preset in Preset::ALL {
        let quality = preset.quality();
        quality.validate().unwrap();
        assert_eq!(quality.preset(), Some(preset));
    }
    // Performance is light and keeps moving; Quality is the source up to 1440p and sharp.
    let performance = Preset::Performance.quality();
    assert_eq!(
        (
            performance.max_size(),
            performance.fps(),
            performance.struggle
        ),
        ((1280, 720), 30, Struggle::Smoothness)
    );
    let best = Preset::Quality.quality();
    assert_eq!(
        (best.max_size(), best.fps(), best.struggle),
        ((2560, 1440), 30, Struggle::Sharpness)
    );
    assert_eq!(Quality::default(), best, "Quality is the default");
    assert_eq!(Resolution::Source.max_size(), (7680, 4320));
    let mut quality = Quality {
        frame_rate: 24,
        resolution: Resolution::P2160,
        video_kbps: 12_000,
        audio_kbps: 256,
        struggle: Struggle::Smoothness,
    };
    assert_eq!(quality.preset(), None);
    assert_eq!(quality.max_size(), (3840, 2160));
    assert!((quality.upload_mbps() - 12.256).abs() < 1e-9);
    assert_eq!(quality.fps(), 24);
    assert_eq!(quality.bitrate(), 12_000_000);
    assert_eq!(quality.audio_bitrate(), 256_000);
    quality.validate().unwrap();
    quality.frame_rate = 0;
    assert!(quality.validate().is_err());
    quality.frame_rate = 60;
    quality.audio_kbps = 321;
    assert!(quality.validate().is_err());
    quality.audio_kbps = 128;
    quality.video_kbps = 20_001;
    assert!(quality.validate().is_err());
}

#[test]
fn a_running_share_takes_audio_and_quality_changes_without_restarting() {
    let (mut publisher, mut commands, _) = fixture();
    let unchanged = publish_media::Live {
        audio: None,
        quality: Quality::default(),
    };
    publisher.configure(1, unchanged).unwrap();
    assert!(
        commands.try_recv().is_err(),
        "nothing changed, nothing sent"
    );
    let speakers = DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    };
    let live = publish_media::Live {
        audio: Some(speakers.clone()),
        quality: Preset::Performance.quality(),
    };
    publisher.configure(1, live.clone()).unwrap();
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::Configure(sent)) if sent == live
    ));
    let options = &share(&publisher).options;
    assert_eq!(options.audio, Some(speakers.clone()));
    assert_eq!(options.quality, Preset::Performance.quality());
    // Switched off, it still knows where its sound came from.
    let silent = publish_media::Live {
        audio: None,
        quality: Preset::Performance.quality(),
    };
    publisher.configure(1, silent).unwrap();
    assert_eq!(share(&publisher).status.output, Some(speakers));
    assert!(!share(&publisher).status.asks_sound());
    assert!(
        publisher
            .configure(
                1,
                publish_media::Live {
                    audio: None,
                    quality: Quality {
                        frame_rate: 0,
                        ..Quality::default()
                    },
                }
            )
            .is_err(),
        "invalid quality is refused"
    );
    publisher.stop(None, "Stopped sharing");
    assert!(publisher.configure(1, live).is_err());
}

#[test]
fn the_sound_button_says_what_goes_out_and_a_press_tries_again() {
    let (mut publisher, mut commands, _output) = fixture();
    let (events, mut heard) = mpsc::channel(128);
    publisher.link.events = events;
    let speakers = DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    };
    let live = publish_media::Live {
        audio: Some(speakers.clone()),
        quality: Quality::default(),
    };
    publisher.configure(1, live.clone()).unwrap();
    assert!(commands.try_recv().is_ok());
    // What the window was told last about the button, and whether the notice went away.
    let mut told = || {
        let (mut said, mut recovered) = ("nothing", false);
        while let Ok(event) = heard.try_recv() {
            match event {
                client::Event::Streaming(Event::Publishing(status)) => {
                    assert!(status.asks_sound());
                    said = match (
                        status.sound_starting,
                        status.system_audio,
                        status.sound_lost,
                    ) {
                        (true, false, false) => "starting",
                        (false, true, false) => "on",
                        (false, false, true) => "lost",
                        other => panic!("{other:?}"),
                    };
                }
                client::Event::Recovered(Source::StreamAudio) => recovered = true,
                _ => {}
            }
        }
        (said, recovered)
    };
    let answer = |publisher: &mut Publisher, on| {
        publisher
            .media_event(1, publish_media::Output::Sound(on))
            .unwrap();
    };
    assert_eq!(told(), ("starting", false), "only the worker knows");
    answer(&mut publisher, true);
    assert_eq!(told(), ("on", true));
    // The headset is gone and nothing takes its place.
    answer(&mut publisher, false);
    assert_eq!(told(), ("lost", false));
    assert!(publisher.active(), "the picture carries on");
    // A slider doesn't claim that the sound is back, and its answer is no news.
    let lighter = publish_media::Live {
        quality: Preset::Performance.quality(),
        ..live.clone()
    };
    publisher.configure(1, lighter.clone()).unwrap();
    assert!(commands.try_recv().is_ok());
    assert_eq!(told(), ("lost", false));
    answer(&mut publisher, false);
    assert_eq!(told(), ("nothing", false));
    // The button asks for what is asked for already, and the worker is told to try.
    publisher.configure(1, lighter.clone()).unwrap();
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::Configure(sent)) if sent == lighter
    ));
    assert_eq!(told(), ("starting", false));
    answer(&mut publisher, true);
    assert_eq!(told(), ("on", true));
    publisher.configure(1, lighter).unwrap();
    assert!(commands.try_recv().is_err(), "it sounds, so nothing to do");
}

#[test]
fn a_share_hears_where_this_app_plays_its_voices() {
    let (mut publisher, mut commands, _output) = fixture();
    let device = |id: &str| DeviceChoice {
        id: id.into(),
        name: id.into(),
    };
    publisher.set_voice_output(None);
    assert!(commands.try_recv().is_err(), "not known yet");
    publisher.set_voice_output(Some(device("headset")));
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::VoiceOutput(Some(output))) if output.id == "headset"
    ));
    // Said once, and again only when the voices move to a stand-in.
    publisher.set_voice_output(Some(device("headset")));
    assert!(commands.try_recv().is_err());
    publisher.set_voice_output(Some(device("speakers")));
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::VoiceOutput(Some(output))) if output.id == "speakers"
    ));
    publisher.set_voice_output(None);
    assert!(commands.try_recv().is_err(), "it last played there");
}

#[test]
fn a_computer_without_an_av1_encoder_just_says_vp8() {
    let running = |asked: bool, runs: bool| {
        let mut publisher = publisher();
        add(
            &mut publisher,
            Options {
                hardware_av1: asked,
                ..options()
            },
        );
        publisher.shares[0].hardware_av1 = runs;
        publisher.shares[0].running_note()
    };
    assert_eq!(running(true, true), "Private · Hardware AV1");
    assert_eq!(running(true, false), "Private · VP8");
    assert_eq!(running(false, false), "Private");
}

#[test]
fn stale_peer_events_cannot_reopen_or_remove_a_new_attempt() {
    let (mut publisher, mut commands, _output) = fixture();
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    publisher.decide(1, 2, true);
    let publish_media::Input::Add(first) = commands.try_recv().unwrap() else {
        panic!()
    };
    let Publisher { shares, link, .. } = &mut publisher;
    shares[0].remove_viewer(link, 2);
    commands.try_recv().unwrap();
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    publisher.decide(1, 2, true);
    let publish_media::Input::Add(second) = commands.try_recv().unwrap() else {
        panic!()
    };
    assert_ne!(first, second);
    publisher
        .media_event(1, publish_media::Output::Offer(first, "v=0\r\n".into()))
        .unwrap();
    publisher
        .media_event(1, publish_media::Output::Connected(first))
        .unwrap();
    publisher
        .media_event(1, publish_media::Output::Left(first))
        .unwrap();
    assert_eq!(share(&publisher).viewers[&2].key, second);
    assert!(!share(&publisher).viewers[&2].ready);
    assert!(publisher.link.pending.is_empty());
}
fn candidate(index: usize) -> serde_json::Value {
    serde_json::json!({"cmd":"iceCandidate","args":{
        "sdp": format!("candidate:{index} 1 udp 1 192.0.2.1 {} typ host", 5000 + index),
        "mid": "0",
        "mLine": 0,
    }})
}
/// The commands carrying a viewer's candidate that the server has not answered.
fn candidates_out(publisher: &Publisher) -> Vec<Ticket> {
    publisher
        .link
        .pending
        .iter()
        .filter_map(|(ticket, kind)| matches!(kind, Pending::Candidate(..)).then_some(*ticket))
        .collect()
}
/// The server took these commands.
fn taken(publisher: &mut Publisher, tickets: Vec<Ticket>) {
    for ticket in tickets {
        publisher.link.flow.borrow_mut().cancel(ticket);
        assert!(publisher.result(ticket, &Ok(())));
    }
}
fn slow_down() -> std::result::Result<(), CommandError> {
    Err(CommandError {
        error: tsclientlib::TsError::ClientIsFlooding,
        missing_permission: None,
    })
}
/// One viewer, admitted, with the offer on its way.
fn admitted(
    publisher: &mut Publisher,
    commands: &mut mpsc::Receiver<publish_media::Input>,
) -> PeerKey {
    notify(publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    publisher.decide(1, 2, true);
    let publish_media::Input::Add(key) = commands.try_recv().unwrap() else {
        panic!("Expected admitted viewer")
    };
    publisher
        .media_event(1, publish_media::Output::Offer(key, "v=0\r\n".into()))
        .unwrap();
    key
}
#[test]
fn viewers_who_join_the_moment_a_share_starts_cannot_end_it() {
    let (mut publisher, mut commands, _output) = fixture();
    publisher.shares[0].options.access = Access::Public;
    publisher.link.members = (1..=4).map(|id| (id, format!("Viewer {id}"))).collect();
    // Two people who join streams by themselves ask as soon as this one appears, and
    // each connection gathers more candidates than the command queue holds.
    for id in [2, 3] {
        notify(
            &mut publisher,
            "notifyjoinstreamrequest",
            &format!("id=ours clid={id}"),
        );
    }
    let mut keys = Vec::new();
    while let Ok(publish_media::Input::Add(key)) = commands.try_recv() {
        keys.push(key);
    }
    assert_eq!(keys.len(), 2);
    for key in &keys {
        publisher
            .media_event(1, publish_media::Output::Offer(*key, "v=0\r\n".into()))
            .unwrap();
        for index in 0..40 {
            publisher
                .media_event(1, publish_media::Output::Signal(*key, candidate(index)))
                .unwrap();
        }
    }
    publisher.tick(true);
    assert!(publisher.active());
    assert_eq!(share(&publisher).viewers.len(), 2);
    let out = candidates_out(&publisher);
    assert_eq!(out.len(), 2, "One a viewer at a time");
    publisher.tick(true);
    assert_eq!(candidates_out(&publisher).len(), 2);
    assert!(publisher.link.flow.borrow().has_room());
    taken(&mut publisher, out);
    publisher.tick(true);
    assert_eq!(candidates_out(&publisher).len(), 2, "The next ones follow");
    // A viewer whose connection is up needs no more of them.
    publisher
        .media_event(1, publish_media::Output::Connected(keys[0]))
        .unwrap();
    let out = candidates_out(&publisher);
    taken(&mut publisher, out);
    publisher.tick(true);
    assert_eq!(candidates_out(&publisher).len(), 1);
    assert!(publisher.active());
}
#[test]
fn a_full_command_queue_costs_a_viewer_their_turn_and_not_the_share() {
    let (mut publisher, mut commands, _output) = fixture();
    let mut told = hear(&mut publisher);
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    publisher.decide(1, 2, true);
    let publish_media::Input::Add(key) = commands.try_recv().unwrap() else {
        panic!("Expected admitted viewer")
    };
    while publisher
        .link
        .flow
        .borrow_mut()
        .enqueue(protocol::stop("other"), Operation::Chat)
        .is_ok()
    {}
    publisher
        .media_event(1, publish_media::Output::Offer(key, "v=0\r\n".into()))
        .unwrap();
    assert!(publisher.active());
    assert!(share(&publisher).viewers.is_empty());
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::Remove(removed)) if removed == key
    ));
    assert_eq!(told(), [NOT_JOINED]);
}

const NOT_JOINED: (Source, &str) = (
    Source::StreamViewer,
    "The connection to Viewer couldn't be made. They can try again.",
);
/// What the publisher tells whoever shares from here on: the notices, one after another.
fn hear(publisher: &mut Publisher) -> impl FnMut() -> Vec<(Source, &'static str)> + use<> {
    let (events, mut heard) = mpsc::channel(256);
    publisher.link.events = events;
    move || {
        std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|event| match event {
                client::Event::Warning { source, detail } => Some((source, &*detail.leak())),
                _ => None,
            })
            .collect()
    }
}

/// Whatever goes wrong with one viewer, the share goes on, and nobody reads that it stopped.
#[test]
fn trouble_with_one_viewer_says_so_and_never_that_sharing_stopped() {
    let refused = || {
        Err(CommandError {
            error: tsclientlib::TsError::ClientInvalidId,
            missing_permission: None,
        })
    };
    let offer = |publisher: &Publisher| {
        let mut pending = publisher.link.pending.iter();
        pending
            .find_map(|(ticket, kind)| matches!(kind, Pending::Peer(..)).then_some(*ticket))
            .unwrap()
    };
    let (mut publisher, mut commands, _output) = fixture();
    let mut told = hear(&mut publisher);
    // The server refuses the offer, or never answers it.
    admitted(&mut publisher, &mut commands);
    assert!(publisher.result(offer(&publisher), &refused()));
    assert_eq!(told(), [NOT_JOINED]);
    commands.try_recv().unwrap();
    admitted(&mut publisher, &mut commands);
    assert!(publisher.timeout(offer(&publisher)));
    assert_eq!(told(), [NOT_JOINED]);
    commands.try_recv().unwrap();
    // One of their connection candidates gets lost on the way.
    let key = admitted(&mut publisher, &mut commands);
    publisher
        .media_event(1, publish_media::Output::Signal(key, candidate(0)))
        .unwrap();
    publisher.tick(true);
    let out = candidates_out(&publisher);
    assert!(publisher.timeout(out[0]));
    assert_eq!(told(), [NOT_JOINED]);
    assert!(publisher.active() && share(&publisher).viewers.is_empty());

    // Turning somebody away is no trouble, even if the server doesn't take it.
    notify(&mut publisher, "notifyjoinstreamrequest", "id=ours clid=2");
    publisher.decide(1, 2, false);
    assert!(publisher.result(offer(&publisher), &refused()));
    assert!(told().is_empty());

    // A fifth viewer, let in from a window that hadn't heard of the fourth yet.
    publisher.link.members = (2..=7).map(|id| (id, format!("Viewer {id}"))).collect();
    for id in 3..=7 {
        let fields = format!("id=ours clid={id}");
        notify(&mut publisher, "notifyjoinstreamrequest", &fields);
        publisher.decide(1, id, true);
    }
    assert_eq!(share(&publisher).viewers.len(), MAX_VIEWERS);
    assert_eq!(
        told(),
        [(Source::StreamViewer, "Four people are watching already.")]
    );
    // An answer that comes too late is no trouble either: they left, or the share ended.
    publisher.link.members.remove(&7);
    publisher.decide(1, 7, true);
    publisher.decide(1, 99, true);
    publisher.decide(9, 7, true);
    assert!(told().is_empty() && publisher.active());
}

/// A share that ends says whether it was ever live, and why in words that help.
#[test]
fn a_share_that_never_started_is_told_from_one_that_stopped() {
    let ends = |live: bool, error: anyhow::Error| {
        let (mut publisher, _commands, output) = fixture();
        if !live {
            publisher.shares[0].id = None;
        }
        let mut told = hear(&mut publisher);
        output
            .try_send(publish_media::Output::Failed(error))
            .unwrap();
        publisher.tick(true);
        assert!(!publisher.active());
        let told = told();
        assert_eq!(told.len(), 1, "{told:?}");
        told[0]
    };
    let closed = || anyhow!("0x887a0005").context(Plain("The window was closed."));
    assert_eq!(
        ends(true, closed()),
        (Source::StreamPublish, "The window was closed.")
    );
    assert_eq!(
        ends(false, closed()),
        (Source::StreamStart, "The window was closed.")
    );
    // What only a developer understands stays in the log.
    for live in [true, false] {
        let (_, words) = ends(live, anyhow!("signaling: SetLocalDescription (os error 5)"));
        assert!(words.starts_with("The capture"), "{words}");
    }
}

/// Only a capture that broke off for no reason of its source's can be shared again as it was.
#[test]
fn a_live_share_that_breaks_off_is_kept_unless_its_source_is_gone() {
    let ending = |live: bool, error: anyhow::Error| {
        let (mut publisher, _commands, _output) = fixture();
        if !live {
            publisher.shares[0].id = None;
        }
        let Publisher { link, shares, .. } = &mut publisher;
        shares[0].fail(link, &error);
        shares[0].status.ending
    };
    let closed = anyhow!("0x887a0005").context(Plain("The window was closed."));
    assert_eq!(ending(true, closed), None);
    assert_eq!(ending(false, anyhow!("0x887a0005")), None);
    assert_eq!(ending(true, anyhow!("0x887a0005")), Some(Ending::Failed));
}

#[test]
fn a_refused_start_says_why() {
    let answer = |error, missing_permission| {
        let mut publisher = publisher();
        let mut told = hear(&mut publisher);
        let (key, ..) = add(&mut publisher, options());
        ready(&mut publisher, key);
        let ticket = publisher.shares[0].setup.unwrap();
        let refused = Err(CommandError {
            error,
            missing_permission,
        });
        assert!(publisher.result(ticket, &refused));
        told()
    };
    use tsclientlib::TsError;
    let denied = (
        Source::StreamStart,
        "You don't have permission to share here.",
    );
    assert_eq!(
        answer(TsError::PermissionsClientInsufficient, None),
        [denied]
    );
    assert_eq!(
        answer(TsError::ParameterInvalid, None),
        [(Source::StreamStart, "The server refused it.")]
    );
    assert!(
        answer(TsError::ClientIsFlooding, None).is_empty(),
        "that has a notice of its own"
    );
    // It never answers.
    let mut publisher = publisher();
    let mut told = hear(&mut publisher);
    let (key, ..) = add(&mut publisher, options());
    ready(&mut publisher, key);
    let ticket = publisher.shares[0].setup.unwrap();
    publisher.timeout(ticket);
    assert_eq!(told(), [(Source::StreamStart, NO_ANSWER.0)]);
}

/// Going live takes away what an earlier share left: one that failed to start, or stopped.
#[test]
fn going_live_clears_both_notices() {
    let mut publisher = publisher();
    let (key, ..) = add(&mut publisher, options());
    publisher.sync(ClientId(1), HashMap::new());
    ready(&mut publisher, key);
    let (events, mut heard) = mpsc::channel(64);
    publisher.link.events = events;
    notify(&mut publisher, "notifystreamstarted", "id=ours clid=1");
    let mut over = Vec::new();
    while let Ok(event) = heard.try_recv() {
        if let client::Event::Recovered(source) = event {
            over.push(source);
        }
    }
    assert_eq!(over, [Source::StreamStart, Source::StreamPublish]);
}

/// A share left behind in another channel can go on in the new one, and so can one the
/// server ended or whose capture broke off. One you stopped can't.
#[test]
fn an_ended_share_says_whether_it_can_go_on() {
    let last = |end: &dyn Fn(&mut Publisher)| {
        let (mut publisher, _commands, _output) = fixture();
        let (events, mut heard) = mpsc::channel(64);
        publisher.link.events = events;
        end(&mut publisher);
        assert!(!publisher.active());
        let mut ending = None;
        while let Ok(event) = heard.try_recv() {
            if let client::Event::Streaming(Event::Publishing(status)) = event {
                assert!(!status.active && !status.lost);
                ending = Some(status.ending);
            }
        }
        ending.expect("the window hears that it ended")
    };
    assert_eq!(last(&Publisher::left_channel), Some(Ending::LeftChannel));
    assert_eq!(
        last(&|publisher| notify(publisher, "notifystreamstopped", "id=ours")),
        Some(Ending::ByServer)
    );
    assert_eq!(last(&|publisher| publisher.stop(None, "Stopped")), None);
    assert_eq!(
        last(&|publisher| {
            let Publisher { shares, link, .. } = publisher;
            shares[0].fail(link, &anyhow!("broken"));
        }),
        Some(Ending::Failed)
    );
}
#[test]
fn a_server_asking_to_slow_down_keeps_the_share_and_the_candidate_goes_again() {
    let (mut publisher, mut commands, _output) = fixture();
    let key = admitted(&mut publisher, &mut commands);
    publisher
        .media_event(1, publish_media::Output::Signal(key, candidate(0)))
        .unwrap();
    publisher.tick(true);
    let out = candidates_out(&publisher);
    assert_eq!(out.len(), 1);
    publisher.link.flow.borrow_mut().cancel(out[0]);
    assert!(publisher.result(out[0], &slow_down()));
    assert!(publisher.active());
    assert_eq!(share(&publisher).viewers.len(), 1);
    publisher.tick(true);
    assert_eq!(candidates_out(&publisher).len(), 1, "It goes again");
    // A candidate the server never answered ends a viewer still connecting, but not
    // one who is watching already.
    publisher
        .media_event(1, publish_media::Output::Connected(key))
        .unwrap();
    let out = candidates_out(&publisher);
    assert!(publisher.timeout(out[0]));
    assert_eq!(share(&publisher).viewers.len(), 1);
    // An offer the server was too busy for costs that viewer their turn only.
    let offer = publisher
        .link
        .pending
        .iter()
        .find_map(|(ticket, kind)| matches!(kind, Pending::Peer(..)).then_some(*ticket))
        .unwrap();
    assert!(publisher.result(offer, &slow_down()));
    assert!(publisher.active());
    assert!(share(&publisher).viewers.is_empty());
}
/// Who was turned away hears the same again without you being asked, once more after a
/// while they may ask you, and after that no more.
#[test]
fn a_no_holds_for_a_while_and_a_second_one_for_good() {
    let (mut publisher, mut commands, _output) = fixture();
    // Asks, and says whether that reached you and how many refusals went out for it.
    let mut asks = |publisher: &mut Publisher| {
        notify(publisher, "notifyjoinstreamrequest", "id=ours clid=2");
        assert!(commands.try_recv().is_err(), "nobody is let in");
        let refusals: Vec<_> = (publisher.link.pending.iter())
            .filter(|(_, kind)| matches!(kind, Pending::Peer(1, peer) if peer.client == 2))
            .map(|(ticket, _)| *ticket)
            .collect();
        for ticket in &refusals {
            assert!(publisher.result(*ticket, &Ok(())));
        }
        (share(publisher).requests.contains_key(&2), refusals.len())
    };
    let a_while_ago = |publisher: &mut Publisher| {
        publisher.shares[0].denied.get_mut(&2).unwrap().last -= ASK_AGAIN;
    };
    assert_eq!(asks(&mut publisher), (true, 0));
    publisher.decide(1, 2, false);
    // One word is on its way, and another one only once that has gone out.
    assert_eq!(asks(&mut publisher), (false, 1));
    assert_eq!(asks(&mut publisher), (false, 1));
    a_while_ago(&mut publisher);
    assert_eq!(asks(&mut publisher), (true, 0));
    publisher.decide(1, 2, false);
    a_while_ago(&mut publisher);
    assert_eq!(asks(&mut publisher), (false, 1));
    assert_eq!(asks(&mut publisher), (false, 1));
}
#[test]
fn a_no_for_want_of_room_does_not_count_towards_the_last_one() {
    let (mut publisher, _commands, _output) = fixture();
    let asks_and_hears_no = |publisher: &mut Publisher| {
        if let Some(denied) = publisher.shares[0].denied.get_mut(&2) {
            denied.last -= ASK_AGAIN;
        }
        notify(publisher, "notifyjoinstreamrequest", "id=ours clid=2");
        let asked = share(publisher).requests.contains_key(&2);
        publisher.decide(1, 2, false);
        asked
    };
    let serial = |client| PeerKey { client, serial: 0 };
    for id in 10..10 + MAX_VIEWERS as u16 {
        let viewer = share::Viewer {
            name: "Viewer".into(),
            ready: true,
            key: serial(id),
            candidates: Default::default(),
        };
        publisher.shares[0].viewers.insert(id, viewer);
    }
    for _ in 0..3 {
        assert!(asks_and_hears_no(&mut publisher));
        assert!(share(&publisher).status.denied.is_empty());
    }
    // With room it does, and the window knows that the next one lasts.
    publisher.shares[0].viewers.clear();
    assert!(asks_and_hears_no(&mut publisher));
    assert_eq!(share(&publisher).status.denied, [2]);
    assert!(asks_and_hears_no(&mut publisher));
    assert!(!asks_and_hears_no(&mut publisher));
}
#[test]
fn requests_are_bounded() {
    let (mut publisher, _commands, _output) = fixture();
    for id in 3..80 {
        publisher.link.members.insert(id, format!("Viewer {id}"));
        notify(
            &mut publisher,
            "notifyjoinstreamrequest",
            &format!("id=ours clid={id}"),
        );
    }
    assert_eq!(share(&publisher).requests.len(), 16);
    assert!(share(&publisher).viewers.is_empty());
}
#[test]
fn stopping_cancels_capture_and_late_start_is_taken_down() {
    let (mut publisher, _commands, _output) = fixture();
    publisher.shares[0].id = None;
    publisher
        .media_event(
            1,
            publish_media::Output::Ready {
                fast_capture: false,
                hardware_av1: false,
            },
        )
        .unwrap();
    let ticket = share(&publisher).setup.unwrap();
    publisher.stop(None, "Stopped");
    assert!(!publisher.active());
    assert!(publisher.shares.is_empty());
    assert!(!publisher.link.pending.contains_key(&ticket));
    assert!(publisher.link.uncertain.is_empty(), "it was never sent");
    notify(&mut publisher, "notifystreamstarted", "id=late clid=1");
    assert!(
        publisher
            .link
            .pending
            .values()
            .any(|kind| matches!(kind, Pending::Stop))
    );
    let count = publisher.link.pending.len();
    publisher.link.own = None;
    notify(&mut publisher, "notifystreamstarted", "id=unknown");
    assert_eq!(publisher.link.pending.len(), count);
    let (worker, _, _, active) = publish_media::test_worker();
    drop(worker);
    assert!(!active.load(Ordering::Acquire));
}
#[test]
fn stills_swap_channels_skip_padding_and_shrink_to_fit() {
    // Two BGRA pixels and four bytes of row padding.
    let data = [1, 2, 3, 9, 4, 5, 6, 9, 7, 7, 7, 7];
    let still = Still::from_bgra(&data, 12, 2, 1).unwrap();
    assert_eq!(still.rgba, [3, 2, 1, 255, 6, 5, 4, 255]);

    let large = vec![100_u8; 3840 * 4 * 2160];
    let still = Still::from_bgra(&large, 3840 * 4, 3840, 2160).unwrap();
    assert_eq!((still.width, still.height), (640, 360));
    assert_eq!(&still.rgba[..4], [100, 100, 100, 255]);

    assert!(Still::from_bgra(&data, 12, -2, 1).is_none());
    assert!(
        Still::from_bgra(&data, 4, 2, 1).is_none(),
        "stride too small"
    );
    assert!(
        Still::from_bgra(&data, 12, 2, 2).is_none(),
        "buffer too short"
    );
}

#[test]
fn each_source_gets_one_picture_and_the_system_picker_none() {
    let mut ui = Ui::default();
    let camera = ShareSource {
        kind: SourceKind::Camera("c".into()),
        name: "Camera".into(),
    };
    let picker = ShareSource {
        kind: SourceKind::Screen(None),
        name: "Choose".into(),
    };
    assert!(!ui.begin_preview(&picker));
    assert!(ui.begin_preview(&camera));
    assert!(!ui.begin_preview(&camera), "only once");
    ui.finish_preview(&camera, None);
    assert!(matches!(
        ui.preview(&camera),
        Some(PreviewState::Unavailable)
    ));

    ui.previews.clear();
    ui.finish_preview(&camera, None);
    assert!(ui.preview(&camera).is_none(), "closed while being taken");
}

#[test]
fn share_defaults_round_trip_and_only_apply_while_idle() {
    let defaults = ShareDefaults {
        quality: Preset::Performance.quality(),
        access: Access::Public,
        audio: false,
        ..ShareDefaults::default()
    };
    let json = serde_json::to_string(&defaults).unwrap();
    assert!(
        json.contains("\"p720\"") && json.contains("\"smoothness\"") && json.contains("\"public\""),
        "{json}"
    );
    assert_eq!(
        serde_json::from_str::<ShareDefaults>(&json).unwrap(),
        defaults
    );

    let mut ui = Ui::default();
    ui.apply(defaults);
    assert_eq!(ui.quality.preset(), Some(Preset::Performance));
    assert_eq!(ui.access, Access::Public);
    assert!(!ui.audio);

    ui.update(Status {
        key: 1,
        active: true,
        ..Status::default()
    });
    ui.apply(ShareDefaults::default());
    assert_eq!(
        ui.quality.preset(),
        Some(Preset::Quality),
        "for the next share"
    );
    ui.apply(defaults);
    ui.editing = Some(1);
    ui.apply(ShareDefaults::default());
    assert_eq!(
        ui.quality.preset(),
        Some(Preset::Performance),
        "not over the running share the dialog shows"
    );
}

#[test]
fn a_camera_and_a_game_keep_a_quality_of_their_own() {
    let mut defaults = ShareDefaults::default();
    let screen = Preset::Quality.quality();
    assert_eq!(defaults.quality_for(Subject::Screen), screen);
    assert_eq!(defaults.quality_for(Subject::Camera), CAMERA_QUALITY);
    assert!(CAMERA_QUALITY.validate().is_ok());
    let smooth = Preset::Smooth.quality();
    assert_eq!(defaults.quality_for(Subject::Game), smooth);
    // Going live with what they start with leaves nothing to write, so older builds still
    // read the file.
    defaults.keep(Subject::Camera, CAMERA_QUALITY);
    defaults.keep(Subject::Game, smooth);
    assert!(defaults.is_default());
    let json = serde_json::to_string(&defaults).unwrap();
    assert!(!json.contains("camera") && !json.contains("game"), "{json}");

    // A file from before: what was chosen goes on for screens, windows and games.
    let mut own = screen;
    own.video_kbps = 12_000;
    let json = format!(r#"{{"quality":{}}}"#, serde_json::to_string(&own).unwrap());
    let mut defaults = serde_json::from_str::<ShareDefaults>(&json).unwrap();
    assert_eq!(defaults.quality_for(Subject::Screen), own);
    assert_eq!(defaults.quality_for(Subject::Game), own);
    assert_eq!(defaults.quality_for(Subject::Camera), CAMERA_QUALITY);

    // From then on each keeps its own.
    let light = Preset::Performance.quality();
    defaults.keep(Subject::Camera, light);
    defaults.keep(Subject::Game, smooth);
    defaults.keep(Subject::Screen, screen);
    let json = serde_json::to_string(&defaults).unwrap();
    let back = serde_json::from_str::<ShareDefaults>(&json).unwrap();
    assert_eq!(back.upgraded(), defaults);
    assert_eq!(back.quality_for(Subject::Screen), screen);
    assert_eq!(back.quality_for(Subject::Game), smooth);
    assert_eq!(back.quality_for(Subject::Camera), light);

    // A value no share can run with is dropped, and the rest kept.
    let mut broken = back;
    broken.camera = Some(Quality {
        frame_rate: 0,
        ..light
    });
    let mended = broken.upgraded();
    assert_eq!(mended.quality_for(Subject::Camera), CAMERA_QUALITY);
    assert_eq!(mended.quality_for(Subject::Game), smooth);
}

#[test]
fn choices_saved_with_the_old_presets_move_to_performance_or_quality() {
    let saved = |json: &str| {
        serde_json::from_str::<ShareDefaults>(json)
            .unwrap()
            .upgraded()
            .quality
            .preset()
    };
    let old = |resolution: &str, fps: u32, video: u32, audio: u32| {
        format!(
            r#"{{"quality":{{"resolution":"{resolution}","frame_rate":{fps},"video_kbps":{video},"audio_kbps":{audio}}}}}"#
        )
    };
    assert_eq!(
        saved(&old("p1080", 30, 4500, 128)),
        Some(Preset::Quality),
        "Sharp text"
    );
    for (resolution, fps, video, audio) in [
        ("p480", 30, 1200, 64),
        ("p720", 30, 2500, 128),
        ("p720", 60, 4000, 128),
    ] {
        assert_eq!(
            saved(&old(resolution, fps, video, audio)),
            Some(Preset::Performance),
            "{resolution} {fps}"
        );
    }
    // Nothing saved was the old default, Balanced: it starts at the new default.
    assert_eq!(saved("{}"), Some(Preset::Quality));
    // Adjusted values stay as they were, now kept sharp as before.
    let custom = serde_json::from_str::<ShareDefaults>(&old("p1080", 24, 6000, 128))
        .unwrap()
        .upgraded();
    assert_eq!(custom.quality.preset(), None);
    assert_eq!(custom.quality.frame_rate, 24);
    assert_eq!(custom.quality.struggle, Struggle::Sharpness);
}

#[test]
fn ui_stop_bypasses_the_voice_command_queue() {
    let (mut publisher, _commands, _output) = fixture();
    let (events, mut heard) = mpsc::channel(128);
    publisher.link.events = events;
    let (_, _second, _camera_output) = add(&mut publisher, camera());
    let Publisher { shares, link, .. } = &mut publisher;
    shares[0].emit(link);
    shares[1].emit(link);
    let mut ui = Ui::default();
    while let Ok(client::Event::Streaming(Event::Publishing(status))) = heard.try_recv() {
        ui.update(status);
    }
    assert_eq!(ui.shares.len(), 2);
    ui.stop_capture(Some(1));
    assert!(share(&publisher).worker.as_ref().unwrap().stop.stopped());
    assert!(!publisher.shares[1].worker.as_ref().unwrap().stop.stopped());
    publisher.tick(false);
    assert!(publisher.active(), "the camera carries on");
    while let Ok(client::Event::Streaming(Event::Publishing(status))) = heard.try_recv() {
        ui.update(status);
    }
    assert_eq!(ui.shares.iter().map(|s| s.key).collect::<Vec<_>>(), [2]);
}
#[test]
fn unconfirmed_start_blocks_retry_and_old_timeouts_cannot_stop_new_share() {
    let (mut publisher, _commands, _output) = fixture();
    publisher.shares[0].id = None;
    publisher
        .media_event(
            1,
            publish_media::Output::Ready {
                fast_capture: false,
                hardware_av1: false,
            },
        )
        .unwrap();
    let ticket = share(&publisher).setup.unwrap();
    // A sent command can no longer be cancelled by removing it from the queue.
    publisher.link.flow.borrow_mut().cancel(ticket);
    publisher.timeout(ticket);
    assert!(!publisher.active());
    assert_eq!(publisher.link.uncertain, [ticket]);
    assert!(publisher.start(options()).is_err());
    publisher.reset();
    assert!(publisher.link.uncertain.is_empty());
    let old = publisher
        .link
        .send(
            protocol::setup(
                "old",
                &SourceKind::Screen(None),
                false,
                Quality::default(),
                Access::Private,
            ),
            Pending::Setup(99),
            Operation::StreamStart,
        )
        .unwrap();
    publisher.timeout(old);
    assert!(publisher.link.uncertain.is_empty());
}

fn ready(publisher: &mut Publisher, key: u64) {
    publisher
        .media_event(
            key,
            publish_media::Output::Ready {
                fast_capture: false,
                hardware_av1: false,
            },
        )
        .unwrap();
}

#[test]
fn shares_start_one_at_a_time_and_each_keeps_its_own_stream_and_viewers() {
    let mut publisher = publisher();
    let (screen, _screen_commands, _) = add(&mut publisher, options());
    let (camera, mut camera_commands, _) = add(&mut publisher, camera());
    publisher.sync(ClientId(1), HashMap::from([(2, "Viewer".into())]));
    ready(&mut publisher, camera);
    ready(&mut publisher, screen);
    let starting = |p: &Publisher| {
        p.shares
            .iter()
            .map(|s| s.setup.is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        starting(&publisher),
        [false, true],
        "the screen waits until the camera's start is confirmed"
    );
    notify(&mut publisher, "notifystreamstarted", "id=cam clid=1");
    assert_eq!(publisher.shares[1].id.as_deref(), Some("cam"));
    assert_eq!(starting(&publisher), [true, false]);
    notify(&mut publisher, "notifystreamstarted", "id=cam clid=1");
    assert!(
        publisher.shares[0].id.is_none(),
        "a repeat is not the next start"
    );
    notify(&mut publisher, "notifystreamstarted", "id=scr clid=1");
    assert_eq!(publisher.shares[0].id.as_deref(), Some("scr"));
    notify(&mut publisher, "notifyjoinstreamrequest", "id=cam clid=2");
    assert!(publisher.shares[0].requests.is_empty());
    assert!(publisher.shares[1].requests.contains_key(&2));
    publisher.decide(screen, 2, true);
    assert!(publisher.shares[0].viewers.is_empty(), "not asked there");
    publisher.decide(camera, 2, true);
    assert!(matches!(
        camera_commands.try_recv(),
        Ok(publish_media::Input::Add(key)) if key.client == 2
    ));
    notify(&mut publisher, "notifystreamstopped", "id=cam");
    assert_eq!(publisher.shares.len(), 1);
    assert_eq!(publisher.shares[0].key, screen);
    assert!(publisher.active(), "the screen carries on");
    publisher.stop(Some(screen), "Stopped sharing");
    assert!(!publisher.active());
    assert!(
        publisher
            .link
            .pending
            .values()
            .any(|kind| matches!(kind, Pending::Stop)),
        "the server hears that the screen's stream ended"
    );
}

#[test]
fn a_rejected_start_lets_the_next_share_ask() {
    let mut publisher = publisher();
    let (first, ..) = add(&mut publisher, options());
    let (second, ..) = add(&mut publisher, camera());
    publisher.sync(ClientId(1), HashMap::new());
    ready(&mut publisher, first);
    ready(&mut publisher, second);
    let ticket = publisher.shares[0].setup.unwrap();
    let refused = Err(CommandError {
        error: tsclientlib::TsError::PermissionsClientInsufficient,
        missing_permission: None,
    });
    assert!(publisher.result(ticket, &refused));
    assert_eq!(publisher.shares.len(), 1);
    assert_eq!(publisher.shares[0].key, second);
    assert!(publisher.shares[0].setup.is_some());
}

#[test]
fn shares_are_bounded_and_a_source_runs_once() {
    let mut publisher = publisher();
    add(&mut publisher, options());
    publisher.shares[0].options.source.kind = SourceKind::Screen(Some(1));
    let same = Options {
        source: ShareSource {
            kind: SourceKind::Screen(Some(1)),
            name: "Screen".into(),
        },
        ..options()
    };
    let error = publisher.start(same).unwrap_err().to_string();
    assert!(error.contains("already sharing"), "{error}");
    add(&mut publisher, camera());
    add(&mut publisher, options());
    let error = publisher.start(options()).unwrap_err().to_string();
    assert!(error.contains("up to 3"), "{error}");
}

#[test]
fn a_share_shows_its_own_picture_only_while_wanted_and_on_screen() {
    let (mut publisher, mut commands, _output) = fixture();
    assert!(!share(&publisher).preview, "a screen starts without");
    let (_, mut camera_commands, _camera_output) = add(&mut publisher, camera());
    assert!(publisher.shares[1].preview, "a camera starts with");
    publisher.set_preview(Some(1), true);
    assert!(
        share(&publisher).shown.is_none(),
        "not while the server is off screen"
    );
    publisher.tick(true);
    let slots: Vec<_> = publisher
        .shares
        .iter()
        .map(|share| share.shown.as_ref().map(|shown| shown.slot))
        .collect();
    assert_eq!(
        slots,
        [
            Some(super::super::MAX_WATCHES),
            Some(super::super::MAX_WATCHES + 1)
        ]
    );
    let Ok(publish_media::Input::Preview(Some((surface, generation)))) = commands.try_recv() else {
        panic!("the worker is told where to show it")
    };
    assert!(matches!(
        camera_commands.try_recv(),
        Ok(publish_media::Input::Preview(Some(_)))
    ));
    surface.publish(
        generation,
        super::super::Image {
            width: 2,
            height: 2,
            pixels: vec![0; 16],
        },
        0.0,
    );
    assert!(surface.latest().is_some());
    publisher.set_preview(Some(1), false);
    assert!(share(&publisher).shown.is_none());
    assert!(matches!(
        commands.try_recv(),
        Ok(publish_media::Input::Preview(None))
    ));
    assert!(surface.latest().is_none(), "its picture goes with it");
    publisher.tick(false);
    assert!(
        publisher.shares[1].shown.is_none(),
        "another server on screen takes the camera's off too"
    );
    assert!(publisher.shares[1].preview, "and brings it back later");
}

#[test]
fn the_dialog_moves_off_a_source_that_runs_and_off_a_share_that_ended() {
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    let screen = source(SourceKind::Screen(Some(1)), "Screen");
    let mut ui = Ui {
        sources: vec![
            screen.clone(),
            source(SourceKind::Screen(Some(2)), "Other screen"),
            source(SourceKind::Camera("c".into()), "Camera"),
        ],
        selected: Some(screen.clone()),
        ..Ui::default()
    };
    ui.update(Status {
        key: 1,
        active: true,
        kind: Some(screen.kind.clone()),
        ..Status::default()
    });
    assert!(ui.in_use(&screen));
    ui.pick_free(true);
    assert_eq!(
        ui.selected,
        Some(ui.sources[2].clone()),
        "a camera beside the screen"
    );
    assert!(!ui.audio, "a camera shares no system sound");
    ui.editing = Some(1);
    ui.update(Status {
        key: 1,
        ..Status::default()
    });
    assert!(!ui.active());
    assert_eq!(ui.editing, None);
    // Back on a screen, the sound is as you last chose it.
    ui.select(Some(screen.clone()), true);
    assert!(ui.audio);
    ui.select(Some(ui.sources[2].clone()), true);
    ui.select(Some(screen), false);
    assert!(!ui.audio, "you had switched it off yourself");
}

/// The list is looked up again each time the dialog opens, while it shows the last one.
#[test]
fn a_new_list_keeps_what_was_chosen_under_its_new_name() {
    let window = |id, name: &str| ShareSource {
        kind: SourceKind::Window(id),
        name: name.into(),
    };
    let mail = window(7, "Inbox (3)");
    let mut ui = Ui {
        sources: vec![mail.clone(), window(8, "Notes")],
        selected: Some(mail.clone()),
        ..Ui::default()
    };
    assert!(ui.begin_preview(&mail) && ui.begin_preview(&window(8, "Notes")));
    let now = vec![window(9, "Factorio"), window(7, "Inbox (4)")];
    ui.found(now.clone(), true);
    assert_eq!(ui.sources, now);
    assert_eq!(ui.selected, Some(window(7, "Inbox (4)")));
    // A picture asked for under the old name still finds its window; one that closed is gone.
    ui.finish_preview(&mail, None);
    assert!(matches!(
        ui.preview(&now[1]),
        Some(PreviewState::Unavailable)
    ));
    assert_eq!(ui.previews.len(), 1);
    // The chosen window closed.
    ui.found(vec![window(9, "Factorio")], true);
    assert_eq!(ui.selected, None);
}

#[test]
fn switching_the_sound_says_what_you_want_only_where_you_had_the_choice() {
    let share = |key, kind, sound| Status {
        key,
        active: true,
        kind: Some(kind),
        system_audio: sound,
        ..Status::default()
    };
    let camera = SourceKind::Camera("c".into());
    let mut ui = Ui::default();
    assert!(ui.sound_is_a_choice(None) && ui.starts_with_sound(true));
    ui.update(share(1, SourceKind::Screen(Some(1)), true));
    assert!(ui.sound_is_a_choice(Some(1)), "the only one");
    assert!(!ui.sound_is_a_choice(None) && !ui.starts_with_sound(true));
    ui.update(share(2, camera, false));
    assert!(!ui.sound_is_a_choice(Some(2)));
    // Neither does the one that lost its output, or hasn't got it yet, say it goes without.
    ui.update(Status {
        sound_lost: true,
        ..share(1, SourceKind::Screen(Some(1)), false)
    });
    assert!(!ui.starts_with_sound(true));
    ui.update(Status {
        sound_starting: true,
        ..share(1, SourceKind::Screen(Some(1)), false)
    });
    assert!(!ui.starts_with_sound(true));
    ui.update(share(1, SourceKind::Screen(Some(1)), false));
    assert!(ui.starts_with_sound(true) && !ui.starts_with_sound(false));
}
