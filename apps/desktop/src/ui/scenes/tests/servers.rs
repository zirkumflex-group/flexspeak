//! The servers as the window shows them: what stays and works while a connection is away, the
//! menus about a server, the rows on Home, the dialogs for one, and what is asked before you
//! leave.

use super::chat_panel::element;
use super::*;
use crate::hub;
use client::Command;
use rune::{ElementInfo, Key};
use tokio::sync::mpsc;

const WIDE: (f32, f32) = (1180.0, 790.0);
const SIZES: [(f32, f32); 2] = [crate::MIN_SIZE, WIDE];

/// The connections of these servers, to read what each is told.
fn listen(rt: &mut Runtime<App>, servers: &[hub::SessionId]) -> Vec<mpsc::Receiver<Command>> {
    let connection = |id: &hub::SessionId| {
        let (sender, commands) = mpsc::channel(8);
        rt.state.session_mut(*id).unwrap().session = Some(sender);
        commands
    };
    servers.iter().map(connection).collect()
}

/// The connection to the server on screen drops, and is tried again after so many seconds.
fn drops(rt: &mut Runtime<App>, seconds: u64) {
    let wait = Duration::from_secs(seconds);
    drop_connection(&mut rt.state, client::Cause::Restarting, wait);
    rt.invalidate();
    settle(rt);
}

fn told(rt: &mut Runtime<App>, event: client::Event) {
    let id = rt.state.active.unwrap();
    let _ = rt.state.update(crate::Message::Backend(id, event));
    rt.invalidate();
    settle(rt);
}

fn within(element: &ElementInfo, outer: &ElementInfo) -> bool {
    let rest = element.path.strip_prefix(&outer.path);
    !element.exiting && rest.is_some_and(|rest| rest.starts_with('/'))
}

/// The texts inside the element with this key, in order.
fn texts(rt: &Runtime<App>, key: &str) -> Vec<String> {
    let outer = element(rt, key);
    let inside = rt.elements().into_iter().filter(|e| within(e, &outer));
    inside.filter_map(|e| e.text).collect()
}

/// Every channel, stream and button that needs the server is out of reach while the connection
/// is away. The buttons for your own microphone and sound aren't, and stay where your hand
/// knows them.
#[test]
fn the_voice_buttons_stay_put_and_work_while_the_connection_is_away() {
    for size in SIZES {
        let mut rt = runtime(connected, size);
        settle(&mut rt);
        let mut commands = commands(&mut rt);
        let foot = |rt: &Runtime<App>| {
            ["mute", "deafen", "disconnect", "mic-level", "share-screen"].map(|key| rect(rt, key))
        };
        let bright = |rt: &Runtime<App>, key: &str| {
            let element = element(rt, key);
            (element.opacity > 0.99, element.inert)
        };
        let before = foot(&rt);
        assert_eq!(bright(&rt, "share-screen"), (true, false));
        for seconds in [0, 11] {
            drops(&mut rt, seconds);
            assert_eq!(foot(&rt), before, "at {size:?}, {seconds} s to wait");
            for key in ["mute", "deafen", "disconnect"] {
                assert_eq!(bright(&rt, key), (true, false), "{key}");
            }
            for key in ["channel-2", "streams", "share-screen", "log-line"] {
                assert_eq!(bright(&rt, key), (false, true), "{key}");
            }
        }
        assert!(asked(&mut commands).is_empty());
        for key in ["mute", "deafen"] {
            click(&mut rt, key);
        }
        assert!(matches!(
            asked(&mut commands)[..],
            [Command::Mute(true), Command::Deafen(true)]
        ));
        assert!(rt.state.server().muted && rt.state.server().deafened);
        let log = rt.state.log_pane;
        for key in ["channel-2/name", "share-screen", "log-name"] {
            click(&mut rt, key);
        }
        assert!(asked(&mut commands).is_empty());
        assert_eq!(rt.state.log_pane, log);
        assert_eq!(rt.state.server().expected_channel, None);

        told(&mut rt, client::Event::Connected(String::new()));
        assert_eq!(foot(&rt), before, "back again");
        assert_eq!(bright(&rt, "share-screen"), (true, false));
    }
}

