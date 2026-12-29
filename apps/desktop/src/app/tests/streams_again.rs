//! Streams that open by themselves: after a drop, a streamer's restart or an update, and those of
//! people you always watch.

use super::*;

fn shared(id: &str, publisher: u16) -> streaming::StreamInfo {
    streaming::StreamInfo {
        id: id.into(),
        publisher,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    }
}

/// A watched stream's first picture, on its place of the stage.
fn playing(app: &mut App, id: hub::SessionId, slot: usize, stream: &streaming::StreamInfo) {
    let surfaces = &app.session(id).unwrap().streaming.surfaces;
    let generation = surfaces.get(slot).begin();
    let event = streaming::Event::State {
        generation,
        slot,
        stream: stream.clone(),
        phase: streaming::Phase::Receiving,
        detail: String::new(),
    };
    streaming(app, id, event);
}

/// The streams asked for since the last look.
fn asked_for(commands: &mut mpsc::Receiver<client::Command>) -> Vec<String> {
    let sent = std::iter::from_fn(|| commands.try_recv().ok());
    sent.filter_map(|command| match command {
        client::Command::WatchStream(id) => Some(id),
        _ => None,
    })
    .collect()
}

/// Two servers with people on the first, whose streams are `a`, `b` and `c`.
fn watching_two() -> (App, Connection, Connection, Vec<streaming::StreamInfo>) {
    let (mut app, first, second) = two_servers();
    let (mut other, _commands) = session_fixture();
    app.session_mut(first.0).unwrap().state = std::mem::take(&mut other.server_mut().state);
    // Mara runs a screen and a camera; only the screen is watched.
    let streams = vec![shared("a", 2), shared("b", 3), shared("c", 2)];
    streaming(
        &mut app,
        first.0,
        streaming::Event::Catalog(streams.clone()),
    );
    for (slot, stream) in streams[..2].iter().enumerate() {
        playing(&mut app, first.0, slot, stream);
    }
    (app, first, second, streams)
}

#[test]
fn the_streams_you_watched_are_there_again_when_you_come_back() {
    let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
    let _ = app.update(Message::FocusStream("b".into()));
    let _ = asked_for(&mut to_first);
    let _ = app.update(Message::SwitchServer(second));
    assert_eq!(app.session(first).unwrap().streaming.watched(), 0);
    // Off screen nothing is watched: the picture would play to nobody.
    let list = || streaming::Event::Catalog(streams.clone());
    streaming(&mut app, first, list());
    assert!(asked_for(&mut to_first).is_empty());

    let _ = app.update(Message::SwitchServer(first));
    app.played_sounds.clear();
    // The list fills up over a moment.
    streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
    streaming(
        &mut app,
        first,
        streaming::Event::Catalog(streams[..1].to_vec()),
    );
    assert_eq!(asked_for(&mut to_first), ["a"]);
    playing(&mut app, first, 0, &streams[0]);
    streaming(&mut app, first, list());
    assert_eq!(asked_for(&mut to_first), ["b"], "not her camera");
    playing(&mut app, first, 1, &streams[1]);
    let view = &app.server().streaming;
    assert_eq!(
        view.stage().map(|watch| watch.stream.id.as_str()),
        Some("b"),
        "laid out as it was"
    );
    assert!(app.played_sounds.is_empty(), "nobody has just gone live");
    streaming(&mut app, first, list());
    assert!(asked_for(&mut to_first).is_empty(), "once");
}

#[test]
fn a_layout_made_while_streams_come_back_stays() {
    let (mut app, (first, _a), (second, _b), streams) = watching_two();
    let _ = app.update(Message::FocusStream("b".into()));
    let _ = app.update(Message::SwitchServer(second));
    let _ = app.update(Message::SwitchServer(first));
    playing(&mut app, first, 0, &streams[0]);
    let _ = app.update(Message::StreamLayout(None));
    playing(&mut app, first, 1, &streams[1]);
    assert!(app.server().streaming.stage().is_none(), "still the grid");
}

#[test]
fn a_stream_you_were_let_in_to_by_hand_isnt_asked_for_again() {
    let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
    app.server_mut().streaming.watching[0].comeback.by_hand = true;
    let _ = app.update(Message::SwitchServer(second));
    let _ = app.update(Message::SwitchServer(first));
    let _ = asked_for(&mut to_first);
    streaming(&mut app, first, streaming::Event::Catalog(streams));
    assert_eq!(asked_for(&mut to_first), ["b"]);
}

