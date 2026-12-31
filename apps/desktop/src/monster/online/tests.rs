use super::super::{FoundIdentity, PasskeyStep};
use super::*;
use crate::monster::Rarity;
use crate::monster::api::monster::Standing;

const SERVER: &str = "https://collection.example.com";
const UID: &str = "Zk3vQ0pT8mYw1LhNf6RdXc2Ae9s=";
/// When a can is tapped, in Unix seconds.
const NOW: i64 = 1_798_100_000;
/// What the page opening, or a launch, asks for.
const OPENING: [Effect; 3] = [Effect::Me, Effect::Cans, Effect::Flavours];

fn me() -> api::Me {
    api::Me {
        id: 1,
        name: "sam".into(),
        needs_name: false,
        email: "sam@example.com".into(),
        hidden: false,
        imported: true,
        identities: Vec::new(),
    }
}

fn online() -> Tracker {
    Tracker {
        server: Some(SERVER.into()),
        ..Default::default()
    }
}

fn signed_in() -> Tracker {
    let mut t = online();
    t.session = Some("s1".into());
    t.session_read = true;
    t.me = Some(me());
    t
}

fn problem(error: &str) -> Problem {
    Problem {
        error: error.into(),
        message: format!("{error} happened"),
        tries_left: None,
    }
}

fn can(id: i64, flavour: &str, rarity: Rarity) -> api::Can {
    api::Can {
        id,
        flavour: flavour.into(),
        at: 100 + id,
        rarity,
        seed: 7,
        legacy: false,
    }
}

fn own() -> FoundIdentity {
    FoundIdentity {
        source: OWN_SOURCE,
        name: "Sam".into(),
        uid: UID.into(),
        linked: false,
        here: true,
    }
}

/// Walks to the Code step for sam@example.com.
fn at_code(t: &mut Tracker) {
    t.connect(None);
    t.act(Action::SendCode("sam@example.com".into()));
    t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
}

#[test]
fn without_a_server_nothing_is_asked() {
    let mut t = Tracker::default();
    assert!(t.connect(Some("old".into())).is_empty());
    assert_eq!(t.gate, None);
    assert!(t.act(Action::SendCode("sam@example.com".into())).is_empty());
    assert!(t.show(Section::Leaderboard).is_empty());
}

#[test]
fn a_kept_session_opens_the_page_and_loads_the_collection() {
    let mut t = online();
    assert_eq!(t.connect(Some("s1".into())), OPENING);
    assert_eq!(t.gate, None);
    assert!(t.loading);
    t.answer(Answer::Cans(Ok(api::Cans {
        cans: vec![can(1, "original", Rarity::Rare)],
    })));
    assert!(!t.loading);
    assert_eq!(t.cans[0].rarity, Rarity::Rare);
    // Without one, signing in.
    let mut t = online();
    assert!(t.connect(None).is_empty());
    assert_eq!(t.gate, Some(Gate::Email));
}

/// Signing in happens in Settings, so its last step may still be open there.
#[test]
fn the_page_loads_the_collection_while_the_identity_step_is_open() {
    let mut t = signed_in();
    t.gate = Some(Gate::Identity(Vec::new()));
    assert_eq!(t.connect(None), OPENING);
    assert!(matches!(t.gate, Some(Gate::Identity(_))));
}

#[test]
fn a_collection_that_was_not_heard_of_yet_is_unknown_and_not_empty() {
    let none = || Answer::Cans(Ok(api::Cans { cans: Vec::new() }));
    let mut t = online();
    assert!(!t.unread(), "signing in shows no collection");
    t.connect(Some("s1".into()));
    assert!(t.unread());
    t.answer(none());
    assert!(!t.unread(), "nobody has added a can yet");

    // It can't be fetched, and stays unknown until a can goes through: then the server is
    // there, and has the others too.
    let mut t = online();
    t.connect(Some("s1".into()));
    t.answer(Answer::Cans(Err(problem(crate::backend_api::OFFLINE))));
    assert!(t.unread() && !t.loading);
    t.add_online(0, NOW);
    let next = t.answer(Answer::Added(Ok(can(3, "khaotic", Rarity::Rare))));
    let board = Effect::Leaderboard(Ranking::Month);
    assert_eq!(next, [Effect::Cans, board.clone()]);
    assert!(!t.unread(), "one of them is known");
    t.answer(Answer::Cans(Ok(api::Cans {
        cans: vec![can(1, "original", Rarity::Common)],
    })));
    assert_eq!(t.cans.iter().map(|can| can.id).collect::<Vec<_>>(), [1, 3]);
    t.add_online(0, NOW);
    let next = t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Rare))));
    assert_eq!(next, [board], "only where it got you");

    // Another account's cans are unknown again, and without a server none ever are.
    t.answer(Answer::Me(Err(problem(problem::SIGNED_OUT))));
    t.session = Some("s2".into());
    assert!(t.unread());
    assert!(!Tracker::default().unread());
}

#[test]
fn launch_asks_for_the_cans_of_a_kept_session_and_never_for_a_sign_in() {
    let mut t = online();
    assert!(t.warm().is_empty());
    assert_eq!(t.gate, None, "signing in waits for the page");
    t.session = Some("s1".into());
    assert_eq!(t.warm(), OPENING);
    // Offline at launch is nothing to report on a page nobody has opened.
    t.answer(Answer::Cans(Err(Problem {
        error: problem::SERVER.into(),
        message: "down".into(),
        tries_left: None,
    })));
    assert_eq!(t.notice, None);
    assert!(Tracker::default().warm().is_empty(), "no server, no call");
}

#[test]
fn a_code_goes_only_to_an_address_and_then_waits_for_the_answer() {
    let mut t = online();
    t.connect(None);
    assert!(t.act(Action::SendCode("sam".into())).is_empty());
    assert_eq!(
        t.act(Action::SendCode(" sam@example.com ".into())),
        [Effect::LoginStart("sam@example.com".into())]
    );
    assert!(t.busy);
    assert!(
        t.act(Action::SendCode("sam@example.com".into())).is_empty(),
        "one at a time"
    );
    t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
    assert_eq!(
        t.gate,
        Some(Gate::Code {
            email: "sam@example.com".into(),
            wrong: false,
            tries_left: None,
            resent: false,
            spent: false
        })
    );
}

