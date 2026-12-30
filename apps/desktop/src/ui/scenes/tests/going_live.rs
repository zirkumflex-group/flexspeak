//! Going live and a share that runs: where it is offered, its menus, and the dialog's choices.

use super::*;

// Sharing, and so going live with one click, only exists on Mac and Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn going_live_is_offered_in_the_empty_pane_or_above_the_voice_buttons_until_you_are_live() {
    let mut rt = runtime(share_quick, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("go-live-0").is_some(), "the main screen");
    assert!(rt.find("go-live-1").is_some(), "the game");
    assert!(rt.find("go-live-options").is_some(), "the dialog");
    assert!(rt.find("share-screen").is_some(), "always in one place");

    // Streams fill the pane, and the row over the voice buttons still offers both.
    let mut rt = runtime(share_quick_streams, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("go-live").is_none());
    assert!(rt.find("share-screen").is_some(), "the main screen");
    assert!(rt.find("share-1").is_some(), "the game");

    for scene in [sharing as fn(&mut App), sharing_alone] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        assert!(rt.find("share-screen").is_none());
        assert!(rt.find("go-live").is_none());
    }
}

// Sharing only exists on Mac and Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn switching_the_shares_sound_moves_nothing() {
    let mut rt = runtime(share_quick, (900.0, 790.0));
    let root = temp_settings(&mut rt, "share-sound");
    settle(&mut rt);
    let places = |rt: &Runtime<App>| {
        [
            "go-live-0",
            "go-live-1",
            "go-live-options",
            "go-live-sound",
            "share-screen",
            "share-sound",
            "share-options",
        ]
        .map(|key| rect(rt, key))
    };
    let (before, sound) = (places(&rt), rt.state.share_defaults.audio);
    // The same switch in both places.
    for (button, on) in [("go-live-sound", !sound), ("share-sound", sound)] {
        click(&mut rt, button);
        assert_eq!(rt.state.share_defaults.audio, on, "{button}");
        assert_eq!(places(&rt), before, "{button}");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A menu of the live bar is as wide as the bar and a gap above it.
fn stands_on(menu: [f32; 4], bar: [f32; 4]) {
    assert_eq!([menu[0], menu[2]], [bar[0], bar[2]]);
    assert_eq!(menu[1] + menu[3] + crate::ui::theme::size::GAP, bar[1]);
}

#[test]
fn going_live_moves_nothing_and_a_second_share_keeps_the_columns() {
    let mut rt = runtime(sharing_starting, (1180.0, 790.0));
    settle(&mut rt);
    let around = |rt: &Runtime<App>| {
        ["mute", "disconnect", "log-line", "channel-scroll"].map(|key| rect(rt, key))
    };
    let controls = |rt: &Runtime<App>| {
        ["share-preview-toggle", "share-audio-toggle", "stop-sharing"].map(|key| rect(rt, key))
    };
    let (bar, before, starting) = (rect(&rt, "live-bar"), around(&rt), controls(&rt));
    let [mute, disconnect, ..] = before;
    assert_eq!(bar[0], mute[0]);
    assert_eq!(bar[0] + bar[2], disconnect[0] + disconnect[2]);
    assert!(rt.find("share-another").is_none(), "nothing is live yet");

    first_share(&mut rt.state).live = true;
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(rect(&rt, "live-bar"), bar);
    assert_eq!(around(&rt), before);
    assert_eq!(controls(&rt), starting);
    let plus = rect(&rt, "share-another");

    // A second one grows the bar upwards: the + stays beside Live, and the last line's controls
    // are where the only line's were.
    add_share(&mut rt.state, camera_share(2));
    rt.invalidate();
    settle(&mut rt);
    let grown = rect(&rt, "live-bar");
    assert_eq!(grown[1] + grown[3], bar[1] + bar[3]);
    assert_eq!(rect(&rt, "share-another")[0], plus[0]);
    let stops: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some("stop-sharing") && !e.exiting)
        .map(|e| e.target)
        .collect();
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0][0], starting[2][0]);
    assert_eq!(stops[1], starting[2]);

    // Without any, Share stands in the same place.
    let sharing = &mut rt.state.server_mut().streaming.sharing;
    sharing.shares.clear();
    rt.invalidate();
    settle(&mut rt);
    assert_eq!(rect(&rt, "share-bar"), bar);
    assert_eq!(around(&rt), before);
}

