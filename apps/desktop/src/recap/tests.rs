use std::collections::BTreeMap;

use flexspeak_api::usage::{
    HOUR_SECONDS, REPORT_DAYS, UsageAgreement, UsageDay, UsageReported, Verdict,
};

use super::*;
use crate::backend_api::{Problem, problem};

/// 2026-12-28, 20:00 in Berlin.
const EVENING: Wall = Wall {
    unix: 1_798_484_400,
    offset: 3600,
};

const ANN: Person = Person {
    uid: "ann=",
    name: "Ann",
};
const BEN: Person = Person {
    uid: "ben=",
    name: "Ben",
};

const LOBBY: Channel = Channel {
    server: "home=",
    server_name: "Home",
    id: 4,
    name: "Lobby",
};

/// Runs a counter through made-up seconds.
struct Clock {
    recap: Recap,
    now: Instant,
    wall: Wall,
}

impl Clock {
    fn agreed() -> Self {
        let mut recap = Recap::in_memory();
        recap.answer(true);
        Self::with(recap)
    }

    fn with(recap: Recap) -> Self {
        Self {
            recap,
            now: Instant::now(),
            wall: EVENING,
        }
    }

    fn pass(&mut self, seconds: u64) {
        self.now += Duration::from_secs(seconds);
        self.wall.unix += seconds as i64;
    }

    /// The same moment for this many seconds, looked at once a second.
    fn run(&mut self, seconds: u64, moment: &Moment) {
        for _ in 0..seconds {
            self.pass(1);
            self.recap.look(self.now, self.wall, moment);
        }
    }

    fn counted(&mut self) -> BTreeMap<String, u64> {
        assert!(self.recap.save());
        let who = self.recap.who;
        self.recap.store.as_ref().unwrap().counted(who)
    }

    fn count(&mut self, metric: Metric) -> u64 {
        self.counted().get(metric.id()).copied().unwrap_or(0)
    }

    fn company(&mut self) -> Vec<(String, Company)> {
        assert!(self.recap.save());
        let who = self.recap.who;
        self.recap.store.as_ref().unwrap().company(who)
    }

    fn next(&mut self, signed: Signed) -> Option<Effect> {
        self.recap.next(self.now, self.wall.unix, signed)
    }

    fn answered(&mut self, answer: Answer) -> bool {
        let generation = self.recap.generation();
        self.recap.answered(self.now, generation, answer)
    }

    /// Signs an account in and gets its agreement noted.
    fn sign_in(&mut self, account: i64) {
        self.recap.account(account);
        assert!(matches!(
            self.next(Signed::As(account)),
            Some(Effect::Agree(_))
        ));
        self.answered(Answer::Agreed(Ok(agreement("k1"))));
    }

    fn report(&mut self, account: i64) -> Option<Vec<UsageDay>> {
        match self.next(Signed::As(account)) {
            Some(Effect::Report(report)) => {
                assert_eq!(report.key, "k1");
                Some(report.days)
            }
            None => None,
            other => panic!("{other:?}"),
        }
    }
}

fn agreement(key: &str) -> UsageAgreement {
    UsageAgreement {
        terms: TERMS,
        agreed_at: 5,
        key: key.into(),
    }
}

fn failed(error: &str) -> Problem {
    Problem {
        error: error.into(),
        message: format!("{error} happened"),
        tries_left: None,
    }
}

fn place<'a>(others: &[(Person<'a>, bool)]) -> Place<'a> {
    Place {
        server: 1,
        room: LOBBY,
        others: others
            .iter()
            .map(|(person, talking)| Other {
                person: *person,
                talking: *talking,
            })
            .collect(),
        ..Place::default()
    }
}

fn said(ms: u64) -> Talked {
    Talked {
        ms,
        phrases: 1,
        longest_ms: ms,
    }
}

fn moment<'a>(talked: Talked, places: Vec<Place<'a>>) -> Moment<'a> {
    Moment { talked, places }
}

/// You and Ann, both talking.
fn talk<'a>() -> Moment<'a> {
    moment(said(500), vec![place(&[(ANN, true)])])
}