#[test]
fn a_wrong_code_says_how_many_tries_are_left() {
    let mut t = online();
    at_code(&mut t);
    assert!(t.act(Action::CheckCode("12345".into())).is_empty());
    assert_eq!(
        t.act(Action::CheckCode("123456".into())),
        [Effect::LoginFinish {
            email: "sam@example.com".into(),
            code: "123456".into()
        }]
    );
    t.answer(Answer::LoginFinished(Err(Problem {
        tries_left: Some(3),
        ..problem(problem::WRONG_CODE)
    })));
    assert!(matches!(
        t.gate,
        Some(Gate::Code {
            wrong: true,
            tries_left: Some(3),
            ..
        })
    ));
    assert!(!t.busy);
    assert_eq!(t.session, None);

    // With none left, or run out, only a new one helps.
    let spent = |t: &Tracker| matches!(t.gate, Some(Gate::Code { spent: true, .. }));
    assert!(!spent(&t));
    for (error, tries_left) in [(problem::WRONG_CODE, Some(0)), (problem::EXPIRED, None)] {
        t.act(Action::CheckCode("123456".into()));
        t.answer(Answer::LoginFinished(Err(Problem {
            tries_left,
            ..problem(error)
        })));
        assert!(spent(&t), "{error}");
        t.act(Action::SendAgain);
        t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
        assert!(!spent(&t));
    }
}

#[test]
fn a_new_account_picks_a_username_before_the_identity_step() {
    let mut t = online();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let new = api::Me {
        name: "User 1".into(),
        needs_name: true,
        ..me()
    };
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: new,
    })));
    t.found(vec![own()]);
    assert_eq!(t.gate, Some(Gate::Name { asked: false }));
    // An address isn't one, and isn't sent.
    assert!(t.act(Action::SaveName("sam@example.com".into())).is_empty());
    assert!(t.gate_problem.is_some());
    assert_eq!(
        t.act(Action::SaveName(" Sam ".into())),
        [Effect::Name("Sam".into())]
    );
    assert!(
        t.act(Action::SaveName("Sam".into())).is_empty(),
        "one at a time"
    );
    t.act(Action::KeepName);
    assert_eq!(
        t.gate,
        Some(Gate::Name { asked: false }),
        "it is on its way"
    );
    t.answer(Answer::Named(Err(problem(problem::TAKEN))));
    assert_eq!(t.gate_problem.as_deref(), Some("taken happened"));
    assert_eq!(t.gate, Some(Gate::Name { asked: false }));
    t.act(Action::SaveName("Sam M".into()));
    t.answer(Answer::Named(Ok(api::Me {
        name: "Sam M".into(),
        ..me()
    })));
    assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
    assert_eq!(t.gate_problem, None);
    assert_eq!(t.me.unwrap().name, "Sam M");
}

#[test]
fn another_username_from_the_account() {
    let mut t = signed_in();
    t.section = Section::Leaderboard;
    t.act(Action::Rename);
    assert_eq!(t.gate, Some(Gate::Name { asked: true }));
    t.act(Action::KeepName);
    assert_eq!(t.gate, None);
    t.act(Action::Rename);
    assert!(
        t.act(Action::SaveName("sam".into())).is_empty(),
        "no change"
    );
    assert_eq!(t.gate, None);
    t.act(Action::Rename);
    t.act(Action::SaveName("Robin".into()));
    let renamed = api::Me {
        name: "Robin".into(),
        ..me()
    };
    assert_eq!(
        t.answer(Answer::Named(Ok(renamed))),
        [Effect::Leaderboard(t.ranking)],
        "your row has the old name"
    );
    assert_eq!(t.gate, None);
    t.act(Action::Rename);
    t.act(Action::SaveName("Kim".into()));
    t.answer(Answer::Named(Err(problem(problem::SIGNED_OUT))));
    assert_eq!(t.gate, Some(Gate::Email));
    assert!(!t.busy);
}

#[test]
fn send_again_and_another_address() {
    let mut t = online();
    at_code(&mut t);
    assert_eq!(
        t.act(Action::SendAgain),
        [Effect::LoginStart("sam@example.com".into())]
    );
    t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
    assert!(matches!(t.gate, Some(Gate::Code { resent: true, .. })));
    t.act(Action::OtherAddress);
    assert_eq!(t.gate, Some(Gate::Email));
    // A late answer to a request left behind changes nothing.
    t.answer(Answer::LoginStarted("sam@example.com".into(), Ok(())));
    assert_eq!(t.gate, Some(Gate::Email));
}

#[test]
fn a_right_code_without_passkeys_signs_in_and_offers_the_identity() {
    let mut t = online();
    t.found(vec![own()]);
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: me(),
    })));
    assert_eq!(
        effects,
        [
            Effect::Keep(Some("s1".into())),
            Effect::Flavours,
            Effect::Cans
        ]
    );
    assert_eq!(t.session.as_deref(), Some("s1"));
    assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
    assert_eq!(t.act(Action::Link(0)), [Effect::Link(UID.into())]);
    let mut linked = me();
    linked.identities.push(api::LinkedIdentity {
        uid: UID.into(),
        source: OWN_SOURCE.into(),
        linked_at: 5,
    });
    t.answer(Answer::Linked(UID.into(), Ok(linked)));
    assert_eq!(t.gate, None, "that was the last of signing in");
}

