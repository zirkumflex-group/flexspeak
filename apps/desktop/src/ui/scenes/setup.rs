//! Setup from its account step on, and the permissions a Mac asks for.

use super::account::{
    SCENE_EMAIL, account_sync_choose, code_step, own_identity, passkey_step, scene_me, unnamed,
    use_scene_server,
};
use super::dark;
use crate::permissions::{Kind, Status};
use crate::{App, onboarding};

scenes! {
    setup, devices, permissions_not_asked, permissions_allowed, permissions_denied,
    permissions_mixed, permissions_windows, setup_account, setup_account_code,
    setup_account_passkey, setup_account_username, setup_account_identity, setup_account_signed_in,
    setup_account_choose,
}

pub fn setup(s: &mut App) {
    dark(s);
    s.begin_setup();
    // The steps most people get: signing in, and nothing the system has to be asked for.
    use_scene_server(s);
    s.setup.permissions = false;
    // And the keys somebody new starts with, whatever this computer has saved. None is
    // registered: other previews running beside this one hold the same.
    s.keybinds = Default::default();
    s.keybind_draft = Default::default();
    s.taken_shortcuts.clear();
    s.shortcuts = None;
    s.nickname = "Jan".into();
    s.onboarding = Some(onboarding::Step::Start);
    s.address = "ts.zirkumflex.io".into();
    s.alerts = Default::default();
    s.sync_fields();
}

/// Setup's last step: signing in, or skipping it.
pub fn setup_account(s: &mut App) {
    setup(s);
    s.monster.session_read = true;
    s.monster.gate = Some(crate::monster::Gate::Email);
    s.ui.monster_email.text = SCENE_EMAIL.into();
    s.onboarding = Some(onboarding::Step::Account);
}

pub fn setup_account_code(s: &mut App) {
    setup_account(s);
    s.monster.gate = Some(code_step(false, None));
}

/// After the code, for an account that has a passkey already.
pub fn setup_account_passkey(s: &mut App) {
    setup_account(s);
    s.monster.gate = Some(passkey_step(crate::monster::PasskeyStep::Confirm, true));
}

/// Signed in there with a new account, whose username the nickname can't be.
pub fn setup_account_username(s: &mut App) {
    setup_account_signed_in(s);
    unnamed(s);
    s.monster.gate = Some(crate::monster::Gate::Name { asked: false });
    s.monster.gate_problem = Some("Someone else has that username. Try another.".into());
    s.ui.monster_name.text = "Jan".into();
}

/// The last thing signing in asks there.
pub fn setup_account_identity(s: &mut App) {
    setup_account_signed_in(s);
    s.monster.gate = Some(crate::monster::Gate::Identity(vec![own_identity(false)]));
}

pub fn setup_account_signed_in(s: &mut App) {
    setup_account(s);
    s.monster.gate = None;
    s.monster.session = Some("scene".into());
    s.monster.me = Some(scene_me());
}

/// The account signed in to there has other settings than this computer.
pub fn setup_account_choose(s: &mut App) {
    account_sync_choose(s);
    let (sync, saved) = (std::mem::take(&mut s.settings_sync), s.saved.take());
    setup_account_signed_in(s);
    s.settings_page = None;
    // Setup is saved by the time this step comes up.
    (s.settings_sync, s.saved) = (sync, saved);
}

pub fn devices(s: &mut App) {
    setup(s);
    plugged_in(s);
    s.onboarding = Some(onboarding::Step::Audio);
}

/// The same microphones, headphones and speakers in every picture, with none of them chosen.
pub fn plugged_in(s: &mut App) {
    let device = |id: &str, name: &str| crate::audio::DeviceChoice {
        id: id.into(),
        name: name.into(),
    };
    let inputs = vec![
        device("headset-in", "Microphone (Arctis Nova 7)"),
        device("webcam", "Webcam (HD Pro C920)"),
    ];
    let outputs = vec![
        device("headset", "Headphones (Arctis Nova 7)"),
        device("speakers", "Speakers (Realtek Audio)"),
    ];
    s.devices = crate::audio::Devices {
        input: inputs.first().cloned(),
        output: outputs.first().cloned(),
        inputs,
        outputs,
    };
    (s.input, s.output) = (None, None);
}

/// The setup step with the OS reporting `status` for microphone, screen and system audio.
fn permissions_step(s: &mut App, status: [Status; 3]) {
    setup(s);
    s.setup.permissions = true;
    s.onboarding = Some(onboarding::Step::Permissions);
    s.permissions.status = status;
}

pub fn permissions_not_asked(s: &mut App) {
    permissions_step(s, [Status::NotDetermined; 3]);
}

pub fn permissions_allowed(s: &mut App) {
    permissions_step(s, [Status::Granted; 3]);
}

pub fn permissions_denied(s: &mut App) {
    permissions_step(s, [Status::Denied; 3]);
    s.permissions.messages[Kind::Microphone.index()] = Some(
        "Microphone access is off. Enable it in System Settings → Privacy & Security → Microphone."
            .into(),
    );
}

pub fn permissions_mixed(s: &mut App) {
    permissions_step(s, [Status::Granted, Status::Denied, Status::NotDetermined]);
}

/// What Windows reports: only the microphone has a privacy switch.
pub fn permissions_windows(s: &mut App) {
    permissions_step(
        s,
        [Status::Denied, Status::NotRequired, Status::NotRequired],
    );
}