#[test]
fn everything_about_a_running_share_is_one_press_and_its_menus_move_nothing() {
    use crate::client::Command;
    let mut rt = runtime(evening, (1180.0, 790.0));
    let (sender, mut commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    settle(&mut rt);
    let places = |rt: &Runtime<App>| {
        [
            "share-name",
            "share-preview-toggle",
            "share-audio-toggle",
            "stop-sharing",
            "share-another",
            "mute",
            "log-line",
            "channel-scroll",
        ]
        .map(|key| rect(rt, key))
    };
    let before = places(&rt);
    let bar = rect(&rt, "live-bar");

    click(&mut rt, "share-preview-toggle");
    assert!(matches!(
        asked(&mut commands)[..],
        [Command::PreviewSharing(Some(1), true)]
    ));

    click(&mut rt, "share-name");
    assert_eq!(rt.state.ui.share_menu, Some(ShareMenu::Share(1)));
    assert!(rt.find("viewer-2").is_some(), "who watches");
    assert_eq!(places(&rt), before, "the menu stands over the sidebar");
    stands_on(rect(&rt, "share-menu-1-menu"), bar);
    click(&mut rt, "manage-share");
    assert_eq!(rt.state.ui.share_menu, None);
    assert_eq!(rt.state.server().streaming.sharing.editing, Some(1));
    deliver(&mut rt, crate::Message::CloseShare);
    settle(&mut rt);

    click(&mut rt, "share-another");
    assert_eq!(rt.state.ui.share_menu, Some(ShareMenu::Another));
    assert_eq!(places(&rt), before);
    stands_on(rect(&rt, "share-menu-another-menu"), bar);
    click(&mut rt, "share-another");
    assert_eq!(rt.state.ui.share_menu, None, "a second press closes it");
    asked(&mut commands);
    click(&mut rt, "stop-sharing");
    assert!(matches!(
        asked(&mut commands)[..],
        [Command::StopSharing(Some(1))]
    ));
}

#[test]
fn another_stream_starts_from_the_menu_or_leads_to_the_windows() {
    use crate::client::Command;
    use crate::streaming::publishing::{SourceGroup, SourceKind};
    let mut rt = runtime(evening_share_another, (1180.0, 790.0));
    let (sender, mut commands) = tokio::sync::mpsc::channel(8);
    rt.state.server_mut().session = Some(sender);
    settle(&mut rt);
    click(&mut rt, "share-other-1");
    assert_eq!(rt.state.ui.share_menu, None);
    match &asked(&mut commands)[..] {
        [Command::StartSharing(options)] => {
            assert_eq!(options.source.kind, SourceKind::Camera("desk".into()));
        }
        other => panic!("Unexpected commands: {other:?}"),
    }
    click(&mut rt, "share-another");
    click(&mut rt, "share-other-options");
    assert!(rt.state.server().streaming.share_open);
    assert_eq!(rt.state.ui.share_group, Some(SourceGroup::Window));
    assert_eq!(rt.state.server().streaming.sharing.selected, None);
}

#[test]
fn the_menu_offers_what_is_free_and_names_it_shortly() {
    use crate::streaming::publishing::{ShareSource, SourceKind};
    let mut rt = runtime(evening_share_another, (1180.0, 790.0));
    let names = |rt: &Runtime<App>| -> Vec<String> {
        crate::ui::streams::other_sources(&rt.state)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    // Your main screen runs already, and windows are left to the dialog.
    assert_eq!(names(&rt), ["Screen 2", "Camera"]);
    // A game stands between them, and two cameras go by their names.
    rt.state.ui.quick_sources.push(ShareSource {
        kind: SourceKind::Window(9),
        name: "Counter-Strike 2".into(),
    });
    let sharing = &mut rt.state.server_mut().streaming.sharing;
    sharing.sources.push(ShareSource {
        kind: SourceKind::Camera("lid".into()),
        name: "Camera · Built-in".into(),
    });
    assert_eq!(
        names(&rt),
        ["Screen 2", "Counter-Strike 2", "Logitech BRIO", "Built-in"]
    );
}

#[test]
fn two_shares_line_up_and_the_tree_marks_who_watches() {
    let mut rt = runtime(sharing_two, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("watches-you-2").is_some() && rt.find("watches-you-3").is_some());
    assert!(rt.find("watches-you-1").is_none(), "not beside yourself");
    let watches = |id| crate::ui::streams::watches_you(&rt.state, id);
    assert_eq!(
        watches(2).as_deref(),
        Some("Watching your screen and camera")
    );
    assert_eq!(watches(3).as_deref(), Some("Connecting to your screen"));
    assert_eq!(watches(4), None);
    let of = |key: &str| -> Vec<[f32; 4]> {
        rt.elements()
            .into_iter()
            .filter(|e| e.key.as_deref() == Some(key) && !e.exiting)
            .map(|e| e.target)
            .collect()
    };
    for key in ["share-preview-toggle", "stop-sharing"] {
        let found = of(key);
        assert_eq!(found.len(), 2, "{key}");
        assert_eq!(found[0][0], found[1][0], "{key}");
    }
    // On its own the camera has nothing to line up with, so no gap stands for its sound.
    let sharing = &mut rt.state.server_mut().streaming.sharing;
    sharing.shares.retain(|share| share.key == 2);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("share-audio-toggle").is_none());
    let [eye, _, wide, _] = rect(&rt, "share-preview-toggle");
    assert_eq!(eye + wide, rect(&rt, "stop-sharing")[0]);
}

#[test]
fn a_shares_menu_goes_with_its_line() {
    let mut rt = runtime(sharing_two_open, (1180.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("manage-share").is_some());
    // The second line's menu covers neither line.
    stands_on(rect(&rt, "share-menu-2-menu"), rect(&rt, "live-bar"));
    let sharing = &mut rt.state.server_mut().streaming.sharing;
    sharing.shares.retain(|share| share.key != 2);
    crate::ui::streams::tick(&mut rt.state, Instant::now());
    assert_eq!(rt.state.ui.share_menu, None);
    // With as many shares as can run, there is no other to add.
    rt.state.ui.share_menu = Some(ShareMenu::Another);
    for key in 2..=crate::streaming::MAX_SHARES as u64 {
        add_share(&mut rt.state, camera_share(key));
    }
    crate::ui::streams::tick(&mut rt.state, Instant::now());
    assert_eq!(rt.state.ui.share_menu, None);
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("share-another").is_none());
}

#[test]
fn sharing_dialog_fits_small_windows_and_keeps_actions_visible_while_scrolling() {
    let mut rt = runtime(share_advanced, crate::MIN_SIZE);
    run(&mut rt, 30, 1.0 / 60.0);
    let panel = rt.presented("share-dialog").unwrap().0;
    assert!(
        panel[1] >= 0.0 && panel[1] + panel[3] <= crate::MIN_SIZE.1,
        "Share dialog must fit the window: {panel:?}"
    );
    let before = rt.presented("start-sharing").unwrap().0;
    assert!(before[1] >= 0.0 && before[1] + before[3] <= crate::MIN_SIZE.1);
    let audio_before = rt.presented("share-audio-bitrate").unwrap().0[1];
    let (x, y) = rt.find("share-scroll").unwrap();
    for _ in 0..8 {
        rt.wheel(x, y, -120.0);
        rt.step_headless(1.0 / 60.0);
    }
    run(&mut rt, 30, 1.0 / 60.0);
    let audio_after = rt.presented("share-audio-bitrate").unwrap().0[1];
    assert!(
        audio_after < audio_before - 40.0,
        "The advanced controls must scroll into view"
    );
    assert_eq!(
        rt.presented("start-sharing").unwrap().0,
        before,
        "Go Live stays fixed"
    );
}

/// What people get to see, who they are and whether they hear your PC come first, and
/// nothing of the dialog hides under its edge until Advanced is opened.
#[test]
fn the_share_dialog_shows_who_may_watch_in_the_smallest_window() {
    let scenes = [share_opened as fn(&mut App), share_windows, share_camera];
    for (index, scene) in scenes.into_iter().enumerate() {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        let [_, top, _, height] = rect(&rt, "share-scroll");
        let fields = [
            "share-source",
            "share-privacy",
            "share-audio",
            "share-preset",
            "share-advanced",
        ]
        .map(|key| rect(&rt, key));
        for pair in fields.windows(2) {
            let end = pair[0][1] + pair[0][3];
            assert!(end <= pair[1][1], "{index}: {fields:?}");
        }
        let [_, last, _, tall] = fields[4];
        assert!(
            fields[0][1] >= top && last + tall <= top + height,
            "{index}: {fields:?} in {top} + {height}"
        );
    }
}

/// Advanced opens under everything else, where the smallest window has no room left.
#[test]
fn opening_advanced_brings_all_of_it_into_view() {
    for scene in [share_opened as fn(&mut App), sharing_stream_options] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        click(&mut rt, "share-advanced");
        settle(&mut rt);
        let shown = |key: &str| rt.presented(key).unwrap().0;
        let [_, top, _, height] = shown("share-scroll");
        let fields = ["share-advanced", "share-struggle", "share-audio-bitrate"].map(shown);
        for [_, y, _, tall] in fields {
            assert!(
                y >= top && y + tall <= top + height,
                "{fields:?} in {top} + {height}"
            );
        }
    }
}