/// From a server that has stopped answering to one that is gone, only the words over the window
/// change.
#[test]
fn both_strips_over_a_server_look_and_stand_the_same() {
    let shown = |scene: fn(&mut App), strip: &str| {
        let mut rt = runtime(scene, WIDE);
        settle(&mut rt);
        let places = ["server-window", "sidebar", "main-pane", "channel-scroll"];
        let places = places.map(|key| rect(&rt, key));
        let band = element(&rt, strip);
        let mut inside = rt.elements().into_iter().filter(|e| within(e, &band));
        let [x, y, ..] = inside.find(|e| e.text.is_some()).unwrap().target;
        (band.target, band.fill, [x, y], places)
    };
    let unstable = shown(server_unstable, "unstable-band");
    assert_eq!(unstable, shown(server_unstable_severe, "unstable-band"));
    assert_eq!(unstable, shown(server_reconnecting, "reconnecting-strip"));
    let waiting = shown(server_reconnecting_waiting, "reconnecting-strip");
    assert_eq!(unstable, waiting);
}

#[test]
fn the_channels_stay_where_you_had_scrolled_them_as_the_connection_drops() {
    let mut rt = runtime(evening_log, crate::MIN_SIZE);
    settle(&mut rt);
    let first = |rt: &Runtime<App>| {
        let at = |key| rt.presented(key).unwrap().0[1];
        at("channel-1") - at("channel-scroll")
    };
    let top = first(&rt);
    let (x, y) = rt.find("channel-scroll").unwrap();
    rt.wheel(x, y, -60.0);
    settle(&mut rt);
    assert!(first(&rt) < top);
    let scrolled = first(&rt);
    let silent = &mut rt.state.server_mut().connection_usage;
    silent.server_silent_seconds = Some(8);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("unstable-band").is_some());
    assert_eq!(first(&rt), scrolled);
    drops(&mut rt, 0);
    assert_eq!(first(&rt), scrolled);
}

#[test]
fn a_servers_name_and_its_menu_are_there_from_the_first_try_on() {
    for scene in [
        servers_connecting as fn(&mut App),
        servers_connecting_waiting,
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        let name = rt.state.server().title().to_owned();
        assert_eq!(texts(&rt, "server-switch"), [name]);
        click(&mut rt, "server-switch");
        assert!(rt.find("servers-add").is_some());
        assert_eq!(texts(&rt, "servers-disconnect"), ["Stop Connecting"]);
        // There are no channels yet that it could show or not.
        assert!(rt.find("servers-everyone").is_none());
        assert!(rt.find("subscribe-all").is_none());
    }
}