fn quiet<'a>() -> Moment<'a> {
    moment(Talked::default(), vec![place(&[(ANN, false)])])
}

fn seconds(count: u64) -> u64 {
    count * 1000
}

#[test]
fn nothing_is_counted_before_a_yes_or_after_a_no() {
    let mut clock = Clock::with(Recap::in_memory());
    assert!(clock.recap.asks());
    clock.run(100, &talk());
    clock.recap.note(Metric::Mutes, 1, EVENING);
    assert!(clock.counted().is_empty());
    assert!(!clock.recap.holds());
    assert_eq!(clock.next(Signed::As(0)), None);

    clock.recap.answer(true);
    assert!(!clock.recap.asks());
    clock.run(100, &talk());
    let before = clock.counted();
    assert_eq!(before["talk"], 50_000);

    clock.recap.answer(false);
    assert!(!clock.recap.asks(), "a no is an answer");
    clock.run(100, &talk());
    clock.recap.note(Metric::Mutes, 1, EVENING);
    assert_eq!(clock.counted(), before);
}

#[test]
fn time_together_needs_you_and_somebody_else_taking_part() {
    // Alone, nobody else ever says a word, or the only other one is deafened away.
    let mut clock = Clock::agreed();
    clock.run(50, &moment(said(100), vec![place(&[])]));
    clock.run(50, &moment(said(100), vec![place(&[(ANN, false)])]));
    clock.run(
        50,
        &moment(
            said(100),
            vec![Place {
                deafened: true,
                ..place(&[(ANN, true)])
            }],
        ),
    );
    assert_eq!(clock.count(Metric::Together), 0);
    assert_eq!(clock.count(Metric::Alone), seconds(49));
    assert_eq!(clock.count(Metric::Deafened), seconds(50));
    assert_eq!(clock.count(Metric::Connected), seconds(149));

    // Others talk, you never do.
    let mut clock = Clock::agreed();
    clock.run(
        50,
        &moment(Talked::default(), vec![place(&[(ANN, true), (BEN, true)])]),
    );
    assert_eq!(clock.count(Metric::Together), 0);

    // Both: it goes on while nobody speaks, until Ann has been quiet for fifteen minutes.
    let mut clock = Clock::agreed();
    clock.run(1, &talk());
    clock.run(3600, &quiet());
    assert_eq!(clock.count(Metric::Together), seconds(15 * 60 - 1));
    assert_eq!(clock.count(Metric::Sitting), seconds(15 * 60 - 1));
    assert_eq!(clock.count(Metric::Crowd), 2);
}

#[test]
fn two_servers_at_once_count_once() {
    let mut clock = Clock::agreed();
    let both = moment(
        said(400),
        vec![
            place(&[(ANN, true), (BEN, true)]),
            Place {
                server: 2,
                you_talk: true,
                room: Channel {
                    server: "away=",
                    server_name: "Away",
                    ..LOBBY
                },
                ..place(&[(ANN, true)])
            },
        ],
    );
    clock.run(61, &both);
    let counted = clock.counted();
    assert_eq!(counted["together"], seconds(60));
    assert_eq!(counted["connected"], seconds(60));
    assert_eq!(counted["talk_over"], seconds(60));
    assert_eq!(counted["talk"], 61 * 400);
    assert_eq!(counted["crowd"], 3);
    for (_, company) in clock.company() {
        assert_eq!(company.together, seconds(60));
    }
    let rooms = clock.recap.rooms();
    assert_eq!(rooms.len(), 2);
    for (_, _, room) in rooms {
        assert_eq!(room.together, seconds(60));
    }
}

#[test]
fn a_channel_counts_while_you_are_together_in_it() {
    let mut clock = Clock::agreed();
    // Alone in the Lobby, together in the Den, and sitting deafened on another server.
    clock.run(50, &moment(said(100), vec![place(&[])]));
    let den = Place {
        room: Channel {
            id: 5,
            name: "Den",
            ..LOBBY
        },
        ..place(&[(ANN, true)])
    };
    let away = Place {
        server: 2,
        deafened: true,
        room: Channel {
            server: "away=",
            ..LOBBY
        },
        ..place(&[(BEN, true)])
    };
    clock.run(20, &moment(said(100), vec![den, away]));
    let rooms = clock.recap.rooms();
    let [(server, 5, den)] = &rooms[..] else {
        panic!("{rooms:?}");
    };
    assert_eq!((server.as_str(), den.name.as_str()), ("home=", "Den"));
    assert_eq!(den.together, seconds(20));
}

