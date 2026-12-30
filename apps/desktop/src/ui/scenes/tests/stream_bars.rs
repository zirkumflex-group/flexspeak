//! The bar on a stream: its buttons, its volume, and when it shows.

use super::*;

#[test]
fn dragging_a_bars_volume_slider_moves_only_the_slider() {
    let mut rt = runtime(watching_grid_hover, (1400.0, 900.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s2");
    let before = rt.state.server().streaming.volume("s2");
    let (x, y) = rt.find("stream-volume").expect("a slider in the bar");
    rt.pointer_down(x, y);
    rt.pointer_move(x + 30.0, y);
    rt.step_headless(1.0 / 60.0);
    rt.pointer_up(x + 30.0, y);
    settle(&mut rt);
    assert_ne!(rt.state.server().streaming.volume("s2"), before);
    assert!(rt.state.ui.tile_drag.is_none(), "not a drag of the stream");
    assert!(rt.state.server().streaming.focused.is_none());
}

#[test]
fn resting_on_a_picture_shows_no_tooltip() {
    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s1");
    rt.step_headless(rt.help_delay + 0.2);
    assert!(rt.help_tooltip().is_none());
}

#[test]
fn the_stream_under_the_pointer_shows_its_bar_after_a_switch() {
    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    let (x, y) = rt.find("tile-s5").unwrap();
    click(&mut rt, "tile-s5");
    settle(&mut rt);
    let under = ["s1", "s2", "s3", "s4", "s5"].into_iter().find(|id| {
        let [left, top, width, height] = rect(&rt, &format!("tile-{id}"));
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    });
    assert_eq!(rt.state.ui.stream_hover.as_deref(), under);
}

/// One notch of the wheel where an element is.
fn notch(rt: &mut Runtime<App>, key: &str, up: bool) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    frames(rt, 3);
    rt.wheel_event(rune::WheelEvent::new(0.0, if up { 120.0 } else { -120.0 }).at(x, y));
    frames(rt, 3);
}

fn volume(rt: &Runtime<App>, id: &str) -> u16 {
    rt.state.server().streaming.volume(id)
}

#[test]
fn every_button_on_a_full_screen_bar_can_be_reached() {
    let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
    settle(&mut rt);
    for to in [
        "mute",
        "stream-volume",
        "more",
        "fullscreen",
        "stop-watching",
    ] {
        rt.pointer_move(1280.0, 500.0);
        frames(&mut rt, 3);
        let (x, y) = rt.find(to).unwrap_or_else(|| panic!("no {to}"));
        for step in 1..=20 {
            let part = step as f32 / 20.0;
            rt.pointer_move(1280.0 + (x - 1280.0) * part, 500.0 + (y - 500.0) * part);
            rt.step_headless(1.0 / 60.0);
            assert!(rt.find("solo-bar").is_some(), "gone on the way to {to}");
        }
        // Resting on the bar keeps it, however long.
        pass(&mut rt, std::time::Duration::from_secs(20));
        assert!(
            rt.find(to).is_some(),
            "gone while the pointer rests on {to}"
        );
    }
}

#[test]
fn a_resting_pointer_hides_with_the_bar_and_a_nudge_does_not_bring_them_back() {
    let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
    settle(&mut rt);
    rt.pointer_move(1280.0, 500.0);
    frames(&mut rt, 3);
    assert_eq!(rt.cursor(), rune::Cursor::Default);
    pass(&mut rt, std::time::Duration::from_secs(2));
    assert!(rt.find("solo-bar").is_some());
    pass(&mut rt, std::time::Duration::from_secs(4));
    assert!(rt.state.ui.streams_bar_hover.is_none());
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none());
    assert_eq!(rt.cursor(), rune::Cursor::Hidden);
    rt.pointer_move(1281.0, 501.0);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none(), "a nudge");
    assert_eq!(rt.cursor(), rune::Cursor::Hidden);
    // Slow movement adds up.
    for step in 2..8 {
        rt.pointer_move(1280.0 + step as f32, 501.0);
        frames(&mut rt, 2);
    }
    assert!(rt.find("solo-bar").is_some());
    assert_eq!(rt.cursor(), rune::Cursor::Default);
}

