//! Setup's pages, with and without a TeamSpeak on the computer, and the servers brought over in
//! Settings: what is in sight in the smallest window, and what is said only where it is news.

use super::super::arrival::*;
use super::*;
use crate::onboarding::Step;
use crate::shortcuts::{Binding, Recorded};
use crate::transmission::Mode;

const WIDE: (f32, f32) = (1180.0, 790.0);

/// Whether the whole of `key` is inside `around`.
fn within(rt: &Runtime<App>, key: &str, around: [f32; 4]) -> bool {
    let [x, y, width, height] = rect(rt, key);
    let [left, top, wide, tall] = around;
    x >= left && y >= top && x + width <= left + wide && y + height <= top + tall
}

const SMALLEST: [f32; 4] = [0.0, 0.0, crate::MIN_SIZE.0, crate::MIN_SIZE.1];

/// The tooltip of the element with this key.
fn hint(rt: &Runtime<App>, key: &str) -> Option<String> {
    let mut elements = rt.elements().into_iter();
    let element = elements.find(|e| e.key.as_deref() == Some(key) && !e.exiting);
    element.unwrap_or_else(|| panic!("no {key}")).help
}

fn labelled(rt: &Runtime<App>, label: &str) -> bool {
    let is = |found: &Option<String>| found.as_deref() == Some(label);
    rt.elements().iter().any(|e| !e.exiting && is(&e.label))
}

#[test]
fn signing_in_fits_setup_in_the_smallest_window_with_the_way_on_in_sight() {
    let ask = "Do you want an account?";
    let yours = "Your Account";
    for (scene, asks, on, says_on) in [
        (setup_account as fn(&mut App), ask, "skip-account", "Skip"),
        (setup_account_code, ask, "skip-account", "Skip"),
        (setup_account_passkey, ask, "skip-account", "Skip"),
        // From here on there is an account, whatever is left out of the rest.
        (setup_account_username, yours, "continue", "Finish Setup"),
        (setup_account_identity, yours, "continue", "Finish Setup"),
        (setup_account_identities, yours, "continue", "Finish Setup"),
        (setup_account_signed_in, yours, "continue", "Finish Setup"),
        (setup_account_choose, yours, "continue", "Finish Setup"),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        assert!(says(&rt, asks) && says(&rt, says_on), "{asks} {on}");
        assert!(!says(&rt, if asks == ask { yours } else { ask }));
        let page = rect(&rt, "setup-scroll");
        assert!(within(&rt, "step-Account", page), "{on}: it has to scroll");
        assert!(within(&rt, on, SMALLEST));
        assert!(labelled(&rt, "Step 3 of 3: Account"));
    }
    let rt = runtime(setup_account, WIDE);
    let later = "You can add an account later in Settings";
    assert_eq!(hint(&rt, "skip-account").as_deref(), Some(later));
}

