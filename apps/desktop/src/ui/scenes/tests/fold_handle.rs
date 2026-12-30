//! The handle that folds the small streams away.

use super::*;

/// The hide button is in the same corner of every small box, and takes away only its own.
#[test]
fn one_press_hides_a_small_stream_and_one_brings_it_back() {
    let mut rt = runtime(multiview_three_below, (1600.0, 950.0));
    settle(&mut rt);
    let large = rect(&rt, "tile-s2");
    let hover = |rt: &mut Runtime<App>, id: &str| {
        let [x, y, width, height] = rect(rt, &format!("tile-{id}"));
        rt.pointer_move(x + width / 2.0, y + height / 2.0);
        settle(rt);
    };
    hover(&mut rt, "s2");
    assert!(rt.find("hide-stream").is_none(), "not on the large one");
    hover(&mut rt, "s1");
    click(&mut rt, "hide-stream");
    settle(&mut rt);
    assert!(rt.find("tile-s1").is_none() && rt.find("tile-s3").is_some());
    assert_eq!(rect(&rt, "tile-s2")[3], large[3], "the large one stays put");
    assert!(rt.find("show-hidden").is_some());
    click(&mut rt, "show-hidden");
    settle(&mut rt);
    assert!(rt.find("tile-s1").is_some() && rt.find("show-hidden").is_none());
    // Both away, the large one has the stage, with the tab that brings them back.
    for id in ["s1", "s3"] {
        hover(&mut rt, id);
        click(&mut rt, "hide-stream");
        settle(&mut rt);
    }
    assert!(rt.find("tile-s3").is_none() && rt.find("stage-header").is_none());
    hover(&mut rt, "s2");
    click(&mut rt, "fold-streams");
    double_click_over(&mut rt);
    settle(&mut rt);
    assert!(rt.find("tile-s1").is_some() && rt.find("tile-s3").is_some());
    assert!(rt.find("show-hidden").is_none());
    // So does Escape, rather than making a grid of the one that is left.
    for id in ["s1", "s3"] {
        hover(&mut rt, id);
        click(&mut rt, "hide-stream");
        settle(&mut rt);
    }
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.find("tile-s1").is_some() && rt.find("tile-s3").is_some());
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
}

/// One press on the handle between them leaves only the large stream, and one on the same
/// handle at the edge brings the small ones back where they were.
#[test]
fn the_handle_folds_the_small_streams_away_and_brings_them_back() {
    use crate::streaming::Strip;
    for strip in [Strip::Beside, Strip::Below] {
        let scene = match strip {
            Strip::Beside => multiview_three_beside,
            Strip::Below => multiview_three_below,
        };
        let mut rt = runtime(scene, (1600.0, 950.0));
        settle(&mut rt);
        assert!(rt.find("fold-streams").is_none(), "only with the pointer");
        let tiles = ["s1", "s2", "s3"].map(|id| format!("tile-{id}"));
        let before = tiles.each_ref().map(|tile| rect(&rt, tile));
        let [x, y] = [before[1][0] + 200.0, before[1][1] + 200.0];
        rt.pointer_move(x, y);
        settle(&mut rt);
        // In the middle of the gap between the large one and the small ones.
        let handle = rect(&rt, "fold-streams");
        let side = usize::from(strip == Strip::Below);
        let middle = handle[side] + handle[side + 2] / 2.0;
        let large_end = before[1][side] + before[1][side + 2];
        assert!(
            middle > large_end && middle < before[0][side],
            "{strip:?}: {handle:?} between {:?} and {:?}",
            before[1],
            before[0]
        );

        click(&mut rt, "fold-streams");
        assert!(rt.find("tile-s1").is_none() && rt.find("tile-s3").is_none());
        let pane = rect(&rt, "main-pane");
        assert_eq!(rect(&rt, "tile-s2"), pane, "the large one has the pane");
        let handle = rect(&rt, "fold-streams");
        if strip == Strip::Beside {
            assert_eq!(handle[0] + handle[2], pane[0] + pane[2], "at its edge");
        } else {
            let bar = rect(&rt, "solo-bar");
            assert!(handle[1] + handle[3] <= bar[1], "clear of the bar");
        }
        assert!(rt.find("fold-count").is_some(), "it says how many");

        click(&mut rt, "fold-streams");
        settle(&mut rt);
        assert_eq!(tiles.each_ref().map(|tile| rect(&rt, tile)), before);
        assert_eq!(
            rt.state.server().streaming.focused.as_deref(),
            Some("s2"),
            "the press is the handle's, not that of the stream now under the pointer"
        );
    }
}

/// Lets the time pass in which a press on the handle may be half a double-click.
pub(super) fn double_click_over(rt: &mut Runtime<App>) {
    let over = std::time::Instant::now() + crate::ui::streams::DOUBLE_CLICK;
    assert!(crate::ui::streams::tick(&mut rt.state, over).0);
}

