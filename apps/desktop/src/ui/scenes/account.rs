//! Signed in to the backend, and on the way there: the leaderboard, the sign-in's steps, what the
//! account asks, and settings sync.

use std::time::{Duration, Instant};

use super::cans::{sample_cans, stocked};
use super::saved;
use crate::{App, SettingsPage, Tab, settings};

scenes! {
    account_sync_syncing, account_sync_up_to_date, account_sync_choose, account_sync_offline,
    account_sync_notice, account_sync_notice_data, monster_flavours_unreachable,
    monster_flavour_failed, monster_leaderboard_failed, monster_leaderboard,
    monster_leaderboard_total, monster_leaderboard_collection, monster_leaderboard_past,
    monster_leaderboard_begun, monster_leaderboard_hidden, monster_leaderboard_local,
    monster_points,
    monster_person_loading, monster_person, monster_signed_in, monster_signed_out,
    account_signed_in, account_erasing, account_delete, account_delete_failed, account_deleting,
    account_delete_usage_data, data_notice, data_notice_usage, data_notice_reports,
    account_session_ended, monster_loading, monster_unreachable, monster_import_failed,
    monster_adding, account_sign_in_email, account_sign_in_code, account_sign_in_code_wrong,
    account_sign_in_code_expired, account_sign_in_passkey, account_sign_in_passkey_confirm,
    account_sign_in_passkey_waiting, account_sign_in_passkey_existing, account_sign_in_naming,
    account_sign_in_username, account_sign_in_username_taken, account_username, account_unnamed,
    monster_leaderboard_unnamed, account_sign_in_identity, account_sign_in_identity_linked,
}

/// Signed in to the collection server on Settings' Profile page, settings sync's first check
/// out. The steps run on their own, so no request goes anywhere and nothing is saved.
fn settings_sync_started(s: &mut App, seen: i64) -> crate::settings_sync::SettingsSync {
    signed_in(s);
    s.open_settings(SettingsPage::Profile);
    let mut sync = crate::settings_sync::SettingsSync::new(seen);
    let _ = sync.signed_in(Instant::now(), settings_sync_context(s));
    sync
}

fn settings_sync_context(s: &App) -> crate::settings_sync::Context<'_> {
    crate::settings_sync::Context {
        signed_in: true,
        onboarding: false,
        local: s.saved.as_ref(),
    }
}

/// The account's copy at `version`, holding what travels from `settings`.
pub fn settings_sync_copy(
    version: i64,
    settings: &settings::Settings,
) -> crate::backend_api::SyncedSettings {
    crate::backend_api::SyncedSettings {
        version,
        updated_at: 1_700_000_000,
        data: serde_json::to_value(settings::Synced::from_settings(settings)).unwrap_or_default(),
    }
}

/// The server's answer to the first check, as if it came at `at`.
fn settings_sync_answer(
    s: &mut App,
    mut sync: crate::settings_sync::SettingsSync,
    at: Instant,
    result: Result<Option<crate::backend_api::SyncedSettings>, crate::backend_api::Problem>,
) {
    let answer = crate::settings_sync::Answer::Fetched(sync.generation(), result);
    let _ = sync.answer(at, answer, settings_sync_context(s));
    s.settings_sync = sync;
}

pub fn account_sync_syncing(s: &mut App) {
    s.settings_sync = settings_sync_started(s, 3);
}

/// The account's copy is the one this computer last saw, checked two minutes ago.
pub fn account_sync_up_to_date(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let copy = s.saved.as_ref().map(|saved| settings_sync_copy(3, saved));
    let now = Instant::now();
    let at = now.checked_sub(Duration::from_secs(125)).unwrap_or(now);
    settings_sync_answer(s, sync, at, Ok(copy));
}