#[test]
fn the_wheel_turns_a_stream_over_its_bar_and_in_the_grid_too() {
    let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
    settle(&mut rt);
    rt.pointer_move(1280.0, 700.0);
    frames(&mut rt, 5);
    for key in ["solo-bar", "stream-volume", "stream-mute", "more"] {
        let before = volume(&rt, "s1");
        notch(&mut rt, key, false);
        assert_eq!(volume(&rt, "s1"), before - 5, "over {key}");
    }

    let mut rt = runtime(watching_five, (1400.0, 900.0));
    settle(&mut rt);
    assert_eq!(volume(&rt, "s1"), 100);
    notch(&mut rt, "tile-s1", false);
    assert_eq!(volume(&rt, "s1"), 95);

    // A small stream has no slider, so its bar says how loud it is while it is turned.
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    hover(&mut rt, "tile-s3");
    assert!(rt.find("turned").is_none());
    notch(&mut rt, "tile-s3", true);
    assert_eq!(volume(&rt, "s3"), 105);
    assert!(rt.find("turned").is_some());
    pass(&mut rt, std::time::Duration::from_secs(2));
    settle(&mut rt);
    assert!(rt.find("turned").is_none());
}

#[test]
fn turning_a_muted_stream_up_brings_it_back_as_loud_as_it_was() {
    let mut rt = runtime(watching_solo_wide, (1400.0, 900.0));
    settle(&mut rt);
    hover(&mut rt, "stage");
    click(&mut rt, "stream-mute");
    assert_eq!(volume(&rt, "s1"), 0);
    notch(&mut rt, "video", true);
    assert_eq!(volume(&rt, "s1"), 175);
    // Turned down to nothing by hand, it starts from there.
    let _ = rt
        .state
        .update(crate::Message::StreamVolume("s1".to_owned(), 0));
    notch(&mut rt, "video", true);
    assert_eq!(volume(&rt, "s1"), 5);
}

#[test]
fn up_down_and_m_turn_the_stream_under_the_pointer() {
    let press = |rt: &mut Runtime<App>, which: rune::Key| key(rt, which, false);
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    rt.pointer_leave();
    settle(&mut rt);
    press(&mut rt, rune::Key::Up);
    assert_eq!(volume(&rt, "s1"), 100, "not from outside the streams");
    hover(&mut rt, "tile-s2");
    press(&mut rt, rune::Key::Up);
    assert_eq!((volume(&rt, "s1"), volume(&rt, "s2")), (100, 105));
    press(&mut rt, rune::Key::Text("m".into()));
    assert_eq!(volume(&rt, "s2"), 0);
    press(&mut rt, rune::Key::Text("m".into()));
    assert_eq!(volume(&rt, "s2"), 105);

    // Full screen, wherever the pointer is, and the bar shows what it did.
    let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
    rt.pointer_leave();
    rt.state.ui.streams_hover = false;
    settle(&mut rt);
    let before = volume(&rt, "s1");
    press(&mut rt, rune::Key::Down);
    assert_eq!(volume(&rt, "s1"), before - 5);
    assert!(rt.find("solo-bar").is_some());
    pass(&mut rt, std::time::Duration::from_secs(2));
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none());
}

#[test]
fn a_streams_bar_stays_while_its_menu_closes() {
    let mut rt = runtime(evening_fullscreen, (2560.0, 1440.0));
    settle(&mut rt);
    rt.pointer_move(1280.0, 500.0);
    frames(&mut rt, 3);
    for pick in [None, Some("stream-stats")] {
        click(&mut rt, "more");
        assert!(rt.find("refresh-streams").is_some());
        if let Some(pick) = pick {
            let (x, y) = rt.find(pick).unwrap();
            rt.pointer_move(x, y);
            rt.step_headless(1.0 / 60.0);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        } else {
            rt.key(rune::KeyEvent {
                key: rune::Key::Escape,
                mods: rune::Mods::default(),
            });
        }
        for frame in 0..30 {
            rt.step_headless(1.0 / 60.0);
            assert!(rt.find("solo-bar").is_some(), "gone in frame {frame}");
        }
        assert!(rt.state.ui.stream_menu.is_none());
        assert!(rt.state.ui.fullscreen.is_some(), "only the menu closed");
    }
}

