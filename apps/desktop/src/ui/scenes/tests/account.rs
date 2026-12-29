//! Signing in, the account's page, linked identities, and settings that follow the account.

use super::chat_panel::element;
use super::*;

#[test]
fn the_monster_page_waits_for_the_sign_in_in_settings() {
    let mut rt = runtime(account_sign_in_passkey, (1100.0, 720.0));
    settle(&mut rt);
    assert!(rt.find("monster-sign-in").is_some());
    // A passkey can't be skipped.
    assert!(rt.find("monster-enter").is_none());
    // Closed halfway, the page leads back to the step it was at.
    rt.state.settings_page = None;
    rt.state.tab = crate::Tab::Monster;
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("monster-add").is_none());
    click(&mut rt, "monster-open-account");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    assert!(rt.find("monster-passkey").is_some());

    let mut rt = runtime(account_sign_in_identity, (1100.0, 720.0));
    settle(&mut rt);
    // Linking the identity is optional: the account opens without it.
    click(&mut rt, "monster-enter");
    settle(&mut rt);
    assert!(rt.find("monster-sign-in").is_none());
    assert!(rt.find("account-sign-out").is_some(), "signed in");
    rt.state.settings_page = None;
    rt.state.tab = crate::Tab::Monster;
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("monster-needs-account").is_none());
    assert!(rt.find("monster-add").is_some());
}