#[test]
fn nothing_says_you_are_live_before_you_are() {
    for scene in [
        sharing_starting_two as fn(&mut App),
        sharing_options_starting,
    ] {
        let mut rt = runtime(scene, (1180.0, 790.0));
        // A lone offer has the stage to itself, without the line that says so.
        rt.state.server_mut().streaming.catalog.clear();
        rt.invalidate();
        settle(&mut rt);
        assert!(says(&rt, "Going live"));
        assert!(!says(&rt, "You're live") && !says(&rt, " of 4"));
        // One of them is, and that is what counts.
        first_share(&mut rt.state).live = true;
        rt.invalidate();
        settle(&mut rt);
        assert!(says(&rt, "You're live"));
    }
}

#[test]
fn share_quality_controls_are_independent_validate_and_change_live() {
    use crate::Message;
    use crate::streaming::publishing::{Access, Preset, Resolution};
    let mut rt = runtime(share, (900.0, 790.0));
    let s = &mut rt.state;
    let _ = s.update(Message::ShareFrameRate(24));
    let _ = s.update(Message::ShareResolution(Resolution::P1440));
    let _ = s.update(Message::ShareVideoBitrate(8000));
    let _ = s.update(Message::ShareAudioBitrate(192));
    let _ = s.update(Message::ShareAccess(Access::Public));
    let quality = s.server().streaming.sharing.quality;
    assert_eq!(
        (quality.frame_rate, quality.video_kbps, quality.audio_kbps),
        (24, 8000, 192)
    );
    assert_eq!(quality.resolution, Resolution::P1440);
    assert!(quality.preset().is_none());
    let _ = s.update(Message::ShareFrameRate(0));
    assert_eq!(s.server().streaming.sharing.quality, quality);
    let camera = s.server().streaming.sharing.sources.last().unwrap().clone();
    let _ = s.update(Message::ShareSource(camera.clone()));
    assert!(
        !s.server().streaming.sharing.audio,
        "Camera selection must not unexpectedly share system sound"
    );
    // While live, quality and sound change at once; what is shared and who may watch stay.
    add_share(
        s,
        crate::streaming::publishing::Status {
            key: 1,
            active: true,
            ..Default::default()
        },
    );
    s.server_mut().streaming.sharing.editing = Some(1);
    // Sound on a running share needs an output to take it from.
    s.devices.output = Some(crate::audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    });
    let _ = s.update(Message::ShareQuality(Preset::Performance.quality()));
    let _ = s.update(Message::ShareAudio(true));
    let _ = s.update(Message::ShareAccess(Access::Private));
    let _ = s.update(Message::ShareSource(
        s.server().streaming.sharing.sources[0].clone(),
    ));
    assert_eq!(
        s.server().streaming.sharing.quality,
        Preset::Performance.quality()
    );
    assert!(s.server().streaming.sharing.audio);
    assert_eq!(s.server().streaming.sharing.access, Access::Public);
    assert_eq!(s.server().streaming.sharing.selected, Some(camera));
}

