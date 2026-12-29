use std::path::{Path, PathBuf};
use std::time::Duration;

use flexspeak_api::usage::{Metric, UsageAgreement};

use super::*;
use crate::alerts::Source;
use crate::app::tests::{chat_event, collecting};
use crate::client::Event;
use crate::hub::Talked;
use crate::monster::{Action, Gate};
use crate::recap::{Answer, Effect, Recap};
use crate::{Message, SettingsPage, reports, settings, settings_sync};

/// Connected as "Me" with Mara (2) and Theo (3) in the Lobby, signed in to account 1, with the
/// card about usage data and problem reports still up.
fn untold() -> App {
    let (mut app, commands) = collecting(true);
    // Dropped, the connection would take no more commands.
    std::mem::forget(commands);
    let me = app.monster.me.take();
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.monster.me = me;
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    app.saved = Some(settings::Settings::default());
    app.recap = Recap::in_memory();
    app
}

fn agreed() -> App {
    let mut app = untold();
    let _ = app.update(Message::DataNoticeOk);
    app
}

/// Lets this many seconds pass, with the same going on in each.
fn pass(app: &mut App, from: Instant, seconds: std::ops::Range<u64>, talked: Talked) {
    for second in seconds {
        app.hub.talk(talked);
        let _ = app.recap_tick(from + Duration::from_secs(second));
    }
}

fn hear(app: &mut App, talking: &[u16]) {
    let id = app.active.unwrap();
    let talking = talking.iter().copied().collect();
    let _ = app.update(Message::Backend(id, Event::Talking(talking)));
}

const SAID: Talked = Talked {
    ms: 500,
    phrases: 1,
    longest_ms: 900,
};

#[test]
fn nothing_is_counted_or_sent_before_the_ok() {
    let mut app = untold();
    let both = DataNotice {
        usage: true,
        reports: true,
    };
    assert_eq!(app.data_notice(), Some(both));
    hear(&mut app, &[1, 2]);
    let now = Instant::now();
    pass(&mut app, now, 0..200, SAID);
    assert!(app.recap_sent.is_empty());
    assert!(app.recap.counted().is_empty());
    assert!(!app.reports.under_way());

    // Opening Settings from the card isn't an OK.
    let _ = app.update(Message::OpenSettings(SettingsPage::Profile));
    assert_eq!(app.data_notice(), Some(both));

    // Not during setup, and never in a build without a server.
    app.onboarding = Some(crate::onboarding::Step::Start);
    assert_eq!(app.data_notice(), None);
    app.onboarding = None;
    app.monster.set_server(None);
    assert_eq!(app.data_notice(), None);
}

#[test]
fn each_can_be_turned_off_before_the_ok_and_after() {
    // Off in Settings while the card is up: it goes on about the other one alone.
    let mut app = untold();
    let _ = app.update(Message::RecapCount(false));
    assert!(!app.recap.counting());
    let reports = DataNotice {
        usage: false,
        reports: true,
    };
    assert_eq!(app.data_notice(), Some(reports));
    let _ = app.update(Message::ProblemReports(false));
    assert_eq!(app.data_notice(), None);
    // Nothing is left for an OK to turn on.
    let _ = app.update(Message::DataNoticeOk);
    assert!(!app.recap.counting());
    assert_eq!(app.problem_reports, Some(false));

    let _ = app.update(Message::RecapCount(true));
    let _ = app.update(Message::ProblemReports(true));
    assert!(app.recap.counting());
    assert_eq!(app.problem_reports, Some(true));
    let _ = app.update(Message::RecapCount(false));
    assert!(!app.recap.counting());
    assert_eq!(app.problem_reports, Some(true));
    assert_eq!(app.data_notice(), None, "a no is an answer");
}

