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
    let yours = "Your account";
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
        // The row of steps is setup's.
        assert!(labelled(&rt, "Step 6 of 6: Account"));
        assert!(!rt.elements().iter().any(|e| {
            let label = e.label.as_deref().unwrap_or_default();
            label.starts_with("Step") && !label.contains(" of 6")
        }));
    }
    let rt = runtime(setup_account, WIDE);
    let later = "You can add an account later in Settings";
    assert_eq!(hint(&rt, "skip-account").as_deref(), Some(later));
}

#[test]
fn a_bookmark_has_its_name_and_address_and_one_is_first() {
    let mut rt = runtime(setup_ts6_server, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "From TeamSpeak 6 · all of these are added"));
    assert!(says(&rt, "Friday Squad") && says(&rt, "voice.friday.gg:9988"));
    assert!(
        rt.find("first-ts.zirkumflex.io").is_none(),
        "it is the first"
    );
    // Read out, a button says whose it is.
    assert!(labelled(&rt, "Put Friday Squad first"));
    assert!(labelled(&rt, "Don't add 198.51.100.7:9103"));
    let leave_out = "leave-out-voice.friday.gg:9988";
    let keeps = "Don't add this server";
    assert_eq!(hint(&rt, leave_out).as_deref(), Some(keeps));
    click(&mut rt, "first-voice.friday.gg:9988");
    assert_eq!(rt.state.address, "voice.friday.gg:9988");
    assert!(rt.find("first-ts.zirkumflex.io").is_some());
    assert!(
        rt.find(leave_out).is_none(),
        "the one the page is about stays"
    );
    click(&mut rt, "leave-out-ts.zirkumflex.io");
    assert!(rt.find("bookmark-ts.zirkumflex.io").is_none());
    // The names of both programs, each over its own.
    let rt = runtime(setup_teamspeak_servers, WIDE);
    assert!(says(&rt, "From TeamSpeak 6 ·") && says(&rt, "From TeamSpeak 3 ·"));
    // Run again, those saved already aren't offered once more.
    let rt = runtime(setup_again, WIDE);
    assert!(rt.find("bookmark-voice.friday.gg:9988").is_none());
    assert!(says(&rt, "2 more are saved here already."));
    assert!(says(&rt, "From TeamSpeak 6 · this one is added"));
}

#[test]
fn setup_says_how_importing_identities_went_only_where_it_was_asked_for() {
    // On the first step they come with everything else.
    let mut rt = runtime(setup_ts6_server, WIDE);
    settle(&mut rt);
    assert!(rt.find("server-identity-trigger").is_some());
    assert!(rt.find("identities-note").is_none());
    let mut rt = runtime(setup_identity_import, WIDE);
    settle(&mut rt);
    assert!(rt.find("dialog-import-identities").is_some());
    let none = crate::identities::Imported::default();
    deliver(
        &mut rt,
        crate::Message::IdentitiesImported(Ok(none), Vec::new()),
    );
    settle(&mut rt);
    assert!(says(&rt, "TeamSpeak has no identity on this computer."));
}

#[test]
fn with_twelve_bookmarks_the_page_scrolls_and_continue_stays() {
    let mut rt = runtime(setup_teamspeak_twelve, crate::MIN_SIZE);
    settle(&mut rt);
    let there = rect(&rt, "continue");
    assert!(within(&rt, "continue", SMALLEST));
    scroll_into_view(&mut rt, "setup-scroll", "bookmark-clan-12.example.org");
    assert_eq!(rect(&rt, "continue"), there);
    click(&mut rt, "first-clan-12.example.org");
    assert_eq!(rt.state.address, "clan-12.example.org");
}