#[test]
fn someone_always_watched_waits_until_you_are_on_their_server() {
    let (mut app, (first, mut to_first), (second, _b), streams) = watching_two();
    app.auto_watch.insert("uid-2".into());
    let _ = app.update(Message::SwitchServer(second));
    let session = app.session_mut(first).unwrap();
    session.rewatch.clear();
    session.streaming.catalog.clear();
    let _ = asked_for(&mut to_first);
    streaming(
        &mut app,
        first,
        streaming::Event::Catalog(streams[..1].to_vec()),
    );
    assert!(asked_for(&mut to_first).is_empty());
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::SwitchServer(first));
    streaming(&mut app, first, streaming::Event::Catalog(streams));
    assert_eq!(asked_for(&mut to_first)[0], "a");
}

#[test]
fn after_a_dropped_connection_an_empty_list_doesnt_end_the_wait() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let state = app.server().state.clone();
    let lost = client::Event::Status(client::CONNECTION_LOST.into());
    let _ = app.update(Message::Backend(first, lost));
    let _ = app.update(Message::Backend(first, client::Event::Connected("".into())));
    let _ = app.update(Message::Backend(first, client::Event::State(state)));
    let _ = asked_for(&mut to_first);
    streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
    streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
    let asked = asked_for(&mut to_first);
    assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
    // Whoever isn't back in time is let go, and doesn't open by themselves later.
    for person in ["uid-9", "uid-2"] {
        app.server_mut().rewatch = vec![Again::Person(person.into())];
        app.server_mut().rewatch_until = Some(Instant::now());
        streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
        assert!(app.server().rewatch.is_empty());
        assert!(asked_for(&mut to_first).is_empty());
    }
}

/// When a whole line goes dead, a watched stream breaks off first and waits to be tried again.
/// The server connection is given up later, and the list of streams empties before it says so.
#[test]
fn a_stream_that_broke_off_before_the_connection_dropped_comes_back_too() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let state = app.server().state.clone();
    let tell = |app: &mut App, event| {
        let _ = app.update(Message::Backend(first, event));
    };
    for (slot, stream) in streams[..2].iter().enumerate() {
        let generation = app
            .server()
            .streaming
            .watching(&stream.id)
            .unwrap()
            .generation;
        let failed = streaming::Event::State {
            generation,
            slot,
            stream: stream.clone(),
            phase: streaming::Phase::Failed,
            detail: "The video connection was interrupted".into(),
        };
        streaming(&mut app, first, failed);
    }
    assert_eq!(app.server().streaming.held().count(), 2);
    streaming(&mut app, first, streaming::Event::Lost);
    streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
    tell(
        &mut app,
        client::Event::Status(client::CONNECTION_LOST.into()),
    );
    tell(&mut app, client::Event::Connected("".into()));
    tell(&mut app, client::Event::State(state));
    streaming(&mut app, first, streaming::Event::Catalog(Vec::new()));
    let _ = asked_for(&mut to_first);
    // Their own connection took longer, but not a minute.
    let left = app.server().rewatch_until.unwrap() - Instant::now();
    assert!(left > std::time::Duration::from_secs(50), "{left:?}");
    streaming(&mut app, first, streaming::Event::Catalog(streams));
    let asked = asked_for(&mut to_first);
    assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
}

/// As the client sends it: the streams end, one by one, then the connection is said to be lost.
#[test]
fn a_dropped_connection_brings_the_streams_back_as_they_were_laid_out() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let state = app.server().state.clone();
    let _ = app.update(Message::FocusStream("a".into()));
    let _ = app.update(Message::HideStream("b".into()));
    // One stream has the screen as it happens. The hidden one is the last to end.
    let _ = app.update(Message::StreamAlone("a".into()));
    assert!(app.ui.fullscreen.is_some());
    let view = &app.server().streaming;
    let generations = [0, 1].map(|n| view.watching(&streams[n].id).unwrap().generation);
    streaming(&mut app, first, streaming::Event::Lost);
    for (slot, generation) in generations.into_iter().enumerate() {
        let stream = &streams[slot];
        let ended = streaming::Event::State {
            generation,
            slot,
            stream: stream.clone(),
            phase: streaming::Phase::Stopped,
            detail: "The server connection ended".into(),
        };
        streaming(&mut app, first, ended);
    }
    assert_eq!(app.server().streaming.watched(), 0);
    let lost = client::Event::Status(client::CONNECTION_LOST.into());
    let _ = app.update(Message::Backend(first, lost));
    assert!(app.ui.fullscreen.is_none());
    let _ = app.update(Message::Backend(first, client::Event::Connected("".into())));
    let _ = app.update(Message::Backend(first, client::Event::State(state)));
    let _ = asked_for(&mut to_first);
    streaming(&mut app, first, streaming::Event::Catalog(streams.clone()));
    let asked = asked_for(&mut to_first);
    assert!(asked.contains(&"a".into()) && asked.contains(&"b".into()));
    for (slot, stream) in streams[..2].iter().enumerate() {
        playing(&mut app, first, slot, stream);
    }
    let view = &app.server().streaming;
    assert_eq!(view.stage().unwrap().stream.id, "a", "large as before");
    assert!(view.is_hidden("b") && !view.others_hidden);
}