#[test]
fn a_right_click_on_a_stream_has_what_its_bar_has() {
    let mut rt = runtime(watching_five_below, (1400.0, 900.0));
    settle(&mut rt);
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    right_click(&mut rt, "tile-s3");
    assert_eq!(
        rt.state.ui.stream_menu,
        Some(crate::ui::StreamMenu::Stream("s3".into()))
    );
    click(&mut rt, "stream-silence");
    assert_eq!(volume(&rt, "s3"), 0);
    assert_eq!(rt.state.ui.stream_menu, None);
    right_click(&mut rt, "tile-s3");
    click(&mut rt, "stream-fullscreen");
    assert!(rt.state.ui.fullscreen.is_some());
    assert_eq!(
        rt.state.server().streaming.focused.as_deref(),
        Some("s3"),
        "that one fills the screen"
    );
    right_click(&mut rt, "video");
    click(&mut rt, "stream-fullscreen");
    assert_eq!(rt.state.ui.fullscreen, None);
    assert_eq!(rt.state.server().streaming.focused.as_deref(), Some("s2"));
    // On its bar as well.
    hover(&mut rt, "tile-s2");
    right_click(&mut rt, "stream-name");
    assert!(rt.find("stream-leave").is_some());
}

/// Whatever the size of the window, the buttons over a large stream can be reached beside
/// the open chat, as tall as it goes.
#[test]
fn the_open_chat_covers_nothing_of_a_large_streams_bar() {
    use crate::streaming::Strip;
    for size in WINDOWS {
        let mut rt = runtime(multiview_fold_chat, size);
        for strip in [Strip::Beside, Strip::Below] {
            rt.state.server_mut().streaming.strip = strip;
            rt.invalidate();
            settle(&mut rt);
            let large = rect(&rt, "tile-s2");
            let bar = place_in(&rt, "s2", "tile-bar");
            assert!(
                clear_of_the_chat(&rt, bar),
                "{strip:?} at {size:?}: {bar:?}"
            );
            assert!(bar[0] >= large[0], "{strip:?} at {size:?}: {bar:?}");
            for key in ["stream-name", "more", "fullscreen", "stop-watching"] {
                let [x, _, width, _] = place_in(&rt, "s2", key);
                assert!(
                    x >= bar[0] && x + width <= bar[0] + bar[2],
                    "{key}, {strip:?} at {size:?}"
                );
            }
        }
    }
    // So can those over a box in the grid, as long as the chat leaves enough of it.
    let mut rt = runtime(multiview_grid_chat, (1180.0, 790.0));
    settle(&mut rt);
    let bar = place_in(&rt, "s1", "tile-bar");
    assert!(clear_of_the_chat(&rt, bar), "{bar:?}");
}

#[test]
fn a_large_streams_bar_hugs_what_it_holds() {
    let mut wide = runtime(watching_solo_wide, (2560.0, 1440.0));
    settle(&mut wide);
    let (bar, pane) = (rect(&wide, "solo-bar"), rect(&wide, "tiles"));
    assert!(bar[2] < 520.0, "not stretched across the pane: {bar:?}");
    let middle = |r: [f32; 4]| r[0] + r[2] / 2.0;
    assert!((middle(bar) - middle(pane)).abs() < 1.0, "centred");
    for key in ["stream-volume", "more", "fullscreen", "stop-watching"] {
        assert!(wide.find(key).is_some(), "{key}");
    }
    let mut small = runtime(watching_solo_wide, crate::MIN_SIZE);
    settle(&mut small);
    assert!(small.find("stream-volume").is_some());
    let (bar, pane) = (rect(&small, "solo-bar"), rect(&small, "tiles"));
    assert!(
        bar[0] >= pane[0] && bar[0] + bar[2] <= pane[0] + pane[2],
        "{bar:?} in {pane:?}"
    );
}