#[test]
fn the_audio_step_names_only_what_isnt_as_in_teamspeak() {
    let mut rt = runtime(setup_ts6_devices, WIDE);
    settle(&mut rt);
    assert!(rt.find("carried-input").is_none() && rt.find("carried-output").is_none());
    // Its key is the one thing that couldn't come over, so it says which one it has here.
    let key = crate::keyboard::in_words(&rt.state.keybind_draft.push_to_talk);
    assert!(says(&rt, &format!("Its key here is {key}.")));
    click(&mut rt, "change-carried-key");
    let recording = rt.state.key_capture.as_ref().map(|capture| capture.binding);
    assert_eq!(recording, Some(Binding::PushToTalk));
    deliver(
        &mut rt,
        crate::Message::Recorded(Recorded::Shortcut("F9".into())),
    );
    settle(&mut rt);
    assert!(rt.find("carried-talk").is_none());
    assert!(says(&rt, "Hold F9 to talk."), "the key just chosen");

    let mut rt = runtime(setup_teamspeak_devices, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "Microphone (Blue Snowball)") && says(&rt, "Not connected"));
    assert!(rt.find("use-carried-input").is_none());
    let headphones = rt.state.devices.outputs[0].clone();
    assert_ne!(rt.state.output.as_ref(), Some(&headphones));
    click(&mut rt, "use-carried-output");
    assert_eq!(rt.state.output.as_ref(), Some(&headphones));
    assert!(rt.find("carried-output").is_none());
    click(&mut rt, "use-carried-talk");
    assert_eq!(rt.state.transmission.mode, Mode::PushToTalk);
    assert_eq!(rt.state.transmission.ptt_release_ms, 200);
    assert!(says(&rt, "Its key here is "));
}

#[test]
fn the_first_step_says_how_bringing_teamspeak_over_goes() {
    let rt = runtime(setup_name, crate::MIN_SIZE);
    assert!(rt.find("teamspeak-offer").is_none());
    let rt = runtime(setup_teamspeak_offer, crate::MIN_SIZE);
    assert!(says(&rt, "but no passwords or shortcuts."));
    let mut rt = runtime(setup_teamspeak_importing, crate::MIN_SIZE);
    assert!(says(&rt, "Importing…"));
    rt.state.nickname = "Jan".into();
    click(&mut rt, "continue");
    assert_eq!(rt.state.onboarding, Some(Step::Username), "not yet");
    let rt = runtime(setup_teamspeak_unread, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak 3's settings couldn't be read."));
    assert!(says(&rt, "Try Again") && !says(&rt, "carried over"));
    let rt = runtime(setup_ts3_problem, crate::MIN_SIZE);
    assert!(says(&rt, "TeamSpeak 3 settings carried over"));
    assert!(says(
        &rt,
        "Your friends and blocked people couldn't be read."
    ));
    assert!(says(&rt, "Try Again"));
    let rt = runtime(setup_ts3_done, crate::MIN_SIZE);
    assert!(says(&rt, "2 friends added."));
    assert!(rt.find("use-teamspeak").is_none());
    assert!(
        rt.find("carried-name").is_none(),
        "that is the name in the field"
    );
    let mut rt = runtime(setup_ts3_name, crate::MIN_SIZE);
    click(&mut rt, "use-carried-name");
    assert_eq!(rt.state.nickname, "Jan");
}

#[test]
fn setup_asks_for_the_push_to_talk_key_only_beside_the_way_of_talking() {
    let mut rt = runtime(setup_shortcuts, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "Mute microphone") && says(&rt, "Deafen"));
    assert!(!says(&rt, "Push to talk"));
    let mut rt = runtime(settings_shortcuts, WIDE);
    settle(&mut rt);
    assert!(says(&rt, "Push to talk"));
}

#[test]
fn setups_password_can_be_remembered() {
    let mut rt = runtime(setup, crate::MIN_SIZE);
    settle(&mut rt);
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
    let rt = runtime(settings_identities, WIDE);
    let what = "Import servers from TeamSpeak";
    assert_eq!(hint(&rt, "import-servers").as_deref(), Some(what));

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
