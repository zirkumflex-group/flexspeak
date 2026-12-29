//! Several servers at once: which one is on screen, and the order they stand in.

use super::*;

#[test]
fn a_server_that_connects_leaves_full_screen_alone() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.ui.fullscreen = Some(app.server().streaming.arrangement());
    let session = app.session_mut(second).unwrap();
    session.connected = false;
    session.activate_on_connect = true;
    let connected = || client::Event::Connected(String::new());
    let _ = app.update(Message::Backend(second, connected()));
    assert_eq!(app.active, Some(first));
    assert!(app.ui.fullscreen.is_some());
    // Nor does it come to the front later by itself.
    app.ui.fullscreen = None;
    let _ = app.update(Message::Backend(second, connected()));
    assert_eq!(app.active, Some(first));
}

#[test]
fn at_launch_the_server_that_is_up_is_shown() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let down = |app: &mut App| {
        let session = app.session_mut(first).unwrap();
        session.connected = false;
        session.outage = Some(Outage {
            cause: client::Cause::NoAnswer,
            next_try: Instant::now(),
        });
    };
    down(&mut app);
    app.show_one_that_is_up();
    assert_eq!(app.active, Some(first), "you chose it");
    app.settling = true;
    app.show_one_that_is_up();
    assert_eq!(app.active, Some(second));
    // Once: the first one coming up changes nothing, nor the second going.
    assert!(!app.settling);
    // Neither does one that got through first and drops hours later.
    app.activate(Some(first));
    app.settling = true;
    let _ = app.update(Message::Backend(
        first,
        client::Event::Connected(String::new()),
    ));
    assert!(!app.settling);
    down(&mut app);
    app.show_one_that_is_up();
    assert_eq!(app.active, Some(first));
    // Nor one shown in place of a server that refused you.
    app.settling = true;
    let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
    assert_eq!(app.active, Some(second));
    assert!(!app.settling);
}

#[test]
fn an_update_brings_back_a_server_that_was_reconnecting() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    for (id, address) in [(first, "a.example"), (second, "b.example")] {
        app.session_mut(id).unwrap().address = address.into();
    }
    let session = app.server_mut();
    (session.connected, session.reconnecting) = (false, true);
    let resume = app.resume_snapshot();
    let servers: Vec<_> = resume.servers.iter().map(|s| s.address.as_str()).collect();
    assert_eq!(servers, ["a.example", "b.example"]);
    assert_eq!(resume.active.as_deref(), Some("a.example"));
    app.session_mut(second).unwrap().stopping = true;
    assert_eq!(app.resume_snapshot().servers.len(), 1);
}

#[test]
fn the_rail_stays_when_the_other_server_goes_by_itself() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
    assert!(app.ui.rail_kept);
    let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
    assert!(!app.ui.rail_kept);
    let (mut app, _first, (second, _b)) = two_servers();
    let _ = app.update(Message::StopServer(second));
    let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
    assert!(!app.ui.rail_kept, "you left it");
}

#[test]
fn servers_keep_the_saved_lists_order_and_the_last_one_shown_takes_over() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let (third, _c) = connection(&mut app);
    for (id, address) in [(first, "c.example"), (second, "a.example"), (third, "x")] {
        app.session_mut(id).unwrap().address = address.into();
    }
    app.servers = ["a.example", "b.example", "c.example"]
        .map(settings::Server::new)
        .to_vec();
    let order = |app: &App| -> Vec<_> { app.rail_sessions().map(|s| s.id).collect() };
    assert_eq!(order(&app), [second, first, third]);
    // The third was looked at last, but is still connecting.
    for id in [second, third, first] {
        let _ = app.update(Message::SwitchServer(id));
    }
    assert_eq!(app.next_active(first), Some(second));
    app.session_mut(third).unwrap().connected = true;
    assert_eq!(app.next_active(first), Some(third));
    app.session_mut(third).unwrap().stopping = true;
    assert_eq!(app.next_active(first), Some(second));
}