/// Somebody who has an account signs in first. Back leads out of that, and nothing else does
/// before it is done.
#[test]
fn signing_in_first_is_left_by_going_back_or_by_doing_it() {
    let mut rt = runtime(setup_name, crate::MIN_SIZE);
    rt.state.monster.session_read = true;
    settle(&mut rt);
    click(&mut rt, "setup-sign-in");
    assert_eq!(rt.state.onboarding, Some(Step::Account));
    settle(&mut rt);
    assert!(labelled(&rt, "Step 1 of 3: Account"));
    assert!(rt.find("skip-account").is_none() && rt.find("continue").is_none());
    click(&mut rt, "back");
    assert_eq!(rt.state.onboarding, Some(Step::Start));
    settle(&mut rt);
    assert!(labelled(&rt, "Step 1 of 3: Name and Server"));
    assert!(says(&rt, "Welcome to Flexspeak"));

    let mut rt = runtime(setup_sign_in_reading, crate::MIN_SIZE);
    settle(&mut rt);
    click(&mut rt, "continue");
    assert_eq!(
        rt.state.onboarding,
        Some(Step::Account),
        "the settings are on their way"
    );
    let mut rt = runtime(setup_sign_in_done, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(rt.find("back").is_none(), "it is the first step");
    click(&mut rt, "continue");
    assert_eq!(rt.state.onboarding, Some(Step::Start));
    let rt = runtime(setup_from_account, crate::MIN_SIZE);
    assert!(says(&rt, "Your Name and Servers") && !says(&rt, "Welcome to Flexspeak"));
    assert!(rt.find("server-ts.zirkumflex.io").is_some());
    // Signed in already, or set up before, there is nobody to ask.
    assert!(rt.find("setup-sign-in").is_none());
    assert!(
        runtime(setup_again, WIDE).find("setup-sign-in").is_none(),
        "the account is a step of its own there"
    );
}

#[test]
fn the_servers_there_will_be_are_listed_and_a_new_one_can_be_left_out() {
    let rt = runtime(setup_name, WIDE);
    assert!(rt.find("setup-servers").is_none());
    assert!(says(&rt, "Your server") && !says(&rt, "Your servers"));
    let mut rt = runtime(setup_ts6_done, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "Your servers"));
    assert!(says(&rt, "Friday Squad") && says(&rt, "voice.friday.gg:9988"));
    // Read out, a button says whose it is.
    assert!(labelled(&rt, "Don't add 198.51.100.7:9103"));
    let leave_out = "leave-out-voice.friday.gg:9988";
    let keeps = "Don't add this server";
    assert_eq!(hint(&rt, leave_out).as_deref(), Some(keeps));
    click(&mut rt, leave_out);
    settle(&mut rt);
    assert!(rt.find("bookmark-voice.friday.gg:9988").is_none());
    assert!(rt.find("bookmark-ts.zirkumflex.io").is_some());
    // Run again, those saved already are there to be seen, and stay.
    let rt = runtime(setup_again, WIDE);
    assert!(rt.find("server-voice.friday.gg:9988").is_some());
    assert!(rt.find(leave_out).is_none());
    assert!(rt.find("leave-out-198.51.100.7:9103").is_some());
}

#[test]
fn a_problem_on_the_first_page_is_said_at_its_field() {
    for (scene, field, says_so) in [
        (
            setup_name_missing as fn(&mut App),
            "Your nickname",
            "Enter a nickname.",
        ),
        (setup_address_wrong, "Your server", "can't contain spaces."),
    ] {
        let mut rt = runtime(scene, crate::MIN_SIZE);
        settle(&mut rt);
        assert!(says(&rt, says_so), "{says_so}");
        let [_, problem, ..] = rect(&rt, "setup-error");
        let other = if field == "Your server" {
            "Your nickname"
        } else {
            "Your server"
        };
        let at = |text: &str| {
            let mut elements = rt.elements().into_iter();
            let element = elements.find(|e| e.text.as_deref() == Some(text));
            element.unwrap_or_else(|| panic!("no {text}")).rect[1]
        };
        assert!(at(field) < problem);
        assert!(at(other) > problem || at(other) < at(field), "{other}");
    }
}

#[test]
fn with_twelve_bookmarks_the_page_scrolls_and_continue_stays() {
    let mut rt = runtime(setup_teamspeak_twelve, crate::MIN_SIZE);
    settle(&mut rt);
    let there = rect(&rt, "continue");
    assert!(within(&rt, "continue", SMALLEST));
    scroll_into_view(&mut rt, "setup-scroll", "bookmark-clan-12.example.org");
    assert_eq!(rect(&rt, "continue"), there);
    click(&mut rt, "leave-out-clan-12.example.org");
    assert!(rt.find("bookmark-clan-12.example.org").is_none());
}

#[test]
fn the_audio_step_says_that_teamspeaks_key_couldnt_come_over() {
    let missing = "Your TeamSpeak key can't come over. Choose it here.";
    let mut rt = runtime(setup_ts6_audio, WIDE);
    settle(&mut rt);
    let key = crate::keyboard::in_words(&rt.state.keybind_draft.push_to_talk);
    assert!(says(&rt, missing));
    assert!(says(&rt, &format!("People hear you while you hold {key}.")));
    click(&mut rt, "change-PushToTalk");
    let recording = rt.state.key_capture.as_ref().map(|capture| capture.binding);
    assert_eq!(recording, Some(Binding::PushToTalk));
    deliver(
        &mut rt,
        crate::Message::Recorded(Recorded::Shortcut("F9".into())),
    );
    settle(&mut rt);
    assert!(!says(&rt, missing));
    assert!(says(&rt, "People hear you while you hold F9."));
    // Somebody who doesn't come from there has no other key to miss.
    let mut rt = runtime(devices, WIDE);
    rt.state.transmission.mode = Mode::PushToTalk;
    rt.invalidate();
    settle(&mut rt);
    assert!(rt.find("transmission-ptt-key").is_some() && !says(&rt, missing));
}