/// A new account is called what you are on the servers, and only asks where it can't be.
#[test]
fn the_nickname_becomes_the_username_by_itself() {
    let sign_in = |nickname: &str, needs_name: bool| {
        let mut t = online();
        t.nickname = nickname.into();
        t.found(vec![own()]);
        at_code(&mut t);
        t.act(Action::CheckCode("123456".into()));
        let me = api::Me { needs_name, ..me() };
        let session = "s1".into();
        let done = api::LoginFinished::SignedIn { session, me };
        let effects = t.answer(Answer::LoginFinished(Ok(done)));
        (t, effects)
    };
    let (mut t, effects) = sign_in(" Sam M ", true);
    let keep = Effect::Keep(Some("s1".into()));
    assert_eq!(effects[..2], [keep, Effect::Name("Sam M".into())]);
    assert!(t.naming && t.busy, "there is nothing to answer meanwhile");
    assert!(t.act(Action::SaveName("Other".into())).is_empty());
    t.answer(Answer::Named(Ok(me())));
    assert!(!t.naming && !t.busy);
    assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));

    // Somebody else has that one, so now it asks, and says why.
    let (mut t, _) = sign_in("Sam", true);
    t.answer(Answer::Named(Err(problem(problem::TAKEN))));
    assert!(!t.naming && !t.busy);
    assert_eq!(t.gate, Some(Gate::Name { asked: false }));
    assert_eq!(t.gate_problem.as_deref(), Some("taken happened"));
    let another = t.act(Action::SaveName("Sam M".into()));
    assert_eq!(another, [Effect::Name("Sam M".into())]);
    assert!(!t.naming, "it stays on screen until it is taken");

    let named = |effects: &[Effect]| effects.iter().any(|e| matches!(e, Effect::Name(_)));
    for unfit in ["", "sam@example.com"] {
        let (t, effects) = sign_in(unfit, true);
        assert!(!named(&effects) && !t.naming && !t.busy, "{unfit}");
        assert_eq!(t.gate, Some(Gate::Name { asked: false }));
    }
    let (t, effects) = sign_in("Sam M", false);
    assert!(!named(&effects), "an account that has one keeps it");
    assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
}

/// Signing in again with the identity linked before skips the step: nothing to do there.
#[test]
fn an_identity_linked_already_skips_its_step() {
    let mut linked = me();
    linked.identities.push(api::LinkedIdentity {
        uid: UID.into(),
        source: OWN_SOURCE.into(),
        linked_at: 5,
    });
    // Found before the sign-in ends.
    let mut t = online();
    t.found(vec![own()]);
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: linked.clone(),
    })));
    assert_eq!(t.gate, None);
    // Found only after it.
    let mut t = online();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: linked,
    })));
    assert_eq!(t.gate, Some(Gate::Identity(Vec::new())));
    t.found(vec![own()]);
    assert_eq!(t.gate, None);
}

/// With identities brought over from TeamSpeak there are several, each linked by itself or
/// all in turn. The step opens again later, for one that came after signing in.
#[test]
fn several_identities_are_linked_in_turn_and_the_step_opens_again() {
    let brought = |uid: &str| FoundIdentity {
        source: TEAMSPEAK_SOURCE,
        name: "Work".into(),
        uid: uid.into(),
        linked: false,
        here: true,
    };
    // The account with these linked, the last of them just now.
    let with = |uids: &[&str]| {
        let mut me = me();
        for uid in uids {
            me.identities.push(api::LinkedIdentity {
                uid: (*uid).into(),
                source: OWN_SOURCE.into(),
                linked_at: 5,
            });
        }
        Answer::Linked(uids.last().unwrap().to_string(), Ok(me))
    };
    let mut t = online();
    t.found(vec![own(), brought("b"), brought("c")]);
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: me(),
    })));
    assert_eq!(t.act(Action::Link(1)), [Effect::Link("b".into())]);
    assert!(t.act(Action::LinkAll).is_empty(), "one at a time");
    assert!(
        t.answer(with(&["b"])).is_empty(),
        "the press meanwhile did nothing"
    );
    assert_eq!(t.act(Action::LinkAll), [Effect::Link(UID.into())]);
    assert_eq!(t.answer(with(&["b", UID])), [Effect::Link("c".into())]);
    // One that is another account's is named and passed over, the rest still go.
    let taken = |uid: &str| {
        let problem = Problem {
            error: problem::TAKEN.into(),
            message: "taken".into(),
            tries_left: None,
        };
        Answer::Linked(uid.into(), Err(problem))
    };
    assert!(t.answer(taken("c")).is_empty());
    assert_eq!(t.gate_problem.as_deref(), Some("Work: taken"));
    t.found(vec![own(), brought("a"), brought("b"), brought("c")]);
    assert_eq!(t.act(Action::LinkAll), [Effect::Link("a".into())]);
    assert_eq!(t.gate_problem, None);
    assert_eq!(t.answer(taken("a")), [Effect::Link("c".into())]);
    assert_eq!(t.gate_problem.as_deref(), Some("Work: taken"));
    // Any other failure ends the round.
    let failed = |uid: &str| {
        let problem = Problem {
            error: problem::INVALID.into(),
            message: "no".into(),
            tries_left: None,
        };
        Answer::Linked(uid.into(), Err(problem))
    };
    t.answer(failed("c"));
    assert_eq!(t.gate_problem.as_deref(), Some("no"));
    t.found(vec![own(), brought("b"), brought("c")]);
    assert_eq!(t.act(Action::LinkAll), [Effect::Link("c".into())]);
    assert!(t.answer(with(&["b", UID, "c"])).is_empty());
    assert_eq!(t.gate, None, "that was the last of signing in");

    assert!(!t.identities_asked);
    assert_eq!(t.act(Action::Identities), [Effect::FindIdentity]);
    assert!(t.identities_asked);
    t.found(vec![own(), brought("d")]);
    let Some(Gate::Identity(found)) = &t.gate else {
        panic!("{:?}", t.gate)
    };
    assert!(found[0].linked && !found[1].linked);
    // Done while it is on its way: the account has it all the same.
    assert_eq!(t.act(Action::Link(1)), [Effect::Link("d".into())]);
    t.act(Action::Enter);
    assert!(t.answer(with(&["b", UID, "c", "d"])).is_empty());
    let linked = &t.me.as_ref().unwrap().identities;
    assert!(linked.iter().any(|identity| identity.uid == "d"));
    assert!(t.gate_problem.is_none() && t.gate.is_none());
    // What went wrong with one left that way isn't said of the next one.
    t.act(Action::Identities);
    t.found(vec![brought("e"), brought("f")]);
    t.act(Action::Link(0));
    t.act(Action::Enter);
    t.act(Action::Identities);
    assert_eq!(t.act(Action::Link(1)), [Effect::Link("f".into())]);
    assert!(t.answer(failed("e")).is_empty());
    assert!(t.gate_problem.is_none() && t.busy, "f is still on its way");
    t.answer(failed("f"));
    assert!(t.gate_problem.is_some() && !t.busy);
    t.act(Action::Enter);
    assert!(t.gate.is_none() && !t.identities_asked);
    // Signed out there is nothing to link to.
    t.act(Action::SignOut);
    assert!(t.act(Action::Identities).is_empty());
    assert_eq!(t.gate, Some(Gate::Email));
}