#[test]
fn the_card_about_usage_data_offers_ok_and_the_settings() {
    let mut rt = runtime(data_notice, (1280.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "notice-data-settings");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    assert!(rt.find("notice-data").is_none(), "not over the switches");
    assert!(rt.state.recap.asks() && rt.state.problem_reports.is_none());
    // Switched off there, the card goes on about the other one.
    click(&mut rt, "recap-count");
    settle(&mut rt);
    assert!(!rt.state.recap.asks() && !rt.state.recap.counting());
    deliver(&mut rt, crate::Message::CloseSettings);
    settle(&mut rt);
    assert!(rt.find("notice-data").is_some(), "looking isn't an answer");
    click(&mut rt, "notice-data-ok");
    settle(&mut rt);
    assert!(rt.find("notice-data").is_none());
    assert_eq!(rt.state.problem_reports, Some(true));
    assert!(!rt.state.recap.counting(), "that stays off");

    // Nothing lies over the switches in the smallest window either.
    let mut rt = runtime(data_notice, (760.0, 560.0));
    settle(&mut rt);
    click(&mut rt, "notice-data-settings");
    settle(&mut rt);
    // It opens at them.
    let (page, _) = rt.presented("settings-body-Profile").unwrap();
    for switch in ["recap-count", "problem-reports"] {
        let (at, _) = rt.presented(switch).unwrap();
        assert!(
            at[1] >= page[1] && at[1] + at[3] <= page[1] + page[3],
            "{switch}"
        );
        click(&mut rt, switch);
        settle(&mut rt);
    }
    assert!(!rt.state.recap.asks() && !rt.state.recap.counting());
    assert_eq!(rt.state.problem_reports, Some(false));

    let mut rt = runtime(data_notice, (1280.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "notice-data-ok");
    settle(&mut rt);
    assert!(rt.find("notice-data").is_none());
    assert!(rt.state.recap.counting());
    assert_eq!(rt.state.problem_reports, Some(true));
}

#[test]
fn a_passkey_step_has_a_way_back_and_a_deletion_under_way_has_none() {
    let mut rt = runtime(account_sign_in_passkey_confirm, (1280.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "monster-other-address");
    settle(&mut rt);
    assert_eq!(rt.state.monster.gate, Some(crate::monster::Gate::Email));

    let mut rt = runtime(account_deleting, (1280.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "account-delete-prompt-cancel");
    settle(&mut rt);
    assert!(rt.state.ui.account_delete);
    assert!(element(&rt, "close").disabled);
}

/// The server ended the session: a card says so and leads to the sign-in, ready to type in.
#[test]
fn a_session_the_server_ended_is_told_and_leads_to_signing_in() {
    let mut rt = runtime(account_signed_in, (1180.0, 790.0));
    deliver(&mut rt, crate::Message::CloseSettings);
    deliver(&mut rt, crate::Message::ShowTab(crate::Tab::Home));
    settle(&mut rt);
    let title = "Signed out of your Flexspeak account";
    let over = crate::backend_api::Problem {
        error: crate::backend_api::problem::SIGNED_OUT.into(),
        message: "You're signed out. Sign in again.".into(),
        tries_left: None,
    };
    let answer = crate::monster::Answer::Me(Err(over));
    deliver(&mut rt, crate::Message::MonsterAnswer(answer));
    settle(&mut rt);
    assert!(rt.state.monster.session.is_none() && says(&rt, title));
    // The collection's place says it itself.
    deliver(&mut rt, crate::Message::ShowTab(crate::Tab::Monster));
    settle(&mut rt);
    assert!(!says(&rt, title));
    deliver(&mut rt, crate::Message::ShowTab(crate::Tab::Home));
    settle(&mut rt);
    rt.state.ui.monster_email.replace_text("");
    let id = rt.state.alerts.current().unwrap().id;
    click(&mut rt, &format!("notice-action-{id}"));
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    assert!(!says(&rt, title));
    typed(&mut rt, "sam@example.com");
    assert_eq!(rt.state.ui.monster_email.text, "sam@example.com");

    // Signing out yourself is no news.
    let mut rt = runtime(account_signed_in, (1180.0, 790.0));
    let sign_out = crate::monster::Action::SignOut;
    deliver(&mut rt, crate::Message::Monster(sign_out));
    deliver(&mut rt, crate::Message::CloseSettings);
    deliver(&mut rt, crate::Message::ShowTab(crate::Tab::Home));
    settle(&mut rt);
    assert!(rt.state.monster.session.is_none() && !says(&rt, title));
}

/// With a code that is used up, the button that helps is the bright one, and the old code can't
/// be sent again.
#[test]
fn a_code_that_has_run_out_leaves_only_a_new_one() {
    let mut rt = runtime(account_sign_in_code_expired, (1100.0, 720.0));
    settle(&mut rt);
    assert!(element(&rt, "monster-check-code").disabled);
    click(&mut rt, "monster-send-again");
    settle(&mut rt);
    assert_eq!(rt.state.ui.monster_login_code.text, "");
    let sent = &rt.state.monster.sent;
    assert_eq!(
        sent[..],
        [crate::monster::Effect::LoginStart(SCENE_EMAIL.into())]
    );
}

#[test]
fn usage_data_is_deleted_only_when_confirmed() {
    let mut rt = runtime(account_signed_in, (1280.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "recap-delete");
    settle(&mut rt);
    click(&mut rt, "recap-delete-prompt-cancel");
    settle(&mut rt);
    assert!(rt.state.recap.counting() && !rt.state.recap.erasing());
    click(&mut rt, "recap-delete");
    settle(&mut rt);
    click(&mut rt, "recap-delete-prompt-confirm");
    settle(&mut rt);
    assert!(rt.find("recap-delete-prompt-confirm").is_none());
    assert!(!rt.state.recap.counting() && rt.state.recap.erasing());
    assert!(!rt.state.recap.asks(), "the card stays away");
}

#[test]
fn without_a_server_the_page_needs_no_account() {
    let mut rt = runtime(monster_board, (1100.0, 900.0));
    settle(&mut rt);
    assert!(rt.find("monster-sign-in").is_none());
    assert!(rt.find("monster-account").is_none());
    click(&mut rt, "monster-tab-leaderboard");
    settle(&mut rt);
    assert!(rt.find("monster-leaderboard-local").is_some());
    assert!(
        rt.state.monster.sent.is_empty(),
        "nothing asked of a server"
    );
}

/// An identity a saved server connects with can't be removed from under it.
#[test]
fn only_an_unused_identity_is_removed_and_on_the_second_press() {
    let mut rt = runtime(settings_identities, (1280.0, 1000.0));
    settle(&mut rt);
    let remove = |id: &str| format!("remove-identity-{}", id.repeat(40));
    click(&mut rt, &remove("a"));
    assert_eq!(rt.state.identities.removing, None);
    click(&mut rt, &remove("b"));
    let asked = rt.state.identities.removing.as_ref();
    assert_eq!(asked.map(|(id, _)| id.clone()), Some("b".repeat(40)));
}

#[test]
fn the_identity_is_linked_through_the_server() {
    use crate::monster::{Answer, Effect, api};
    let mut rt = runtime(account_sign_in_identity, (1100.0, 900.0));
    settle(&mut rt);
    click(&mut rt, "monster-link-identity-0");
    settle(&mut rt);
    assert_eq!(rt.state.monster.sent, [Effect::Link(SCENE_UID.into())]);
    assert!(
        rt.find("monster-linked-0").is_none(),
        "not until it answers"
    );
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Linked(
            SCENE_UID.into(),
            Ok(api::Me {
                id: 1,
                name: "Sam".into(),
                needs_name: false,
                email: SCENE_EMAIL.into(),
                hidden: false,
                imported: true,
                identities: vec![api::LinkedIdentity {
                    uid: SCENE_UID.into(),
                    source: "Flexspeak".into(),
                    linked_at: 1,
                }],
            }),
        )),
    );
    settle(&mut rt);
    // It was the only one, so that was the last of signing in.
    assert_eq!(rt.state.monster.gate, None);
    assert!(rt.find("monster-sign-in").is_none());
    assert!(rt.find("account-sign-out").is_some());
}

#[test]
fn a_code_is_sent_only_to_something_shaped_like_an_address() {
    use crate::monster::{Answer, Effect, Gate};
    let mut rt = runtime(account_sign_in_email, (1100.0, 720.0));
    settle(&mut rt);
    click(&mut rt, "monster-send-code");
    settle(&mut rt);
    assert_eq!(
        rt.state.monster.sent,
        [Effect::LoginStart(SCENE_EMAIL.into())]
    );
    assert_eq!(rt.state.monster.gate, Some(Gate::Email), "until it answers");
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::LoginStarted(SCENE_EMAIL.into(), Ok(()))),
    );
    settle(&mut rt);
    assert_eq!(rt.state.monster.gate, Some(code_step(false, None)));

    let mut rt = runtime(
        |s| {
            account_sign_in_email(s);
            s.ui.monster_email.text = "sam".into();
        },
        (1100.0, 720.0),
    );
    settle(&mut rt);
    click(&mut rt, "monster-send-code");
    settle(&mut rt);
    assert_eq!(rt.state.monster.gate, Some(Gate::Email));
    assert!(rt.state.monster.sent.is_empty());
}

#[test]
fn a_wrong_code_shows_the_tries_the_server_counts() {
    use crate::monster::{Answer, Effect, api};
    let mut rt = runtime(account_sign_in_code, (1100.0, 720.0));
    settle(&mut rt);
    click(&mut rt, "monster-check-code");
    settle(&mut rt);
    assert_eq!(
        rt.state.monster.sent,
        [Effect::LoginFinish {
            email: SCENE_EMAIL.into(),
            code: "482913".into()
        }]
    );
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::LoginFinished(Err(api::Problem {
            error: api::problem::WRONG_CODE.into(),
            message: "That code doesn't match.".into(),
            tries_left: Some(2),
        }))),
    );
    settle(&mut rt);
    assert_eq!(rt.state.monster.gate, Some(code_step(true, Some(2))));
    assert!(rt.find("monster-wrong-code").is_some());
    // Typing again clears it.
    deliver(&mut rt, crate::Message::MonsterSignInTyped);
    settle(&mut rt);
    assert!(rt.find("monster-wrong-code").is_none());
}

