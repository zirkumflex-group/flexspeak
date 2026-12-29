//! Settings: its pages, themes and switches.

use super::*;

#[test]
fn omarchy_sets_the_theme_until_switched_off() {
    let mut rt = runtime(settings_omarchy, (1000.0, 1500.0));
    settle(&mut rt);
    let nord = rt.state.omarchy.as_ref().unwrap().colors;
    assert_eq!(crate::ui::theme(&rt.state).surface, nord.surface);
    click(&mut rt, "follow-omarchy");
    assert!(rt.state.appearance.ignore_omarchy);
    assert_ne!(crate::ui::theme(&rt.state).surface, nord.surface);
}

#[test]
fn searching_names_a_theme_and_opens_its_collection() {
    let mut rt = runtime(settings_more_themes, (1000.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("found-appearance-catppuccin-mocha").is_some());
    assert!(rt.find("found-appearance-tokyo-night-night").is_none());
    // The page under the results stays as it was, its collections folded.
    assert!(rt.find("more-themes-open").is_some());
    assert!(rt.find("extra-catppuccin-mocha").is_none());
    click(&mut rt, "result-0");
    settle(&mut rt);
    assert_eq!(rt.state.settings_query, "");
    assert!(rt.find("extra-catppuccin-mocha").is_some(), "it opens them");
    assert!(rt.find("open-settings-folder").is_some());
    assert_eq!(
        rt.state
            .ui
            .settings_target
            .as_ref()
            .map(|(key, _)| key.as_str()),
        Some("row-more-themes-catppuccin")
    );
}

#[test]
fn the_changelog_shows_the_latest_build_and_opens_to_all_earlier_ones() {
    let entries = crate::changelog::entries();
    let latest = format!("build-{}", entries[0].build.number);
    let oldest = format!("build-{}", entries[entries.len() - 1].build.number);
    let mut rt = runtime(update_settings, (1000.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find(&latest).is_some());
    assert!(rt.find(&oldest).is_none());
    click(&mut rt, "changelog-earlier");
    settle(&mut rt);
    assert!(rt.find(&latest).is_some());
    assert!(rt.find(&oldest).is_some());
    // With its day as the app writes one, not as the changelog has it.
    let day = entries[entries.len() - 1].date;
    assert!(day.starts_with("20") && !says(&rt, day), "{day}");
    click(&mut rt, "changelog-earlier");
    settle(&mut rt);
    assert!(rt.find(&oldest).is_none());
}

#[test]
fn the_omarchy_section_only_shows_on_omarchy() {
    let mut rt = runtime(settings_appearance, (1000.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("follow-omarchy").is_none());
}

/// One theme of your own is a card like the others, not one as wide as the page.
#[test]
fn every_theme_card_has_the_same_width() {
    let mut rt = runtime(settings_more_themes_open, (1180.0, 1500.0));
    rt.state.theme_library = crate::themes::Library::new(&[serde_json::json!({
        "id": "mine",
        "label": "Mine",
        "appearance": "dark",
        "colors": {
            "canvas": "#111",
            "surface": "#222",
            "text": "#eee",
            "accent": "#4080ff"
        }
    })]);
    rt.invalidate();
    settle(&mut rt);
    let width = |id: &str| rect(&rt, &format!("extra-{id}"))[2].round();
    assert_eq!(width("mine"), width("catppuccin-mocha"));
}

#[test]
fn choosing_a_bundled_theme_uses_it_and_a_builtin_replaces_it() {
    let mut rt = runtime(settings_appearance, (1000.0, 1500.0));
    settle(&mut rt);
    scroll_into_view(&mut rt, "settings-body-Appearance", "more-themes-open");
    click(&mut rt, "more-themes-open");
    settle(&mut rt);
    scroll_into_view(
        &mut rt,
        "settings-body-Appearance",
        "tokyo-night-storm-dark",
    );
    click(&mut rt, "tokyo-night-storm-dark");
    assert_eq!(
        rt.state.appearance.dark_theme_id.as_deref(),
        Some("tokyo-night-storm")
    );
    let chosen = crate::ui::theme(&rt.state);
    let expected = crate::ui::theme::Theme::extra(
        rt.state
            .theme_library
            .find("tokyo-night-storm")
            .and_then(|theme| theme.dark.as_ref())
            .unwrap(),
        true,
    );
    assert_eq!(chosen.surface, expected.surface);
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn the_tray_icon_stays_on_until_switched_off_in_general() {
    let mut rt = runtime(settings_general, (1000.0, 1500.0));
    settle(&mut rt);
    assert!(!rt.state.appearance.hide_tray_icon, "on by default");
    assert!(rt.state.tray_status().is_some());
    let root = std::env::temp_dir().join(format!("flexspeak-tray-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    crate::settings::save(&path, &crate::settings::Settings::default()).unwrap();
    rt.state.settings_path = Some(path.clone());
    scroll_into_view(&mut rt, "settings-body-General", "tray-icon");
    click(&mut rt, "tray-icon");
    assert!(rt.state.appearance.hide_tray_icon);
    assert!(rt.state.tray_status().is_none(), "no icon once it's off");
    let saved = crate::settings::load(&path).unwrap().unwrap();
    assert!(saved.appearance.hide_tray_icon, "saved right away");
    click(&mut rt, "tray-icon");
    assert!(!rt.state.appearance.hide_tray_icon);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn animations_stay_on_until_switched_off_in_appearance() {
    let mut rt = runtime(settings_appearance, (900.0, 790.0));
    settle(&mut rt);
    assert!(!rt.state.appearance.disable_animations, "on by default");
    let root = std::env::temp_dir().join(format!("flexspeak-motion-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    crate::settings::save(&path, &crate::settings::Settings::default()).unwrap();
    rt.state.settings_path = Some(path.clone());
    // Motion follows More Themes, below the fold.
    scroll_into_view(&mut rt, "settings-body-Appearance", "disable-animations");
    click(&mut rt, "disable-animations");
    assert!(rt.state.appearance.disable_animations);
    let saved = crate::settings::load(&path).unwrap().unwrap();
    assert!(saved.appearance.disable_animations, "saved right away");
    click(&mut rt, "disable-animations");
    assert!(!rt.state.appearance.disable_animations);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn header_buttons_switch_pages_and_escape_returns_home() {
    let mut rt = runtime(connected, (900.0, 790.0));
    settle(&mut rt);
    // A press opens the connection's card at once, and its foot leads to the rest.
    click(&mut rt, "connection");
    click(&mut rt, "Statistics");
    assert_eq!(rt.state.tab, Tab::Statistics);
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.tab, Tab::Home);
}

#[test]
fn settings_opens_over_home_switches_categories_and_closes() {
    let mut rt = runtime(home, (900.0, 790.0));
    press(&mut rt, "Settings");
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    assert_eq!(rt.state.tab, Tab::Home, "Settings floats over the page");
    assert!(rt.find("settings-window").is_some());
    press(&mut rt, "nav-Audio");
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
    assert!(rt.find("input-device-trigger").is_some());
    press(&mut rt, "close-settings");
    assert_eq!(rt.state.settings_page, None);
    // It reopens on the category it was left on, from ⌘, too.
    key(&mut rt, rune::Key::Command(','), true);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.settings_page, None);
    assert_eq!(rt.state.tab, Tab::Home);
}

#[test]
fn the_device_lists_start_with_the_systems_default_and_say_which_is_in_use() {
    let mut rt = runtime(settings_audio, (900.0, 790.0));
    settle(&mut rt);
    let in_use = "Microphone (Arctis Nova 7)";
    assert!(says(&rt, "System default") && says(&rt, in_use));
    click(&mut rt, "input-device-trigger");
    assert_eq!(rt.state.ui.open, Some("input-device"));
    let row = |id: &str| format!("input-device-option-{id}");
    let place = |rt: &Runtime<App>, id: &str| rect(rt, &row(id))[1];
    let before = ["default", "headset-in", "webcam"].map(|id| place(&rt, id));
    assert!(before.is_sorted(), "{before:?}");
    // One more is plugged in and another goes while the list is open: the rest stay put.
    let mut now = rt.state.devices.clone();
    now.inputs.remove(1);
    now.inputs.push(crate::audio::DeviceChoice {
        id: "usb".into(),
        name: "Yeti Stereo Microphone".into(),
    });
    deliver(&mut rt, crate::Message::DevicesRead(Ok(now)));
    settle(&mut rt);
    assert_eq!(
        ["default", "headset-in"].map(|id| place(&rt, id)),
        before[..2]
    );
    assert!(rt.find(&row("webcam")).is_none());
    // Chosen, a device is named by the picker alone; unplugged, it says what stands in.
    click(&mut rt, &row("usb"));
    assert_eq!(rt.state.input.as_ref().unwrap().id, "usb");
    assert!(says(&rt, "Yeti Stereo Microphone") && !says(&rt, in_use));
    rt.state.devices.inputs.pop();
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, "Yeti Stereo Microphone (not connected)"));
    assert!(says(
        &rt,
        "Using Microphone (Arctis Nova 7) until it's back."
    ));
    click(&mut rt, "input-device-trigger");
    click(&mut rt, &row("default"));
    assert_eq!(rt.state.input, None);
    assert!(says(&rt, "System default"));

    let mut rt = runtime(settings_audio_no_microphone, (900.0, 790.0));
    settle(&mut rt);
    assert!(says(&rt, "No microphone is connected."));
}

#[test]
fn the_threshold_shows_your_voice_while_muted_without_building_the_view() {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    settings_audio_voice(&mut app);
    app.ui.voice_db = None;
    app.transmission.voice_threshold_db = -40;
    // Only your voice wakes the window here.
    app.next_usage_tick = Instant::now() + Duration::from_secs(3600);
    app.ui.next_device_read = app.next_usage_tick;
    let mut rt = Runtime::new(app, counted_view, (1180.0, 790.0), Env::new(true, 1.0));
    rt.poll = Some(crate::ui::polling::poll);
    run(&mut rt, 60, 1.0 / 30.0);
    let shown = |rt: &Runtime<App>| {
        let [under, over] = &rt.state.ui.voice_meter;
        (under.get(), over.get())
    };
    let hear = |rt: &mut Runtime<App>, db: f64| {
        let asked = rt.state.hub.speak_at(db);
        rt.frame(0.1);
        asked
    };
    assert_eq!(shown(&rt), (0.0, 0.0), "nothing until you say something");
    VIEWS.set(0);
    assert!(rt.state.server().muted && hear(&mut rt, -50.0));
    // Half the way from -60 to the handle at -40.
    assert_eq!(shown(&rt), (0.5, 0.0));
    hear(&mut rt, -30.0);
    assert_eq!(shown(&rt), (1.0, 0.25));
    hear(&mut rt, -90.0);
    assert_eq!(shown(&rt), (0.0, 0.0));
    hear(&mut rt, 0.0);
    assert_eq!(shown(&rt), (1.0, 1.0));
    assert_eq!(VIEWS.get(), 0);

    // Off the page, or with nothing running, there is nothing to measure or to draw.
    let _ = rt
        .state
        .update(crate::Message::OpenSettings(SettingsPage::Chat));
    rt.invalidate();
    hear(&mut rt, -30.0);
    assert!(!hear(&mut rt, -30.0));
    assert_eq!(shown(&rt), (0.0, 0.0));
    let _ = rt
        .state
        .update(crate::Message::OpenSettings(SettingsPage::Audio));
    rt.state.sessions.clear();
    rt.state.active = None;
    rt.invalidate();
    hear(&mut rt, -30.0);
    hear(&mut rt, -30.0);
    assert_eq!(shown(&rt), (0.0, 0.0));
}

#[test]
fn settings_closes_when_pressed_outside_the_panel() {
    let mut rt = runtime(settings_page, (1200.0, 900.0));
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_down(6.0, 450.0);
    rt.pointer_up(6.0, 450.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.settings_page, None);
}

#[test]
fn search_lists_results_for_the_categories_and_escape_clears_it_before_closing() {
    let mut rt = runtime(settings_page, (900.0, 790.0));
    press(&mut rt, "nav-Shortcuts");
    // `/` jumps to the search field from anywhere in the window.
    key(&mut rt, rune::Key::Text("/".into()), false);
    assert!(rt.state.ui.settings_search.focused);
    for c in ["d", "e", "a", "f"] {
        key(&mut rt, rune::Key::Text(c.into()), false);
    }
    assert_eq!(rt.state.settings_query, "deaf");
    assert!(rt.find("settings-nav").is_none(), "results take its place");
    assert!(
        rt.find("found-shortcuts-deafen").is_some(),
        "the deafen shortcut matches"
    );
    assert!(
        rt.find("found-servers-nickname").is_none(),
        "server rows don't"
    );
    // The page stays as it was while results are listed.
    assert!(rt.find("shortcuts").is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.settings_query, "");
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Shortcuts));
    assert!(rt.find("settings-nav").is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(rt.state.settings_page, None);
}

#[test]
fn a_search_finds_every_category_by_name_and_says_when_nothing_matches() {
    let mut rt = runtime(settings_page, (900.0, 790.0));
    let search = |rt: &mut Runtime<App>, query: &str| {
        key(rt, rune::Key::Escape, false);
        if rt.state.settings_page.is_none() {
            key(rt, rune::Key::Command(','), true);
        }
        if !rt.state.ui.settings_search.focused {
            key(rt, rune::Key::Text("/".into()), false);
        }
        key(rt, rune::Key::Text(query.into()), false);
        assert_eq!(rt.state.settings_query, query);
    };
    search(&mut rt, "ember");
    assert!(rt.find("found-appearance-ember").is_some());
    // A category's name finds the category, and in it only what says the word itself.
    search(&mut rt, "streaming");
    assert!(rt.find("found-streaming-streaming").is_some());
    assert!(rt.find("found-streaming-fast-capture").is_none());
    search(&mut rt, "mic");
    assert!(rt.find("found-audio-microphone").is_some());
    assert!(rt.find("found-audio-echo-cancellation").is_none());
    // Where the system asks about nothing else, the microphone's page answers for it. On a
    // server they come with who you are there.
    search(&mut rt, "permissions");
    assert!(rt.find("found-audio-microphone").is_some());
    assert!(rt.find("found-servers-zirkumflex").is_some());
    assert!(rt.find("found-profile-teamspeak-identities").is_some());
    search(&mut rt, "identity");
    assert!(rt.find("found-servers-zirkumflex").is_some());
    assert!(rt.find("found-profile-teamspeak-identities").is_some());
    search(&mut rt, "bluetooth");
    assert!(rt.find("no-results").is_some());
    // A saved server is found by what its row holds, and says which category it is in.
    search(&mut rt, "password");
    assert!(rt.find("found-servers-zirkumflex").is_some());
    search(&mut rt, "auto connect");
    assert!(rt.find("found-servers-zirkumflex").is_some());
    // The words may be spread over a row and its category.
    search(&mut rt, "audio output");
    assert!(rt.find("found-audio-headphones-or-speakers").is_some());
    assert!(rt.find("found-audio-microphone").is_none());
    search(&mut rt, "muted");
    assert!(rt.find("found-audio-when-you-connect").is_some());
    assert_eq!(
        rt.find("found-notifications-tell-me-when-i-talk-while-muted")
            .is_some(),
        crate::audio_processing::AVAILABLE
    );
    for word in ["notification", "notifications"] {
        search(&mut rt, word);
        assert!(
            rt.find("found-notifications-notify-me-in-the-background")
                .is_some()
        );
    }
    // The names TeamSpeak has for things, and what is chosen elsewhere.
    for (word, found) in [
        ("sensitivity", "found-audio-how-you-talk"),
        ("transmission", "found-audio-how-you-talk"),
        ("headset", "found-audio-headphones-or-speakers"),
        ("bitrate", "found-streaming-sharing"),
        ("autoconnect", "found-servers-zirkumflex"),
        ("push-to-talk", "found-shortcuts-push-to-talk-key"),
    ] {
        search(&mut rt, word);
        assert!(rt.find(found).is_some(), "{word}");
    }
    search(&mut rt, "mouse button");
    assert_eq!(
        rt.find("found-shortcuts-push-to-talk-key").is_some(),
        cfg!(windows)
    );
    // History is the chat's, not the changelog's or the error log's.
    search(&mut rt, "history");
    assert!(rt.find("found-chat-keep-chat-history").is_some());
    assert!(
        rt.find("found-general-what-s-new").is_none()
            && rt.find("found-general-error-log").is_none()
    );
}

#[test]
fn choosing_a_result_opens_its_category_at_that_row() {
    let mut rt = runtime(settings_page, (900.0, 790.0));
    let target = |rt: &Runtime<App>| rt.state.ui.settings_target.clone().map(|(key, _)| key);
    let shown = |rt: &Runtime<App>, body: &str, key: &str| {
        let ([_, top, _, height], _) = rt.presented(body).unwrap();
        let ([_, y, _, h], _) = rt.presented(key).unwrap();
        y >= top && y + h <= top + height
    };
    if !rt.state.ui.settings_search.focused {
        key(&mut rt, rune::Key::Text("/".into()), false);
    }
    // The best title leads: the microphone itself before what only mentions it.
    key(&mut rt, rune::Key::Text("mic".into()), false);
    assert!(rt.find("found-audio-microphone").is_some());
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Audio));
    assert_eq!(rt.state.settings_query, "");
    assert_eq!(target(&rt).as_deref(), Some("row-talking-microphone"));
    // A row folded away under Advanced is there too, and brought into view.
    assert!(rt.find("echo-cancellation").is_none());
    key(&mut rt, rune::Key::Text("echo".into()), false);
    key(&mut rt, rune::Key::Enter, false);
    settle(&mut rt);
    let echo = "row-advanced-echo-cancellation";
    assert_eq!(target(&rt).as_deref(), Some(echo));
    assert!(shown(&rt, "settings-body-Audio", echo));
    // The mark goes when its own timer says so, not an earlier jump's.
    let (_, jump) = rt.state.ui.settings_target.clone().unwrap();
    let _ = rt
        .state
        .update(crate::Message::SettingsTargetSeen(jump - 1));
    assert!(rt.state.ui.settings_target.is_some());
    let _ = rt.state.update(crate::Message::SettingsTargetSeen(jump));
    assert!(rt.state.ui.settings_target.is_none());
    // The arrow keys move through the results and come round at the ends.
    key(&mut rt, rune::Key::Text("volume".into()), false);
    assert_eq!(rt.state.ui.settings_pick, 0);
    key(&mut rt, rune::Key::Down, false);
    assert_eq!(rt.state.ui.settings_pick, 1);
    key(&mut rt, rune::Key::Up, false);
    key(&mut rt, rune::Key::Up, false);
    assert!(
        rt.state.ui.settings_pick > 1,
        "up from the first is the last"
    );
    key(&mut rt, rune::Key::Down, false);
    assert_eq!(rt.state.ui.settings_pick, 0);
    key(&mut rt, rune::Key::Escape, false);
    // A sound inside a closed group is found too, and its group opens for it.
    key(&mut rt, rune::Key::Text("whispering to you".into()), false);
    click(&mut rt, "result-0");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Notifications));
    let key_of = target(&rt).unwrap();
    assert_eq!(key_of, "row-sounds-someone-is-whispering-to-you");
    assert!(shown(&rt, "settings-body-Notifications", &key_of));
}

#[test]
fn escape_closes_the_server_dialog_before_the_settings_window() {
    let mut rt = runtime(server_edit, (900.0, 790.0));
    assert!(rt.find("server-editor-dialog").is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.server_editor.is_none());
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Servers));
    press(&mut rt, "edit-server-2");
    assert_eq!(rt.state.server_editor.as_ref().unwrap().index, Some(2));
}

