//! The rail of connected servers and the list of saved ones: what a tile and its mark show and do.

use super::*;

#[test]
fn one_server_has_no_rail_and_its_name_lists_the_servers() {
    use crate::ui::state::ServersMenu;
    let mut rt = runtime(connected_quiet, (900.0, 790.0));
    settle(&mut rt);
    assert!(
        rt.find("server-rail").is_none(),
        "nothing to switch between"
    );
    assert!(rt.find("servers-menu").is_none());
    click(&mut rt, "server-switch");
    assert_eq!(rt.state.ui.servers_menu, Some(ServersMenu::Name));
    assert!(
        rt.find("servers-saved-1").is_some(),
        "Friday Squad isn't connected"
    );
    assert!(rt.find("servers-saved-0").is_none(), "Zirkumflex is");
    let only = rt.state.active.unwrap();
    assert!(
        rt.find(&format!("servers-on-{}", only.0)).is_none(),
        "one server isn't a list to switch in"
    );
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.servers_menu.is_none(), "Escape puts it away");
    // Pressed again while open, the name closes its list.
    click(&mut rt, "server-switch");
    click(&mut rt, "server-switch");
    assert!(rt.state.ui.servers_menu.is_none());
    click(&mut rt, "server-switch");
    click(&mut rt, "servers-add");
    assert!(rt.state.ui.servers_menu.is_none());
    assert!(rt.state.server_editor.is_some(), "a new server to fill in");

    // A right-click has this server's own menu, as its tile in the rail would.
    let mut rt = runtime(connected_quiet, (900.0, 790.0));
    settle(&mut rt);
    let (x, y) = rt.find("server-switch").unwrap();
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.rail_menu.map(|(open, _)| open), rt.state.active);
    assert!(rt.state.ui.servers_menu.is_none());

    // With several, the rail stands and the name switches between them too.
    let mut rt = runtime(servers_rail, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("server-rail").is_some());
    let other = rt.state.sessions[1].id;
    click(&mut rt, "server-switch");
    click(&mut rt, &format!("servers-on-{}", other.0));
    assert_eq!(rt.state.active, Some(other));
    assert!(rt.state.ui.servers_menu.is_none());
}

#[test]
fn clicking_tiles_switches_servers_and_the_plus_offers_the_rest() {
    use crate::ui::state::ServersMenu;
    let mut rt = runtime(servers_rail, (900.0, 790.0));
    settle(&mut rt);
    let first = rt.state.active.unwrap();
    let other = rt.state.sessions[1].id;
    click(&mut rt, &format!("rail-{}", other.0));
    assert_eq!(rt.state.active, Some(other));
    click(&mut rt, &format!("rail-{}", first.0));
    assert_eq!(rt.state.active, Some(first));
    click(&mut rt, "rail-add");
    assert_eq!(rt.state.ui.servers_menu, Some(ServersMenu::Rail));
    assert!(
        rt.find("servers-saved-1").is_some(),
        "Friday Squad isn't connected"
    );
    assert!(rt.find("servers-saved-0").is_none(), "Zirkumflex is");
    assert!(
        rt.find(&format!("servers-on-{}", other.0)).is_none(),
        "the tiles beside it switch"
    );
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.ui.servers_menu.is_none());
}

#[test]
fn the_servers_name_is_in_the_title_bar_with_one_server_or_several() {
    for scene in [connected as fn(&mut App), servers_rail] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        assert!(rect(&rt, "server-switch")[1] < theme::size::HEADER);
    }
}

/// Whatever happens on a server, its tile and its mark stay where they are.
#[test]
fn nothing_that_happens_on_a_server_moves_the_rail() {
    let place = |scene: fn(&mut App)| {
        let mut rt = runtime(scene, (1280.0, 800.0));
        settle(&mut rt);
        let ids: Vec<u64> = rt.state.rail_sessions().take(4).map(|s| s.id.0).collect();
        ids.iter()
            .map(|id| rect(&rt, &format!("rail-plate-{id}")))
            .collect::<Vec<_>>()
    };
    let still = place(servers_rail);
    assert_eq!(still.len(), 4);
    for scene in [
        servers_heard as fn(&mut App),
        servers_nobody_hears,
        servers_poked,
        servers_live_elsewhere,
        servers_reconnecting,
        servers_connecting,
        servers_eight,
    ] {
        assert_eq!(place(scene), still);
    }
}