/// The small streams the handle brings back slide under the pointer: the second press of a
/// double one on the handle makes none of them large, joins none and hides none.
#[test]
fn a_double_click_on_the_fold_handle_only_brings_the_streams_back() {
    fn watched(s: &mut App) {
        watching_second(s);
        s.chat_options.hidden = true;
        s.server_mut().streaming.focused = Some("s1".into());
        s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
        s.server_mut().streaming.others_hidden = true;
    }
    fn offered(s: &mut App) {
        watching(s);
        s.stream_view.hide_unjoined = false;
        s.chat_options.hidden = true;
        s.server_mut().streaming.strip = crate::streaming::Strip::Beside;
        s.server_mut().streaming.others_hidden = true;
    }
    // One picture under the pointer, one offer, and the eye in the upper one's bar.
    for (scene, large, small) in [
        (watched as fn(&mut App), "s1", "s2"),
        (offered, "s1", "s2"),
        (multiview_folded_beside, "s2", "s1"),
    ] {
        let mut rt = runtime(scene, (1400.0, 900.0));
        let (sender, mut commands) = tokio::sync::mpsc::channel(8);
        rt.state.server_mut().session = Some(sender);
        settle(&mut rt);
        hover(&mut rt, &format!("tile-{large}"));
        let [x, y, _, height] = rect(&rt, "fold-streams");
        // On its inner side, where the stream comes to lie.
        let (x, y) = (x + 4.0, y + height / 2.0);
        let press = |rt: &mut Runtime<App>| {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..4 {
                rt.step_headless(1.0 / 60.0);
            }
        };
        rt.pointer_move(x, y);
        press(&mut rt);
        // A hand is never quite still.
        rt.pointer_move(x + 1.0, y);
        press(&mut rt);
        settle(&mut rt);
        let under = rect(&rt, &format!("tile-{small}"));
        assert!(under[0] < x && x < under[0] + under[2], "under the pointer");
        assert!(under[1] < y && y < under[1] + under[3]);
        let streaming = &rt.state.server().streaming;
        assert!(!streaming.others_hidden);
        assert!(!streaming.is_hidden(small), "the eye there wasn't meant");
        assert_eq!(streaming.stage().unwrap().stream.id, large);
        assert!(rt.state.ui.fullscreen.is_none());
        assert!(commands.try_recv().is_err(), "not joined either");
        // Elsewhere a press counts at once, and there once a double-click's time is over.
        let (_, at) = rt.state.ui.streams_unfolded.expect("still that recent");
        double_click_over(&mut rt);
        assert!(rt.state.ui.streams_unfolded.is_none());
        let elsewhere = (at.0 - 200.0, at.1);
        rt.state.ui.streams_unfolded = Some((std::time::Instant::now(), elsewhere));
        rt.pointer_move(x, y);
        settle(&mut rt);
        press(&mut rt);
        settle(&mut rt);
        let streaming = &rt.state.server().streaming;
        let watched = matches!(
            commands.try_recv(),
            Ok(crate::client::Command::WatchStream(id)) if id == small
        );
        assert!(
            watched || streaming.is_hidden(small) || streaming.focused.as_deref() == Some(small),
            "what is under the pointer took it"
        );
    }
}

#[test]
fn the_wheel_on_the_fold_handle_turns_the_stream_under_it() {
    for scene in [
        multiview_folded_beside as fn(&mut App),
        multiview_fold_beside,
    ] {
        let mut rt = runtime(scene, (1600.0, 950.0));
        rt.state.server_mut().streaming.set_volume("s2", 80);
        settle(&mut rt);
        let (x, y) = rt.find("fold-streams").unwrap();
        rt.pointer_move(x, y);
        rt.step_headless(1.0 / 60.0);
        rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(x, y));
        settle(&mut rt);
        assert_eq!(rt.state.server().streaming.volume("s2"), 85);
    }
}

#[test]
fn the_fold_handle_glides_to_the_edge_as_one_element() {
    let mut rt = runtime(multiview_fold_beside, (1600.0, 950.0));
    settle(&mut rt);
    glides(&mut rt, "fold-streams", "tile-s2");
    assert!(rt.state.server().streaming.others_hidden);
    let before = rect(&rt, "fold-streams")[0];
    let (x, y) = rt.find("fold-streams").unwrap();
    rt.pointer_move(x, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.step_headless(1.0 / 60.0);
    }
    let (now, count) = drawn(&rt, "fold-streams");
    let after = rect(&rt, "fold-streams")[0];
    assert_eq!(count, 1);
    assert!(after < now[0] && now[0] < before, "on its way back in");
}

