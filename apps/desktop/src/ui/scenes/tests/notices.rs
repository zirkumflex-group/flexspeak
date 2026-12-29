//! Notices over the page: an update's, the ones about your microphone, and what their buttons do.

use super::*;

#[test]
fn the_update_notices_buttons_stay_put_while_whats_new_opens_and_folds() {
    // In Settings the notice stands on the window's foot instead of hanging from its top.
    fn in_settings(s: &mut App) {
        settings_at(s, SettingsPage::Chat);
        with_update(s, Phase::Ready);
    }
    for (scene, button) in [
        (update_available as fn(&mut App), "download-update"),
        (update_ready, "restart-update"),
        (in_settings, "restart-update"),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        let places = |rt: &Runtime<App>| [button, "update-whats-new"].map(|key| rect(rt, key));
        let before = places(&rt);
        let card = rect(&rt, "update-notice");
        hover(&mut rt, "update-notice");
        assert_eq!(rect(&rt, "update-notice"), card, "pointing changes nothing");
        assert!(rt.find("update-notes-pane").is_none());

        click(&mut rt, "update-whats-new");
        assert!(rt.find("update-notes-pane").is_some());
        assert_eq!(places(&rt), before, "the buttons stay where they were");
        rt.pointer_move(20.0, 400.0);
        settle(&mut rt);
        assert!(
            rt.find("update-notes-pane").is_some(),
            "leaving keeps it open"
        );
        assert_eq!(places(&rt), before);

        click(&mut rt, "update-whats-new");
        assert!(rt.find("update-notes-pane").is_none());
        assert_eq!(rect(&rt, "update-notice"), card);
    }
}

/// General has the update with its buttons, and a card would say it twice.
#[test]
fn the_update_card_stays_away_from_the_page_that_says_the_same() {
    let mut rt = runtime(update_settings, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("update-notice").is_none() && rt.find("settings-restart").is_some());
    deliver(&mut rt, crate::Message::OpenSettings(SettingsPage::Chat));
    settle(&mut rt);
    assert!(rt.find("update-notice").is_some());
}

/// A save that failed has nothing to be done about it on General, but a damaged file has.
#[test]
fn the_card_about_a_failed_save_leads_to_general_only_with_a_damaged_file() {
    for damaged in [false, true] {
        let mut rt = runtime(connected, (900.0, 790.0));
        rt.state.settings_damaged = damaged.then(|| "It is broken.".into());
        rt.state.alerts.raise(Source::SettingsSave, "Not saved.");
        let id = rt.state.alerts.current().unwrap().id;
        rt.invalidate();
        settle(&mut rt);
        let offered = rt.find(&format!("notice-action-{id}")).is_some();
        assert_eq!(offered, damaged);
    }
    // Usage data that couldn't be deleted is no setting, and General has nothing on it.
    let mut rt = runtime(connected, (900.0, 790.0));
    rt.state.usage_data_not_deleted();
    let id = rt.state.alerts.current().unwrap().id;
    rt.invalidate();
    settle(&mut rt);
    assert!(says(&rt, "Usage data not deleted"));
    assert!(rt.find(&format!("notice-action-{id}")).is_none());
}

#[test]
fn return_never_presses_the_update_card() {
    for scene in [
        update_available as fn(&mut App),
        update_ready,
        update_download_failed,
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        let before = rt.state.updater.phase.clone();
        rt.state.servers.clear();
        settle(&mut rt);
        key(&mut rt, rune::Key::Enter, false);
        settle(&mut rt);
        assert_eq!(rt.state.updater.phase, before);
    }
}

#[test]
fn a_running_update_download_can_be_stopped() {
    for (scene, key) in [
        (update_downloading as fn(&mut App), "cancel-update"),
        (update_settings_downloading, "settings-cancel-download"),
    ] {
        let mut rt = runtime(scene, (900.0, 790.0));
        settle(&mut rt);
        click(&mut rt, key);
        assert_eq!(rt.state.updater.phase, Phase::Available);
        assert!(rt.find("update-notice").is_none(), "it waits in Settings");
    }
}