#[test]
fn settings_stays_closed_during_setup() {
    let mut app = App::with_devices(crate::audio::Devices::default(), None);
    setup(&mut app);
    let _ = app.update(crate::Message::OpenSettings(SettingsPage::Audio));
    assert_eq!(app.settings_page, None);
    home(&mut app);
    let _ = app.update(crate::Message::OpenSettings(SettingsPage::Audio));
    assert_eq!(app.settings_page, Some(SettingsPage::Audio));
}

#[test]
fn theme_swatches_choose_a_theme_for_one_mode_and_scheme_cards_switch_modes() {
    let mut rt = runtime(settings_appearance, (900.0, 790.0));
    // Nothing to store to: the choices apply without a settings file to write.
    rt.state.saved = None;
    rt.frame(1.0 / 60.0);
    let press = |rt: &mut Runtime<App>, label: &str| {
        let (x, y) = rt.find(label).unwrap_or_else(|| panic!("no {label}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    };
    press(&mut rt, "Grove-dark");
    assert_eq!(rt.state.appearance.dark_theme, settings::ThemeName::Grove);
    assert_eq!(
        rt.state.appearance.light_theme,
        settings::ThemeName::Flexspeak
    );
    press(&mut rt, "Iris-light");
    assert_eq!(rt.state.appearance.light_theme, settings::ThemeName::Iris);
    press(&mut rt, "scheme-Light");
    assert_eq!(rt.state.appearance.scheme, settings::ColorScheme::Light);
    assert!(!crate::ui::theme(&rt.state).dark);
    // On a fixed scheme the swatch's own mode shows at once; System goes on as it was.
    press(&mut rt, "Ocean-dark");
    assert_eq!(rt.state.appearance.scheme, settings::ColorScheme::Dark);
    press(&mut rt, "scheme-System");
    press(&mut rt, "Ember-light");
    assert_eq!(rt.state.appearance.scheme, settings::ColorScheme::System);
}

#[test]
fn typing_in_a_locked_field_is_reverted_while_connected() {
    let mut rt = runtime(settings_page, (900.0, 790.0));
    let id = add_session(&mut rt.state, "Locked", "locked.example");
    rt.state.activate(Some(id));
    rt.state.ui.address.replace_text("changed.example");
    let message = crate::Message::Address("changed.example".into());
    let _ = rt.state.update(message);
    rt.state.sync_fields();
    assert_eq!(rt.state.address, "ts.zirkumflex.io");
    assert_eq!(rt.state.ui.address.text, "ts.zirkumflex.io");
}

#[test]
fn noise_suppression_is_one_choice_and_only_standard_has_a_level() {
    use crate::audio_processing::{AVAILABLE, Suppression};
    let mut rt = runtime(settings_audio, (900.0, 2000.0));
    settle(&mut rt);
    click(&mut rt, "advanced-open");
    let offered: Vec<Suppression> = Suppression::ALL
        .into_iter()
        .filter(|choice| choice.available())
        .collect();
    for (index, choice) in offered.into_iter().enumerate().rev() {
        press(&mut rt, "noise-suppression");
        settle(&mut rt);
        press(&mut rt, &format!("option{index}"));
        settle(&mut rt);
        assert_eq!(rt.state.audio_processing.suppression(), choice);
        assert_eq!(
            rt.find("suppression-level").is_some(),
            AVAILABLE && choice == Suppression::Standard
        );
    }
    assert_eq!(rt.state.audio_processing.suppression(), Suppression::Off);
}

// The switches exist only where WebRTC processing is built (Mac and Windows).
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn processing_switches_apply_while_idle_and_during_a_session() {
    let mut rt = runtime(settings_audio, (900.0, 2000.0));
    settle(&mut rt);
    assert!(rt.find("echo-cancellation-switch").is_none());
    click(&mut rt, "advanced-open");
    settle(&mut rt);
    let (x, y) = rt
        .find("echo-cancellation-switch")
        .expect("echo cancellation switch");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.audio_processing.echo_cancellation,
        crate::audio_processing::AVAILABLE
    );
    let before = rt.state.audio_processing;
    let id = add_session(&mut rt.state, "Busy", "busy.example");
    rt.state.activate(Some(id));
    for _ in 0..10 {
        rt.frame(1.0 / 30.0);
    }
    let (x, y) = rt
        .find("echo-cancellation-switch")
        .expect("echo cancellation switch");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.audio_processing.echo_cancellation,
        before.echo_cancellation != crate::audio_processing::AVAILABLE
    );
}

/// The connected scene with enough streams to overflow the pane, whether or not this
/// platform shows the share card.
fn crowded_streams(s: &mut App) {
    connected(s);
    let base = s.server().streaming.catalog[0].clone();
    for id in 0..12 {
        s.server_mut()
            .streaming
            .catalog
            .push(crate::streaming::StreamInfo {
                id: format!("extra-{id}"),
                name: format!("Screen {id}"),
                ..base.clone()
            });
    }
}

/// Every scrolling page must move its content under the wheel at a small window size.
#[test]
fn long_pages_scroll_under_the_wheel() {
    type Case = (&'static str, fn(&mut App), &'static str, &'static str);
    let cases: [Case; 5] = [
        (
            "settings",
            settings_audio,
            "settings-scroll",
            "input-device-trigger",
        ),
        (
            "statistics",
            statistics,
            "statistics-scroll",
            "app-internals-open",
        ),
        ("streams", crowded_streams, "streams-scroll", "tile-s1"),
        ("channels", connected, "channel-scroll", "channels"),
        ("setup", devices, "setup-scroll", "input-device-trigger"),
    ];
    for (name, scene, viewport, probe) in cases {
        let mut rt = runtime(scene, (760.0, 420.0));
        if name == "channels" {
            // Enough channels to overflow the sidebar.
            let base = rt.state.server_mut().state.channels[0].clone();
            for id in 10..40 {
                rt.state.server_mut().state.channels.push(client::Channel {
                    id,
                    name: format!("Room {id}"),
                    members: Vec::new(),
                    ..base.clone()
                });
            }
            // Changed outside a handler, so the next frame must be told to re-run the view.
            rt.invalidate();
        }
        for _ in 0..10 {
            rt.frame(1.0 / 30.0);
        }
        let before = rt
            .presented(probe)
            .unwrap_or_else(|| panic!("{name}: no {probe}"))
            .0[1];
        let (x, y) = rt
            .find(viewport)
            .unwrap_or_else(|| panic!("{name}: no {viewport}"));
        for _ in 0..6 {
            rt.wheel(x, y, -120.0);
            rt.frame(1.0 / 60.0);
        }
        run(&mut rt, 30, 1.0 / 60.0);
        let after = rt.presented(probe).unwrap().0[1];
        assert!(
            (after - before).abs() > 40.0,
            "{name}: {probe} stayed at y {before} → {after}"
        );
    }
}

#[test]
fn a_press_anywhere_on_somebody_to_bring_over_ticks_them() {
    let mut rt = runtime(settings_contacts_import_many, crate::MIN_SIZE);
    settle(&mut rt);
    let picked = |rt: &Runtime<App>| rt.state.contacts_import.as_ref().unwrap().picked();
    let all = rt.state.contacts_import.as_ref().unwrap().found.len();
    let before = picked(&rt);
    let [left, top, wide, tall] = rect(&rt, "contacts-import-pick-0");
    click_at(&mut rt, left + wide - 40.0, top + tall / 2.0);
    assert_eq!(picked(&rt), before - 1);
    // One marked differently here isn't picked at first, so the first press picks them all.
    for wanted in [all, 0, all] {
        click(&mut rt, "contacts-import-all");
        assert_eq!(picked(&rt), wanted);
    }
}

#[test]
fn a_long_list_of_friends_opens_and_folds_again() {
    let mut rt = runtime(settings_contacts_removing, (1000.0, 2000.0));
    settle(&mut rt);
    assert!(says(&rt, "Press Again to Remove"));
    let people = |rt: &Runtime<App>| rt.find("contact-uid-more-19").is_some();
    assert!(people(&rt) && says(&rt, "Show Fewer"));
    scroll_into_view(&mut rt, "settings-body-Friends", "contacts-more-Friend");
    click(&mut rt, "contacts-more-Friend");
    settle(&mut rt);
    assert!(!people(&rt) && says(&rt, "Show 13 More"));
    scroll_into_view(&mut rt, "settings-body-Friends", "contacts-more-Friend");
    click(&mut rt, "contacts-more-Friend");
    settle(&mut rt);
    assert!(people(&rt));
}