/// Mara, whose stream `a` you watch, drops out of the channel. As the client tells it: the
/// tree first, then the end of her stream, then the list without her streams.
fn mara_drops_out(app: &mut App, id: hub::SessionId, streams: &[streaming::StreamInfo]) {
    let mut state = app.session(id).unwrap().state.clone();
    let lobby = state.current.as_mut().unwrap();
    lobby.members.retain(|member| member.uid != "uid-2");
    state.channels[0] = lobby.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    her_stream_ends(app, id, "Mara left your channel.");
    let left = streams.iter().filter(|stream| stream.publisher != 2);
    let left = streaming::Event::Catalog(left.cloned().collect());
    streaming(app, id, left);
}

/// Stream `a`, if you watch it, ends for the reason given.
fn her_stream_ends(app: &mut App, id: hub::SessionId, detail: &str) {
    let watching = app.session(id).unwrap().streaming.watching("a");
    let Some(watch) = watching.map(|watch| (watch.generation, watch.slot, &watch.stream)) else {
        return;
    };
    let ended = streaming::Event::State {
        generation: watch.0,
        slot: watch.1,
        stream: watch.2.clone(),
        phase: streaming::Phase::Stopped,
        detail: detail.into(),
    };
    streaming(app, id, ended);
}

/// Mara is back, as after her app restarted: under another number, with another stream.
fn mara_is_back(app: &mut App, id: hub::SessionId, streams: &[streaming::StreamInfo]) {
    let mut state = app.session(id).unwrap().state.clone();
    let lobby = state.current.as_mut().unwrap();
    lobby.members.push(client::Member {
        id: 9,
        uid: "uid-2".into(),
        name: "Mara".into(),
        ..client::Member::default()
    });
    state.channels[0] = lobby.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let others = streams.iter().filter(|stream| stream.publisher != 2);
    let live = others.cloned().chain([shared("new", 9)]);
    let live = streaming::Event::Catalog(live.collect());
    streaming(app, id, live);
}

/// What you were told of streams that ended.
fn told_of_ends(app: &App) -> Vec<(String, u32)> {
    let told = app.alerts.history();
    told.filter(|logged| logged.source == Source::StreamEnded)
        .map(|logged| (logged.detail.clone(), logged.reports))
        .collect()
}

#[test]
fn a_streamer_whose_app_restarts_is_watched_again_without_a_word() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let _ = asked_for(&mut to_first);
    assert!(app.auto_watch.is_empty(), "opened by hand");
    mara_drops_out(&mut app, first, &streams);
    assert_eq!(app.server().streaming.watched(), 1, "hers is gone");
    app.tell_of_departures(Instant::now());
    mara_is_back(&mut app, first, &streams);
    assert_eq!(asked_for(&mut to_first), ["new"]);
    app.tell_of_departures(Instant::now() + BACK_SOON);
    assert!(told_of_ends(&app).is_empty());
    // Once: what she shares after that waits for you.
    let list = vec![shared("b", 3), shared("new", 9), shared("newer", 9)];
    streaming(&mut app, first, streaming::Event::Catalog(list));
    assert!(asked_for(&mut to_first).is_empty());
}

#[test]
fn a_streamer_who_stays_away_is_told_by_name_after_a_moment() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let _ = asked_for(&mut to_first);
    mara_drops_out(&mut app, first, &streams);
    let now = Instant::now();
    app.tell_of_departures(now + BACK_SOON / 2);
    assert!(told_of_ends(&app).is_empty(), "she may only be restarting");
    for later in [BACK_SOON, BACK_SOON * 2] {
        app.tell_of_departures(now + later);
        let told = ("Mara left your channel.".to_owned(), 1);
        assert_eq!(told_of_ends(&app), [told], "once");
    }
    // After a minute her stream waits for you like any other.
    let left = app.server().rewatch_until.unwrap() - now;
    assert!(left <= REWATCH_WAIT_LOST && left > REWATCH_WAIT_LOST / 2);
    app.server_mut().rewatch_until = Some(Instant::now());
    mara_is_back(&mut app, first, &streams);
    assert!(asked_for(&mut to_first).is_empty());
}