#[test]
fn a_talk_counts_with_the_people_in_it_and_not_with_bots() {
    let mut app = agreed();
    let id = app.active.unwrap();
    // Theo is a music bot, and a query login sits in the channel as well.
    let _ = app.update(Message::Backend(id, Event::MusicBots([3].into())));
    let mut state = app.server().state.clone();
    for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
        if channel.id == 1 {
            channel.members.push(crate::client::Member {
                id: 9,
                uid: "serveradmin".into(),
                system: true,
                ..Default::default()
            });
        }
    }
    let _ = app.update(Message::Backend(id, Event::State(state)));
    hear(&mut app, &[1, 2, 3, 9]);
    let now = Instant::now();
    pass(&mut app, now, 0..11, SAID);
    let counted = app.recap.counted();
    assert_eq!(counted["together"], 10_000);
    assert_eq!(counted["talk"], 11 * 500);
    assert_eq!(counted["talk_over"], 10_000);
    assert_eq!(counted["music"], 10_000);
    assert_eq!(counted["crowd"], 2, "you and Mara");
    let company = app.recap.company();
    let names: Vec<_> = company.iter().map(|(_, who)| who.name.as_str()).collect();
    assert_eq!(names, ["Mara"]);
    let rooms = app.recap.rooms();
    let [(server, 1, room)] = &rooms[..] else {
        panic!("{rooms:?}");
    };
    assert_eq!(*server, app.server().state.server_uid);
    assert_eq!((room.name.as_str(), room.together), ("Lobby", 10_000));

    // Deafened, you aren't in the talk.
    app.server_mut().deafened = true;
    pass(&mut app, now, 11..21, SAID);
    let counted = app.recap.counted();
    assert_eq!(counted["together"], 10_000);
    assert_eq!(counted["deafened"], 10_000);
    // And away from the server, nothing goes on.
    app.server_mut().connected = false;
    pass(&mut app, now, 21..31, Talked::default());
    assert_eq!(app.recap.counted()["deafened"], 10_000);
}

#[test]
fn your_messages_count_and_those_of_others_files_and_cards_dont() {
    let mut app = agreed();
    let id = app.active.unwrap();
    let said = |scope, text: &str, own| Message::Backend(id, chat_event(scope, "Me", text, own));
    let link = format!("{}/share#{}", chat_preview::ORIGIN, "a".repeat(43));
    let file = format!("notes.txt (2 KB) {link}");
    for message in [
        said(chat::Scope::Channel, "hello", true),
        said(chat::Scope::Server, "hello all", true),
        said(chat::Scope::Channel, "hello", false),
        said(chat::Scope::Private("mara=".into()), "between us", true),
        said(chat::Scope::Channel, &file, true),
    ] {
        let _ = app.update(message);
    }
    let counted = app.recap.counted();
    assert_eq!(
        counted.get("messages"),
        Some(&2),
        "{counted:?}, not {file:?}"
    );
}

#[test]
fn what_you_press_counts() {
    let mut app = agreed();
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Deafen);
    let counted = app.recap.counted();
    assert_eq!((counted["mutes"], counted["deafens"]), (1, 1));
    app.recap_note(Metric::PokesSent, 1);
    app.recap_note(Metric::Files, 2);
    let counted = app.recap.counted();
    assert_eq!((counted["pokes_sent"], counted["files"]), (1, 2));
}

#[test]
fn a_poke_counts_once_the_server_took_it() {
    let mut app = agreed();
    let id = app.active.unwrap();
    let _ = app.update(Message::OpenPoke(2));
    let _ = app.update(Message::SubmitPoke);
    let refused = Event::Warning {
        source: Source::Poke,
        detail: "Mara couldn't be poked: you don't have permission.".into(),
    };
    let _ = app.update(Message::Backend(id, refused));
    assert_eq!(app.recap.counted().get("pokes_sent"), None);
    let taken = Event::PokeSent {
        key: "uid-2".into(),
        name: "Mara".into(),
        message: String::new(),
    };
    let _ = app.update(Message::Backend(id, taken));
    assert_eq!(app.recap.counted()["pokes_sent"], 1);
}