#[test]
fn a_servers_mark_mutes_it_and_its_tile_shows_it() {
    let mut rt = runtime(servers_heard, (1280.0, 800.0));
    let (first, second, third) = {
        let mut servers = rt.state.rail_sessions().map(|session| session.id);
        let mut next = || servers.next().unwrap();
        (next(), next(), next())
    };
    let mut receivers = Vec::new();
    for id in [first, second, third] {
        let (sender, receiver) = tokio::sync::mpsc::channel(16);
        rt.state.session_mut(id).unwrap().session = Some(sender);
        receivers.push(receiver);
    }
    settle(&mut rt);
    click(&mut rt, &format!("rail-mic-{}", second.0));
    assert!(rt.state.session(second).unwrap().muted);
    assert!(!rt.state.session(first).unwrap().muted);
    assert_eq!(rt.state.active, Some(first));
    // Deafened there, it undeafens.
    assert!(rt.state.session(third).unwrap().deafened);
    click(&mut rt, &format!("rail-mic-{}", third.0));
    assert!(!rt.state.session(third).unwrap().deafened);
    // The sidebar's button is about the server on screen, and says so.
    click(&mut rt, &format!("rail-mic-{}", second.0));
    let help = crate::ui::home::microphone_help(&rt.state);
    let title = rt.state.server().title();
    assert!(help.contains(&format!("Mute on {title}")), "{help}");
    click(&mut rt, "mute");
    assert!(rt.state.session(first).unwrap().muted);
    assert!(!rt.state.session(second).unwrap().muted);
    // One you muted by its mark opens with the button once it is on screen, whoever hears
    // you elsewhere.
    click(&mut rt, "mute");
    click(&mut rt, &format!("rail-mic-{}", second.0));
    click(&mut rt, &format!("rail-{}", second.0));
    assert_eq!(rt.state.active, Some(second));
    click(&mut rt, "mute");
    assert!(!rt.state.session(second).unwrap().muted);
    assert!(!rt.state.session(first).unwrap().muted);
}

#[test]
fn a_missing_microphone_shows_on_its_button_your_row_and_the_rail() {
    let mut rt = runtime(servers_no_microphone, (1280.0, 800.0));
    settle(&mut rt);
    let help = crate::ui::home::microphone_help(&rt.state);
    assert!(help.starts_with("No microphone is connected\n"), "{help}");
    assert_eq!(tooltip(&mut rt, "mute"), help);
    assert!(!crate::ui::home::deafen_help(&rt.state).contains("connected"));
    let own = format!("member-{}/voice", rt.state.server().own_id().unwrap());
    assert_eq!(tooltip(&mut rt, &own), "No microphone is connected");
    let shown = rt.state.active.unwrap();
    let mark = tooltip(&mut rt, &format!("rail-mic-{}", shown.0));
    assert!(mark.starts_with("No microphone is connected · "), "{mark}");
    // Muted, you are muted; the reason nobody hears you stays what it is.
    rt.state.server_mut().muted = true;
    assert!(!rt.state.lacking_here());
    assert!(crate::ui::home::microphone_help(&rt.state).starts_with(help.lines().next().unwrap()));
    // Without headphones the other button says it as well.
    let mut rt = runtime(alert_no_audio, (900.0, 790.0));
    settle(&mut rt);
    for key in ["mute", "deafen"] {
        let help = tooltip(&mut rt, key);
        let missing = "No headphones or speakers are connected\n";
        assert!(help.starts_with(missing), "{key}: {help}");
    }
}

#[test]
fn a_card_about_a_device_leads_to_where_that_one_is_chosen() {
    for (scene, title, button, page) in [
        (
            alert_no_audio as fn(&mut App),
            "No sound",
            "Choose Headphones",
            SettingsPage::Audio,
        ),
        (
            alert_audio_fallback,
            "Headphones or speakers switched",
            "Choose Headphones",
            SettingsPage::Audio,
        ),
        (
            alert_no_microphone,
            "No microphone",
            "Choose Microphone",
            SettingsPage::Audio,
        ),
        (
            alert_microphone_fallback,
            "Microphone switched",
            "Choose Microphone",
            SettingsPage::Audio,
        ),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        assert!(says(&rt, title) && says(&rt, button), "{title}");
        let card = rt.state.alerts.current().unwrap().id;
        click(&mut rt, &format!("notice-action-{card}"));
        assert_eq!(rt.state.settings_page, Some(page), "{title}");
    }
}

/// Unmuting changed nothing you could see there, and the mark was dead after it.
#[test]
fn a_channel_that_does_not_let_you_talk_looks_unlike_a_muted_one() {
    let mut rt = runtime(servers_switched, (1280.0, 800.0));
    let shown = rt.state.active.unwrap();
    let (sender, _commands) = tokio::sync::mpsc::channel(16);
    rt.state.session_mut(shown).unwrap().session = Some(sender);
    rt.state.server_mut().state.silenced = true;
    settle(&mut rt);
    assert!(!rt.state.blocked_here(), "muted comes first");
    let mark = format!("rail-mic-{}", shown.0);
    click(&mut rt, &mark);
    assert!(!rt.state.server().muted && rt.state.blocked_here());
    assert!(rt.find("voice/blocked").is_some(), "your row says it too");
    let help = crate::ui::home::microphone_help(&rt.state);
    assert!(help.contains("doesn't let you talk"), "{help}");
    click(&mut rt, &mark);
    assert!(rt.state.server().muted, "and back");
}