/// Stopped by you or by her, her stream isn't opened for you once she is back.
#[test]
fn a_stream_that_was_stopped_stays_so_when_its_streamer_comes_back() {
    type Way = fn(&mut App, hub::SessionId, &[streaming::StreamInfo]);
    fn stop(id: Option<&str>) -> Message {
        Message::StopWatching(id.map(str::to_owned))
    }
    let ways: [Way; 4] = [
        |app, id, streams| {
            let _ = app.update(stop(Some("a")));
            mara_drops_out(app, id, streams);
        },
        |app, id, streams| {
            let _ = app.update(stop(None));
            mara_drops_out(app, id, streams);
        },
        // She has just left as you press Stop Watching All.
        |app, id, streams| {
            mara_drops_out(app, id, streams);
            let _ = app.update(stop(None));
        },
        |app, id, streams| {
            her_stream_ends(app, id, "Mara stopped sharing.");
            mara_drops_out(app, id, streams);
        },
    ];
    for (way, stops) in ways.iter().enumerate() {
        let (mut app, (first, mut to_first), _second, streams) = watching_two();
        stops(&mut app, first, &streams);
        let _ = asked_for(&mut to_first);
        mara_is_back(&mut app, first, &streams);
        assert!(asked_for(&mut to_first).is_empty(), "way {way}");
        app.tell_of_departures(Instant::now() + BACK_SOON);
        assert!(told_of_ends(&app).is_empty(), "way {way}");
    }
}

#[test]
fn leaving_the_channel_yourself_says_nothing_of_who_is_left_behind() {
    let (mut app, (first, _a), _second, streams) = watching_two();
    mara_drops_out(&mut app, first, &streams);
    let mut state = app.server().state.clone();
    state.current = Some(state.channels[1].clone());
    let _ = app.update(Message::Backend(first, client::Event::State(state)));
    app.tell_of_departures(Instant::now() + BACK_SOON);
    assert!(told_of_ends(&app).is_empty());
}

/// Somebody back with more streams than you can watch opens as many as there is room for:
/// one more would be refused, and said so, though nobody asked for it.
#[test]
fn no_more_streams_open_by_themselves_than_can_be_watched() {
    let (mut app, (first, mut to_first), _second, _streams) = watching_two();
    let _ = asked_for(&mut to_first);
    app.server_mut()
        .expect(vec![Again::Person("uid-2".into())], REWATCH_WAIT);
    let many = (0..streaming::MAX_WATCHES).map(|n| shared(&format!("more-{n}"), 2));
    let many = [shared("a", 2), shared("b", 3)].into_iter().chain(many);
    streaming(&mut app, first, streaming::Event::Catalog(many.collect()));
    let asked = asked_for(&mut to_first).len();
    assert_eq!(asked, streaming::MAX_WATCHES - 2);
}

/// Whom you watched is saved for an update's restart and watched again after it, but not who
/// let you in by hand: they would be asked again.
#[test]
fn an_update_brings_back_the_streams_you_watched() {
    let (mut app, (first, _a), (second, _b), streams) = watching_two();
    for (id, address) in [(first, "a.example"), (second, "b.example")] {
        app.session_mut(id).unwrap().address = address.into();
    }
    let watched = |app: &App| {
        let servers = app.resume_snapshot().servers.into_iter();
        servers.map(|server| server.watching).collect::<Vec<_>>()
    };
    assert_eq!(watched(&app), [vec!["uid-2", "uid-3"], vec![]]);
    app.server_mut().streaming.watching[1].comeback.by_hand = true;
    assert_eq!(watched(&app), [vec!["uid-2"], vec![]]);
    // Neither is lost while their own app restarts, or while you are on another server.
    let mut gone = watching_two();
    for id in [gone.1.0, gone.2.0] {
        gone.0.session_mut(id).unwrap().address = format!("{}.example", id.0);
    }
    mara_drops_out(&mut gone.0, gone.1.0, &streams);
    assert_eq!(watched(&gone.0)[0], ["uid-2", "uid-3"]);
    let _ = app.update(Message::SwitchServer(second));
    assert_eq!(watched(&app), [vec!["uid-2"], vec![]]);

    let saved = app.resume_snapshot().servers.remove(0);
    let (mut back, (first, mut to_first), _second) = two_servers();
    let state = app.session(first).unwrap().state.clone();
    let session = back.server_mut();
    session.connected = false;
    session.watch_people_again(&saved.watching);
    session.resume = Some(saved);
    let connected = client::Event::Connected(String::new());
    for event in [connected, client::Event::State(state)] {
        let _ = back.update(Message::Backend(first, event));
    }
    // The list fills up over a moment.
    for list in [Vec::new(), streams] {
        streaming(&mut back, first, streaming::Event::Catalog(list));
    }
    assert_eq!(asked_for(&mut to_first), ["a", "c"], "Mara's, not Theo's");
}