#[test]
fn a_short_break_keeps_an_evening_going_and_a_long_one_ends_it() {
    let mut clock = Clock::agreed();
    clock.run(100, &talk());
    let away = moment(Talked::default(), vec![place(&[])]);
    clock.run(300, &away);
    clock.run(100, &talk());
    assert_eq!(clock.count(Metric::Sitting), seconds(199));
    clock.run(660, &away);
    clock.run(100, &talk());
    assert_eq!(clock.count(Metric::Sitting), seconds(199));
    assert_eq!(clock.count(Metric::Together), seconds(299));
}

#[test]
fn a_computer_asleep_counts_next_to_nothing() {
    let mut clock = Clock::agreed();
    clock.run(10, &talk());
    clock.pass(8 * 3600);
    clock.recap.look(clock.now, clock.wall, &talk());
    // The nine seconds, and at most five of the eight hours.
    assert_eq!(clock.count(Metric::Together), seconds(14));
    assert_eq!(clock.count(Metric::Connected), seconds(14));
}

#[test]
fn streams_are_counted_by_how_many_were_opened_not_how_often_they_broke_off() {
    let mut clock = Clock::agreed();
    let live = |shares: &[(u64, bool)], viewers: &[Person<'static>]| {
        moment(
            Talked::default(),
            vec![Place {
                shares: shares.to_vec(),
                viewers: viewers.to_vec(),
                ..place(&[(ANN, false)])
            }],
        )
    };
    clock.run(1, &live(&[], &[]));
    clock.run(10, &live(&[(1, false)], &[]));
    clock.run(10, &live(&[(1, false), (2, true)], &[ANN, BEN]));
    clock.run(5, &live(&[], &[]));
    // The connection drops and the share comes back as another one.
    clock.recap.share_comes_back(clock.now);
    clock.run(10, &live(&[(3, false)], &[ANN]));
    let counted = clock.counted();
    assert_eq!(counted["shares"], 2);
    assert_eq!(counted["share"], seconds(30));
    assert_eq!(counted["share_watched"], seconds(20));
    assert_eq!(counted["camera"], seconds(10));
    assert_eq!(counted["viewers"], 2);
    assert_eq!(counted["audience"], seconds(30));

    let watch = |watches: &[(&'static str, Person<'static>)]| {
        moment(
            Talked::default(),
            vec![Place {
                watches: watches.to_vec(),
                ..place(&[(ANN, false)])
            }],
        )
    };
    clock.run(10, &watch(&[("s1", ANN), ("s2", ANN)]));
    clock.run(10, &watch(&[]));
    clock.run(10, &watch(&[("s1", ANN), ("s3", BEN)]));
    let counted = clock.counted();
    assert_eq!(counted["watches"], 3);
    assert_eq!(counted["watch"], seconds(20));
    let company = clock.company();
    assert_eq!(company[0].1.watched, seconds(20));
    assert_eq!(company[0].1.viewed, seconds(20));
    assert_eq!(company[1].1.watched, seconds(10));
}