/// The menu under a server's name ends in what the rail's own menu ends in, in the same words.
#[test]
fn the_menu_under_a_servers_name_ends_in_edit_and_disconnect() {
    let mut rt = runtime(servers, WIDE);
    settle(&mut rt);
    let shown = rt.state.active.unwrap();
    right_click(&mut rt, &format!("rail-{}", shown.0));
    let entries = ["edit", "disconnect"];
    let rail = entries.map(|entry| texts(&rt, &format!("rail-menu-{entry}")));
    for size in SIZES {
        let mut rt = runtime(server_switch_saved, size);
        settle(&mut rt);
        assert_eq!(rt.state.servers.len(), 8);
        assert_eq!(
            entries.map(|entry| texts(&rt, &format!("servers-{entry}"))),
            rail
        );
        // Everything else in it stands above them, and all of it can be got at.
        let end = rect(&rt, "servers-disconnect")[1];
        let keys = rt.elements().into_iter().filter_map(|e| e.key);
        let mut others = keys.filter(|key| key.starts_with("servers-saved-"));
        assert!(others.all(|key| rect(&rt, &key)[1] < end));
        let [_, y, _, tall] = rect(&rt, "servers-scroll-area");
        assert!(y >= 0.0 && y + tall <= size.1, "in the window at {size:?}");
        scroll_into_view(&mut rt, "servers-scroll-area", "servers-disconnect");
        let shown = rt.state.active.unwrap();
        let mut commands = commands(&mut rt);
        click(&mut rt, "servers-disconnect");
        assert!(matches!(asked(&mut commands)[..], [Command::Stop]));
        assert!(rt.state.session(shown).unwrap().stopping);
    }
    // They are about the server on screen, and one you haven't saved has nothing to edit.
    let mut rt = runtime(server_switch_saved, WIDE);
    settle(&mut rt);
    click(&mut rt, "servers-edit");
    assert!(rt.state.ui.servers_menu.is_none());
    assert_eq!(rt.state.server_editor.as_ref().unwrap().index, Some(0));
    let mut rt = runtime(server_switch_saved, WIDE);
    rt.state.servers.remove(0);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("servers-edit").is_none());
    assert!(rt.find("servers-disconnect").is_some());
    // The rail's + is about the others.
    let mut rt = runtime(servers_add, WIDE);
    settle(&mut rt);
    assert!(rt.find("servers-add").is_some());
    assert!(rt.find("servers-disconnect").is_none());
}

#[test]
fn a_server_that_waits_can_be_tried_now_from_its_tile() {
    let mut rt = runtime(servers_rail_menu_waiting, WIDE);
    settle(&mut rt);
    let (friends, _) = rt.state.ui.rail_menu.unwrap();
    let shown = rt.state.active.unwrap();
    assert_ne!(friends, shown);
    let mut commands = listen(&mut rt, &[friends, shown]);
    assert_eq!(texts(&rt, "rail-menu-disconnect"), ["Stop Connecting"]);
    click(&mut rt, "rail-menu-try-now");
    assert!(rt.state.ui.rail_menu.is_none());
    assert!(matches!(asked(&mut commands[0])[..], [Command::Reconnect]));
    assert!(asked(&mut commands[1]).is_empty(), "not the one on screen");

    // One that is up has nothing to try, and one that was up is one you are still on.
    let mut rt = runtime(servers_rail_menu, WIDE);
    settle(&mut rt);
    assert!(rt.find("rail-menu-try-now").is_none());
    assert_eq!(texts(&rt, "rail-menu-disconnect"), ["Disconnect"]);
    let mut rt = runtime(servers_reconnecting, WIDE);
    settle(&mut rt);
    let shown = rt.state.active.unwrap();
    right_click(&mut rt, &format!("rail-{}", shown.0));
    assert!(rt.find("rail-menu-try-now").is_some());
    assert_eq!(texts(&rt, "rail-menu-disconnect"), ["Disconnect"]);
}

/// What waits for you on a server is one number, wherever it stands.
#[test]
fn the_menu_counts_what_waits_on_a_server_as_the_rail_does() {
    let mut rt = runtime(server_switch_several, WIDE);
    settle(&mut rt);
    let counts = |list: &str| -> Vec<u32> {
        let sessions = rt.state.sessions.iter();
        let texts = sessions.map(|session| texts(&rt, &format!("{list}-{}", session.id.0)));
        texts
            .filter_map(|texts| texts.iter().find_map(|text| text.parse().ok()))
            .collect()
    };
    // Mentions on two of them and a poke on a third, which on its tile is a hand alone.
    assert_eq!(counts("servers-on"), [3, 1, 12]);
    assert_eq!(counts("rail"), [3, 12]);
}