#[test]
fn notices_over_settings_take_presses_and_leave_settings_open() {
    fn scene(s: &mut App) {
        settings_at(s, SettingsPage::Chat);
        with_update(s, Phase::Ready);
    }
    let key = "dismiss-update";
    for size in [(900.0, 790.0), (1600.0, 1000.0)] {
        let mut rt = runtime(scene, size);
        settle(&mut rt);
        assert!(
            rt.portal_warnings().is_empty(),
            "{:?}",
            rt.portal_warnings()
        );
        click(&mut rt, key);
        assert!(rt.state.updater.dismissed, "{key}");
        assert!(rt.state.settings_page.is_some(), "{key}");
        assert!(rt.find("update-notice").is_none());
        // With no card left, its layer covers nothing.
        click(&mut rt, "close-settings");
        assert!(rt.state.settings_page.is_none());
    }
}

#[test]
fn a_long_list_of_whats_new_scrolls_inside_the_smallest_window() {
    fn scene(s: &mut App) {
        update_whats_new(s);
        if let Some(release) = &mut s.updater.release {
            release.notes.new = (0..40).map(|n| format!("Improvement {n}")).collect();
        }
    }
    let mut rt = runtime(scene, crate::MIN_SIZE);
    settle(&mut rt);
    let card = rect(&rt, "update-notice");
    assert!(card[1] + card[3] <= crate::MIN_SIZE.1, "{card:?}");
    let list = rect(&rt, "update-notes-scroll");
    assert!(rect(&rt, "update-notes")[3] > list[3], "it scrolls");
}

#[test]
fn the_low_caffeine_notice_closes_or_goes_on_to_add_a_can() {
    let mut rt = runtime(caffeine_low, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("notice-caffeine").is_some());
    click(&mut rt, "notice-caffeine-close");
    assert!(rt.find("notice-caffeine").is_none());

    let mut rt = runtime(caffeine_low, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "notice-caffeine-add");
    assert!(rt.find("notice-caffeine").is_none());
    assert_eq!(rt.state.tab, crate::Tab::Monster);

    // Also from over Settings, which would hide the page.
    let mut rt = runtime(caffeine_low, (900.0, 790.0));
    let settings = crate::Message::OpenSettings(SettingsPage::Audio);
    deliver(&mut rt, settings);
    settle(&mut rt);
    click(&mut rt, "notice-caffeine-add");
    assert_eq!(rt.state.settings_page, None);
    assert_eq!(rt.state.tab, crate::Tab::Monster);
}

#[test]
fn the_notices_about_your_microphone_do_what_their_buttons_say() {
    let mut rt = runtime(microphone_on, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("notice-mic-on").is_some());
    click(&mut rt, "notice-mic-on-close");
    assert!(rt.find("notice-mic-on").is_none());
    assert!(!rt.state.server().muted && rt.state.mic_on_notice);
    // With push-to-talk, or on another server, there is nothing to warn of.
    rt.update(|s, _| {
        microphone_on(s);
        s.transmission.mode = crate::transmission::Mode::PushToTalk;
    });
    settle(&mut rt);
    assert!(rt.find("notice-mic-on").is_none());
    // Nor where the channel doesn't let you talk.
    for silenced in [false, true] {
        rt.update(move |s, _| {
            microphone_on(s);
            s.transmission.mode = crate::transmission::Mode::VoiceActivation;
            s.server_mut().state.silenced = silenced;
        });
        settle(&mut rt);
        assert_eq!(rt.find("notice-mic-on").is_some(), !silenced);
    }
    // Turned off from the notice itself, it goes and the microphone stays as it is.
    rt.update(|s, _| {
        microphone_on(s);
        s.server_mut().state.silenced = false;
    });
    settle(&mut rt);
    click(&mut rt, "notice-mic-on-never");
    assert!(rt.find("notice-mic-on").is_none());
    assert!(!rt.state.server().muted && !rt.state.mic_on_notice);

    let mut rt = runtime(talking_while_muted, (900.0, 790.0));
    settle(&mut rt);
    assert!(rt.find("notice-muted-talk-unmute").is_some());
    click(&mut rt, "notice-muted-talk-close");
    assert!(rt.find("notice-muted-talk").is_none() && rt.state.muted_notice);
    rt.update(|s, _| talking_while_muted(s));
    settle(&mut rt);
    click(&mut rt, "notice-muted-talk-never");
    assert!(rt.find("notice-muted-talk").is_none() && !rt.state.muted_notice);
}