#[test]
fn usage_data_goes_out_under_its_own_account_only() {
    let mut app = agreed();
    let now = Instant::now();
    let _ = app.recap_tick(now);
    assert!(matches!(app.recap_sent.as_slice(), [Effect::Agree(_)]));
    let agreement = UsageAgreement {
        terms: 1,
        agreed_at: 5,
        key: "k1".into(),
    };
    let generation = app.recap.generation();
    let _ = app.update(Message::RecapAnswer(
        generation,
        Answer::Agreed(Ok(agreement)),
    ));
    assert_eq!(app.data_notice(), None);

    // Someone else signs in here: the card is back for them, about the usage data alone.
    app.recap_sent.clear();
    app.monster.me.as_mut().unwrap().id = 2;
    let _ = app.recap_tick(now + Duration::from_secs(1));
    let asked = app.data_notice().unwrap();
    assert!(asked.usage && !asked.reports);
    let _ = app.update(Message::RecapCount(false));
    let _ = app.recap_tick(now + Duration::from_secs(4000));
    assert!(app.recap_sent.is_empty());
    assert_eq!(app.problem_reports, Some(true), "that answer stands");
}

#[test]
fn a_session_the_server_ended_asks_to_sign_in_again() {
    let mut app = agreed();
    let _ = app.recap_tick(Instant::now());
    let ended = crate::backend_api::Problem {
        error: crate::backend_api::problem::SIGNED_OUT.into(),
        message: "Sign in again.".into(),
        tries_left: None,
    };
    let generation = app.recap.generation();
    let _ = app.update(Message::RecapAnswer(generation, Answer::Agreed(Err(ended))));
    assert_eq!(app.monster.session, None);
    assert_eq!(app.monster.gate, Some(Gate::Email));
}

#[test]
fn a_deleted_account_takes_everything_along_and_one_that_wasnt_says_why() {
    let mut app = agreed();
    let _ = app.recap_tick(Instant::now());
    app.recap_note(Metric::Files, 2);
    let _ = app.update(Message::AccountDeleteAsk(true));
    let _ = app.update(Message::Monster(Action::DeleteAccount));
    assert!(app.monster.deleting);
    let offline = crate::backend_api::Problem {
        error: crate::backend_api::OFFLINE.into(),
        message: "Can't reach it.".into(),
        tries_left: None,
    };
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Deleted(Err(
        offline,
    ))));
    assert_eq!(
        app.monster.account_problem.as_deref(),
        Some("Can't reach it.")
    );
    assert!(app.ui.account_delete && app.monster.session.is_some());
    assert!(app.recap.counting());

    app.monster.sent.clear();
    let _ = app.update(Message::Monster(Action::DeleteAccount));
    assert_eq!(app.monster.sent, [monster::Effect::DeleteAccount]);
    let _ = app.update(Message::AccountDeleteAsk(false));
    assert!(app.ui.account_delete, "under way, it can't be put away");
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Deleted(Ok(()))));
    assert!(!app.ui.account_delete);
    assert_eq!(app.monster.session, None);
    assert!(app.recap.counted().is_empty() && !app.recap.counting());
    assert_eq!(app.data_notice(), None);
}

/// Gone is gone: when only the answer to that got lost, the session that ended with the account
/// tells, whoever hears of it first.
#[test]
fn an_account_deleted_without_an_answer_is_cleared_away_all_the_same() {
    let problem = |error: &str| crate::backend_api::Problem {
        error: error.into(),
        message: "Sign in again.".into(),
        tries_left: None,
    };
    let mut app = agreed();
    let _ = app.recap_tick(Instant::now());
    app.recap_note(Metric::Files, 2);
    let _ = app.update(Message::UsageTick);
    assert_eq!(app.settings_sync_sent, [settings_sync::Effect::Fetch]);
    let _ = app.update(Message::AccountDeleteAsk(true));
    let _ = app.update(Message::Monster(Action::DeleteAccount));
    let lost = problem(crate::backend_api::OFFLINE);
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Deleted(Err(lost))));
    assert!(app.ui.account_delete && app.recap.counting());

    let ended = problem(crate::backend_api::problem::SIGNED_OUT);
    let answer = settings_sync::Answer::Fetched(app.settings_sync.generation(), Err(ended));
    let _ = app.update(Message::SettingsSyncAnswer(answer));
    assert_eq!(app.monster.session, None);
    assert_eq!(app.monster.gate, Some(Gate::Email));
    assert_eq!(app.monster.gate_problem, None, "it didn't just end");
    assert!(!app.ui.account_delete && !app.monster.deleted);
    assert!(app.recap.counted().is_empty() && !app.recap.counting());
}