#[test]
fn a_linked_identity_can_be_unlinked_again() {
    let linked = || {
        let mut me = me();
        me.identities.push(api::LinkedIdentity {
            uid: UID.into(),
            source: OWN_SOURCE.into(),
            linked_at: 5,
        });
        me
    };
    let shown = |t: &Tracker| match &t.gate {
        Some(Gate::Identity(found)) => found[0].linked,
        gate => panic!("{gate:?}"),
    };
    let mut t = signed_in();
    t.me = Some(linked());
    t.act(Action::Identities);
    t.found(vec![own()]);
    assert!(shown(&t));
    assert_eq!(t.act(Action::Unlink(0)), [Effect::Unlink(UID.into())]);
    assert!(t.busy && t.linking == UID);
    assert!(t.act(Action::Link(0)).is_empty(), "one at a time");
    t.answer(Answer::Linked(UID.into(), Err(lost())));
    assert_eq!(t.gate_problem.as_deref(), Some("offline happened"));
    assert!(shown(&t) && !t.busy);
    t.act(Action::Unlink(0));
    assert!(t.answer(Answer::Linked(UID.into(), Ok(me()))).is_empty());
    assert!(!shown(&t) && !t.busy);
    assert_eq!(t.gate_problem, None);

    // Another computer did it before: the account says what it has.
    t.answer(Answer::Me(Ok(linked())));
    assert!(shown(&t));
    t.act(Action::Unlink(0));
    let gone = Answer::Linked(UID.into(), Err(problem(problem::NOT_FOUND)));
    assert_eq!(t.answer(gone), [Effect::Me]);
    t.answer(Answer::Me(Ok(me())));
    assert!(!shown(&t));
    assert_eq!(t.gate_problem, None);
    // The step stays: it was opened to look at them.
    t.answer(Answer::Me(Ok(linked())));
    assert!(shown(&t));
    assert!(t.act(Action::Unlink(9)).is_empty(), "no such row");
}

#[test]
fn what_other_computers_linked_is_listed_from_the_account_and_can_be_unlinked() {
    let mut account = me();
    for (uid, source) in [
        (UID, OWN_SOURCE),
        ("phone", OWN_SOURCE),
        ("old", TEAMSPEAK_SOURCE),
    ] {
        account.identities.push(api::LinkedIdentity {
            uid: uid.into(),
            source: source.into(),
            linked_at: 5,
        });
    }
    let rows = |t: &Tracker| match &t.gate {
        Some(Gate::Identity(found)) => found
            .iter()
            .map(|identity| (identity.uid.clone(), identity.linked, identity.here))
            .collect::<Vec<_>>(),
        gate => panic!("{gate:?}"),
    };
    // Signing in there is nothing to do with them, so that step still goes by itself.
    let mut t = online();
    t.found(vec![own()]);
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: account.clone(),
    })));
    assert_eq!(t.gate, None);

    t.act(Action::Identities);
    t.found(vec![own()]);
    let here = (UID.to_owned(), true, true);
    let phone = ("phone".to_owned(), true, false);
    assert_eq!(
        rows(&t),
        [here.clone(), phone.clone(), ("old".into(), true, false)]
    );
    assert!(t.act(Action::LinkAll).is_empty(), "nothing is left to link");
    assert_eq!(t.act(Action::Unlink(2)), [Effect::Unlink("old".into())]);
    account.identities.pop();
    t.answer(Answer::Linked("old".into(), Ok(account)));
    assert_eq!(rows(&t), [here, phone]);
}

#[test]
fn the_identity_is_looked_up_when_its_step_comes() {
    let mut t = online();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: me(),
    })));
    assert!(effects.contains(&Effect::FindIdentity));
    assert_eq!(t.gate, Some(Gate::Identity(Vec::new())));
    t.found(vec![own()]);
    assert_eq!(t.gate, Some(Gate::Identity(vec![own()])));
    // Skip stays possible.
    t.act(Action::Enter);
    assert_eq!(t.gate, None);
}

#[test]
fn a_passkey_is_waited_for_until_the_page_is_done() {
    let mut t = online();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::Passkey {
        ticket: "t1".into(),
        has_passkey: false,
    })));
    assert!(matches!(
        t.gate,
        Some(Gate::Passkey {
            step: PasskeyStep::Create,
            waiting: false,
            ..
        })
    ));
    let effects = t.act(Action::OpenPasskey);
    let Effect::Poll { generation, .. } = effects[1].clone() else {
        panic!("{effects:?}")
    };
    assert_eq!(
        effects,
        [
            Effect::Browse(format!("{SERVER}/passkey#ticket=t1")),
            Effect::Poll {
                ticket: "t1".into(),
                generation
            }
        ]
    );
    assert_eq!(
        t.answer(Answer::Polled(generation, Ok(api::Polled::Pending))),
        [Effect::Poll {
            ticket: "t1".into(),
            generation
        }]
    );
    let effects = t.answer(Answer::Polled(
        generation,
        Ok(api::Polled::Done {
            session: "s2".into(),
            me: me(),
        }),
    ));
    assert_eq!(effects[0], Effect::Keep(Some("s2".into())));
    assert!(matches!(t.gate, Some(Gate::Identity(_))));
}

/// A code for an account that has a passkey leads to using it, not to making another.
#[test]
fn after_a_code_an_account_with_a_passkey_uses_it() {
    let mut t = online();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    t.answer(Answer::LoginFinished(Ok(api::LoginFinished::Passkey {
        ticket: "t1".into(),
        has_passkey: true,
    })));
    assert!(matches!(
        t.gate,
        Some(Gate::Passkey {
            step: PasskeyStep::Confirm,
            waiting: false,
            ..
        })
    ));
    let effects = t.act(Action::OpenPasskey);
    assert_eq!(
        effects[0],
        Effect::Browse(format!("{SERVER}/passkey#ticket=t1"))
    );
    assert!(matches!(
        t.gate,
        Some(Gate::Passkey {
            step: PasskeyStep::Confirm,
            waiting: true,
            ..
        })
    ));
}