/// First contact, and the account keeps other settings: nothing changes until a choice.
pub fn account_sync_choose(s: &mut App) {
    let sync = settings_sync_started(s, 0);
    let servers = [
        "voice.friday.gg",
        "ts.example.com",
        "raid.example.org",
        "night.example.net",
    ];
    let theirs = settings::Settings {
        nickname: "Sam".into(),
        servers: servers.map(settings::Server::new).into(),
        ..settings::Settings::default()
    };
    settings_sync_answer(
        s,
        sync,
        Instant::now(),
        Ok(Some(settings_sync_copy(6, &theirs))),
    );
}

/// The same question anywhere but on the Account page and in setup: on a card.
pub fn account_sync_notice(s: &mut App) {
    account_sync_choose(s);
    s.settings_page = None;
    s.tab = Tab::Home;
}

/// With the card about usage data above it, as after signing in on a new computer.
pub fn account_sync_notice_data(s: &mut App) {
    account_sync_notice(s);
    s.recap = crate::recap::Recap::in_memory();
    s.problem_reports = None;
}

pub fn account_sync_offline(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let problem = crate::backend_api::Problem {
        error: crate::backend_api::OFFLINE.into(),
        message: "Can't reach the Flexspeak server.".into(),
        tries_left: None,
    };
    settings_sync_answer(s, sync, Instant::now(), Err(problem));
}

/// The collection server the online scenes use. Nothing contacts it: scenes only draw.
pub const SCENE_SERVER: &str = "https://collection.example.com";

/// The scene server, standing in for the one built into the app.
pub fn use_scene_server(s: &mut App) {
    s.monster.server = Some(SCENE_SERVER.into());
}

/// Signed in to the collection server as Sam, with the collection the other scenes show.
pub fn signed_in(s: &mut App) {
    stocked(s);
    use_scene_server(s);
    s.monster.session = Some("scene".into());
    s.monster.session_read = true;
    s.monster.me = Some(scene_me());
}

/// Sam's account, as the server describes it.
pub fn scene_me() -> crate::monster::api::Me {
    crate::monster::api::Me {
        id: 1,
        name: "Sam".into(),
        needs_name: false,
        email: SCENE_EMAIL.into(),
        hidden: false,
        imported: true,
        identities: Vec::new(),
    }
}

pub fn monster_signed_in(s: &mut App) {
    signed_in(s);
}

/// Just opened with a kept session: the collection is on its way.
pub fn monster_loading(s: &mut App) {
    signed_in(s);
    s.monster.cans.clear();
    s.monster.loading = true;
}

/// The same, but the collection couldn't be fetched.
pub fn monster_unreachable(s: &mut App) {
    monster_loading(s);
    s.monster.loading = false;
    s.monster.notice = Some(crate::monster::Notice::NotLoaded(OFFLINE.into()));
}

const OFFLINE: &str = "Can't reach the Flexspeak server. Check your connection.";

/// The same on the Flavours tab, whose count is unknown.
pub fn monster_flavours_unreachable(s: &mut App) {
    monster_unreachable(s);
    s.monster.section = crate::monster::Section::Flavours;
}

/// A can added from its flavour's page that the server didn't take.
pub fn monster_flavour_failed(s: &mut App) {
    signed_in(s);
    let (gold, _) = crate::monster::flavour_by_id("ultra-gold").unwrap();
    s.monster.section = crate::monster::Section::Flavour(gold);
    s.monster.notice = Some(crate::monster::Notice::Failed(OFFLINE.into()));
}

/// The leaderboard, but it couldn't be fetched.
pub fn monster_leaderboard_failed(s: &mut App) {
    signed_in(s);
    s.monster.section = crate::monster::Section::Leaderboard;
    s.monster.people_problem = Some(OFFLINE.into());
}

/// The cans kept on this computer couldn't be sent yet, which is the longest that can go wrong
/// beside Add a Can.
pub fn monster_import_failed(s: &mut App) {
    signed_in(s);
    s.monster.notice = Some(crate::monster::Notice::Failed(
        "Your cans from this computer aren't in your account yet. Can't reach the Flexspeak \
         server. Check your connection."
            .into(),
    ));
}