#[test]
fn a_stream_put_away_shows_once_it_opens_by_itself() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let _ = asked_for(&mut to_first);
    let _ = app.update(Message::HideStream("c".into()));
    assert!(app.server().streaming.is_hidden("c"));
    // Mara, whose camera it is.
    let _ = app.update(Message::ToggleAutoWatch(2));
    assert_eq!(asked_for(&mut to_first), ["c"]);
    assert!(!app.server().streaming.is_hidden("c"));
    // It opens as well when the connection was lost while it was only on offer.
    let _ = app.update(Message::HideStream("c".into()));
    app.server_mut().lose_streams(None);
    app.server_mut().streaming.reset();
    let due = app.server_mut().watch_again(&streams, Instant::now());
    assert!(due.contains(&"c".into()));
    assert!(!app.server().streaming.is_hidden("c"));
    // And when a try at it that failed is made again.
    playing(&mut app, first, 1, &streams[1]);
    let _ = app.update(Message::HideStream("c".into()));
    let now = Instant::now();
    let retry = WatchRetry {
        tries: 1,
        failed: now,
        due: Some(now),
    };
    let session = app.server_mut();
    session.streaming.settle();
    session.streaming.catalog = streams.clone();
    session.watch_retries.insert("c".into(), retry);
    assert_eq!(app.due_watch_retries(now), [(first, "c".to_owned())]);
    assert!(!app.server().streaming.is_hidden("c"));
    // And when it is opened for being hers, as in a channel you come to.
    playing(&mut app, first, 1, &streams[1]);
    let _ = app.update(Message::HideStream("c".into()));
    assert!(app.server().streaming.is_hidden("c"));
    app.server_mut().rewatch.clear();
    app.server_mut().streaming.settle();
    app.server_mut().catalog_seen = false;
    streaming(&mut app, first, streaming::Event::Catalog(streams));
    assert!(asked_for(&mut to_first).contains(&"c".into()));
    assert!(!app.server().streaming.is_hidden("c"));
}

#[test]
fn a_layout_isnt_kept_for_a_stream_that_wont_come_back() {
    let (mut app, (first, _a), (second, _b), streams) = watching_two();
    app.server_mut().streaming.watching[0].comeback.by_hand = true;
    app.server_mut().streaming.watching[1].comeback.by_hand = true;
    let _ = app.update(Message::FocusStream("b".into()));
    let _ = app.update(Message::SwitchServer(second));
    let _ = app.update(Message::SwitchServer(first));
    assert!(!app.server().streaming.had_a_place("b"));
    // Neither once the wait for the rest is over.
    playing(&mut app, first, 1, &streams[1]);
    app.server_mut().streaming.leave(|_| true);
    assert!(app.server().streaming.had_a_place("b"));
    app.server_mut().streaming.clear_picture();
    let _ = app.update(Message::WatchStream("c".into()));
    assert!(!app.server().streaming.had_a_place("b"));
}

/// Folded away, the others come back for a stream you ask for, which would otherwise join
/// them out of sight. In full screen as well, and once that is left.
#[test]
fn a_stream_you_ask_for_is_not_folded_away() {
    let (mut app, (_, mut to_first), _second, _streams) = watching_two();
    let _ = asked_for(&mut to_first);
    let _ = app.update(Message::FocusStream("a".into()));
    let _ = app.update(Message::HideOtherStreams(true));
    let _ = app.update(Message::StreamAlone("a".into()));
    assert!(app.server().streaming.others_hidden);
    let _ = app.update(Message::WatchStream("c".into()));
    assert!(!app.server().streaming.others_hidden);
    let _ = app.update(Message::LeaveFullscreen);
    assert!(!app.server().streaming.others_hidden);
    assert_eq!(app.server().streaming.focused.as_deref(), Some("a"));
}