#[test]
fn cancel_stops_the_polling() {
    let mut t = online();
    t.connect(None);
    assert_eq!(t.act(Action::PasskeySignIn), [Effect::LoginPasskey]);
    let effects = t.answer(Answer::Ticket(Ok(api::Ticket {
        ticket: "t9".into(),
    })));
    assert!(
        matches!(effects[0], Effect::Browse(_)),
        "opens straight away"
    );
    let Effect::Poll { generation, .. } = effects[1].clone() else {
        panic!()
    };
    assert!(matches!(
        t.gate,
        Some(Gate::Passkey {
            step: PasskeyStep::SignIn,
            waiting: true,
            ..
        })
    ));
    t.act(Action::CancelPasskey);
    assert!(
        t.answer(Answer::Polled(generation, Ok(api::Polled::Pending)))
            .is_empty()
    );
    assert!(
        t.answer(Answer::Polled(
            generation,
            Ok(api::Polled::Done {
                session: "late".into(),
                me: me()
            })
        ))
        .is_empty()
    );
    assert_eq!(t.session, None);
}

#[test]
fn a_ticket_that_ran_out_starts_again() {
    let mut t = online();
    t.connect(None);
    t.act(Action::PasskeySignIn);
    let effects = t.answer(Answer::Ticket(Ok(api::Ticket { ticket: "t".into() })));
    let Effect::Poll { generation, .. } = effects[1].clone() else {
        panic!()
    };
    assert!(
        !t.answer(Answer::Polled(
            generation,
            Err(problem(crate::backend_api::OFFLINE))
        ))
        .is_empty(),
        "offline keeps asking"
    );
    t.answer(Answer::Polled(generation, Err(problem(problem::EXPIRED))));
    assert_eq!(t.gate, Some(Gate::Email));
    assert!(t.gate_problem.is_some());
}

#[test]
fn a_signed_out_answer_mid_session_returns_to_sign_in() {
    let mut t = signed_in();
    t.cans = vec![can(1, "original", Rarity::Common).into()];
    t.section = Section::Leaderboard;
    let effects = t.answer(Answer::Leaderboard(
        Ranking::Month,
        Err(problem(problem::SIGNED_OUT)),
    ));
    assert_eq!(effects, [Effect::Keep(None)]);
    assert_eq!(t.session, None);
    assert_eq!(t.gate, Some(Gate::Email));
    assert!(t.cans.is_empty());
    assert_eq!(t.section, Section::Overview);
    // Answers still on their way find nobody to change.
    t.answer(Answer::Cans(Ok(api::Cans {
        cans: vec![can(1, "original", Rarity::Common)],
    })));
    assert!(t.cans.is_empty());
}

#[test]
fn a_kept_session_the_server_ended_asks_to_sign_in() {
    let mut t = online();
    t.connect(Some("old".into()));
    assert_eq!(
        t.answer(Answer::Me(Err(problem(problem::SIGNED_OUT)))),
        [Effect::Keep(None)]
    );
    assert_eq!(t.gate, Some(Gate::Email));
    assert!(t.gate_problem.is_some());
    // Offline, the page carries on.
    let mut t = online();
    t.connect(Some("s1".into()));
    assert!(
        t.answer(Answer::Me(Err(problem(crate::backend_api::OFFLINE))))
            .is_empty()
    );
    assert_eq!(t.session.as_deref(), Some("s1"));
    assert_eq!(t.gate, None);
}

#[test]
fn a_can_is_added_when_the_server_answers_with_its_card() {
    let mut t = signed_in();
    let (index, _) = crate::monster::flavour_by_id("khaotic").unwrap();
    let effects = t.add_online(index, NOW);
    let [Effect::Add(add)] = &effects[..] else {
        panic!("{effects:?}")
    };
    assert_eq!(add.flavour, "khaotic");
    assert_eq!(add.key.len(), 32);
    assert!(t.add_online(index, NOW).is_empty(), "a request is out");
    assert!(t.cans.is_empty(), "nothing until the answer");
    t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Mythic))));
    assert_eq!(t.cans.len(), 1);
    assert_eq!(t.notice, Some(Notice::Added(Rarity::Mythic)));
    assert_eq!(t.selected.as_deref(), Some("can-4"));
    // The same can again, after a lost answer, isn't a second can.
    t.adding = true;
    t.answer(Answer::Added(Ok(can(4, "khaotic", Rarity::Mythic))));
    assert_eq!(t.cans.len(), 1);
    // Another key per tap.
    let Effect::Add(next) = &t.add_online(index, NOW)[0] else {
        panic!()
    };
    assert_ne!(next.key, add.key);
}

/// The key a tap on this flavour goes out under.
fn tap(t: &mut Tracker, flavour: usize, now: i64) -> String {
    match &t.add_online(flavour, now)[..] {
        [Effect::Add(add)] => add.key.clone(),
        effects => panic!("{effects:?}"),
    }
}

/// The collection as the server sends it.
fn sent(cans: &[api::Can]) -> Answer {
    Answer::Cans(Ok(api::Cans {
        cans: cans.to_vec(),
    }))
}

fn lost() -> Problem {
    problem(crate::backend_api::OFFLINE)
}