#[test]
fn a_small_windows_bar_gives_up_words_before_the_volume() {
    let mut rt = runtime(watching_solo_hover, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(rt.find("stream-volume").is_some());
    let (bar, pane) = (rect(&rt, "solo-bar"), rect(&rt, "tiles"));
    assert!(
        bar[0] >= pane[0] && bar[0] + bar[2] <= pane[0] + pane[2],
        "{bar:?} in {pane:?}"
    );
}

#[test]
fn your_own_streams_bar_has_what_goes_for_it_and_no_empty_menu() {
    let mut rt = runtime(sharing_screen_hover, (1180.0, 790.0));
    settle(&mut rt);
    for key in ["own-viewers", "own-options", "fullscreen"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    assert!(rt.find("more").is_none(), "nothing would be in it");
    assert!(rt.find("stream-volume").is_none(), "you don't hear it");
    click(&mut rt, "own-options");
    assert_eq!(rt.state.server().streaming.sharing.editing, Some(1));
}

#[test]
fn several_streams_keep_their_tools_in_the_stage_header() {
    let mut rt = runtime(watching, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("stage-header").is_some());
    assert!(rt.find("more-streams").is_some(), "there at rest");
    assert!(rt.find("stage-tools").is_none(), "nothing floats");
}

#[test]
fn a_lone_streams_bar_appears_while_the_pointer_is_over_it() {
    let mut rt = runtime(watching_solo, (900.0, 790.0));
    settle(&mut rt);
    assert!(
        rt.find("stage-header").is_none(),
        "the picture has the pane"
    );
    assert!(rt.find("solo-bar").is_none(), "hidden at rest");
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_some());
    assert!(rt.find("stage-tools").is_none(), "nothing else floats");
    rt.pointer_move(1.0, 1.0);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none(), "hidden again");
}

#[test]
fn the_wheel_over_the_picture_turns_the_stream_up_and_down() {
    let mut rt = runtime(watching_solo_wide, (1400.0, 900.0));
    settle(&mut rt);
    let volume = |rt: &Runtime<App>| rt.state.server().streaming.volume("s1");
    assert_eq!(volume(&rt), 175);
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
    settle(&mut rt);
    assert!(volume(&rt) < 175, "{}", volume(&rt));
    let quieter = volume(&rt);
    rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(x, y));
    settle(&mut rt);
    assert!(volume(&rt) > quieter);
    // Turned down on a muted stream, it still comes back as loud as it was.
    let loud = volume(&rt);
    let mute = |rt: &mut Runtime<App>| {
        let _ = rt
            .state
            .update(crate::Message::ToggleStreamMute("s1".to_owned()));
    };
    mute(&mut rt);
    assert_eq!(volume(&rt), 0);
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
    settle(&mut rt);
    mute(&mut rt);
    assert_eq!(volume(&rt), loud);
    // A touchpad's small steps add up.
    for _ in 0..8 {
        let mut small = rune::WheelEvent::new(0.0, -1.0).at(x, y);
        small.precise = true;
        rt.wheel_event(small);
        settle(&mut rt);
    }
    assert_eq!(volume(&rt), loud - 2);
}

#[test]
fn a_small_stream_still_connecting_says_so_and_can_be_stopped() {
    let mut rt = runtime(watching_second, crate::MIN_SIZE);
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    let small = rt.state.server().streaming.watching[1].clone();
    assert!(says(&rt, small.label()), "{}", small.label());
    let [x, y, width, height] = rect(&rt, &format!("tile-{}", small.stream.id));
    let [left, top, wide, tall] = rect(&rt, "waiting");
    assert!(left >= x && left + wide <= x + width && top >= y);
    assert!(top + tall <= rect(&rt, "tile-bar")[1] && y + height <= 790.0);
    click(&mut rt, "stop-watching");
    assert_eq!(rt.state.server().streaming.watching.len(), 1);
    drop(asked(&mut commands));
}