/// How a server's connection is coming along stands in its own row, which stays as it is.
#[test]
fn each_row_on_home_says_how_its_own_server_is_doing() {
    for size in SIZES {
        let rows = |scene: fn(&mut App)| {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            let rows = [0, 1, 2].map(|index| rect(&rt, &format!("server-{index}")));
            (rt, rows)
        };
        let (_, idle) = rows(home);
        for scene in [home_connecting as fn(&mut App), home_connecting_waiting] {
            let (rt, connecting) = rows(scene);
            assert_eq!(connecting, idle);
            assert!(rt.find("status").is_none(), "nothing is said twice");
        }
        let (mut rt, several) = rows(home_connecting_several);
        assert_eq!(several, idle);
        let line = |rt: &Runtime<App>, index| texts(rt, &format!("server-status-{index}"));
        assert!(line(&rt, 1).concat().contains("trying again in "));
        assert!(!line(&rt, 0).concat().contains("trying again in "));
        assert!(rt.find("server-status-2").is_none(), "nobody tries it");

        // Each has its own way to try at once and to cancel.
        let at = |rt: &Runtime<App>, address: &str| rt.state.session_at(address).unwrap().id;
        let servers = [at(&rt, "ts.zirkumflex.io"), at(&rt, "voice.friday.gg:9988")];
        let mut commands = listen(&mut rt, &servers);
        for index in [1, 0] {
            click(&mut rt, &format!("try-now-{index}"));
            assert!(matches!(
                asked(&mut commands[index])[..],
                [Command::Reconnect]
            ));
            assert!(asked(&mut commands[1 - index]).is_empty());
        }
        click(&mut rt, "connect-0");
        assert!(matches!(asked(&mut commands[0])[..], [Command::Stop]));
        assert!(asked(&mut commands[1]).is_empty());
        assert!(rt.find("try-now-0").is_none() && rt.find("try-now-1").is_some());

        // The microphone test belongs to none of them.
        let (rt, testing) = rows(home_microphone_test);
        assert_eq!(testing.map(|[.., tall]| tall), idle.map(|[.., tall]| tall));
        assert!(rt.find("status").is_some() && rt.find("stop-test").is_some());
        // Connect ends it by itself.
        let mut rt = rt;
        click(&mut rt, "connect-1");
        assert!(rt.state.server().stopping);
    }
}

/// Every reason can be read in its row, with the seconds to the next try after it. What is too
/// long all the same has its tooltip.
#[test]
fn a_row_on_home_has_room_for_why_its_server_isnt_there() {
    use client::Cause;
    const WHY: &str = "server-status-why";
    let tip = |rt: &mut Runtime<App>| {
        hover(rt, WHY);
        rt.step_headless(rt.help_delay + 0.2);
        rt.help_tooltip().map(|(tip, _)| tip.to_owned())
    };
    let mut rt = runtime(home_connecting, crate::MIN_SIZE);
    for cause in [
        Cause::ServerStopped,
        Cause::NoAnswer,
        Cause::Restarting,
        Cause::Network,
        Cause::NetworkChanged,
        Cause::Lookup,
        Cause::Full,
        Cause::Refused,
    ] {
        let next_try = Instant::now() + Duration::from_secs(15);
        rt.state.server_mut().outage = Some(crate::Outage { cause, next_try });
        rt.invalidate();
        settle(&mut rt);
        assert_eq!(element(&rt, WHY).text.as_deref(), Some(cause.sentence()));
        assert_eq!(tip(&mut rt), None, "it is cut short");
        rt.pointer_move(1.0, 1.0);
    }
    let status = "Opening your microphone and speakers · allow access if you're asked";
    let server = rt.state.server_mut();
    (server.outage, server.status) = (None, status.into());
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(tip(&mut rt).as_deref(), Some(status));
}