// Sharing only exists on Mac and Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn what_one_press_puts_on_air_says_who_can_watch_it() {
    let sees = [
        (share_quick as fn(&mut App), "Public: anyone"),
        (share_private, "Private: people ask"),
    ];
    let mut places = Vec::new();
    for (scene, who) in sees {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        for button in ["share-screen", "share-1", "go-live-0", "go-live-1"] {
            let help = tooltip(&mut rt, button);
            assert!(help.contains(who), "{button}: {help}");
        }
        assert_eq!(rt.find("private").is_some(), who.starts_with("Private"));
        places.push(["share-screen", "share-1", "share-sound"].map(|key| rect(&rt, key)));
    }
    assert_eq!(places[0], places[1], "the lock moves nothing");
}

// Sharing only exists on Mac and Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn a_share_on_its_way_back_can_be_called_off() {
    for size in [crate::MIN_SIZE, (1180.0, 790.0)] {
        let mut rt = runtime(sharing_drops, size);
        settle(&mut rt);
        assert!(says(&rt, "Live again when connected"));
        assert!(rt.find("share-screen").is_none());
        let line = rect(&rt, "live-again");
        let mute = rect(&rt, "mute");
        click(&mut rt, "stop-live-again");
        assert!(rt.state.server().reshare.is_none());
        assert!(rt.find("live-again").is_none());
        // Share is back in its place, for once the connection is.
        assert_eq!(rect(&rt, "share-bar"), line);
        assert_eq!(rect(&rt, "mute"), mute);
    }
}