#[test]
fn a_stream_in_the_grid_goes_full_screen_from_its_menu() {
    let mut rt = runtime(multiview_grid_menu, (1180.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "stream-fullscreen");
    assert!(rt.state.ui.fullscreen.is_some() && rt.state.server().streaming.others_hidden);
    assert_eq!(
        rt.state.server().streaming.focused.as_deref(),
        Some("s1"),
        "that one alone"
    );

    // With the whole grid on the screen, too; alone, it is the way back.
    let mut rt = runtime(multiview_fullscreen, (1180.0, 790.0));
    settle(&mut rt);
    let id = rt.state.server().streaming.watching[1].stream.id.clone();
    right_click(&mut rt, &format!("tile-{id}"));
    assert!(says(&rt, "This Stream Alone"));
    click(&mut rt, "stream-fullscreen");
    assert!(rt.state.ui.fullscreen.is_some() && rt.state.server().streaming.others_hidden);
    right_click(&mut rt, "video");
    assert!(says(&rt, "Leave Full Screen"));
}

#[test]
fn a_stream_in_trouble_says_so_beside_a_chat_as_tall_as_it_goes() {
    for size in [crate::MIN_SIZE, (1180.0, 790.0)] {
        let mut rt = runtime(watching_trouble_yours, size);
        settle(&mut rt);
        let video = rect(&rt, "video");
        let mut rt = runtime(watching_trouble_chat, size);
        settle(&mut rt);
        assert_eq!(rect(&rt, "video"), video, "the picture stays");
        let sign = rect(&rt, "trouble");
        assert!(clear_of_the_chat(&rt, sign), "{size:?}: {sign:?}");
        assert!(sign[2] > 24.0, "{size:?}: {sign:?}");
        // Where it stands otherwise, the chat covers it.
        let mut rt = runtime(watching_trouble_yours, size);
        settle(&mut rt);
        assert!(rect(&rt, "trouble")[0] > sign[0]);
    }
}

#[test]
fn tab_brings_up_a_streams_bar_and_a_click_does_not_pin_it() {
    let mut rt = runtime(watching_solo, (900.0, 790.0));
    settle(&mut rt);
    let id = rt.state.server().streaming.watching[0].stream.id.clone();
    let tile = format!("tile-{id}");
    let within = |rt: &Runtime<App>, part: &str| {
        let elements = rt.elements();
        let focused = elements.iter().find(|e| e.focused);
        focused.is_some_and(|e| e.path.split('/').any(|other| other == part))
    };
    let tab_to = |rt: &mut Runtime<App>, wanted: &str| {
        for _ in 0..80 {
            key(rt, rune::Key::Tab, false);
            settle(rt);
            let elements = rt.elements();
            let focused = elements.iter().find(|e| e.focused);
            if focused.is_some_and(|e| e.key.as_deref() == Some(wanted)) {
                return;
            }
        }
        panic!("Tab never came to {wanted}");
    };
    tab_to(&mut rt, &tile);
    assert!(rt.find("solo-bar").is_some());
    key(&mut rt, rune::Key::Down, false);
    assert_eq!(volume(&rt, &id), 95, "the keys turn it");
    pass(&mut rt, std::time::Duration::from_secs(2));
    tab_to(&mut rt, "stop-watching");
    assert!(within(&rt, &tile) && rt.find("solo-bar").is_some());
    // The chat's button comes and goes with the bar, so it keeps both. After it the bar goes.
    tab_to(&mut rt, "chat-button");
    pass(&mut rt, std::time::Duration::from_secs(1));
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_some() && !within(&rt, &tile));
    key(&mut rt, rune::Key::Tab, false);
    settle(&mut rt);
    assert!(rt.find("solo-bar").is_none() && rt.find("chat-button").is_none());
    assert!(!within(&rt, "streams"), "nothing holds the keyboard there");

    click(&mut rt, "video");
    rt.pointer_leave();
    pass(&mut rt, std::time::Duration::from_secs(4));
    settle(&mut rt);
    assert!(rt.state.ui.stream_focus.is_none() && rt.find("solo-bar").is_none());
}