#[test]
fn the_question_about_deleting_goes_with_the_account_it_was_about() {
    let mut app = agreed();
    let _ = app.update(Message::AccountDeleteAsk(true));
    let _ = app.update(Message::Monster(Action::SignOut));
    assert!(!app.ui.account_delete);
    // An answer nobody waits for any more deletes nothing here.
    app.monster.session = Some("s2".into());
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Deleted(Ok(()))));
    assert!(app.recap.counting());
}

/// A folder with a can from before there were accounts, and its settings.json, which isn't
/// written yet.
fn can_from_before(name: &str) -> (PathBuf, PathBuf) {
    let name = format!("flexspeak-{name}-{}", std::process::id());
    let root = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let settings = root.join("settings.json");
    let mut before = monster::Tracker::default();
    before.open(Some(&settings));
    before.add(3, 1_798_100_000);
    assert_eq!(before.cans.len(), 1);
    (root, settings)
}

/// The cans in the one file of this folder that was put away under a name that begins so.
fn put_away(root: &Path, name: &str) -> i64 {
    let files = std::fs::read_dir(root).unwrap();
    let mut files = files.map(|entry| entry.unwrap().path()).filter(|path| {
        let file = path.file_name().unwrap().to_string_lossy();
        file.starts_with(name) && file.ends_with(".sqlite")
    });
    let file = files.next().expect("nothing was put away");
    assert_eq!(files.next(), None);
    let db = rusqlite::Connection::open(file).unwrap();
    db.query_row("SELECT count(*) FROM drinks", [], |row| row.get(0))
        .unwrap()
}

/// The collection from before there were accounts was part of the account that is gone.
#[test]
fn a_deleted_account_leaves_the_next_one_no_cans() {
    let (root, settings) = can_from_before("gone");
    let mut app = agreed();
    app.settings_path = Some(settings.clone());
    app.monster.read(Some(&settings));
    assert_eq!(app.monster.local.len(), 1);
    let _ = app.update(Message::Monster(Action::DeleteAccount));
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Deleted(Ok(()))));
    assert!(app.monster.local.is_empty());
    assert!(!monster::path(&settings).exists());
    // Put away, not destroyed.
    assert_eq!(put_away(&root, "monster-deleted-"), 1);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

/// Signed in at launch to an account that never got the cans kept on this computer, as after an
/// import that failed.
fn cans_still_here(name: &str) -> (App, PathBuf, PathBuf) {
    let (root, settings) = can_from_before(name);
    let mut app = agreed();
    app.settings_path = Some(settings.clone());
    app.monster.me = None;
    let _ = app.update(Message::MonsterWarm);
    assert_eq!(app.monster.local.len(), 1);
    app.monster.sent.clear();
    let me = account(1, false);
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Me(Ok(me))));
    assert_eq!(imports(&app), [1], "sent without signing in anew");
    (app, root, settings)
}

fn account(id: i64, imported: bool) -> monster::api::Me {
    monster::api::Me {
        id,
        name: "me".into(),
        needs_name: false,
        email: "me@example.com".into(),
        hidden: false,
        imported,
        identities: Vec::new(),
    }
}

/// How many cans were in each import sent since the last look.
fn imports(app: &App) -> Vec<usize> {
    let sent = app.monster.sent.iter();
    sent.filter_map(|effect| match effect {
        monster::Effect::Import(import) => Some(import.cans.len()),
        _ => None,
    })
    .collect()
}

/// Once they are in an account, the cans kept on this computer are no longer offered to the
/// next one that signs in here, and the file is still there.
#[test]
fn the_cans_on_this_computer_go_to_one_account_only() {
    let (mut app, root, settings) = cans_still_here("moved");
    let done = monster::api::Imported { imported: 1 };
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Imported(Ok(done))));
    assert!(!monster::path(&settings).exists());
    assert_eq!(put_away(&root, "monster-moved-"), 1);

    let _ = app.update(Message::Monster(Action::SignOut));
    app.monster.sent.clear();
    app.monster.busy = true;
    let _ = app.update(Message::MonsterAnswer(monster::Answer::LoginFinished(Ok(
        monster::api::LoginFinished::SignedIn {
            session: "s2".into(),
            me: account(2, false),
        },
    ))));
    assert_eq!(app.monster.session.as_deref(), Some("s2"));
    assert_eq!(imports(&app), [0; 0]);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