#[test]
fn an_evening_past_midnight_is_one_day_and_goes_out_once_that_is_over() {
    let mut clock = Clock::agreed();
    clock.run(2 * 60, &talk());
    clock.pass(5 * 3600);
    // One in the morning.
    clock.run(2 * 60, &talk());
    clock.recap.note(Metric::PokesGot, 3, clock.wall);
    clock.sign_in(7);
    assert_eq!(clock.report(7), None, "not over yet");

    clock.pass(17 * 3600);
    let days = clock.report(7).unwrap();
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].day.to_string(), "2026-12-28");
    let day = &days[0];
    // The two times two minutes but for the first look, and five seconds of what was between.
    let whole = 119 + 5 + 119;
    assert_eq!(day.totals()["talk"], 120);
    assert_eq!(day.totals()["together"], whole);
    assert_eq!(day.totals()["pokes_got"], 3);
    let hours: Vec<_> = day.hours.iter().map(|(h, t)| (*h, t["together"])).collect();
    assert_eq!(hours, [(1, 124), (20, 119)]);
    assert_eq!(
        day.people,
        [flexspeak_api::usage::Company {
            who: "ann=".into(),
            name: "Ann".into(),
            together: whole,
            watched: 0,
            viewed: 0,
        }]
    );
    assert_eq!(
        day.rooms,
        [flexspeak_api::usage::Room {
            server: "home=".into(),
            server_name: "Home".into(),
            channel: 4,
            name: "Lobby".into(),
            together: whole,
        }]
    );
    assert_eq!(day.check().as_ref(), Ok(day), "the server takes it");

    // An answer that got lost: the same day goes again, whole.
    assert_eq!(clock.report(7), None, "one at a time");
    clock.answered(Answer::Reported(
        vec![days[0].day],
        Err(failed(crate::backend_api::OFFLINE)),
    ));
    assert_eq!(clock.report(7), None, "not at once");
    clock.pass(61);
    assert_eq!(clock.report(7).unwrap(), days);
    clock.answered(Answer::Reported(
        vec![days[0].day],
        Ok(UsageReported {
            days: vec![Verdict::Known],
        }),
    ));
    clock.pass(24 * 3600);
    assert_eq!(clock.report(7), None, "sent once");
}

#[test]
fn a_day_with_less_than_a_second_in_it_isnt_sent() {
    let mut clock = Clock::agreed();
    clock.run(1, &moment(said(900), vec![place(&[])]));
    clock
        .recap
        .counted
        .tally
        .remove(&(EVENING.slot(), Metric::Phrases));
    clock.sign_in(7);
    clock.pass(3 * 86_400);
    assert_eq!(clock.report(7), None);
}

#[test]
fn weeks_offline_go_in_several_reports_and_an_early_day_waits() {
    let mut clock = Clock::agreed();
    for _ in 0..REPORT_DAYS + 3 {
        clock.recap.note(Metric::Mutes, 1, clock.wall);
        clock.pass(86_400);
    }
    clock.pass(2 * 86_400);
    clock.sign_in(7);
    let first = clock.report(7).unwrap();
    assert_eq!(first.len(), REPORT_DAYS);
    let verdicts = |days: &[UsageDay], verdict| {
        (
            days.iter().map(|day| day.day).collect::<Vec<_>>(),
            vec![verdict; days.len()],
        )
    };
    let (days, kept) = verdicts(&first, Verdict::Kept);
    clock.answered(Answer::Reported(days, Ok(UsageReported { days: kept })));
    clock.pass(61);
    let rest = clock.report(7).unwrap();
    assert_eq!(rest.len(), 3);
    // This computer's clock runs ahead of the server's: later, not in a circle.
    let (days, early) = verdicts(&rest, Verdict::Early);
    clock.answered(Answer::Reported(days, Ok(UsageReported { days: early })));
    clock.pass(61);
    assert_eq!(clock.report(7), None);
    clock.pass(30 * 60);
    assert_eq!(clock.report(7).unwrap(), rest);
}

#[test]
fn nothing_goes_out_signed_out_or_under_somebody_elses_session() {
    let mut clock = Clock::agreed();
    clock.run(10, &talk());
    clock.pass(3 * 86_400);
    assert_eq!(clock.next(Signed::Out), None);
    // Launch asks whose session it is; only if that fails, this does.
    assert_eq!(clock.next(Signed::In), None);
    clock.pass(61);
    assert_eq!(clock.next(Signed::In), Some(Effect::WhoAmI));
    assert_eq!(clock.next(Signed::In), None);
    assert_eq!(clock.next(Signed::As(7)), None, "not known here yet");
    clock.sign_in(7);
    assert!(clock.report(7).is_some());
}