#[test]
fn a_hidden_stream_plays_on_and_comes_back() {
    let (mut app, (first, mut to_first), _second, streams) = watching_two();
    let _ = asked_for(&mut to_first);
    app.ui.stream_hover = Some("b".into());
    let _ = app.update(Message::HideStream("b".into()));
    assert!(to_first.try_recv().is_err(), "the server isn't told");
    assert!(app.ui.stream_hover.is_none(), "its bar went with it");
    let view = &app.server().streaming;
    assert_eq!((view.watched(), view.shown().count()), (2, 1));
    // Watching one you had put away brings it back, as does the button over the streams.
    let _ = app.update(Message::HideStream("c".into()));
    assert!(app.server().streaming.is_hidden("c"));
    let _ = app.update(Message::WatchStream("c".into()));
    assert!(!app.server().streaming.is_hidden("c"));
    let _ = app.update(Message::ShowStream(Some("b".into())));
    assert_eq!(app.server().streaming.shown().count(), 2);
    // Away and back, one that was hidden still is.
    let _ = app.update(Message::HideStream("b".into()));
    let second = app.sessions[1].id;
    let _ = app.update(Message::SwitchServer(second));
    let _ = app.update(Message::SwitchServer(first));
    for (slot, stream) in streams[..2].iter().enumerate() {
        playing(&mut app, first, slot, stream);
    }
    assert!(app.server().streaming.is_hidden("b"));
    // With all of them hidden one by one, the tab over the last brings them back.
    let _ = app.update(Message::HideStream("c".into()));
    let _ = app.update(Message::ShowOthers);
    assert!(
        !["b", "c"]
            .iter()
            .any(|id| app.server().streaming.is_hidden(id))
    );
}

#[test]
fn a_person_picked_for_it_has_their_streams_joined_as_they_go_live() {
    let (mut app, mut commands) = session_fixture();
    if !streaming::AVAILABLE {
        return;
    }
    let id = app.active.unwrap();
    let other = app
        .server()
        .state
        .current_members()
        .iter()
        .find(|member| !member.is_self)
        .unwrap()
        .clone();
    let stream = |publisher: u16| streaming::StreamInfo {
        id: format!("stream-{publisher}"),
        publisher,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    };
    let mut joined = |app: &mut App, streams: Vec<streaming::StreamInfo>| {
        let event = streaming::Event::Catalog(streams);
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        let mut joined = Vec::new();
        while let Ok(command) = commands.try_recv() {
            if let client::Command::WatchStream(stream) = command {
                joined.push(stream);
            }
        }
        joined
    };
    let theirs = format!("stream-{}", other.id);
    assert!(
        joined(&mut app, vec![stream(other.id)]).is_empty(),
        "nobody is picked at first"
    );

    // Picked while live: joined straight away, and kept for the next launch.
    let _ = app.update(Message::ToggleAutoWatch(other.id));
    assert_eq!(
        joined(&mut app, vec![stream(other.id)]),
        std::slice::from_ref(&theirs)
    );
    assert!(app.edited_settings().auto_watch.contains(&other.uid));
    assert!(
        joined(&mut app, vec![stream(other.id)]).is_empty(),
        "a stream you left isn't joined again while it runs"
    );

    assert!(joined(&mut app, vec![]).is_empty());
    assert_eq!(joined(&mut app, vec![stream(other.id)]), [theirs]);

    let _ = app.update(Message::ToggleAutoWatch(other.id));
    assert!(app.edited_settings().auto_watch.is_empty());
    assert!(joined(&mut app, vec![]).is_empty());
    assert!(joined(&mut app, vec![stream(other.id)]).is_empty());
}