#[test]
fn the_first_step_says_how_bringing_teamspeak_over_goes() {
    let rt = runtime(setup_name, crate::MIN_SIZE);
    assert!(rt.find("teamspeak-offer").is_none());
    // Friends and blocked people come from TeamSpeak 3 only.
    let friends = "friends and blocked people come along.";
    let rt = runtime(setup_teamspeak_offer, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak is on this computer") && says(&rt, friends));
    let rt = runtime(setup_ts6_offer, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak 6 is on this computer") && !says(&rt, friends));
    let mut rt = runtime(setup_teamspeak_importing, crate::MIN_SIZE);
    assert!(says(&rt, "Reading TeamSpeak…"));
    rt.state.nickname = "Jan".into();
    click(&mut rt, "continue");
    assert_eq!(rt.state.onboarding, Some(Step::Start), "not yet");
    let rt = runtime(setup_teamspeak_unread, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak 3's settings couldn't be read."));
    assert!(says(&rt, "Try Again") && !says(&rt, "settings are here"));
    let rt = runtime(setup_teamspeak_nothing, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak 6 has nothing to bring over"));
    assert!(rt.find("use-teamspeak").is_none());
    let rt = runtime(setup_ts3_problem, crate::MIN_SIZE);
    assert!(says(&rt, "Your TeamSpeak 3 settings are here"));
    assert!(says(
        &rt,
        "Your friends and blocked people couldn't be read."
    ));
    assert!(says(&rt, "Try Again"));
    let mut rt = runtime(setup_ts3_done, crate::MIN_SIZE);
    assert!(says(
        &rt,
        "Your name, 3 servers, 1 identity, your audio devices, push-to-talk, 2 friends"
    ));
    assert!(rt.find("use-teamspeak").is_none());
    // Devices that aren't connected can't be used here, and aren't said to be.
    rt.state.devices.inputs.clear();
    rt.state.devices.outputs.clear();
    rt.invalidate();
    settle(&mut rt);
    assert!(says(
        &rt,
        "Your name, 3 servers, 1 identity, push-to-talk, 2 friends"
    ));
}

#[test]
fn a_password_that_came_with_an_invitation_can_be_remembered() {
    let rt = runtime(setup, crate::MIN_SIZE);
    assert!(
        rt.find("setup-password").is_none(),
        "a server that has one asks for it"
    );
    let mut rt = runtime(setup_invitation, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(says(&rt, "Server password"));
    assert_eq!(
        rt.find("setup-remember").is_some(),
        crate::secret::AVAILABLE
    );
    if crate::secret::AVAILABLE {
        assert!(!rt.state.setup_remembers());
        click(&mut rt, "setup-remember");
        assert!(rt.state.setup_remembers());
    }
}

#[test]
fn settings_brings_servers_over_where_there_is_a_teamspeak() {
    let rt = runtime(settings_page, WIDE);
    assert!(rt.find("import-servers").is_none());
    let rt = runtime(settings_servers_import, WIDE);
    assert!(rt.find("import-servers").is_some());

    let mut rt = runtime(settings_servers_import, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(says(&rt, "Import 2 Servers") && says(&rt, "2 servers are saved here already."));
    click(&mut rt, "servers-import-pick-0");
    assert!(says(&rt, "Import 1 Server"));
    click(&mut rt, "servers-import-pick-1");
    click(&mut rt, "servers-import-confirm");
    assert!(rt.state.teamspeak.import.is_some(), "none is picked");
    click(&mut rt, "servers-import-cancel");
    assert!(rt.state.teamspeak.import.is_none());

    // However many there are, the buttons stay.
    let mut rt = runtime(settings_servers_import_many, crate::MIN_SIZE);
    settle(&mut rt);
    assert!(within(&rt, "servers-import-confirm", SMALLEST));
}