#[test]
fn what_was_counted_goes_to_the_first_account_and_another_is_asked_anew() {
    let mut clock = Clock::agreed();
    clock.run(11, &talk());
    clock.recap.account(7);
    assert!(clock.recap.counting(), "the yes comes along");
    assert_eq!(clock.count(Metric::Together), seconds(10));

    // Signed out, it goes on under that account, from the next look on.
    clock.run(11, &talk());
    assert_eq!(clock.count(Metric::Together), seconds(20));

    clock.recap.account(8);
    assert!(clock.recap.asks());
    assert!(!clock.recap.counting());
    clock.run(10, &talk());
    assert!(clock.counted().is_empty());

    clock.recap.account(7);
    assert!(clock.recap.counting());
    assert_eq!(clock.count(Metric::Together), seconds(20));
}

#[test]
fn deleting_takes_it_from_here_at_once_and_from_the_server_when_it_can() {
    let mut clock = Clock::agreed();
    clock.sign_in(7);
    clock.run(20, &talk());
    assert!(clock.recap.holds());
    assert!(clock.recap.delete());
    assert!(!clock.recap.holds());
    assert!(clock.recap.erasing());
    assert!(!clock.recap.counting());
    assert!(!clock.recap.asks());
    assert!(clock.counted().is_empty());
    assert!(clock.company().is_empty());

    // Signed out, it waits. A yes meanwhile doesn't overtake it.
    assert_eq!(clock.next(Signed::Out), None);
    clock.recap.answer(true);
    assert_eq!(clock.next(Signed::As(7)), Some(Effect::Erase));
    clock.answered(Answer::Erased(Err(failed(problem::SERVER))));
    assert!(clock.recap.erasing());
    clock.pass(61);
    assert_eq!(clock.next(Signed::As(7)), Some(Effect::Erase));
    clock.answered(Answer::Erased(Ok(())));
    assert!(!clock.recap.erasing());
    assert!(matches!(clock.next(Signed::As(7)), Some(Effect::Agree(_))));
}

#[test]
fn an_answer_from_before_the_deletion_changes_nothing() {
    let mut clock = Clock::agreed();
    clock.recap.account(7);
    assert!(clock.next(Signed::As(7)).is_some());
    let old = clock.recap.generation();
    clock.recap.delete();
    clock
        .recap
        .answered(clock.now, old, Answer::Agreed(Ok(agreement("old"))));
    assert_eq!(clock.recap.choice.as_ref().unwrap().key, None);
    assert!(!clock.recap.counting());
}

#[test]
fn deleting_on_another_computer_stops_this_one() {
    let mut clock = Clock::agreed();
    clock.sign_in(7);
    clock.run(20, &talk());
    clock.pass(3 * 86_400);
    let days = clock.report(7).unwrap();
    clock.answered(Answer::Reported(
        days.iter().map(|day| day.day).collect(),
        Err(failed(problem::WITHDRAWN)),
    ));
    assert!(!clock.recap.counting());
    assert!(!clock.recap.asks());
    assert!(!clock.recap.erasing(), "the server has none left");
    assert!(clock.counted().is_empty());
}

#[test]
fn a_backend_from_before_usage_data_is_left_alone_for_hours() {
    let mut clock = Clock::agreed();
    clock.recap.account(7);
    assert!(clock.next(Signed::As(7)).is_some());
    clock.answered(Answer::Agreed(Err(failed(problem::NOT_FOUND))));
    clock.pass(5 * 3600);
    assert_eq!(clock.next(Signed::As(7)), None);
    clock.pass(3601);
    assert!(clock.next(Signed::As(7)).is_some());
    // It has nothing to delete either.
    clock.recap.delete();
    assert_eq!(clock.next(Signed::As(7)), Some(Effect::Erase));
    clock.answered(Answer::Erased(Err(failed(problem::NOT_FOUND))));
    assert!(!clock.recap.erasing());
}

#[test]
fn an_ended_session_is_passed_on() {
    let mut clock = Clock::agreed();
    clock.recap.account(7);
    assert!(clock.next(Signed::As(7)).is_some());
    assert!(clock.answered(Answer::Agreed(Err(failed(problem::SIGNED_OUT)))));
}