#[test]
fn a_can_tried_again_after_a_lost_answer_is_the_same_can() {
    let mut t = signed_in();
    t.answer(sent(&[]));
    let first = tap(&mut t, 0, NOW);
    // The server may have it, so the collection is asked for, and that fails too.
    assert_eq!(t.answer(Answer::Added(Err(lost()))), [Effect::Cans]);
    assert_eq!(t.notice, Some(Notice::Failed("offline happened".into())));
    assert!(!t.adding && !t.fresh);
    assert!(t.answer(Answer::Cans(Err(lost()))).is_empty());

    assert_eq!(tap(&mut t, 0, NOW + 60), first);
    let error = Answer::Added(Err(problem(problem::SERVER)));
    assert_eq!(t.answer(error), [Effect::Cans]);
    // A can of another flavour in between is its own.
    assert_ne!(tap(&mut t, 1, NOW + 70), first);
    let other = Answer::Added(Ok(can(8, "ultra-gold", Rarity::Rare)));
    let board = Effect::Leaderboard(Ranking::Month);
    let asked = [Effect::Cans, board.clone()];
    assert_eq!(t.answer(other), asked, "is the first one there?");
    assert!(std::mem::take(&mut t.fresh));

    assert_eq!(tap(&mut t, 0, NOW + 80), first);
    let saved = Answer::Added(Ok(can(7, "original", Rarity::Common)));
    assert_eq!(t.answer(saved), [board]);
    assert_eq!(t.notice, Some(Notice::Added(Rarity::Common)));
    assert_eq!(t.selected.as_deref(), Some("can-7"));
    assert!(t.fresh, "its card is opened");
    // Once it is there, the next one is another can.
    assert_ne!(tap(&mut t, 0, NOW + 90), first);

    // Long after a lost answer, a tap means a new can too.
    let mut t = signed_in();
    let first = tap(&mut t, 0, NOW);
    t.answer(Answer::Added(Err(lost())));
    assert_ne!(tap(&mut t, 0, NOW + SAME_CAN), first);
    // So it does in another account.
    t.answer(Answer::Added(Err(lost())));
    t.act(Action::SignOut);
    assert!(t.unanswered.is_empty());
}

#[test]
fn a_can_whose_answer_got_lost_is_opened_once_the_collection_has_it() {
    let at = |id, flavour: &str, at| api::Can {
        at,
        ..can(id, flavour, Rarity::Mythic)
    };
    let mut t = signed_in();
    t.answer(sent(&[at(3, "original", NOW - 30)]));
    let first = tap(&mut t, 0, NOW);
    t.answer(Answer::Added(Err(lost())));
    // It isn't there: the one from half a minute before is no answer to this tap.
    t.answer(sent(&[at(3, "original", NOW - 30)]));
    assert!(!t.fresh);
    assert!(matches!(t.notice, Some(Notice::Failed(_))));
    assert_eq!(tap(&mut t, 0, NOW + 60), first, "still the same can");
    t.answer(Answer::Added(Err(lost())));
    // The first try had made it.
    t.answer(sent(&[
        at(3, "original", NOW - 30),
        at(4, "khaotic", NOW - 5),
        at(5, "original", NOW + 1),
    ]));
    assert!(std::mem::take(&mut t.fresh), "its card is opened");
    assert_eq!(t.selected.as_deref(), Some("can-5"));
    assert_eq!(t.notice, Some(Notice::Added(Rarity::Mythic)));
    assert_ne!(tap(&mut t, 0, NOW + 120), first, "a second can is one");

    // With the collection unknown, one drunk long before isn't taken for it.
    let mut t = signed_in();
    tap(&mut t, 0, NOW);
    t.answer(Answer::Added(Err(lost())));
    t.answer(sent(&[at(3, "original", NOW - 3600)]));
    assert!(!t.fresh);
    assert_eq!(t.unanswered.len(), 1);

    // While another can is on its way, or a card is being opened, it is only counted.
    let mut t = signed_in();
    tap(&mut t, 0, NOW);
    t.answer(Answer::Added(Err(lost())));
    tap(&mut t, 1, NOW + 10);
    t.answer(sent(&[at(5, "original", NOW + 1)]));
    assert!(!t.fresh && t.adding);
    assert_eq!(t.unanswered.len(), 1, "the other one still has no answer");
}

#[test]
fn a_can_the_server_refuses_isnt_counted() {
    let mut t = signed_in();
    t.add_online(0, NOW);
    assert!(
        t.answer(Answer::Added(Err(problem(problem::SLOW_DOWN))))
            .is_empty()
    );
    assert!(t.unanswered.is_empty(), "it was an answer");
    assert!(t.cans.is_empty());
    assert!(!t.adding);
    assert_eq!(t.notice, Some(Notice::Failed("slow_down happened".into())));
    // No taps while a card opens.
    t.answer(Answer::Added(Ok(can(1, "original", Rarity::Common))));
    assert!(t.start_reveal("can-1".into(), false).is_some());
    assert!(t.add_online(0, NOW).is_empty());
}

#[test]
fn a_can_added_while_the_collection_was_on_its_way_stays_in_it() {
    let ids = |t: &Tracker| t.cans.iter().map(|can| can.id).collect::<Vec<_>>();
    let sent = |cans: &[i64]| {
        Answer::Cans(Ok(api::Cans {
            cans: cans
                .iter()
                .map(|id| can(*id, "original", Rarity::Common))
                .collect(),
        }))
    };
    let mut t = online();
    t.connect(Some("s1".into()));
    t.answer(sent(&[1, 2]));
    // Asked for again as the page opens, and a can added before that answer is here: the
    // server read the collection first, so its answer doesn't have the can.
    t.connect(Some("s1".into()));
    t.add_online(0, NOW);
    t.answer(Answer::Added(Ok(can(3, "khaotic", Rarity::Rare))));
    t.start_reveal("can-3".into(), false);
    t.answer(sent(&[1, 2]));
    assert_eq!(ids(&t), [1, 2, 3]);
    assert_eq!(t.selected.as_deref(), Some("can-3"));
    assert!(t.opens_here("can-3"), "its opening goes on");
    // The next answer that knows of it has it once.
    t.reveal = None;
    t.connect(Some("s1".into()));
    t.answer(sent(&[1, 2, 3]));
    assert_eq!(ids(&t), [1, 2, 3]);
    // And one the server no longer has goes, whoever took it out.
    t.connect(Some("s1".into()));
    t.answer(sent(&[1, 2]));
    assert_eq!(ids(&t), [1, 2]);
    assert_eq!(t.selected, None);
}