#[test]
fn ctrl_and_a_number_shows_that_server() {
    let mut rt = runtime(servers_rail, (1280.0, 800.0));
    settle(&mut rt);
    let servers: Vec<_> = rt.state.rail_sessions().map(|s| s.id).collect();
    for (number, shown) in [('2', 1), ('9', 1), ('1', 0)] {
        key(&mut rt, rune::Key::Command(number), true);
        assert_eq!(rt.state.active, Some(servers[shown]), "{number}");
    }
    rt.state.settings_page = Some(crate::SettingsPage::Servers);
    key(&mut rt, rune::Key::Command('2'), true);
    assert_eq!(rt.state.active, Some(servers[0]), "not under Settings");
}

#[test]
fn servers_have_colours_of_their_own() {
    use crate::ui::rail::server_colour;
    let mut rt = runtime(servers_eight, (1280.0, 800.0));
    settle(&mut rt);
    let s = &rt.state;
    let addresses: Vec<_> = s.sessions.iter().map(|s| s.address.clone()).collect();
    let colours: Vec<_> = addresses
        .iter()
        .map(|address| format!("{:?}", server_colour(s, address)))
        .collect();
    let different: std::collections::BTreeSet<_> = colours.iter().collect();
    assert_eq!(different.len(), addresses.len());
}

#[test]
fn a_tile_shows_the_server_state_without_a_fake_list() {
    assert_eq!(initials("Raid Night"), "RN");
    assert_eq!(initials("Zirkumflex"), "ZI");
    assert_eq!(initials("ts.example.org"), "TE");
    assert_eq!(initials(""), "");
}

/// On a server with very many channels you lose sight of yourself.
#[test]
fn find_me_brings_your_row_into_view_from_any_server() {
    let mut rt = runtime(servers_rail, (1280.0, 800.0));
    let raid = rt.state.rail_sessions().nth(1).unwrap().id;
    many_channels(&mut rt.state, raid);
    settle(&mut rt);
    assert_ne!(rt.state.active, Some(raid));
    let shown = |rt: &Runtime<App>| {
        let [_, top, _, height] = rect(rt, "channel-scroll");
        rt.find("member-1")
            .is_some_and(|(_, y)| y > top + height * 0.2 && y < top + height * 0.8)
    };

    // Off screen: shown, unfolded and scrolled to in one go.
    right_click(&mut rt, &format!("rail-{}", raid.0));
    click(&mut rt, "rail-menu-find");
    settle(&mut rt);
    assert_eq!(rt.state.active, Some(raid));
    assert!(rt.state.ui.rail_menu.is_none());
    assert!(shown(&rt), "at {:?}", rt.find("member-1"));
    assert!(rt.state.ui.found_me);
    let folded = &rt.state.server().collapsed_channels;
    assert!(!folded.contains(&91) && folded.len() == 11, "only its own");

    // Scrolled away and folded again, from the server's name as well.
    for key in ["server-switch".to_owned(), format!("rail-{}", raid.0)] {
        rt.state.server_mut().collapsed_channels.insert(91);
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.find("member-1").is_none());
        right_click(&mut rt, &key);
        click(&mut rt, "rail-menu-find");
        settle(&mut rt);
        assert!(shown(&rt), "from {key}");
    }
}

/// In full screen there is no rail to say that another server hears you.
#[test]
fn full_screen_says_when_another_server_hears_you() {
    let mut rt = runtime(evening_fullscreen_heard_elsewhere, (2560.0, 1440.0));
    settle(&mut rt);
    rt.pointer_move(1280.0, 500.0);
    frames(&mut rt, 3);
    assert!(rt.find("heard-elsewhere").is_some());
    let help = crate::ui::home::microphone_help(&rt.state);
    assert!(help.contains("Heard on Raid Night"), "{help}");
    rt.state.server_mut().muted = false;
    rt.invalidate();
    frames(&mut rt, 3);
    assert!(rt.find("heard-elsewhere").is_none(), "heard here as well");
}