#[test]
fn the_passkey_opens_in_the_browser_and_cancel_stops_waiting() {
    use crate::monster::Effect;
    let mut rt = runtime(account_sign_in_passkey, (1100.0, 720.0));
    settle(&mut rt);
    click(&mut rt, "monster-passkey");
    settle(&mut rt);
    assert_eq!(
        rt.state.monster.sent[0],
        Effect::Browse(format!("{SCENE_SERVER}/passkey#ticket=scene-ticket"))
    );
    assert!(matches!(rt.state.monster.sent[1], Effect::Poll { .. }));
    assert!(rt.find("monster-passkey-browser").is_some());
    click(&mut rt, "monster-passkey-cancel");
    settle(&mut rt);
    assert_eq!(
        rt.state.monster.gate,
        Some(passkey_step(crate::monster::PasskeyStep::Create, false))
    );
}

#[test]
fn a_username_is_picked_from_the_leaderboard_or_the_account() {
    use crate::monster::{Answer, Effect, Gate, api};
    let mut rt = runtime(monster_leaderboard_unnamed, (1100.0, 900.0));
    rt.state.nickname = "Robin".into();
    settle(&mut rt);
    click(&mut rt, "monster-choose-name");
    settle(&mut rt);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Profile));
    assert_eq!(rt.state.monster.gate, Some(Gate::Name { asked: true }));
    assert_eq!(
        rt.state.ui.monster_name.text, "Robin",
        "the nickname, to start"
    );
    rt.state.monster.sent.clear();
    click(&mut rt, "monster-save-name");
    assert_eq!(rt.state.monster.sent, [Effect::Name("Robin".into())]);
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Named(Ok(api::Me {
            name: "Robin".into(),
            ..scene_me()
        }))),
    );
    settle(&mut rt);
    assert_eq!(rt.state.monster.gate, None);
    // From then on it starts with the username there is.
    rt.state.nickname = "Other".into();
    click(&mut rt, "account-username");
    settle(&mut rt);
    assert_eq!(rt.state.ui.monster_name.text, "Robin");
    click(&mut rt, "monster-keep-name");
    assert_eq!(rt.state.monster.gate, None);
}