/// Who you are on a server can be read whole, and what a long address loses to it is in its
/// tooltip.
#[test]
fn a_long_address_on_home_leaves_room_for_who_you_are_there() {
    let mut rt = runtime(home_identities, crate::MIN_SIZE);
    settle(&mut rt);
    let mut tip = |key: &str| {
        hover(&mut rt, key);
        rt.step_headless(rt.help_delay + 0.2);
        rt.help_tooltip().map(|(tip, _)| tip.to_owned())
    };
    assert_eq!(tip("server-place-0"), None);
    assert_eq!(tip("server-you-1"), None, "it is cut short");
    let address = tip("server-place-1");
    assert_eq!(
        address.as_deref(),
        Some("a-rather-long-host-name.community.example.org:9988")
    );
    let you = element(&rt, "server-you-1");
    assert_eq!(
        you.text.as_deref(),
        Some("· TeamSpeak identity: Raid Night")
    );
}

/// The page, the server and the page of Settings that are open.
fn place(rt: &Runtime<App>) -> (Tab, Option<hub::SessionId>, Option<SettingsPage>) {
    (rt.state.tab, rt.state.active, rt.state.settings_page)
}

#[test]
fn a_new_servers_address_can_be_typed_as_the_dialog_opens() {
    for (scene, way) in [
        (home as fn(&mut App), &["add-server"][..]),
        (connected_quiet, &["server-switch", "servers-add"]),
        (servers, &["rail-add", "servers-add"]),
        (settings_page, &["add-server-settings"]),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        let root = temp_settings(&mut rt, "new-server");
        settle(&mut rt);
        let (open, saved) = (place(&rt), rt.state.servers.len());
        let add = |rt: &mut Runtime<App>, address: &str| {
            for key in way {
                click(rt, key);
            }
            // It stands over what was there: Settings is behind it only if it was open.
            assert_eq!(place(rt), open);
            assert_eq!(rt.find("settings-window").is_some(), open.2.is_some());
            typed(rt, address);
            let editor = rt.state.server_editor.as_ref().expect("the dialog");
            assert_eq!(editor.address, address);
        };
        add(&mut rt, "never.example");
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.server_editor.is_none());
        assert_eq!(place(&rt), open, "back where you were");
        add(&mut rt, "never.example");
        click(&mut rt, "cancel-server");
        assert!(rt.state.server_editor.is_none());
        assert_eq!(place(&rt), open);
        add(&mut rt, "new.example");
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.server_editor.is_none());
        assert_eq!(rt.state.servers.len(), saved + 1);
        assert_eq!(rt.state.servers[saved].address, "new.example");
        assert_eq!(place(&rt), open);
        assert_eq!(rt.state.ui.settings_search.text, "");
        let _ = std::fs::remove_dir_all(root);
    }
    // Settings wants the cursor in its search as it opens. The dialog on top of it has it.
    let mut rt = runtime(home, WIDE);
    settle(&mut rt);
    let settings = crate::Message::OpenSettings(SettingsPage::Servers);
    for message in [settings, crate::Message::AddServer] {
        let _ = rt.state.update(message);
    }
    rt.invalidate();
    settle(&mut rt);
    typed(&mut rt, "new.example");
    let editor = rt.state.server_editor.as_ref().unwrap();
    assert_eq!(editor.address, "new.example");
}