/// A can on its way to the server, before its card comes back.
pub fn monster_adding(s: &mut App) {
    signed_in(s);
    s.monster.adding = true;
}

/// The scene people's cans, by their user id: Robin is 2, Kai 3, and so on.
pub fn scene_cans(user: i64) -> Vec<crate::monster::Can> {
    let busy = [3, 2, 1, 2, 0];
    let n = (user - 2) as u32;
    sample_cans(11 + n * 37, busy[n as usize % busy.len()])
}

/// Someone on the leaderboard, counted from these cans as the server does.
pub fn on_the_leaderboard(
    user: i64,
    name: &str,
    cans: &[crate::monster::Can],
) -> crate::monster::Person {
    use crate::monster::{api, points, standing};
    let rolled: Vec<api::Can> = cans
        .iter()
        .map(|can| api::Can {
            id: can.id,
            flavour: can.flavour.clone(),
            at: can.at,
            rarity: can.rarity,
            seed: can.seed,
            legacy: false,
        })
        .collect();
    crate::monster::Person {
        user,
        name: name.into(),
        you: user == 1,
        standing: standing(cans),
        months: points::months(&rolled),
    }
}

/// You and five others, ranked by the server; their standings counted from their cans.
fn with_people(s: &mut App) {
    signed_in(s);
    let mut people = vec![on_the_leaderboard(1, "Sam", &s.monster.cans)];
    for (n, name) in ["Robin", "Kai", "Noor", "Alex", "Mika"]
        .into_iter()
        .enumerate()
    {
        let user = n as i64 + 2;
        people.push(on_the_leaderboard(user, name, &scene_cans(user)));
    }
    s.monster.people = people;
}

pub fn monster_leaderboard(s: &mut App) {
    with_people(s);
    s.monster.section = crate::monster::Section::Leaderboard;
}

pub fn monster_leaderboard_total(s: &mut App) {
    monster_leaderboard(s);
    s.monster.ranking = crate::monster::Ranking::Total;
}

pub fn monster_leaderboard_collection(s: &mut App) {
    monster_leaderboard(s);
    s.monster.ranking = crate::monster::Ranking::Collection;
}

/// A month that is over, with the pointer on a day of its race.
pub fn monster_leaderboard_past(s: &mut App) {
    monster_leaderboard(s);
    s.ui.monster.month = "2026-10".parse().ok();
    s.ui.monster.race_day = Some(17);
}

/// The month has just begun: one had a can, and the steps beside theirs are still open.
pub fn monster_leaderboard_begun(s: &mut App) {
    monster_leaderboard(s);
    let now = crate::monster::Month::of(crate::clock::timestamp());
    for person in s.monster.people.iter_mut().filter(|one| one.user != 2) {
        person.months.retain(|month| month.month != now);
    }
}

/// A can just added, whose points took you past somebody.
pub fn monster_points(s: &mut App) {
    with_people(s);
    // Without today's Legendary you were behind Robin.
    let robin = &mut s.monster.people[1];
    if let Some(month) = robin.months.last_mut() {
        month.cans.0[4] += 1;
    }
    s.monster.notice = Some(crate::monster::Notice::Added(
        crate::monster::Rarity::Legendary,
    ));
}

pub fn monster_leaderboard_hidden(s: &mut App) {
    monster_leaderboard(s);
    s.monster.hidden = true;
}

/// Without a collection server, the tab says where to set one.
pub fn monster_leaderboard_local(s: &mut App) {
    stocked(s);
    s.monster.section = crate::monster::Section::Leaderboard;
}

/// Kai's board, opened from the leaderboard, while it's on its way.
pub fn monster_person_loading(s: &mut App) {
    with_people(s);
    s.monster.section = crate::monster::Section::Person(3);
    s.monster.visit = Some(crate::monster::Visit {
        user: 3,
        name: "Kai".into(),
        cans: None,
        problem: None,
    });
}