#[test]
fn sign_out_returns_to_the_first_step() {
    use crate::monster::{Effect, Gate};
    let mut rt = runtime(account_signed_in, (1100.0, 900.0));
    settle(&mut rt);
    rt.state.monster.sent.clear();
    click(&mut rt, "account-sign-out");
    settle(&mut rt);
    assert_eq!(
        rt.state.monster.sent,
        [Effect::Keep(None), Effect::SignOut("scene".into())]
    );
    assert_eq!(rt.state.monster.gate, Some(Gate::Email));
    assert!(rt.find("monster-sign-in").is_some());
    assert!(rt.state.monster.cans.is_empty());
}

#[test]
fn choosing_the_accounts_settings_applies_them_and_sends_nothing_back() {
    let root = std::env::temp_dir().join(format!("flexspeak-settings-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let path = root.join("settings.json");
    let mut rt = runtime(settings_sync_choose, (1100.0, 900.0));
    settle(&mut rt);
    rt.state.settings_path = Some(path.clone());
    assert!(rt.find("settings-sync-computer").is_some());
    click(&mut rt, "settings-sync-account");
    settle(&mut rt);
    assert_eq!(rt.state.nickname, "Sam");
    assert!(rt.find("settings-sync-choice").is_none());
    let saved = crate::settings::load(&path).unwrap().unwrap();
    assert_eq!(saved.nickname, "Sam");
    assert_eq!(saved.settings_sync_version, 6);
    // The next ticks see the change it made, and send none of it back.
    for _ in 0..4 {
        deliver(&mut rt, crate::Message::UsageTick);
    }
    assert!(
        rt.state.settings_sync_sent.is_empty(),
        "{:?}",
        rt.state.settings_sync_sent
    );
    // A check that finds the version it remembers changes nothing.
    let current = rt.state.saved.clone().unwrap();
    let generation = rt.state.settings_sync.generation();
    deliver(
        &mut rt,
        crate::Message::SettingsSyncAnswer(crate::settings_sync::Answer::Fetched(
            generation,
            Ok(Some(settings_sync_copy(6, &current))),
        )),
    );
    assert_eq!(rt.state.saved.as_ref(), Some(&current));
    assert!(rt.state.settings_sync_sent.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

/// Nothing syncs until it is answered, so it is asked wherever you are.
#[test]
fn a_card_asks_which_settings_to_keep_until_it_is_answered() {
    use crate::settings_sync::Effect;
    let mut rt = runtime(settings_sync_notice, crate::MIN_SIZE);
    let root = temp_settings(&mut rt, "sync-notice");
    settle(&mut rt);
    assert!(says(&rt, "Your account has 4 servers, this computer 3."));
    deliver(
        &mut rt,
        crate::Message::OpenSettings(SettingsPage::Shortcuts),
    );
    settle(&mut rt);
    assert!(rt.find("notice-sync").is_some());
    // Profile asks it itself.
    deliver(&mut rt, crate::Message::OpenSettings(SettingsPage::Profile));
    settle(&mut rt);
    assert!(rt.find("notice-sync").is_none());
    assert!(rt.find("settings-sync-choice").is_some());
    deliver(&mut rt, crate::Message::CloseSettings);
    settle(&mut rt);
    click(&mut rt, "settings-sync-computer");
    settle(&mut rt);
    assert!(rt.find("notice-sync").is_none());
    assert_eq!(rt.state.nickname, "Jan");
    let sent = rt.state.settings_sync_sent.as_slice();
    assert!(matches!(sent, [Effect::Save { base: 6, .. }]), "{sent:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// Together they would hide most of a small window.
#[test]
fn the_card_about_your_settings_waits_until_the_one_about_usage_data_is_answered() {
    let mut rt = runtime(settings_sync_notice_data, crate::MIN_SIZE);
    let root = temp_settings(&mut rt, "sync-notice-data");
    settle(&mut rt);
    assert!(rt.find("notice-sync").is_none());
    click(&mut rt, "notice-data-ok");
    settle(&mut rt);
    assert!(rt.find("notice-data").is_none());
    click(&mut rt, "settings-sync-account");
    settle(&mut rt);
    assert_eq!(rt.state.nickname, "Sam");
    assert!(rt.find("notice-sync").is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn setup_asks_which_settings_to_keep_on_the_account_step() {
    for size in [crate::MIN_SIZE, (900.0, 790.0)] {
        let mut rt = runtime(setup_account_choose, size);
        let root = temp_settings(&mut rt, "sync-setup");
        settle(&mut rt);
        assert!(rt.find("notice-sync").is_none());
        assert!(rt.find("setup-signed-in").is_some());
        click(&mut rt, "settings-sync-account");
        settle(&mut rt);
        assert_eq!(rt.state.nickname, "Sam");
        assert!(rt.find("settings-sync-choice").is_none());
        assert_eq!(rt.state.onboarding, Some(onboarding::Step::Account));
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn your_channel_hearing_of_new_cards_is_a_switch_for_accounts() {
    let mut rt = runtime(settings_extras_new, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(rt.find("extras-announce").is_none(), "no account");
    // Not among the caffeine options, where nobody looks for it.
    let mut rt = runtime(monster_caffeine_options_signed_in, (1100.0, 1500.0));
    settle(&mut rt);
    assert!(!says(&rt, "Tell my channel"));
    let mut rt = runtime(settings_extras, (1100.0, 1500.0));
    let root = temp_settings(&mut rt, "announce-switch");
    settle(&mut rt);
    assert!(says(&rt, "Works once you link an identity"));
    click(&mut rt, "extras-announce");
    settle(&mut rt);
    assert!(!rt.state.announce_cards);
    assert!(!rt.state.saved.as_ref().unwrap().announce_cards);
    click(&mut rt, "extras-announce");
    settle(&mut rt);
    assert!(rt.state.announce_cards);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_linked_identity_is_unlinked_from_its_row() {
    use crate::monster::Effect;
    let mut rt = runtime(account_identities, (1100.0, 900.0));
    settle(&mut rt);
    click(&mut rt, "monster-unlink-identity-0");
    assert_eq!(rt.state.monster.sent, [Effect::Unlink(SCENE_UID.into())]);
    assert!(says(&rt, "Unlinking…"));
    assert!(!says(&rt, "Linking…"), "the others only wait");
    // One at a time.
    click(&mut rt, "monster-link-identity-1");
    assert_eq!(rt.state.monster.sent.len(), 1);
    let answer = crate::monster::Answer::Linked(SCENE_UID.into(), Ok(scene_me()));
    deliver(&mut rt, crate::Message::MonsterAnswer(answer));
    settle(&mut rt);
    assert!(rt.find("monster-link-identity-0").is_some());
}

/// A row says what it is about, and its button only what pressing it does.
#[test]
fn the_account_page_says_each_thing_once() {
    let mut rt = runtime(account_signed_in, (1100.0, 1500.0));
    settle(&mut rt);
    let shown: Vec<_> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for once in [
        "Username",
        "Linked identities",
        "Delete account",
        "What is sent",
        "Delete usage data",
    ] {
        let said = |text: &&String| text.to_lowercase().contains(&once.to_lowercase());
        assert_eq!(shown.iter().filter(said).count(), 1, "{once}");
    }
    // Read out on its own, a button says all of it.
    for (button, label) in [
        ("account-username", "Change your username"),
        ("account-identities", "Change your linked identities"),
        ("account-delete", "Delete your account"),
        ("recap-delete", "Delete your usage data"),
    ] {
        let elements = rt.elements();
        let is_it = |e: &&rune::ElementInfo| e.key.as_deref() == Some(button);
        let found = elements.iter().find(is_it).and_then(|e| e.label.as_deref());
        assert_eq!(found, Some(label));
    }
}

/// Each step of signing in is ready to type into as it comes up, in Settings and in setup.
#[test]
fn a_sign_in_step_has_the_cursor_in_its_field() {
    let send_code = |rt: &mut Runtime<App>| {
        let to = "sam@example.com".to_owned();
        let press = crate::monster::Action::SendCode(to.clone());
        let _ = rt.state.update(crate::Message::Monster(press));
        let sent = crate::monster::Answer::LoginStarted(to, Ok(()));
        let _ = rt.state.update(crate::Message::MonsterAnswer(sent));
        rt.invalidate();
        settle(rt);
    };
    let mut rt = runtime(account_sign_in_email, (1180.0, 790.0));
    rt.state.ui.monster_email.replace_text("");
    rt.state.ui.monster_login_code.replace_text("");
    let _ = rt.state.update(crate::Message::CloseSettings);
    rt.invalidate();
    settle(&mut rt);
    // Opened like any other page, it leaves the cursor in the search.
    let account = crate::SettingsPage::Profile;
    let _ = rt.state.update(crate::Message::OpenSettings(account));
    rt.invalidate();
    settle(&mut rt);
    assert!(!rt.state.ui.monster_email.focused);
    let _ = rt.state.update(crate::Message::CloseSettings);
    rt.invalidate();
    settle(&mut rt);
    let _ = rt.state.update(crate::Message::OpenSignIn);
    rt.invalidate();
    settle(&mut rt);
    typed(&mut rt, "sam@example.com");
    assert_eq!(rt.state.ui.monster_email.text, "sam@example.com");
    send_code(&mut rt);
    typed(&mut rt, "123456");
    assert_eq!(rt.state.ui.monster_login_code.text, "123456");
    assert_eq!(rt.state.ui.settings_search.text, "");

    let mut rt = runtime(setup_account, (1180.0, 790.0));
    rt.state.ui.monster_login_code.replace_text("");
    send_code(&mut rt);
    typed(&mut rt, "123456");
    assert_eq!(rt.state.ui.monster_login_code.text, "123456");
}