#[test]
fn a_failed_watch_of_someone_picked_is_tried_again_a_few_times() {
    let (mut app, mut commands) = session_fixture();
    if !streaming::AVAILABLE {
        return;
    }
    let id = app.active.unwrap();
    let other = app
        .server()
        .state
        .current_members()
        .iter()
        .find(|member| !member.is_self)
        .unwrap()
        .clone();
    let stream = streaming::StreamInfo {
        id: format!("stream-{}", other.id),
        publisher: other.id,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    };
    let catalog = streaming::Event::Catalog(vec![stream.clone()]);
    let _ = app.update(Message::Backend(id, client::Event::Streaming(catalog)));
    let fail = |app: &mut App, generation: u64| {
        let event = streaming::Event::State {
            generation,
            slot: 0,
            stream: stream.clone(),
            phase: streaming::Phase::Failed,
            detail: "The video connection was interrupted. Watch again to reconnect.".into(),
        };
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    };
    let mut tried = |app: &mut App, after: u64| {
        let later = Instant::now() + std::time::Duration::from_secs(after);
        for (id, stream) in app.due_watch_retries(later) {
            app.send_to(id, client::Command::WatchStream(stream));
        }
        let mut tries = 0;
        while let Ok(command) = commands.try_recv() {
            tries += usize::from(matches!(command, client::Command::WatchStream(_)));
        }
        tries
    };

    let reported = |app: &App| {
        app.alerts
            .history()
            .filter(|logged| logged.source == Source::StreamWatch)
            .map(|logged| logged.reports)
            .sum::<u32>()
    };
    // Nobody picked: a failed watch waits for you, and says so.
    fail(&mut app, 1);
    assert_eq!(tried(&mut app, 60), 0);
    assert_eq!(reported(&app), 1);

    // Picked: tried again three times, later each time, without a word until the last.
    let _ = app.update(Message::ToggleAutoWatch(other.id));
    assert_eq!(tried(&mut app, 0), 1, "joined at once as it is live");
    for (generation, delay) in [(2, 3), (3, 10), (4, 30)] {
        fail(&mut app, generation);
        assert_eq!(reported(&app), 1, "a try is coming");
        assert_eq!(tried(&mut app, delay - 1), 0, "not before {delay} s");
        assert_eq!(tried(&mut app, delay), 1);
    }
    fail(&mut app, 5);
    assert_eq!(tried(&mut app, 600), 0, "then it waits for you");
    assert_eq!(reported(&app), 2);

    // A streamer who declines, or doesn't answer, is not asked again, even with tries to
    // spare.
    app.server_mut().watch_retries.clear();
    for (generation, detail) in [
        (6, "Mara didn't let you in."),
        (7, "Mara didn't answer your request."),
    ] {
        let event = streaming::Event::State {
            generation,
            slot: 0,
            stream: stream.clone(),
            phase: streaming::Phase::Failed,
            detail: detail.into(),
        };
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        assert_eq!(tried(&mut app, 600), 0, "{detail}");
    }
    assert!(streaming::publisher_said_no(
        "The streamer didn't answer your request."
    ));
    assert!(!streaming::publisher_said_no(
        "The video connection was interrupted. Watch again to reconnect."
    ));

    // Your own Watch or Stop takes over from a try that is still to come.
    for (generation, own) in [
        (8, Message::WatchStream(stream.id.clone())),
        (9, Message::StopWatching(Some(stream.id.clone()))),
    ] {
        let watch = usize::from(matches!(own, Message::WatchStream(_)));
        app.server_mut().watch_retries.clear();
        fail(&mut app, generation);
        assert!(app.server().watch_retries.contains_key(&stream.id));
        let _ = app.update(own);
        assert!(!app.server().watch_retries.contains_key(&stream.id));
        assert!(
            tried(&mut app, 600) <= watch,
            "only your own Watch went out"
        );
    }

    // A try that finds the stream gone leaves it.
    let soon = Instant::now();
    app.server_mut().watch_retries.insert(
        "gone".into(),
        WatchRetry {
            tries: 1,
            failed: soon,
            due: Some(soon),
        },
    );
    assert_eq!(tried(&mut app, 1), 0);

    // A failure long after the last starts the tries over.
    let mut retries = HashMap::new();
    let now = Instant::now();
    assert_eq!(
        retry_watch(&mut retries, "s", false, now + WATCH_RETRY_RESET),
        Some(WATCH_RETRIES[0])
    );
    assert_eq!(
        retry_watch(&mut retries, "s", false, now + WATCH_RETRY_RESET * 2),
        Some(WATCH_RETRIES[0])
    );
}

/// The stream someone shares in the session fixture, listed in the channel.
fn live_stream(app: &mut App) -> streaming::StreamInfo {
    let members = app.server().state.current_members();
    let publisher = members.iter().find(|member| !member.is_self).unwrap().id;
    let stream = streaming::StreamInfo {
        id: "s".into(),
        publisher,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    };
    streaming_event(app, streaming::Event::Catalog(vec![stream.clone()]));
    stream
}

fn streaming_event(app: &mut App, event: streaming::Event) {
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
}

/// Takes a watch through `phases`; a failed one was interrupted.
fn watch_goes(
    app: &mut App,
    stream: &streaming::StreamInfo,
    generation: u64,
    phases: &[streaming::Phase],
) {
    for phase in phases {
        let event = streaming::Event::State {
            generation,
            slot: 0,
            stream: stream.clone(),
            phase: *phase,
            detail: if *phase == streaming::Phase::Failed {
                "The video connection was interrupted. Watch again to reconnect.".into()
            } else {
                String::new()
            },
        };
        streaming_event(app, event);
    }
}

/// The streams tried again by `seconds` from now.
fn tried_after(app: &mut App, seconds: u64) -> Vec<String> {
    let later = Instant::now() + std::time::Duration::from_secs(seconds);
    let due = app.due_watch_retries(later).into_iter();
    due.map(|(_, stream)| stream).collect()
}