pub fn monster_person(s: &mut App) {
    monster_person_loading(s);
    if let Some(visit) = &mut s.monster.visit {
        visit.cans = Some(scene_cans(3));
    }
}

/// The address the sign-in scenes type in.
pub const SCENE_EMAIL: &str = "sam@example.com";

/// A TeamSpeak identity uid of the usual shape, for the sign-in scenes.
pub const SCENE_UID: &str = "Zk3vQ0pT8mYw1LhNf6RdXc2Ae9s=";

/// Signing in to the scene server, at this step.
fn gated(s: &mut App, gate: crate::monster::Gate) {
    stocked(s);
    use_scene_server(s);
    s.monster.session_read = true;
    s.monster.cans.clear();
    s.monster.gate = Some(gate);
    s.recap = crate::recap::Recap::in_memory();
    s.recap.answer(true);
    s.problem_reports = Some(true);
    s.open_settings(SettingsPage::Profile);
}

/// The Monster page while signed out points to the account.
pub fn monster_signed_out(s: &mut App) {
    gated(s, crate::monster::Gate::Email);
    s.settings_page = None;
}

/// Settings > Profile, signed in, with usage data counted and both kinds sent.
pub fn account_signed_in(s: &mut App) {
    let sync = settings_sync_started(s, 3);
    let copy = s.saved.as_ref().map(|saved| settings_sync_copy(3, saved));
    settings_sync_answer(s, sync, Instant::now(), Ok(copy));
    s.recap = crate::recap::Recap::in_memory();
    s.recap.account(1);
    s.recap.answer(true);
    s.problem_reports = Some(true);
    s.identities.kept = vec![crate::identities::Kept {
        name: "Default".into(),
        uid: "q0Fz7mGQyV1oBk2sW8xTnLrHd4E=".into(),
        level: 29,
        id: "a".repeat(40),
    }];
}

/// Both turned off, and the usage data deleted while the server couldn't be reached.
pub fn account_erasing(s: &mut App) {
    account_signed_in(s);
    s.recap.delete();
    s.problem_reports = Some(false);
}

pub fn account_delete(s: &mut App) {
    account_signed_in(s);
    s.ui.account_delete = true;
}

/// The request is out, and can't be called off.
pub fn account_deleting(s: &mut App) {
    account_delete(s);
    s.monster.deleting = true;
}

pub fn account_delete_failed(s: &mut App) {
    account_delete(s);
    s.monster.account_problem =
        Some("Can't reach the Flexspeak server. Check your connection.".into());
}

pub fn account_delete_usage_data(s: &mut App) {
    account_signed_in(s);
    s.ui.recap_delete = true;
}

/// The first launch with usage data and problem reports: nothing starts before the OK.
pub fn data_notice(s: &mut App) {
    saved(s);
    use_scene_server(s);
    s.recap = crate::recap::Recap::in_memory();
    s.problem_reports = None;
}

/// Another account signed in here, which says OK for itself.
pub fn data_notice_usage(s: &mut App) {
    data_notice(s);
    s.problem_reports = Some(true);
}

/// A computer where the usage data can't be kept is only told about the reports.
pub fn data_notice_reports(s: &mut App) {
    data_notice(s);
    s.recap = crate::recap::Recap::default();
}

/// The server ended the session while another page is open.
pub fn account_session_ended(s: &mut App) {
    account_signed_in(s);
    s.settings_page = None;
    s.tab = Tab::Home;
    let effects = s.monster.session_ended();
    debug_assert!(!effects.is_empty());
    s.tell_signed_out();
}

pub fn account_sign_in_email(s: &mut App) {
    gated(s, crate::monster::Gate::Email);
    s.ui.monster_email.text = SCENE_EMAIL.into();
}

pub fn code_step(wrong: bool, tries_left: Option<u32>) -> crate::monster::Gate {
    crate::monster::Gate::Code {
        email: SCENE_EMAIL.into(),
        wrong,
        tries_left,
        resent: false,
        spent: tries_left == Some(0),
    }
}

