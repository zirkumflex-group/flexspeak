use super::*;

fn fixture() -> (Session, Connection, mpsc::Receiver<client::Event>) {
    let (session, connection, output, _hub) = fixture_on_hub();
    (session, connection, output)
}

/// A session that is the hub's active server, with the hub to switch away from it.
fn fixture_on_hub() -> (
    Session,
    Connection,
    mpsc::Receiver<client::Event>,
    Arc<crate::hub::AudioHub>,
) {
    let (events, output) = mpsc::channel(32);
    let hub = Arc::new(crate::hub::AudioHub::default());
    hub.set_active(Some(crate::hub::SessionId(1)));
    let mut session = Session::new(
        events,
        Arc::new(Surfaces::default()),
        Arc::new(AtomicBool::new(true)),
        Foreground::new(hub.clone(), crate::hub::SessionId(1)),
        Rc::new(RefCell::new(Flow::default())),
    );
    session.channel = Some(ChannelId(1));
    session.supported = true;
    session.members.insert(7);
    // The connection future is never polled: these tests send no network packets.
    let connection = Connection::build("127.0.0.1:0")
        .identity(tsclientlib::Identity::create())
        .connect()
        .unwrap();
    (session, connection, output, hub)
}

fn active(session: &mut Session) -> u64 {
    let info = session.catalog.get("stream-a").unwrap().clone();
    let generation = session.surfaces.get(0).begin();
    session.watches.push(Watch {
        info,
        name: "Mara".into(),
        generation,
        slot: 0,
        started: Instant::now(),
        phase: Phase::Requesting,
        candidates: vec![],
        outgoing: Backlog::default(),
        receiver: None,
    });
    generation
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_watchs_candidates_wait_their_turn_and_cannot_end_it() {
    let (mut session, mut connection, _output) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    let generation = active(&mut session);
    let out = |session: &Session| -> Vec<Ticket> {
        session
            .pending
            .iter()
            .filter_map(|(ticket, (kind, _))| {
                matches!(kind, Pending::Candidate(_)).then_some(*ticket)
            })
            .collect()
    };
    // More than the command queue holds.
    for index in 0..70 {
        let candidate = serde_json::json!({"cmd":"iceCandidate","args":{
            "sdp": format!("candidate:{index} 1 udp 1 192.0.2.1 {} typ host", 5000 + index),
            "mid": "0",
            "mLine": 0,
        }});
        session.media_event(
            &mut connection,
            generation,
            Some(rtc::Output::Signal(candidate)),
        );
    }
    session.tick(&mut connection);
    session.tick(&mut connection);
    assert_eq!(session.watches.len(), 1);
    let waiting = out(&session);
    assert_eq!(waiting.len(), 1, "One at a time");
    // The server was too busy for it: it goes again, and the watch carries on.
    session.flow.borrow_mut().cancel(waiting[0]);
    let slow_down = Err(CommandError {
        error: tsclientlib::TsError::ClientIsFlooding,
        missing_permission: None,
    });
    assert!(session.message_result(&mut connection, waiting[0], &slow_down));
    assert_eq!(session.watches.len(), 1);
    session.tick(&mut connection);
    let waiting = out(&session);
    assert_eq!(waiting.len(), 1);
    // Once the connection is up the rest are not sent.
    session.media_event(
        &mut connection,
        generation,
        Some(rtc::Output::TransportConnected),
    );
    session.flow.borrow_mut().cancel(waiting[0]);
    assert!(session.message_result(&mut connection, waiting[0], &Ok(())));
    session.tick(&mut connection);
    assert!(out(&session).is_empty());
    assert_eq!(session.watches.len(), 1);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn you_can_watch_a_stream_while_sharing_your_own() {
    let (mut session, mut connection, _output) = fixture();
    let _share = session.publisher.pretend_sharing();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    session.watch(&mut connection, "stream-a").unwrap();
    assert_eq!(session.watches.len(), 1);
    assert!(session.publisher.active());
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn five_streams_can_be_watched_each_in_its_own_slot_but_not_a_sixth() {
    let (mut session, mut connection, _output) = fixture();
    for publisher in 10..16 {
        session.members.insert(publisher);
        session.notification(
            &mut connection,
            "notifystreaminfo",
            &format!("notifystreaminfo id=s{publisher} clid={publisher} name=Window"),
        );
    }
    for publisher in 10..15 {
        session
            .watch(&mut connection, &format!("s{publisher}"))
            .unwrap();
    }
    let slots: HashSet<_> = session.watches.iter().map(|watch| watch.slot).collect();
    assert_eq!(slots.len(), MAX_WATCHES);
    assert!(session.watch(&mut connection, "s15").is_err());
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn switching_servers_stops_watches_but_keeps_your_own_share() {
    let (mut session, mut connection, _output, hub) = fixture_on_hub();
    let _share = session.publisher.pretend_sharing();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    session.watch(&mut connection, "stream-a").unwrap();
    hub.set_active(Some(crate::hub::SessionId(2)));
    session.tick(&mut connection);
    assert!(
        session.watches.is_empty(),
        "watching follows the active server"
    );
    assert!(session.publisher.active(), "your own share keeps running");
    assert!(session.watch(&mut connection, "stream-a").is_err());
    // Leaving the server view altogether still ends both, as it always has.
    hub.set_active(Some(crate::hub::SessionId(1)));
    session.visible.store(false, Ordering::Relaxed);
    session.tick(&mut connection);
    assert!(!session.publisher.active());
}

#[test]
fn one_publisher_can_share_several_streams_at_once() {
    let (mut session, mut connection, _) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Screen|id=stream-b clid=7 name=Game",
    );
    assert_eq!(
        session.catalog.len(),
        2,
        "a second stream doesn't replace the first"
    );
    active(&mut session);
    session.notification(
        &mut connection,
        "notifystreamstarted",
        "notifystreamstarted id=stream-c clid=7 name=Camera",
    );
    assert_eq!(session.catalog.len(), 3);
    assert_eq!(
        session.watches.len(),
        1,
        "watching one isn't ended by another starting"
    );
    session.notification(
        &mut connection,
        "notifystreamstopped",
        "notifystreamstopped id=stream-b",
    );
    assert_eq!(session.catalog.len(), 2);
    assert_eq!(
        session.streaming_flags.get(&7),
        Some(&true),
        "still streaming the others"
    );
}

#[test]
fn discovery_is_scoped_and_unrelated_or_malformed_signals_cannot_end_a_view() {
    let (mut session, mut connection, _) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=outside clid=8 name=Other",
    );
    assert!(session.catalog.is_empty());
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    assert_eq!(session.catalog.len(), 1);
    active(&mut session);
    session.notification(
        &mut connection,
        "notifystreamstopped",
        "notifystreamstopped id=other",
    );
    session.notification(
        &mut connection,
        "notifystreamsignaling",
        "notifystreamsignaling id=stream-a id=other",
    );
    session.notification(
        &mut connection,
        "notifyrespondjoinstreamrequest",
        "notifyrespondjoinstreamrequest id=other decision=0",
    );
    assert_eq!(session.watches.len(), 1);
    session.notification(
        &mut connection,
        "notifyrespondjoinstreamrequest",
        "notifyrespondjoinstreamrequest id=stream-a invokerid=8 decision=0",
    );
    assert_eq!(session.watches.len(), 1);
    session.notification(
        &mut connection,
        "notifyrespondjoinstreamrequest",
        "notifyrespondjoinstreamrequest id=stream-a invokerid=7 decision=0",
    );
    assert!(session.watches.is_empty());
}

/// How the watches ended that did since the last look.
fn endings(output: &mut mpsc::Receiver<client::Event>) -> Vec<String> {
    let mut endings = Vec::new();
    while let Ok(event) = output.try_recv() {
        if let client::Event::Streaming(Event::State { phase, detail, .. }) = event
            && !phase.active()
        {
            endings.push(detail);
        }
    }
    endings
}

#[test]
fn a_watch_its_streamer_ended_says_who_they_are() {
    let (mut session, mut connection, mut output) = fixture();
    let share = "notifystreaminfo id=stream-a clid=7 name=Window";
    for (event, ending, said_no) in [
        (
            "notifyrespondjoinstreamrequest id=stream-a invokerid=7 decision=0",
            "Mara didn't let you in.",
            true,
        ),
        (
            "notifystreamstopped id=stream-a",
            "Mara stopped sharing.",
            false,
        ),
        (
            "notifyclientupdated clid=7 client_is_streaming=0",
            "Mara stopped sharing.",
            false,
        ),
    ] {
        session.notification(&mut connection, "notifystreaminfo", share);
        active(&mut session);
        let name = event.split(' ').next().unwrap();
        session.notification(&mut connection, name, event);
        assert_eq!(endings(&mut output), [ending]);
        assert_eq!(publisher_said_no(ending), said_no, "{ending}");
        assert_eq!(ended_as_expected(ending), !said_no, "{ending}");
    }

    session.notification(&mut connection, "notifystreaminfo", share);
    let generation = active(&mut session);
    session.end_by_streamer(&mut connection, generation, Phase::Stopped, LEFT_CHANNEL);
    let ending = endings(&mut output);
    assert_eq!(ending, ["Mara left your channel."]);
    assert!(ended_as_expected(&ending[0]), "the window tells it later");

    // Whoever was never seen by name is still the streamer.
    active(&mut session);
    session.watches[0].name.clear();
    session.watches[0].started -= Duration::from_secs(46);
    session.tick(&mut connection);
    assert_eq!(
        endings(&mut output),
        ["The streamer didn't answer your request."]
    );
}

#[test]
fn what_ends_a_watch_is_told_without_the_words_of_the_server_or_the_video() {
    let (mut session, mut connection, mut output) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    for (permission, ending) in [
        (None, REFUSED),
        (Some(tsproto_types::Permission(1)), NOT_PERMITTED),
    ] {
        let generation = active(&mut session);
        let join = protocol::join(&session.watches[0].info, false);
        let ticket = session
            .send(join, Pending::Control(generation), Operation::StreamJoin)
            .unwrap();
        let refused = Err(CommandError {
            error: tsclientlib::TsError::ClientInvalidId,
            missing_permission: permission,
        });
        assert!(session.message_result(&mut connection, ticket, &refused));
        assert_eq!(endings(&mut output), [ending]);
    }
    for (failure, ending) in [
        ("The video offer could not be parsed", CONNECTION_FAILED),
        (rtc::INTERRUPTED, rtc::INTERRUPTED),
    ] {
        let generation = active(&mut session);
        let failed = Some(rtc::Output::Failed(failure.into()));
        session.media_event(&mut connection, generation, failed);
        assert_eq!(endings(&mut output), [ending]);
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_stream_through_the_server_says_why_it_cant_be_watched() {
    let (mut session, mut connection, _output) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    session.catalog.get_mut("stream-a").unwrap().server_relayed = true;
    let refused = session.watch(&mut connection, "stream-a").unwrap_err();
    assert_eq!(refused.to_string(), THROUGH_THE_SERVER);
    assert!(session.watches.is_empty());
}

#[test]
fn streamers_in_other_channels_reach_the_window_without_discovery() {
    let (mut session, mut connection, mut output) = fixture();
    let streamers = |output: &mut mpsc::Receiver<client::Event>| {
        let mut sent = Vec::new();
        while let Ok(event) = output.try_recv() {
            if let client::Event::Streaming(Event::Streamers(ids)) = event {
                sent.push(ids);
            }
        }
        sent
    };
    // Client 9 is in another channel: only the server's flag says it streams.
    session.notification(
        &mut connection,
        "notifycliententerview",
        "notifycliententerview clid=9 client_is_streaming=1",
    );
    assert_eq!(streamers(&mut output), vec![vec![9]]);
    assert!(session.discovery.is_empty() && session.catalog.is_empty());
    // The same flag again changes nothing, so the window hears nothing.
    session.notification(
        &mut connection,
        "notifyclientupdated",
        "notifyclientupdated clid=9 client_is_streaming=1",
    );
    assert!(streamers(&mut output).is_empty());
    session.notification(
        &mut connection,
        "notifyclientupdated",
        "notifyclientupdated clid=9 client_is_streaming=0",
    );
    assert_eq!(streamers(&mut output), vec![Vec::<u16>::new()]);
}

#[test]
fn early_ice_is_bounded_and_stop_flags_clear_receiver_state_without_stopping_voice() {
    let (mut session, mut connection, mut output) = fixture();
    session.notification(
        &mut connection,
        "notifystreaminfo",
        "notifystreaminfo id=stream-a clid=7 name=Window",
    );
    let generation = active(&mut session);
    for _ in 0..MAX_CANDIDATES {
        session
            .media_input(
                generation,
                Input::Candidate {
                    sdp: "candidate:1 1 udp 1 127.0.0.1 5000 typ host".into(),
                    mid: "0".into(),
                    mline: 0,
                },
            )
            .unwrap();
    }
    assert!(
        session
            .media_input(
                generation,
                Input::Candidate {
                    sdp: "x".into(),
                    mid: "0".into(),
                    mline: 0
                }
            )
            .is_err()
    );
    session.notification(
        &mut connection,
        "notifyclientupdated",
        "notifyclientupdated clid=7 client_is_streaming=0",
    );
    assert!(session.watches.is_empty());
    assert!(session.catalog.is_empty());
    while let Ok(event) = output.try_recv() {
        assert!(matches!(event, client::Event::Streaming(_)));
    }
}
