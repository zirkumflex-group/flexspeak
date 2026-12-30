//! Streams you don't watch yet, those that can't be watched, and the stage's own menu.

use super::*;

#[test]
fn a_press_anywhere_on_an_offered_streams_box_watches_it() {
    let mut rt = runtime(watching, (1400.0, 900.0));
    settle(&mut rt);
    let (sender, mut commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    let [x, y, width, height] = rect(&rt, "tile-s2");
    let mut asked = |rt: &mut Runtime<App>, x: f32, y: f32| {
        rt.pointer_move(x, y);
        rt.step_headless(1.0 / 60.0);
        assert_eq!(rt.cursor(), rune::Cursor::Pointer);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.step_headless(1.0 / 60.0);
        let mut watches = 0;
        while let Ok(command) = commands.try_recv() {
            watches += usize::from(
                matches!(command, crate::client::Command::WatchStream(id) if id == "s2"),
            );
        }
        watches
    };
    assert_eq!(asked(&mut rt, x + 12.0, y + 12.0), 1, "in its corner");
    assert_eq!(asked(&mut rt, x + width - 12.0, y + 12.0), 1);
    assert_eq!(asked(&mut rt, x + 12.0, y + height - 12.0), 1);
    let (button_x, button_y) = rt.find("watch-s2").unwrap();
    assert_eq!(asked(&mut rt, button_x, button_y), 1, "once on the button");
    assert!(rt.state.ui.stream_menu.is_none());

    let mut rt = runtime(watching_offer_menu, (1400.0, 900.0));
    rt.state.ui.stream_menu = None;
    settle(&mut rt);
    right_click(&mut rt, "tile-s2");
    assert!(rt.find("stream-watch").is_some());
    assert!(rt.find("stream-always").is_some());
}

/// The words that stand in a stream's box.
fn words_in(rt: &Runtime<App>, id: &str) -> Vec<String> {
    let inside = in_box(rt, id).into_iter();
    inside.filter_map(|e| e.text).collect()
}

#[test]
fn the_menu_for_all_streams_stays_open_before_you_watch_any() {
    let mut rt = runtime(streams_live, (1180.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "more-streams");
    pass(&mut rt, std::time::Duration::ZERO);
    assert_eq!(rt.state.ui.stream_menu, Some(crate::ui::StreamMenu::Stage));
    assert!(rt.find("refresh-streams").is_some());
    click(&mut rt, "hide-unjoined");
    assert!(rt.state.stream_view.hide_unjoined);
    // Its button went with the streams, so it can't stay behind.
    rt.state.ui.stream_menu = Some(crate::ui::StreamMenu::Stage);
    pass(&mut rt, std::time::Duration::ZERO);
    assert_eq!(rt.state.ui.stream_menu, None);
}

/// A stream on its own has the pane before you watch it as after, and nothing on the stage
/// moves for Watch: not its box, nor the chat's button on the corner.
#[test]
fn watching_the_only_stream_moves_nothing() {
    use crate::streaming::{Event, Phase};
    for size in WINDOWS {
        let mut rt = runtime(connected, size);
        settle(&mut rt);
        assert!(rt.find("stage-header").is_none(), "at {size:?}");
        let places = |rt: &Runtime<App>| ["tile-s1", "chat-corner"].map(|key| rect(rt, key));
        let before = places(&rt);
        assert_eq!(before[0], rect(&rt, "main-pane"), "at {size:?}");
        let streaming = &mut rt.state.server_mut().streaming;
        let stream = streaming.catalog[0].clone();
        let generation = streaming.surfaces.get(0).begin();
        for phase in [Phase::Requesting, Phase::Negotiating] {
            rt.state.server_mut().streaming.update(Event::State {
                generation,
                slot: 0,
                stream: stream.clone(),
                phase,
                detail: String::new(),
            });
            rt.invalidate();
            settle(&mut rt);
            assert!(rt.find("solo-bar").is_some(), "Stop is at hand");
            assert_eq!(places(&rt), before, "{phase:?} at {size:?}");
            assert_eq!(drawn(&rt, "tile-s1").1, 1, "one box all along");
        }
    }
}

/// Whatever the channel is called, and with your own share on the line as well, the tools
/// over the streams stay on the stage and nothing runs into them.
#[test]
fn a_long_channel_name_pushes_none_of_the_stages_tools_away() {
    for size in WINDOWS {
        for name in [
            "Lobby",
            "Einsatzleitung Altis, Funkkreis 4 (bitte nur mit Headset)",
        ] {
            let mut rt = runtime(sharing_watching, size);
            let state = &mut rt.state.server_mut().state;
            let current = state.current.as_mut().expect("the demo joins the lobby");
            current.name = name.into();
            rt.invalidate();
            settle(&mut rt);
            let right = |[x, _, width, _]: [f32; 4]| x + width;
            let end = right(rect(&rt, "stage-header")) - 12.0;
            let at = format!("{name} at {size:?}");
            assert_eq!(right(rect(&rt, "chat-button")), end, "{at}");
            let line = rt.elements().into_iter();
            let line: Vec<_> = line.filter(|e| e.path.contains("/stage-header/")).collect();
            let live = line
                .iter()
                .find(|e| e.text.as_deref() == Some("You're live"));
            let live = live.expect("you share");
            assert!(right(live.target) <= rect(&rt, "streams-tools")[0], "{at}");
            let title = line.iter().find(|e| e.text.as_deref() == Some(name));
            let cut = title.expect("the channel's name").text_cut;
            assert_eq!(cut, name != "Lobby" && size.0 < 1000.0, "{at}");
            put_away(rt);
        }
    }
}

#[test]
fn the_only_stream_offers_what_the_stages_menu_would_on_a_right_click() {
    let mut rt = runtime(connected, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("more-streams").is_none());
    right_click(&mut rt, "stream-name");
    for entry in [
        "stream-watch",
        "stream-always",
        "hide-unjoined",
        "refresh-streams",
    ] {
        assert!(rt.find(entry).is_some(), "{entry}");
    }
    // Beside others the stage's own menu has it.
    let mut rt = runtime(streams_live, (1180.0, 790.0));
    settle(&mut rt);
    right_click(&mut rt, "tile-s1");
    assert!(rt.find("stream-watch").is_some());
    assert!(rt.find("refresh-streams").is_none());
}

/// The press on the chat's button is not one on the stream it floats over.
#[test]
fn the_chats_button_over_the_only_stream_opens_the_chat_and_not_the_stream() {
    let mut rt = runtime(connected, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "chat-over-offer");
    settle(&mut rt);
    let (sender, mut commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    click(&mut rt, "chat-button");
    assert!(rt.find("chat").is_some());
    while let Ok(command) = commands.try_recv() {
        assert!(!matches!(command, crate::client::Command::WatchStream(_)));
    }
    let _ = std::fs::remove_dir_all(root);
}

/// With the chat open, whose stream it is and the way in stand in what the chat leaves, on
/// the line the stream's bar will be centred on.
#[test]
fn the_open_chat_leaves_the_only_streams_watch_button_free() {
    let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
    for size in WINDOWS {
        let mut rt = runtime(stream_live_chat, size);
        settle(&mut rt);
        for key in ["stream-name", "watch-s1"] {
            let place = rect(&rt, key);
            assert!(
                clear_of_the_chat(&rt, place),
                "{key} at {size:?}: {place:?}"
            );
        }
        let offer = middle(rect(&rt, "watch-s1"));
        let mut rt = runtime(watching_asked, size);
        settle(&mut rt);
        let bar = middle(rect(&rt, "solo-bar"));
        assert!((offer - bar).abs() < 1.0, "{offer} and {bar} at {size:?}");
    }
    // Where there is room for both, it stays in the middle of the pane.
    let mut rt = runtime(stream_live_chat, (2560.0, 1392.0));
    settle(&mut rt);
    let (offer, pane) = (rect(&rt, "watch-s1"), rect(&rt, "main-pane"));
    assert!((middle(offer) - middle(pane)).abs() < 1.0);
}

/// What a stream is waiting for stands in its box, once, and whose it is on its bar, clear
/// of the buttons.
#[test]
fn a_stream_still_connecting_says_its_state_once_and_keeps_its_name() {
    for size in WINDOWS {
        let mut rt = runtime(watching_toolbar, size);
        settle(&mut rt);
        for (id, name, state) in [
            ("s2", "Ines", "Connecting video"),
            ("s3", "Theo", "Waiting to be let in"),
        ] {
            let words = words_in(&rt, id);
            let said = |what: &str| words.iter().filter(|line| line.contains(what)).count();
            assert_eq!(said(state), 1, "{id} at {size:?}: {words:?}");
            assert_eq!(said(name), 1, "{id} at {size:?}: {words:?}");
            let inside = in_box(&rt, id);
            let shown = inside.iter().find(|e| e.text.as_deref() == Some(name));
            let shown = shown.expect("the name stands on the bar");
            assert!(!shown.text_cut, "{id} at {size:?}");
            let sound = place_in(&rt, id, "stream-sound");
            assert!(shown.target[0] + shown.target[2] <= sound[0], "{id}");
        }
    }
    // One that broke off and is tried again, on its own as well as large among others.
    for (build, id, name) in [
        (watching_reconnecting as fn(&mut App), "s1", "Mara"),
        (multiview_reconnecting, "s2", "Ines"),
    ] {
        let mut rt = runtime(build, (1180.0, 790.0));
        settle(&mut rt);
        let words = words_in(&rt, id);
        for one in [name, "Reconnecting"] {
            let said = words.iter().filter(|line| *line == one).count();
            assert_eq!(said, 1, "{one}: {words:?}");
        }
    }
}

/// However many streams there are, and whatever they are called, what one says before you
/// watch it stands inside its box.
#[test]
fn an_offer_never_reaches_over_its_box() {
    fn long_names(s: &mut App) {
        streams_crowded(s);
        for stream in &mut s.server_mut().streaming.catalog {
            stream.name = "The second monitor on the left with everything on it".into();
        }
    }
    fn long_nickname(s: &mut App) {
        watching(s);
        joins_you(s, 4, "Ines, thirty letters at most..");
        s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
    }
    let scenes: [fn(&mut App); 7] = [
        watching,
        streams_live,
        streams_crowded,
        long_names,
        long_nickname,
        watching_crowded,
        stream_live_chat,
    ];
    for (scene, build) in scenes.into_iter().enumerate() {
        for size in WINDOWS {
            let mut rt = runtime(build, size);
            settle(&mut rt);
            let offers: Vec<String> = rt
                .elements()
                .into_iter()
                .filter_map(|e| Some(e.key?.strip_prefix("watch-")?.to_owned()))
                .filter(|id| rt.find(&format!("tile-{id}")).is_some())
                .collect();
            assert!(!offers.is_empty(), "scene {scene} at {size:?}");
            for id in offers {
                let [left, top, wide, tall] = rect(&rt, &format!("tile-{id}"));
                for part in in_box(&rt, &id) {
                    let [x, y, width, height] = part.target;
                    let inside = x >= left - 0.5
                        && y >= top - 0.5
                        && x + width <= left + wide + 0.5
                        && y + height <= top + tall + 0.5;
                    assert!(
                        inside,
                        "scene {scene} at {size:?}: {:?} of {id} is at {:?} in a box at {:?}",
                        part.key.or(part.text),
                        part.target,
                        [left, top, wide, tall],
                    );
                }
            }
            put_away(rt);
        }
    }
}

/// Whose stream it is stands over it once. What the stream calls itself follows only where
/// that says more.
#[test]
fn a_stream_goes_by_its_streamer_and_by_its_own_name_only_where_that_adds_something() {
    for (build, about) in [
        (connected as fn(&mut App), "2 viewers"),
        (watching_solo_hover, "270p"),
    ] {
        let mut rt = runtime(build, (1180.0, 790.0));
        for (name, adds) in [
            ("Mara’s screen", ""),
            ("Mara's Stream", ""),
            ("Screen share", ""),
            ("Mara", ""),
            ("", ""),
            ("Mara’s game", "Game · "),
            ("Mara's camera", "Camera · "),
            ("Camera", "Camera · "),
            ("Counter-Strike 2", "Counter-Strike 2 · "),
            // A name of its own stays as it is written.
            ("osu!", "osu! · "),
            ("iRacing", "iRacing · "),
        ] {
            let streaming = &mut rt.state.server_mut().streaming;
            for stream in &mut streaming.catalog {
                stream.name = name.into();
            }
            for watch in &mut streaming.watching {
                watch.stream.name = name.into();
            }
            rt.invalidate();
            settle(&mut rt);
            let words = words_in(&rt, "s1");
            let whose = words.iter().filter(|line| line.contains("Mara")).count();
            assert_eq!(whose, 1, "{name}: {words:?}");
            let about = format!("{adds}{about}");
            assert!(
                words.iter().any(|line| line.starts_with(&about)),
                "{name}: {words:?}"
            );
        }
    }
}

#[test]
fn a_link_or_a_file_that_cant_be_shown_says_so() {
    use crate::ui::Task;
    use crate::ui::tasks::{execute, open_link};
    let mut rt = runtime(connected, (1180.0, 790.0));
    let told = |rt: &Runtime<App>| {
        let alert = rt.state.alerts.current()?;
        Some((alert.source, alert.detail.clone()))
    };
    rt.update(|s, tx| open_link(s, "https://example.org/notes", tx));
    settle(&mut rt);
    assert_eq!(told(&rt), None);
    rt.update(|s, tx| open_link(s, "steam://run/570", tx));
    settle(&mut rt);
    let (source, why) = told(&rt).unwrap();
    assert_eq!(source, Source::Link);
    assert!(why.ends_with("not steam: links."), "{why}");
    let card = rt.state.alerts.current().unwrap().id;
    rt.state.alerts.dismiss(card);
    // Downloaded and deleted since.
    let gone = std::env::temp_dir().join("flexspeak-a-file-nobody-made.pdf");
    rt.update(|s, tx| execute(s, tx, Task::Reveal(gone)));
    settle(&mut rt);
    let (source, why) = told(&rt).unwrap();
    assert_eq!(source, Source::Folder);
    assert_eq!(why, "The file isn't there any more.");
}

#[test]
fn a_stream_you_cant_watch_says_why() {
    use crate::streaming;
    for (build, key, words, why) in [
        (
            watching_crowded as fn(&mut App),
            "watch-extra-0",
            "5 streams at most",
            "You can watch 5 streams at once. Stop one first.",
        ),
        (
            stream_live_relayed,
            "watch-s1",
            "Can't be played yet",
            streaming::THROUGH_THE_SERVER,
        ),
    ] {
        let mut rt = runtime(build, (1180.0, 790.0));
        settle(&mut rt);
        assert!(says(&rt, words));
        let button = rt.elements().into_iter();
        let mut button = button.filter(|e| e.key.as_deref() == Some(key));
        assert_eq!(button.next().unwrap().help.as_deref(), Some(why));
    }
}

/// The menu's tick and the switch in the settings are the same way round, under one name.
#[test]
fn hiding_the_streams_you_dont_watch_is_ticked_while_it_is_on() {
    let ticked = |rt: &Runtime<App>| {
        let elements = rt.elements();
        let entry = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("hide-unjoined") && !e.exiting)
            .expect("offered");
        let mark = format!("{}/", entry.path);
        let mark = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("indicator") && e.path.starts_with(&mark))
            .expect("it can have a tick");
        let glyph = format!("{}/", mark.path);
        let glyph = elements.iter().find(|e| e.path.starts_with(&glyph));
        glyph.expect("drawn, if only clear").opacity > 0.5
    };
    let mut rt = runtime(streams_live_menu, (1180.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "Hide Streams You Don't Watch"));
    assert!(!ticked(&rt));
    let mut rt = runtime(watching_two_hide_unjoined, (1180.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "more-streams");
    assert!(ticked(&rt));
    let mut rt = runtime(settings_streaming, (1180.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "Hide streams you don't watch"));
    assert!(says(&rt, "They wait as buttons under the stage."));
}

#[test]
fn hiding_unjoined_streams_is_offered_only_while_there_are_some() {
    let mut alone = runtime(watching_solo_wide, (1400.0, 900.0));
    settle(&mut alone);
    click(&mut alone, "more");
    assert!(alone.find("refresh-streams").is_some());
    assert!(alone.find("hide-unjoined").is_none(), "nothing to show");
    let mut others = runtime(watching_hide_unjoined_hover, (1400.0, 900.0));
    settle(&mut others);
    let (x, y) = others.find("stage").unwrap();
    others.pointer_move(x, y);
    settle(&mut others);
    click(&mut others, "more");
    click(&mut others, "hide-unjoined");
    assert!(!others.state.stream_view.hide_unjoined);
    assert!(others.find("stage-more").is_none(), "closes on choosing");
}

#[test]
fn a_stream_elsewhere_you_cannot_get_to_says_why() {
    let mut rt = runtime(live_elsewhere, (1180.0, 790.0));
    let raid = |rt: &mut Runtime<App>, access| {
        let channels = &mut rt.state.server_mut().state.channels;
        let has_ines =
            |channel: &&mut client::Channel| channel.members.iter().any(|member| member.id == 4);
        channels.iter_mut().find(has_ines).unwrap().join_access = access;
        rt.invalidate();
        settle(rt);
    };
    raid(&mut rt, client::JoinAccess::Allowed);
    assert!(tooltip(&mut rt, "live-elsewhere-join-4").starts_with("Join "));
    raid(&mut rt, client::JoinAccess::Denied);
    assert_eq!(
        tooltip(&mut rt, "live-elsewhere-join-4"),
        client::JoinAccess::Denied.refusal().unwrap()
    );
}