pub fn account_sign_in_code(s: &mut App) {
    gated(s, code_step(false, None));
    s.ui.monster_login_code.text = "482913".into();
}

/// The server's answer to a wrong code says how many tries it has left.
pub fn account_sign_in_code_wrong(s: &mut App) {
    gated(s, code_step(true, Some(4)));
    s.ui.monster_login_code.text = "482913".into();
}

/// A code that has run out, in the server's words.
pub fn account_sign_in_code_expired(s: &mut App) {
    gated(s, code_step(false, None));
    if let Some(crate::monster::Gate::Code { spent, .. }) = &mut s.monster.gate {
        *spent = true;
    }
    s.ui.monster_login_code.text = "482913".into();
    s.monster.gate_problem = Some("That code has run out. Send a new one.".into());
}

pub fn passkey_step(step: crate::monster::PasskeyStep, waiting: bool) -> crate::monster::Gate {
    crate::monster::Gate::Passkey {
        ticket: "scene-ticket".into(),
        step,
        waiting,
    }
}

pub fn account_sign_in_passkey(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Create, false));
}

/// The passkey page is open in the browser, and the app asks the server until it's done.
pub fn account_sign_in_passkey_waiting(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Create, true));
}

/// After a code, for an account that has a passkey already: it uses that one.
pub fn account_sign_in_passkey_confirm(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::Confirm, false));
}

/// Signing in with a passkey made before, from the Email step's second button.
pub fn account_sign_in_passkey_existing(s: &mut App) {
    gated(s, passkey_step(crate::monster::PasskeyStep::SignIn, true));
}

/// Flexspeak's own identity, the one the last step offers.
pub fn own_identity(linked: bool) -> crate::monster::FoundIdentity {
    crate::monster::FoundIdentity {
        source: crate::monster::OWN_SOURCE,
        name: "Sam".into(),
        uid: SCENE_UID.into(),
        linked,
        here: true,
    }
}

/// Signed in, at the identity step: the session is there, the page not yet.
pub fn identity_step(s: &mut App, linked: bool) {
    gated(
        s,
        crate::monster::Gate::Identity(vec![own_identity(linked)]),
    );
    s.monster.session = Some("scene".into());
    s.monster.me = Some(scene_me());
    s.monster.found = vec![own_identity(false)];
}

/// Signed in to an account nobody picked a username for.
pub fn unnamed(s: &mut App) {
    if let Some(me) = &mut s.monster.me {
        me.name = "User 12".into();
        me.needs_name = true;
    }
}

/// A new account, whose username the nickname is about to be.
pub fn account_sign_in_naming(s: &mut App) {
    account_sign_in_username(s);
    (s.monster.busy, s.monster.naming) = (true, true);
}

/// A new account, where there is no nickname to take for it.
pub fn account_sign_in_username(s: &mut App) {
    identity_step(s, false);
    unnamed(s);
    s.monster.gate = Some(crate::monster::Gate::Name { asked: false });
    s.ui.monster_name.text = "Sam".into();
}

pub fn account_sign_in_username_taken(s: &mut App) {
    account_sign_in_username(s);
    s.monster.gate_problem = Some("Someone else has that username. Try another.".into());
}

/// Another username, asked for from the account.
pub fn account_username(s: &mut App) {
    account_signed_in(s);
    s.monster.gate = Some(crate::monster::Gate::Name { asked: true });
    s.ui.monster_name.text = "Sam".into();
}

pub fn account_unnamed(s: &mut App) {
    account_signed_in(s);
    unnamed(s);
}

pub fn monster_leaderboard_unnamed(s: &mut App) {
    monster_leaderboard(s);
    unnamed(s);
    if let Some(you) = s.monster.people.iter_mut().find(|person| person.you) {
        you.name = "User 12".into();
    }
}

pub fn account_sign_in_identity(s: &mut App) {
    identity_step(s, false);
}

pub fn account_sign_in_identity_linked(s: &mut App) {
    identity_step(s, true);
}