#[test]
fn right_clicking_a_server_in_the_rail_offers_disconnect() {
    let mut rt = runtime(servers_rail, (900.0, 790.0));
    settle(&mut rt);
    let second = rt.state.rail_sessions().nth(1).unwrap();
    let (id, active) = (second.id, rt.state.active);
    right_click(&mut rt, &format!("rail-{}", id.0));
    assert_eq!(rt.state.ui.rail_menu.map(|(open, _)| open), Some(id));
    assert_eq!(rt.state.active, active, "right-clicking doesn't switch");
    click(&mut rt, "rail-menu-disconnect");
    assert!(rt.state.ui.rail_menu.is_none());
    assert!(rt.state.session(id).is_none_or(|session| session.stopping));
}

/// The list opens over the dialog, a pick changes this server alone, and Escape closes the
/// list before the dialog.
#[test]
fn an_identity_is_picked_in_the_server_dialog() {
    let mut rt = runtime(server_edit_identity, (1280.0, 800.0));
    settle(&mut rt);
    let list = crate::ui::settings::IDENTITY_LIST;
    click(&mut rt, &format!("{list}-trigger"));
    assert_eq!(rt.state.ui.open, Some(list));
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.ui.open, None);
    assert!(rt.state.server_editor.is_some(), "the dialog stays");
    click(&mut rt, &format!("{list}-trigger"));
    click(&mut rt, &format!("{list}-option-{}", "b".repeat(40)));
    assert_eq!(
        rt.state.server_editor.as_ref().unwrap().identity,
        "b".repeat(40)
    );
    assert_eq!(rt.state.servers[0].identity, "a".repeat(40), "not yet");
    click(&mut rt, "submit-server");
    assert_eq!(rt.state.servers[0].identity, "b".repeat(40));
    assert!(rt.state.servers[1].identity.is_empty());
}

/// The dialog tells the server's name from yours, and keeps each where it belongs.
#[test]
fn a_server_gets_a_nickname_of_its_own_in_its_dialog() {
    let mut rt = runtime(server_edit, (760.0, 560.0));
    settle(&mut rt);
    assert_eq!(rt.state.ui.server_name.text, "Friday Squad");
    assert_eq!(rt.state.ui.server_nickname.text, "");
    let _ = rt.state.update(crate::Message::ServerNickname("Jo".into()));
    rt.state.sync_fields();
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "submit-server");
    assert!(rt.state.server_editor.is_some(), "too short for a server");
    let _ = rt
        .state
        .update(crate::Message::ServerNickname(" Jan P ".into()));
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "submit-server");
    assert!(rt.state.server_editor.is_none());
    let server = &rt.state.servers[1];
    assert_eq!(server.own_nickname(), Some("Jan P"));
    assert_eq!(server.name, "Friday Squad");
    assert_eq!(rt.state.nickname, "Jan", "the others keep the usual one");
}

#[test]
fn a_server_that_keeps_trying_says_so_and_can_be_tried_now() {
    for (scene, button) in [
        (home_connecting_waiting as fn(&mut App), "try-now-1"),
        (servers_connecting_waiting, "reconnect-now"),
    ] {
        let rt = runtime(scene, (900.0, 790.0));
        assert!(says(&rt, "trying again in "));
        assert!(rt.find(button).is_some());
    }
    // Connecting by hand, there is nothing to wait for.
    for (scene, button) in [
        (home_connecting as fn(&mut App), "try-now-1"),
        (servers_connecting, "reconnect-now"),
    ] {
        let rt = runtime(scene, (900.0, 790.0));
        assert!(!says(&rt, "trying again"));
        assert!(rt.find(button).is_none());
    }
}

#[test]
fn a_dropped_connection_is_not_called_an_old_server() {
    let words = "needs a TeamSpeak 6 server";
    let mut rt = runtime(server_reconnecting, (900.0, 790.0));
    rt.state.server_mut().streaming.catalog.clear();
    rt.invalidate();
    settle(&mut rt);
    assert!(!says(&rt, words), "it was TeamSpeak 6 a moment ago");
    // Told nothing yet, nothing is known to be missing.
    rt.state.server_mut().state.server_version.clear();
    rt.invalidate();
    settle(&mut rt);
    assert!(!says(&rt, words));
    let mut rt = runtime(connected, (900.0, 790.0));
    rt.state.server_mut().streaming.catalog.clear();
    rt.state.server_mut().state.server_version = "3.13.7".into();
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, words), "a TeamSpeak 3 server is one");
}

#[test]
fn each_home_row_connects_to_its_own_server() {
    let mut rt = runtime(home, (900.0, 790.0));
    assert!(rt.find("server-2").is_some());
    // The card fades in before it takes presses.
    run(&mut rt, 30, 1.0 / 60.0);
    press(&mut rt, "connect-1");
    assert_eq!(rt.state.address, "voice.friday.gg:9988");
}