#[test]
fn a_stream_that_breaks_off_comes_back_by_itself_unless_you_stop_it() {
    use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
    let (mut app, _commands) = session_fixture();
    if !streaming::AVAILABLE {
        return;
    }
    let stream = live_stream(&mut app);
    let label = |app: &App| app.server().streaming.watching("s").map(|w| w.label());
    let reported = |app: &App| {
        app.alerts
            .history()
            .any(|logged| logged.source == Source::StreamWatch)
    };
    assert!(app.auto_watch.is_empty(), "nobody is picked for it");
    let whole = [Requesting, Negotiating, Receiving, Failed];
    watch_goes(&mut app, &stream, 1, &whole);
    assert_eq!(label(&app), Some("Reconnecting"), "it keeps its place");
    assert!(!reported(&app), "a try is coming");
    assert!(tried_after(&mut app, 2).is_empty());
    assert_eq!(tried_after(&mut app, 3), ["s"]);
    watch_goes(&mut app, &stream, 2, &[Requesting, Negotiating]);
    assert_eq!(label(&app), Some("Reconnecting"));
    // Back again, it is a stream like any other.
    watch_goes(&mut app, &stream, 2, &[Receiving]);
    assert_eq!(label(&app), Some(Receiving.label()));

    // Down for good, the tries run out: it leaves the stage and says why.
    watch_goes(&mut app, &stream, 2, &[Failed]);
    assert_eq!(tried_after(&mut app, 10), ["s"], "the second is later");
    watch_goes(&mut app, &stream, 3, &[Requesting, Failed]);
    assert_eq!(tried_after(&mut app, 30), ["s"]);
    assert!(!reported(&app));
    watch_goes(&mut app, &stream, 4, &[Requesting, Negotiating, Failed]);
    assert_eq!(label(&app), None);
    assert!(reported(&app));
    assert!(tried_after(&mut app, 600).is_empty());

    // Your Stop ends it while it waits, and while it is tried.
    app.server_mut().watch_retries.clear();
    watch_goes(&mut app, &stream, 5, &whole);
    let _ = app.update(Message::StopWatching(Some("s".into())));
    assert_eq!(label(&app), None);
    assert!(tried_after(&mut app, 600).is_empty());
    watch_goes(&mut app, &stream, 6, &whole);
    assert_eq!(tried_after(&mut app, 3), ["s"]);
    watch_goes(&mut app, &stream, 7, &[Requesting]);
    let _ = app.update(Message::StopWatching(Some("s".into())));
    assert_eq!(label(&app), None);
    assert!(tried_after(&mut app, 600).is_empty());

    // One that never showed a picture waits for you, as before.
    watch_goes(&mut app, &stream, 8, &[Requesting, Negotiating, Failed]);
    assert_eq!(label(&app), None);
    assert!(tried_after(&mut app, 600).is_empty());
}

#[test]
fn a_stream_on_its_way_back_leaves_when_there_is_nothing_to_come_back_to() {
    use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
    let (mut app, _commands) = session_fixture();
    if !streaming::AVAILABLE {
        return;
    }
    let stream = live_stream(&mut app);
    let whole = [Requesting, Negotiating, Receiving, Failed];
    watch_goes(&mut app, &stream, 1, &whole);
    streaming_event(&mut app, streaming::Event::Catalog(Vec::new()));
    assert!(
        app.server().streaming.watching.is_empty(),
        "its share ended"
    );
    assert!(tried_after(&mut app, 600).is_empty());

    // The client could not start the try, so nothing takes the place over.
    live_stream(&mut app);
    app.server_mut().watch_retries.clear();
    watch_goes(&mut app, &stream, 2, &whole);
    assert_eq!(tried_after(&mut app, 3), ["s"]);
    assert_eq!(app.server().streaming.watching.len(), 1);
    assert!(tried_after(&mut app, 4).is_empty());
    assert!(app.server().streaming.watching.is_empty());
}

#[test]
fn a_streamer_who_lets_people_in_by_hand_is_asked_once_more_at_most() {
    use streaming::Phase::{Failed, Negotiating, Receiving, Requesting};
    let (mut app, _commands) = session_fixture();
    if !streaming::AVAILABLE {
        return;
    }
    let stream = live_stream(&mut app);
    watch_goes(&mut app, &stream, 1, &[Requesting, Negotiating, Receiving]);
    app.server_mut().streaming.watching[0].comeback.by_hand = true;
    watch_goes(&mut app, &stream, 1, &[Failed]);
    assert_eq!(tried_after(&mut app, 3), ["s"]);
    watch_goes(&mut app, &stream, 2, &[Requesting]);
    // Whether they answer or not, that was it.
    app.server_mut().streaming.watching[0].comeback.by_hand = true;
    watch_goes(&mut app, &stream, 2, &[Failed]);
    assert!(app.server().streaming.watching.is_empty());
    assert!(tried_after(&mut app, 600).is_empty());
}