#[test]
fn a_share_that_broke_off_offers_to_go_on() {
    let mut rt = runtime(sharing_broke_off, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(says(&rt, "Your share stopped") && says(&rt, "Share Again"));
    assert!(rt.find("notice-ended-1").is_none());
    // Once it can't be, as when you shared something else, only the words are left.
    rt.state.server_mut().ended_shares = None;
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, "Your share stopped") && !says(&rt, "Share Again"));
}

#[test]
fn sound_that_is_lost_can_be_switched_off_from_the_bar() {
    let mut rt = runtime(sharing_sound_lost, (1180.0, 790.0));
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    let help = tooltip(&mut rt, "share-audio-toggle");
    assert!(help.contains("follows as soon as it can"), "{help}");
    click(&mut rt, "share-audio-toggle");
    let asked = asked(&mut commands);
    assert!(
        asked.iter().any(|command| matches!(
            command,
            client::Command::ConfigureSharing(_, live) if live.audio.is_none()
        )),
        "{asked:?}"
    );
}

#[test]
fn the_share_dialog_is_named_for_what_it_does() {
    for (scene, title) in [
        (share_opened as fn(&mut App), "Share"),
        (sharing_stream_options, "Share Options"),
    ] {
        let mut rt = runtime(scene, (1180.0, 790.0));
        settle(&mut rt);
        let elements = rt.elements();
        let titles: Vec<_> = elements
            .iter()
            .filter(|e| e.text.as_deref().is_some_and(|text| text == title))
            .map(|e| e.path.clone())
            .collect();
        assert!(
            titles.iter().any(|path| path.contains("dialog")),
            "{titles:?}"
        );
    }
}

/// The dialog starts on Private, so a press on it is a choice though nothing changes in the dialog.
#[test]
fn pressing_private_while_it_is_lit_picks_it() {
    use crate::streaming::publishing::Access;
    let mut rt = runtime(share_opened, (1180.0, 790.0));
    let root = temp_settings(&mut rt, "private-lit");
    settle(&mut rt);
    let lit = Access::ALL.iter().position(|a| *a == Access::Private);
    let private = format!("share-privacy-{}", lit.unwrap());
    let access = rt.state.server().streaming.sharing.access;
    assert_eq!(access, Access::Private, "as it starts");
    assert_eq!(rt.state.share_private, None);
    click(&mut rt, &private);
    assert_eq!(rt.state.share_private, Some(true));
    assert_eq!(rt.state.quick_access(), Access::Private);
    let _ = std::fs::remove_dir_all(root);
}

/// Return picks the screen the keyboard is on, and only then goes live, with that one.
#[test]
fn return_on_another_screen_picks_it_before_it_goes_live() {
    let mut rt = runtime(share_opened, (1180.0, 790.0));
    let mut sent = commands(&mut rt);
    settle(&mut rt);
    let before = rt.state.server().streaming.sharing.selected.clone();
    rt.update(|_, tx| tx.focus("share-screen-1", true));
    settle(&mut rt);
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    let picked = rt.state.server().streaming.sharing.selected.clone();
    assert!(picked != before && rt.state.server().streaming.share_open);
    let mut shares = move || {
        std::iter::from_fn(|| sent.try_recv().ok()).find_map(|command| match command {
            client::Command::StartSharing(options) => Some(options.source),
            _ => None,
        })
    };
    assert_eq!(shares(), None);
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    assert_eq!(shares(), picked);
}

/// The keyboard stays on the button while it looks, and Return doesn't close the dialog.
#[test]
fn looking_for_sources_again_keeps_the_keyboard_on_its_button() {
    let mut rt = runtime(share_opened, (1180.0, 790.0));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("find-sources", true));
    settle(&mut rt);
    for _ in 0..2 {
        key(&mut rt, rune::Key::Enter, false);
        settle(&mut rt);
        assert!(rt.state.server().streaming.sharing.loading);
        assert_eq!(rt.presented_focus_key(), Some("find-sources"));
        assert!(rt.state.server().streaming.share_open);
    }
}

// Sharing only exists on Mac and Windows.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn what_a_share_waits_for_shows_until_it_is_called_off() {
    let waits = [
        (
            sharing_waits_for_window as fn(&mut App),
            "Live again when the window is back",
        ),
        (
            sharing_waits_for_channel,
            "Live again when you're back in Lobby",
        ),
    ];
    for (scene, words) in waits {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        assert!(says(&rt, words), "{words}");
        assert!(rt.find("share-screen").is_none());
        click(&mut rt, "stop-live-again");
        assert!(rt.state.server().reshare.is_none() && rt.find("live-again").is_none());
        assert!(rt.state.alerts.visible().is_empty(), "{words}");
    }
}