#[test]
fn the_cans_on_this_computer_are_sent_once() {
    let mut t = online();
    t.local = vec![Can {
        id: 1,
        flavour: "ultra-gold".into(),
        at: 50,
        rarity: Rarity::Legendary,
        seed: 3,
    }];
    let mut first = me();
    first.imported = false;
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: first,
    })));
    let Some(Effect::Import(import)) = effects.last() else {
        panic!("{effects:?}")
    };
    assert_eq!(
        import.cans,
        [api::ImportedCan {
            flavour: "ultra-gold".into(),
            at: 50,
            rarity: Rarity::Legendary,
            seed: 3
        }]
    );
    assert_eq!(
        t.answer(Answer::Imported(Ok(api::Imported { imported: 1 }))),
        [Effect::Cans]
    );
    assert!(t.me.as_ref().unwrap().imported);
    assert!(t.local_done);
    // Signing in again on an account that has them sends nothing.
    t.act(Action::SignOut);
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s2".into(),
        me: me(),
    })));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Import(_)))
    );
    assert_eq!(effects.last(), Some(&Effect::Cans));
    // Refused as taken (imported from another computer), it still loads the collection.
    let mut t = signed_in();
    t.local = old_cans();
    assert_eq!(
        t.answer(Answer::Imported(Err(problem(problem::TAKEN)))),
        [Effect::Cans]
    );
    assert!(!t.local_done, "the account has others");
}

/// Two cans from before there were accounts.
fn old_cans() -> Vec<Can> {
    let can = |id: i64, flavour: &str| Can {
        id,
        flavour: flavour.into(),
        at: 50 * id,
        rarity: Rarity::Legendary,
        seed: 3,
    };
    vec![can(1, "ultra-gold"), can(2, "original")]
}

/// The same cans as the server has them after the import.
fn as_imported(cans: &[Can], first: i64) -> Vec<api::Can> {
    let imported = cans.iter().zip(first..).map(|(can, id)| api::Can {
        id,
        flavour: can.flavour.clone(),
        at: can.at,
        rarity: can.rarity,
        seed: can.seed,
        legacy: true,
    });
    imported.collect()
}

#[test]
fn cans_that_couldnt_be_sent_go_as_soon_as_the_account_answers_again() {
    let empty = || api::Me {
        imported: false,
        ..me()
    };
    let mut t = online();
    t.local = old_cans();
    at_code(&mut t);
    t.act(Action::CheckCode("123456".into()));
    let effects = t.answer(Answer::LoginFinished(Ok(api::LoginFinished::SignedIn {
        session: "s1".into(),
        me: empty(),
    })));
    let Some(import @ Effect::Import(_)) = effects.last().cloned() else {
        panic!("{effects:?}")
    };
    assert!(t.answer(Answer::Me(Ok(empty()))).is_empty(), "on their way");
    assert_eq!(t.answer(Answer::Imported(Err(lost()))), [Effect::Cans]);
    let Some(Notice::Failed(said)) = &t.notice else {
        panic!("{:?}", t.notice)
    };
    assert!(said.contains("aren't in your account yet"), "{said}");
    assert!(!t.local_done);
    t.answer(sent(&[]));

    // The page opens again, or the app starts.
    assert_eq!(t.connect(None), OPENING);
    assert_eq!(t.answer(Answer::Me(Ok(empty()))), [import]);
    let done = Answer::Imported(Ok(api::Imported { imported: 2 }));
    assert_eq!(t.answer(done), [Effect::Cans]);
    assert_eq!(t.notice, None, "nothing keeps them back any more");
    assert!(t.local_done);
    assert!(t.answer(Answer::Me(Ok(me()))).is_empty());
    // Without any here there is nothing to send.
    t.local.clear();
    assert!(t.answer(Answer::Me(Ok(empty()))).is_empty());
}

#[test]
fn the_cans_on_this_computer_are_done_with_once_an_account_has_them_all() {
    let old = old_cans();
    // From an import whose answer was lost, or one before the file was put away.
    let mut t = signed_in();
    t.local.clone_from(&old);
    t.notice = Some(Notice::Failed("They aren't in your account yet.".into()));
    t.answer(sent(&as_imported(&old[..1], 4)));
    assert!(!t.local_done, "one is only here");
    assert!(matches!(t.notice, Some(Notice::Failed(_))));
    let mut all = as_imported(&old, 4);
    all.push(can(6, "khaotic", Rarity::Common));
    t.answer(sent(&all));
    assert!(t.local_done);
    assert_eq!(t.notice, None, "they are now");
    // The same day, but not the same card.
    let mut t = signed_in();
    t.local.clone_from(&old);
    all[0].seed += 1;
    t.answer(sent(&all));
    assert!(!t.local_done);
    // Signed out before the import was answered: the account has them all the same.
    t.act(Action::SignOut);
    let done = Answer::Imported(Ok(api::Imported { imported: 2 }));
    assert!(t.answer(done).is_empty());
    assert!(t.local_done);
    // None here is nothing to put away.
    let mut t = signed_in();
    t.answer(sent(&all));
    assert!(!t.local_done);
}

#[test]
fn the_leaderboard_comes_from_the_server_and_a_board_opens_from_it() {
    let mut t = signed_in();
    assert_eq!(
        t.show(Section::Leaderboard),
        [Effect::Leaderboard(Ranking::Month)]
    );
    let row = |user: i64, name: &str, cards: usize| api::LeaderboardRow {
        user,
        name: name.into(),
        you: user == 1,
        standing: Standing {
            cards,
            legendary: 0,
            flavours: 1,
        },
        months: Vec::new(),
    };
    t.answer(Answer::Leaderboard(
        Ranking::Month,
        Ok(api::Leaderboard {
            rows: vec![row(7, "robin", 9), row(1, "sam", 4)],
        }),
    ));
    assert!(!t.people_loading);
    assert_eq!(t.people[0].name, "robin");
    assert_eq!(t.people[0].standing.cards, 9);
    // An answer for a ranking no longer asked for is dropped.
    assert_eq!(
        t.rank(Ranking::Total),
        [Effect::Leaderboard(Ranking::Total)]
    );
    t.answer(Answer::Leaderboard(
        Ranking::Month,
        Ok(api::Leaderboard { rows: Vec::new() }),
    ));
    assert_eq!(t.people.len(), 2);

    assert_eq!(t.show(Section::Person(7)), [Effect::Person(7)]);
    assert_eq!(
        t.visit,
        Some(Visit {
            user: 7,
            name: "robin".into(),
            cans: None,
            problem: None
        })
    );
    t.answer(Answer::Person(
        7,
        Ok(api::Collection {
            user: 7,
            name: "robin".into(),
            cans: vec![can(1, "original", Rarity::Rare)],
        }),
    ));
    assert_eq!(t.visit.as_ref().unwrap().cans.as_ref().unwrap().len(), 1);
    // Hidden in the meantime.
    t.show(Section::Person(8));
    t.answer(Answer::Person(8, Err(problem(problem::NOT_FOUND))));
    assert!(t.visit.as_ref().unwrap().problem.is_some());
}