/// Cans that aren't known to be in an account stay where they are.
#[test]
fn the_cans_on_this_computer_stay_until_an_account_has_them() {
    use crate::backend_api::{OFFLINE, problem};
    for refused in [OFFLINE, problem::SERVER, problem::TAKEN, problem::INVALID] {
        let (mut app, root, settings) = cans_still_here(&format!("kept-{refused}"));
        let refused = crate::backend_api::Problem {
            error: refused.into(),
            message: "No.".into(),
            tries_left: None,
        };
        let _ = app.update(Message::MonsterAnswer(monster::Answer::Imported(Err(
            refused,
        ))));
        assert!(monster::path(&settings).exists());
        assert_eq!(app.monster.local.len(), 1);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// The collection from before there were accounts goes up when you sign in from Settings, as it
/// did from its own page.
#[test]
fn signing_in_from_settings_takes_the_cans_on_this_computer_along() {
    let (root, settings) = can_from_before("account");
    let mut app = untold();
    app.monster = monster::Tracker::default();
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.monster.session_read = true;
    app.settings_path = Some(settings);

    let _ = app.update(Message::OpenSettings(SettingsPage::Profile));
    assert_eq!(app.monster.gate, Some(Gate::Email));
    assert_eq!(app.monster.local.len(), 1);
    let _ = app.update(Message::Monster(Action::SendCode("me@example.com".into())));
    let _ = app.update(Message::MonsterAnswer(monster::Answer::LoginStarted(
        "me@example.com".into(),
        Ok(()),
    )));
    let _ = app.update(Message::Monster(Action::CheckCode("123456".into())));
    let _ = app.update(Message::MonsterAnswer(monster::Answer::LoginFinished(Ok(
        monster::api::LoginFinished::SignedIn {
            session: "s1".into(),
            me: account(1, false),
        },
    ))));
    assert_eq!(imports(&app), [1], "{:?}", app.monster.sent);
    // Still in Settings, at the last step, and the collection is there when it is opened.
    assert!(matches!(app.monster.gate, Some(Gate::Identity(_))));
    let _ = app.update(Message::Monster(Action::Enter));
    assert_eq!(app.settings_page, Some(SettingsPage::Profile));
    assert_eq!(app.monster.gate, None);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn turning_reports_off_forgets_this_computer() {
    let root = std::env::temp_dir().join(format!("flexspeak-telling-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = untold();
    app.settings_path = Some(root.join("settings.json"));
    // Left from an earlier time: a yes begins with a new number, and nothing from before it.
    let old = r#"{"device":"0123456789abcdef0123456789abcdef","since":5,"seen":""}"#;
    std::fs::write(root.join("reports.json"), old).unwrap();
    let _ = app.update(Message::DataNoticeOk);
    let begun = std::fs::read_to_string(root.join("reports.json")).unwrap();
    assert!(!begun.contains("0123456789abcdef"), "{begun}");
    // Another yes on top changes nothing.
    let _ = app.update(Message::ProblemReports(true));
    let again = std::fs::read_to_string(root.join("reports.json")).unwrap();
    assert_eq!(again, begun);
    let saved = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(saved.problem_reports, Some(true));
    let now = Instant::now();
    let _ = app.recap_tick(now);
    let _ = app.recap_tick(now + Duration::from_secs(61));
    assert!(app.reports.under_way());
    let _ = app.update(Message::ReportsSent(reports::Outcome::Later));
    assert!(!app.reports.under_way());
    let _ = app.update(Message::ProblemReports(false));
    assert!(!root.join("reports.json").exists());
    let _ = app.recap_tick(now + Duration::from_secs(9000));
    assert!(!app.reports.under_way());
    std::fs::remove_dir_all(root).unwrap();
}