/// The grid has no large stream to leave alone, and a dragged stream may be dropped there.
#[test]
fn the_fold_handle_is_only_there_when_it_can_be_used() {
    let mut rt = runtime(multiview_three, (1600.0, 950.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s2");
    assert!(rt.find("fold-streams").is_none(), "not in the grid");

    let mut rt = runtime(multiview_three_beside, (1600.0, 950.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s1");
    assert!(rt.find("fold-streams").is_some(), "over a small one too");
    let (x, y) = rt.find("tile-s1").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x - 60.0, y);
    settle(&mut rt);
    assert!(rt.state.ui.tile_drag.is_some());
    assert!(rt.find("fold-streams").is_none(), "not during a drag");
    rt.pointer_up(x - 60.0, y);
}

/// Whatever the chat covers, in every size of window and chat, the handle isn't under it,
/// nor under the toolbar of full screen.
#[test]
fn nothing_covers_the_fold_handle_in_a_small_window() {
    nothing_covers_the_fold_handle((1000.0, 640.0));
}

#[test]
fn nothing_covers_the_fold_handle_on_a_laptop() {
    nothing_covers_the_fold_handle((1280.0, 720.0));
}

#[test]
fn nothing_covers_the_fold_handle_on_a_large_screen() {
    nothing_covers_the_fold_handle((1920.0, 1080.0));
}

fn nothing_covers_the_fold_handle(size: (f32, f32)) {
    use crate::streaming::Strip;
    let mut cases = Vec::new();
    for tall in [None, Some(420), Some(636), Some(5000)] {
        for strip in [Strip::Beside, Strip::Below] {
            for (folded, full) in [(false, false), (true, false), (false, true)] {
                cases.push((size, tall, strip, folded, full));
            }
        }
    }
    for case @ (size, tall, strip, folded, full) in cases {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        // One of four put away, so that full screen's toolbar is at its widest.
        multiview_hidden_one(&mut app);
        app.ui.streams_hover = true;
        app.chat_options.hidden = false;
        app.chat_height = tall;
        app.server_mut().streaming.strip = strip;
        app.server_mut().streaming.others_hidden = folded;
        if full {
            app.ui.fullscreen = Some(app.server().streaming.arrangement());
            app.ui.window_fullscreen = true;
        }
        let mut rt = shown(app, size);
        settle(&mut rt);
        let handle = rect(&rt, "fold-streams");
        let apart = |other: [f32; 4]| {
            (0..2).any(|side| {
                handle[side] + handle[side + 2] <= other[side] + 0.5
                    || other[side] + other[side + 2] <= handle[side] + 0.5
            })
        };
        let chat = rect(&rt, "chat");
        assert!(apart(chat), "{case:?}: {handle:?} under {chat:?}");
        if full {
            let voice = rect(&rt, "voice-buttons");
            let tools = rect(&rt, "streams-tools");
            assert!(apart(voice) && apart(tools), "{case:?}: {handle:?}");
        }
        let pane = rect(&rt, "main-pane");
        let inside = (0..2).all(|side| {
            handle[side] >= pane[side] - 0.5
                && handle[side] + handle[side + 2] <= pane[side] + pane[side + 2] + 0.5
        });
        assert!(inside, "{case:?}: {handle:?} in {pane:?}");
        put_away(rt);
    }
}

/// A row of chips under the streams makes their room smaller, not the chat taller.
#[test]
fn the_fold_handle_stays_on_its_line_over_a_row_of_offers() {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    multiview_fold_beside(&mut app);
    app.stream_view.hide_unjoined = true;
    let mut offer = app.server().streaming.watching[0].stream.clone();
    offer.id = "s9".into();
    app.server_mut().streaming.catalog.push(offer);
    app.chat_options.hidden = false;
    app.chat_height = Some(640);
    let mut rt = Runtime::new(app, crate::ui::view, (1280.0, 800.0), Env::new(true, 2.0));
    settle(&mut rt);
    assert!(rt.find("also-live").is_some());
    let (large, small) = (rect(&rt, "tile-s2"), rect(&rt, "tile-s1"));
    let handle = rect(&rt, "fold-streams");
    let middle = handle[0] + handle[2] / 2.0;
    assert!(large[0] + large[2] < middle && middle < small[0]);
    assert!(handle[1] + handle[3] <= rect(&rt, "chat")[1]);
}

#[test]
fn several_hidden_streams_come_back_from_a_list() {
    let mut rt = runtime(multiview_hidden_menu, (1600.0, 950.0));
    settle(&mut rt);
    click(&mut rt, "show-s3");
    settle(&mut rt);
    assert!(rt.find("tile-s3").is_some() && rt.find("tile-s4").is_none());
    assert!(rt.state.ui.stream_menu.is_none());
    click(&mut rt, "show-hidden");
    settle(&mut rt);
    assert!(rt.find("tile-s4").is_some());
}