#[test]
fn hide_shows_at_once_and_goes_back_if_refused() {
    let mut t = signed_in();
    t.section = Section::Leaderboard;
    assert_eq!(t.hide(true), [Effect::Hide(true)]);
    assert!(t.hidden);
    let mut hidden = me();
    hidden.hidden = true;
    assert_eq!(
        t.answer(Answer::Hidden(true, Ok(hidden))),
        [Effect::Leaderboard(Ranking::Month)],
        "the board without you"
    );
    assert!(t.me.as_ref().unwrap().hidden);
    t.hide(false);
    assert!(!t.hidden);
    t.answer(Answer::Hidden(false, Err(problem(problem::SERVER))));
    assert!(t.hidden, "still hidden");
    assert!(t.people_problem.is_some());
}

#[test]
fn sign_out_forgets_the_session_and_ends_it_on_the_server() {
    let mut t = signed_in();
    t.cans = vec![can(1, "original", Rarity::Common).into()];
    assert_eq!(
        t.act(Action::SignOut),
        [Effect::Keep(None), Effect::SignOut("s1".into())]
    );
    assert_eq!(t.session, None);
    assert_eq!(t.me, None);
    assert!(t.cans.is_empty());
    assert_eq!(t.gate, Some(Gate::Email));
}

#[test]
fn an_account_deleted_without_an_answer_is_known_by_its_ended_session() {
    let signed_out = || Answer::Cans(Err(problem(problem::SIGNED_OUT)));
    let mut t = signed_in();
    t.act(Action::DeleteAccount);
    // Another request heard first that the session is over: the deletion's answer decides.
    assert!(t.answer(signed_out()).is_empty());
    assert!(t.session_ended().is_empty());
    assert!(t.deleting && t.session.is_some());
    assert_eq!(
        t.answer(Answer::Deleted(Ok(()))),
        [Effect::Keep(None)],
        "deleted"
    );
    assert!(t.deleted);

    // Its answer got lost. The account is asked for, and is gone.
    let mut t = signed_in();
    t.act(Action::DeleteAccount);
    assert_eq!(t.answer(Answer::Deleted(Err(lost()))), [Effect::Me]);
    assert!(t.account_problem.is_some() && !t.deleted && !t.deleting);
    assert!(t.answer(Answer::Me(Err(lost()))).is_empty());
    assert_eq!(t.session_ended(), [Effect::Keep(None)]);
    assert!(t.deleted);
    assert_eq!(t.gate, Some(Gate::Email));
    assert_eq!(t.gate_problem, None, "no session to sign in to again");
    // Deleted once more, that finds no account either.
    let mut t = signed_in();
    t.act(Action::DeleteAccount);
    t.answer(Answer::Deleted(Err(lost())));
    t.act(Action::DeleteAccount);
    t.answer(Answer::Deleted(Err(problem(problem::SIGNED_OUT))));
    assert!(t.deleted);

    // It is still there after all, and a session that ends later is only that.
    let mut t = signed_in();
    t.act(Action::DeleteAccount);
    t.answer(Answer::Deleted(Err(lost())));
    t.answer(Answer::Me(Ok(me())));
    t.answer(signed_out());
    assert!(!t.deleted && t.gate_problem.is_some());
    // So is one that had ended before the deletion reached the server: the account is there.
    let mut t = signed_in();
    t.act(Action::DeleteAccount);
    t.answer(Answer::Deleted(Err(problem(problem::SIGNED_OUT))));
    assert!(!t.deleted && t.gate_problem.is_some());
    assert_eq!(t.session, None);
}

#[test]
fn another_server_starts_from_nothing() {
    let mut t = signed_in();
    t.set_server(Some("https://other.example.com".into()));
    assert_eq!(t.session, None);
    assert!(!t.session_read);
    t.set_server(None);
    assert!(!t.online());
    assert_eq!(t.gate, None);
}

#[test]
fn a_server_address_must_be_a_web_address() {
    assert_eq!(server_address("  "), Ok(None));
    assert_eq!(
        server_address(" https://collection.example.com/ "),
        Ok(Some("https://collection.example.com".into()))
    );
    assert!(server_address("collection.example.com").is_err());
    assert!(server_address("https://").is_err());
    assert!(server_address("https://a b").is_err());
}

/// A failure is over when what failed works: reading the cans, or adding one.
#[test]
fn a_failed_load_ends_with_the_cans_and_a_failed_add_doesnt() {
    let cans = || Answer::Cans(Ok(api::Cans { cans: Vec::new() }));
    let offline = || problem(crate::backend_api::OFFLINE);
    let mut t = online();
    t.connect(Some("s1".into()));
    t.answer(Answer::Cans(Err(offline())));
    assert!(matches!(t.notice, Some(Notice::NotLoaded(_))));
    t.connect(None);
    t.answer(cans());
    assert_eq!(t.notice, None);

    t.add_online(0, NOW);
    t.answer(Answer::Added(Err(offline())));
    let failed = t.notice.clone();
    assert!(matches!(failed, Some(Notice::Failed(_))));
    t.answer(cans());
    assert_eq!(t.notice, failed, "that can is still not added");
    t.answer(Answer::Cans(Err(offline())));
    assert_eq!(t.notice, failed);

    // What was added is told once, not on every visit.
    t.notice = Some(Notice::Added(Rarity::Mythic));
    t.open(None);
    assert_eq!(t.notice, None);
}