/// What a saved server is called or what its address is stays as it is until you pick a field.
#[test]
fn editing_a_server_starts_in_no_field() {
    for (scene, way) in [
        (server_switch_saved as fn(&mut App), "servers-edit"),
        (servers_rail_menu, "rail-menu-edit"),
        (settings_page, "edit-server-1"),
    ] {
        let mut rt = runtime(scene, WIDE);
        let root = temp_settings(&mut rt, "edit-server");
        settle(&mut rt);
        let open = place(&rt);
        // Even right after a new one was saved with Return in one of them.
        let _ = rt.state.update(crate::Message::AddServer);
        rt.invalidate();
        settle(&mut rt);
        typed(&mut rt, "new.example");
        // Its name is one of the things a new server can do without.
        key(&mut rt, Key::Tab, false);
        key(&mut rt, Key::Text(" ".into()), false);
        assert!(rt.state.server_editor.as_ref().unwrap().more, "{way}");
        key(&mut rt, Key::Tab, false);
        typed(&mut rt, "n");
        assert_eq!(rt.state.server_editor.as_ref().unwrap().name, "n");
        key(&mut rt, Key::Enter, false);
        assert!(rt.state.server_editor.is_none());
        let _ = rt.state.update(crate::Message::EditServer(1));
        rt.invalidate();
        settle(&mut rt);
        let editor = rt.state.server_editor.clone().expect("the dialog");
        typed(&mut rt, "x");
        let now = rt.state.server_editor.as_ref().expect("the dialog");
        assert_eq!(
            [&now.address, &now.name, &now.nickname, &now.password],
            [
                &editor.address,
                &editor.name,
                &editor.nickname,
                &editor.password
            ],
            "{way}"
        );
        assert_eq!(rt.state.ui.settings_search.text, "");
        key(&mut rt, Key::Escape, false);
        assert!(rt.state.server_editor.is_none());
        assert_eq!(place(&rt), open);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Under the dialog, the keys that mean something in the window behind it don't.
#[test]
fn the_dialog_for_a_server_has_the_keys_to_itself() {
    let mut rt = runtime(servers, WIDE);
    settle(&mut rt);
    let open = place(&rt);
    let _ = rt.state.update(crate::Message::EditServer(1));
    rt.invalidate();
    settle(&mut rt);
    key(&mut rt, Key::Command('2'), true);
    key(&mut rt, Key::Command('f'), true);
    assert_eq!(place(&rt), open);
    assert!(rt.state.server_editor.is_some());
}

/// A key held down answers for one server, not for the next that asks as well.
#[test]
fn servers_that_ask_for_their_passwords_are_answered_one_press_each() {
    for (answer, tried) in [(Key::Enter, true), (Key::Escape, false)] {
        let mut rt = runtime(home, crate::MIN_SIZE);
        // Also over Settings, whose search has the cursor.
        let _ = rt
            .state
            .update(crate::Message::OpenSettings(SettingsPage::Servers));
        rt.invalidate();
        settle(&mut rt);
        assert!(rt.state.ui.settings_search.focused);
        for index in [0, 1, 2] {
            rt.state.ask_password(crate::ServerPasswordPrompt {
                index,
                title: rt.state.servers[index].title().to_owned(),
                ..Default::default()
            });
        }
        rt.invalidate();
        settle(&mut rt);
        assert!(says(&rt, "Connect to Zirkumflex"));
        typed(&mut rt, "first");
        let press = || rune::KeyEvent {
            key: answer.clone(),
            mods: rune::Mods::default(),
        };
        rt.key(press());
        for _ in 0..20 {
            rt.step_headless(1.0 / 60.0);
            rt.repeat_key(press());
        }
        settle(&mut rt);
        assert_eq!(rt.state.server_password_prompts.len(), 2);
        assert!(says(&rt, "Connect to Friday Squad"));
        let known = rt.state.server_passwords.get("ts.zirkumflex.io");
        assert_eq!(known.map(String::as_str), tried.then_some("first"));
        // What you type next is for the one it asks about now.
        typed(&mut rt, "second");
        let front = rt.state.server_password_prompts.front().unwrap();
        assert_eq!((front.index, front.password.as_str()), (1, "second"));
        for left in [1, 0] {
            key(&mut rt, Key::Escape, false);
            assert_eq!(rt.state.server_password_prompts.len(), left);
        }
    }
}

/// A question as a scene asks it: its title and its sentences.
type Question = (fn(&mut App), &'static str, &'static [&'static str]);

#[test]
fn the_questions_before_leaving_say_what_it_ends() {
    const FILES: &str = "2 files are still being sent.";
    let questions: [Question; 12] = [
        (
            close_prompt,
            "Still connected",
            &["Quitting disconnects you from Zirkumflex."],
        ),
        (
            |s| {
                four_servers(s);
                closing(s, settings::CloseButton::Ask);
            },
            "Still connected",
            &["Quitting disconnects you from all 3 servers."],
        ),
        (
            close_prompt_live,
            "You're live",
            &["Quitting disconnects you and ends your stream."],
        ),
        (
            |s| {
                chat_files(s);
                add_share(s, screen_share(1));
                add_share(s, camera_share(2));
                closing(s, settings::CloseButton::Ask);
            },
            "You're live",
            &["Quitting disconnects you and ends your streams.", FILES],
        ),
        (
            |s| {
                home_connecting(s);
                closing(s, settings::CloseButton::Ask);
            },
            "Still connecting",
            &["Quitting stops connecting to Friday Squad."],
        ),
        (
            close_prompt_connecting,
            "Still connecting",
            &["Quitting stops connecting to 2 servers."],
        ),
        (
            |s| {
                chat_files(s);
                closing(s, settings::CloseButton::Ask);
            },
            "Still connected",
            &["Quitting disconnects you from Zirkumflex.", FILES],
        ),
        // Otherwise it asks about nothing but files.
        (close_prompt_files, "Stop sending and quit?", &[FILES]),
        (
            close_prompt_transfers,
            "Stop the transfers and quit?",
            &[
                "20 files are still being sent.",
                "2 files are still being downloaded.",
            ],
        ),
        // They got through meanwhile.
        (
            |s| {
                connected(s);
                closing(s, settings::CloseButton::HideToTray);
            },
            "Quit Flexspeak?",
            &[],
        ),
        (update_restart_files, "Stop sending and restart?", &[FILES]),
        (disconnect_files, "Stop sending and disconnect?", &[FILES]),
    ];
    for (scene, title, detail) in questions {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        for words in [title].iter().chain(detail) {
            assert!(texts.iter().any(|text| text == words), "no {words:?}");
        }
        let files = texts.iter().any(|text| text.contains("still being sent"));
        assert_eq!(files, detail.iter().any(|words| words.contains("files")));
    }
}

/// Minimized with no other window to take over, this one keeps the focus. Coming back is then
/// what says that you have looked.
#[test]
fn a_loss_told_while_the_window_was_minimized_is_taken_back_as_it_returns() {
    let mut rt = runtime(connected, WIDE);
    settle(&mut rt);
    assert!(rt.state.window_focused);
    rt.state.ui.unseen = true;
    let words = "The connection broke off";
    let refusal = client::Refusal::Other(words);
    told(&mut rt, client::Event::Refused(refusal));
    let stopped = client::Event::Stopped(Some((Source::Connection, words.into())));
    told(&mut rt, stopped);
    assert_eq!(rt.state.shown_toasts, ["Disconnected from Zirkumflex"]);
    assert_eq!(rt.state.toast_links.len(), 1);
    rt.poll = Some(crate::ui::polling::poll);
    settle(&mut rt);
    assert!(rt.state.toast_links.is_empty());
}

/// An update's restart ends files on their way, so it asks about them first and offers to go
/// ahead, but not to hide.
#[test]
fn the_restart_for_an_update_asks_about_files_on_their_way() {
    let mut rt = runtime(update_restart_files, crate::MIN_SIZE);
    rt.state.appearance.hide_tray_icon = false;
    settle(&mut rt);
    assert!(rt.find("close-hide").is_none() && rt.find("close-quit").is_none());
    click(&mut rt, "close-cancel");
    assert!(!rt.state.close_prompt);
    assert_eq!(rt.state.updater.phase, Phase::Ready);
    // From its card and from Settings.
    let in_settings = |s: &mut App| {
        chat_files(s);
        update_settings(s);
    };
    for (scene, button) in [
        (update_restart_files as fn(&mut App), "restart-update"),
        (in_settings, "settings-restart"),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        rt.state.close_prompt = false;
        rt.state.updater.staged = Some("/tmp/Flexspeak.app".into());
        settle(&mut rt);
        click(&mut rt, button);
        assert!(says(&rt, "Stop sending and restart?"), "{button}");
        assert_eq!(rt.state.updater.phase, Phase::Ready);
        click(&mut rt, "close-restart");
        assert_eq!(rt.state.updater.phase, Phase::Installing);
    }
}

/// A press outside closes Settings, a dialog or a picture, and once that was all × did there.
#[cfg(windows)]
#[test]
fn the_windows_own_buttons_work_over_whatever_is_open() {
    type Scene = fn(&mut App);
    type Open = fn(&App) -> bool;
    let over: [(Scene, Open); 3] = [
        (settings_connected, |s| s.settings_page.is_some()),
        (password, |s| s.server().password_channel.is_some()),
        (chat_file_viewer, |s| s.previews.viewer.is_some()),
    ];
    for (scene, open) in over {
        for size in SIZES {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            click(&mut rt, "window-close");
            assert!(rt.state.closing, "at {size:?}");
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            for button in ["window-minimize", "window-maximize"] {
                click(&mut rt, button);
                assert!(open(&rt.state) && !rt.state.closing, "{button} at {size:?}");
            }
            // The keyboard is still for what is open.
            key(&mut rt, Key::Escape, false);
            assert!(!open(&rt.state) && !rt.state.closing, "at {size:?}");
        }
    }
    // It asks about files, and pressed again it goes on asking.
    let mut rt = runtime(chat_files, WIDE);
    settle(&mut rt);
    for _ in 0..2 {
        click(&mut rt, "window-close");
        assert!(rt.state.close_prompt && !rt.state.closing);
    }
}

/// Alt+F4 and the tray can ask while a picture from the chat fills the window.
#[test]
fn a_question_before_quitting_shows_over_a_picture_open_full_size() {
    let mut rt = runtime(chat_file_viewer, crate::MIN_SIZE);
    let running = crate::chat_preview::Saving::Running(Default::default());
    let download = crate::chat_preview::Download {
        shared: None,
        name: "clip.mp4".into(),
        path: None,
        got: 1,
        total: 4,
        state: running,
    };
    rt.state.previews.show_download("a", download);
    settle(&mut rt);
    let _ = rt.state.update(crate::Message::TrayQuit);
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, "close-cancel");
    assert!(!rt.state.close_prompt && rt.state.previews.viewer.is_some());
    // With the question gone, the picture has the window again.
    key(&mut rt, Key::Escape, false);
    assert!(rt.state.previews.viewer.is_none());
}

/// A screen reader gets the word for the connection with its figure, and no word twice.
#[test]
fn the_connection_is_read_out_once() {
    assert!(
        runtime(home, WIDE).find("connection").is_none(),
        "there is none to speak of"
    );
    for (scene, said) in [
        (home_connecting as fn(&mut App), "Connection: Connecting"),
        (connected, "Connection Good, 31 ms"),
        (channel_tree_large, "Connection: no reading yet"),
        (watching_trouble_yours, "Connection Poor, 6% loss"),
        (limited, "Connection: Limited"),
        (server_reconnecting, "Connection: Reconnecting"),
        (server_reconnecting_waiting, "Connection lost"),
    ] {
        let mut rt = runtime(scene, WIDE);
        settle(&mut rt);
        assert_eq!(element(&rt, "connection").label.as_deref(), Some(said));
    }
}

/// The library's own words are for the log.
#[test]
fn a_card_about_a_lost_server_has_our_words_and_the_error_log_the_librarys() {
    let mut rt = runtime(alert_dropped, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "Disconnected from Zirkumflex"));
    assert!(says(&rt, "The connection broke off."));
    assert!(!says(&rt, "TeamSpeak connection failed"));
    let mut rt = runtime(settings_error_log, WIDE);
    settle(&mut rt);
    assert!(says(
        &rt,
        "TeamSpeak connection failed: The connection broke off"
    ));
}