#[test]
fn a_deleted_account_leaves_nothing_and_nobody_is_asked_again() {
    let mut clock = Clock::agreed();
    clock.sign_in(7);
    clock.run(20, &talk());
    clock.recap.account_deleted();
    assert!(clock.counted().is_empty());
    assert!(!clock.recap.asks() && !clock.recap.counting() && !clock.recap.erasing());
    let store = clock.recap.store.as_ref().unwrap();
    assert!(store.counted(7).is_empty());
    assert_eq!(store.choice(7).unwrap(), None);
}

#[test]
fn it_is_all_there_after_a_restart_and_a_new_build_is_an_update() {
    let dir = std::env::temp_dir().join(format!("flexspeak-recap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let settings = dir.join("settings.json");
    let open = |build: &str| {
        let mut recap = Recap::default();
        recap.open(&settings, build);
        Clock::with(recap)
    };
    let device = {
        let mut clock = open("1");
        assert!(clock.recap.asks());
        clock.recap.answer(true);
        clock.sign_in(7);
        clock.run(11, &talk());
        assert!(clock.recap.save());
        clock.recap.store.as_ref().unwrap().device().unwrap()
    };
    assert_eq!(device.len(), 32);
    {
        let mut clock = open("1");
        assert!(clock.recap.counting());
        assert_eq!(clock.count(Metric::Together), seconds(10));
        assert_eq!(clock.count(Metric::Updates), 0);
        assert_eq!(
            clock.recap.store.as_ref().unwrap().device().unwrap(),
            device
        );
        assert!(clock.recap.choice.as_ref().unwrap().key.is_some());
    }
    let mut clock = open("2");
    assert_eq!(clock.count(Metric::Updates), 1);
    clock.recap.delete();
    drop(clock);
    // What is deleted can't be read back out of the file either.
    for file in std::fs::read_dir(&dir).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(4).any(|part| part == b"ann="));
    }

    // A file that isn't one: nothing is counted, and nobody is asked for nothing.
    std::fs::write(
        dir.join(store::FILE),
        b"not a database, but long enough to look like one",
    )
    .unwrap();
    let mut clock = open("2");
    assert!(!clock.recap.works() && !clock.recap.asks() && !clock.recap.counting());
    clock.recap.answer(true);
    clock.run(10, &talk());
    assert!(!clock.recap.counting());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_days_totals_fit_whatever_was_counted() {
    let mut clock = Clock::agreed();
    // Every metric counted far past what a day can hold.
    for metric in Metric::ALL {
        clock
            .recap
            .note(*metric, u64::from(u32::MAX) * 1000, EVENING);
    }
    clock.sign_in(7);
    clock.pass(3 * 86_400);
    let day = clock.report(7).unwrap().remove(0);
    assert_eq!(day.totals()["connected"], HOUR_SECONDS);
    assert_eq!(day.check().as_ref(), Ok(&day));
}

#[test]
fn a_glimpse_of_somebody_isnt_company() {
    let mut clock = Clock::agreed();
    clock.run(30, &moment(said(100), vec![place(&[(ANN, true)])]));
    clock.run(
        90,
        &moment(
            said(100),
            vec![Place {
                room: Channel {
                    id: 5,
                    name: "Den",
                    ..LOBBY
                },
                ..place(&[(BEN, true)])
            }],
        ),
    );
    clock.sign_in(7);
    clock.pass(3 * 86_400);
    let day = clock.report(7).unwrap().remove(0);
    let who: Vec<_> = day.people.iter().map(|one| one.who.as_str()).collect();
    assert_eq!(who, ["ben="]);
    assert_eq!(day.rooms.len(), 1);
    assert_eq!(day.rooms[0].name, "Den");
    assert_eq!(
        day.totals()["together"],
        119,
        "the time counts all the same"
    );
}

#[test]
fn a_choice_that_cant_be_written_down_says_so() {
    let mut recap = Recap::in_memory();
    assert!(recap.answer(true));
    recap.store.as_ref().unwrap().read_only(true);
    assert!(!recap.answer(false));
    assert!(!recap.counting(), "it holds for now");
    assert!(!recap.delete());
    assert!(!recap.account_deleted());
    recap.store.as_ref().unwrap().read_only(false);
    assert!(recap.delete());
}
