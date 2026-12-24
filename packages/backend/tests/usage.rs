//! Usage data: nothing without an agreement, each day once, only days that are over and add up,
//! nobody else's, and all of it gone when its owner says so.

mod common;

use axum::http::{Method, StatusCode};
use common::{Answer, START, Server};
use flexspeak_api::usage::{
    DEVICES, Day, FIRST_DAY, REPORT_BYTES, REPORT_DAYS, Usage, UsageAgreement, UsageDay,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const LAPTOP: &str = "0123456789abcdef0123456789abcdef";
const DESKTOP: &str = "fedcba9876543210fedcba9876543210";

/// A server on the last day of January, so a month of days can be sent.
fn server() -> Server {
    let server = Server::new(false);
    server.clock.advance(1_801_396_800 - START);
    server
}

fn day(number: i64) -> Day {
    FIRST_DAY.plus(number)
}

async fn agree(server: &Server, session: &str) -> String {
    let agreed = server
        .post("/v1/usage/agree", Some(session), json!({ "terms": 1 }))
        .await;
    assert_eq!(agreed.status, StatusCode::OK, "{:?}", agreed.body);
    let agreed: UsageAgreement = serde_json::from_value(agreed.body).unwrap();
    agreed.key
}

/// Sends days with these totals, all of it between eight and nine in the evening.
async fn report(
    server: &Server,
    session: &str,
    key: &str,
    device: &str,
    days: Vec<(Day, Value)>,
) -> Answer {
    let days = days
        .into_iter()
        .map(|(day, totals)| json!({ "day": day, "hours": { "20": totals } }))
        .collect();
    send(server, session, key, device, days).await
}

async fn send(server: &Server, session: &str, key: &str, device: &str, days: Vec<Value>) -> Answer {
    server
        .post(
            "/v1/usage",
            Some(session),
            json!({ "key": key, "device": device, "days": days }),
        )
        .await
}

async fn kept(server: &Server, session: &str) -> Usage {
    let kept = server.get("/v1/usage", session).await;
    assert_eq!(kept.status, StatusCode::OK, "{:?}", kept.body);
    serde_json::from_value(kept.body).unwrap()
}

#[tokio::test]
async fn nothing_is_kept_without_an_agreement() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    assert_eq!(
        kept(&server, &sam).await,
        Usage {
            agreement: None,
            days: vec![]
        }
    );
    let days = || vec![(day(0), json!({ "talk": 60 }))];
    let refused = report(&server, &sam, "", LAPTOP, days()).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.error(), "withdrawn");

    let key = agree(&server, &sam).await;
    let wrong = report(&server, &sam, "another", LAPTOP, days()).await;
    assert_eq!(wrong.error(), "withdrawn");
    let taken = report(&server, &sam, &key, LAPTOP, days()).await;
    assert_eq!(taken.body, json!({ "days": ["kept"] }));

    // Somebody else's agreement opens nothing.
    let (kim, _) = server.sign_in("kim@example.com").await;
    let foreign = report(&server, &kim, &key, LAPTOP, days()).await;
    assert_eq!(foreign.error(), "withdrawn");
    assert!(kept(&server, &kim).await.days.is_empty());
}

#[tokio::test]
async fn every_call_needs_a_session() {
    let server = server();
    for (method, path) in [
        (Method::GET, "/v1/usage"),
        (Method::POST, "/v1/usage"),
        (Method::DELETE, "/v1/usage"),
        (Method::POST, "/v1/usage/agree"),
    ] {
        for session in [None, Some("made-up")] {
            let body = json!({ "terms": 1, "key": "", "device": LAPTOP, "days": [] });
            let answer = server
                .send(method.clone(), path, session, None, Some(body))
                .await;
            assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }
}

#[tokio::test]
async fn an_agreement_is_noted_once_and_newer_terms_replace_it() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let first = kept(&server, &sam).await.agreement.unwrap();
    server.clock.advance(500);
    assert_eq!(agree(&server, &sam).await, key);
    assert_eq!(kept(&server, &sam).await.agreement.unwrap(), first);

    let newer = server
        .post("/v1/usage/agree", Some(&sam), json!({ "terms": 2 }))
        .await;
    let newer: UsageAgreement = serde_json::from_value(newer.body).unwrap();
    assert_eq!(
        newer,
        UsageAgreement {
            terms: 2,
            agreed_at: first.agreed_at + 500,
            key
        }
    );
    // An app from before those terms doesn't take them back.
    agree(&server, &sam).await;
    assert_eq!(kept(&server, &sam).await.agreement.unwrap(), newer);

    let none = server
        .post("/v1/usage/agree", Some(&sam), json!({ "terms": 0 }))
        .await;
    assert_eq!(none.error(), "invalid");
}

#[tokio::test]
async fn a_day_is_kept_once_and_never_changes() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let totals = json!({ "connected": 3000, "together": 2000, "talk": 900, "crowd": 4 });
    let first = report(
        &server,
        &sam,
        &key,
        LAPTOP,
        vec![(day(1), totals.clone()), (day(1), json!({ "talk": 1 }))],
    )
    .await;
    assert_eq!(first.body, json!({ "days": ["kept", "known"] }));
    for _ in 0..3 {
        let again = report(
            &server,
            &sam,
            &key,
            LAPTOP,
            vec![(day(1), json!({ "talk": 3000 }))],
        )
        .await;
        assert_eq!(again.body, json!({ "days": ["known"] }));
    }
    let days = kept(&server, &sam).await.days;
    assert_eq!(days.len(), 1);
    assert_eq!(serde_json::to_value(days[0].totals()).unwrap(), totals);
}

#[tokio::test]
async fn only_days_that_are_over_and_add_up_are_kept() {
    let server = Server::new(false);
    // One second before the 26th is over in the last place on earth.
    server.clock.advance(1_798_243_200 + 41 * 3600 - 1 - START);
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let fine = || json!({ "talk": 60 });
    let answer = report(
        &server,
        &sam,
        &key,
        LAPTOP,
        vec![
            (day(-1), fine()),
            (day(0), fine()),
            (day(1), json!({ "talk": 3601 })),
            (day(1), json!({ "together": 60 })),
            (day(1), json!({ "talk": 60, "window_titles": 7 })),
            (day(2), fine()),
            (day(4000), fine()),
        ],
    )
    .await;
    assert_eq!(
        answer.body,
        json!({ "days": [
            "refused", "kept", "refused", "refused", "kept", "early", "early",
        ] })
    );
    server.clock.advance(1);
    let later = report(&server, &sam, &key, LAPTOP, vec![(day(2), fine())]).await;
    assert_eq!(later.body, json!({ "days": ["kept"] }));

    let days = kept(&server, &sam).await.days;
    assert_eq!(
        days.iter().map(|d| d.day).collect::<Vec<_>>(),
        [day(0), day(1), day(2)]
    );
    assert_eq!(
        serde_json::to_value(days[1].totals()).unwrap(),
        json!({ "talk": 60 }),
        "a name nobody knows isn't kept"
    );

    // Past a year and a bit, a day is too old to arrive.
    server.clock.advance(400 * 86_400);
    let (sam, _) = server.sign_in("sam@example.com").await;
    let old = report(
        &server,
        &sam,
        &key,
        DESKTOP,
        vec![(day(0), fine()), (day(3), fine())],
    )
    .await;
    assert_eq!(old.body, json!({ "days": ["refused", "kept"] }));
}

#[tokio::test]
async fn a_report_that_isnt_one_is_turned_away() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let send = async |body: Value| server.post("/v1/usage", Some(&sam), body).await;
    let day = |day: &str, totals: Value| json!([{ "day": day, "hours": { "20": totals } }]);
    for (device, days) in [
        (
            "0123456789ABCDEF0123456789ABCDEF",
            day("2026-12-25", json!({})),
        ),
        ("my-laptop", day("2026-12-25", json!({}))),
        (LAPTOP, day("2026-12-32", json!({}))),
        (LAPTOP, day("2026-12-25", json!({ "talk": -5 }))),
        (LAPTOP, day("2026-12-25", json!({ "talk": 1.5 }))),
        (LAPTOP, day("2026-12-25", json!({ "talk": "a lot" }))),
        (LAPTOP, json!("2026-12-25")),
        (
            LAPTOP,
            json!([{ "day": "2026-12-25", "hours": { "noon": {} } }]),
        ),
        (LAPTOP, json!([{ "day": "2026-12-25", "people": ["ann="] }])),
        (
            LAPTOP,
            json!(vec![json!({ "day": "2026-12-25" }); REPORT_DAYS + 1]),
        ),
    ] {
        let answer = send(json!({ "key": key, "device": device, "days": days })).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{device} {days}");
        assert_eq!(answer.error(), "invalid");
    }
    assert!(kept(&server, &sam).await.days.is_empty());
}

#[tokio::test]
async fn several_computers_share_a_day() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    for (device, totals) in [
        (LAPTOP, json!({ "talk": 100, "crowd": 5, "mutes": 1 })),
        (DESKTOP, json!({ "talk": 50, "crowd": 3 })),
    ] {
        let answer = report(&server, &sam, &key, device, vec![(day(0), totals)]).await;
        assert_eq!(answer.body, json!({ "days": ["kept"] }));
    }
    let days = kept(&server, &sam).await.days;
    assert_eq!(days.len(), 1);
    assert_eq!(
        serde_json::to_value(days[0].totals()).unwrap(),
        json!({ "talk": 150, "crowd": 5, "mutes": 1 })
    );

    // Making up computers doesn't fill the disk.
    for number in 2..DEVICES + 3 {
        let device = format!("{number:032x}");
        let answer = report(
            &server,
            &sam,
            &key,
            &device,
            vec![(day(0), json!({ "talk": 3600 }))],
        )
        .await;
        let verdict = if number < DEVICES { "kept" } else { "refused" };
        assert_eq!(answer.body, json!({ "days": [verdict] }), "{number}");
    }
    assert_eq!(kept(&server, &sam).await.days[0].totals()["talk"], 3600);
}

/// Who somebody was with, and where, is there for them alone.
#[tokio::test]
async fn people_and_channels_come_back_to_their_account_only() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let (kim, _) = server.sign_in("kim@example.com").await;
    let key = agree(&server, &sam).await;
    agree(&server, &kim).await;
    let counted = |who: &str, together: u64| {
        json!({
            "day": day(0),
            "hours": { "20": { "connected": 3000, "together": 1500 } },
            "people": [
                { "who": who, "name": "Ann", "together": together, "watched": 0, "viewed": 0 }
            ],
            "rooms": [{
                "server": "server=", "server_name": "Home", "channel": 4, "name": "Lobby",
                "together": together
            }],
        })
    };
    let answer = send(&server, &sam, &key, LAPTOP, vec![counted("ann=", 1500)]).await;
    assert_eq!(answer.body, json!({ "days": ["kept"] }));
    // On the other computer, with someone for longer than anyone was there.
    let forged = send(&server, &sam, &key, DESKTOP, vec![counted("ann=", 1501)]).await;
    assert_eq!(forged.body, json!({ "days": ["refused"] }));
    let answer = send(&server, &sam, &key, DESKTOP, vec![counted("ben=", 700)]).await;
    assert_eq!(answer.body, json!({ "days": ["kept"] }));

    let days = kept(&server, &sam).await.days;
    let [day] = &days[..] else {
        panic!("{days:?}");
    };
    let people: Vec<_> = (day.people.iter())
        .map(|one| (one.who.as_str(), one.together))
        .collect();
    assert_eq!(people, [("ann=", 1500), ("ben=", 700)]);
    assert_eq!((day.rooms.len(), day.rooms[0].together), (1, 2200));
    assert!(kept(&server, &kim).await.days.is_empty());
}

/// The most a report can hold goes through, and more than that is cut off.
#[tokio::test]
async fn a_full_report_fits() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let name = "\u{1f3b5}".repeat(32);
    let full = |number: i64| {
        let totals: serde_json::Map<String, Value> = flexspeak_api::usage::Metric::ALL
            .iter()
            .map(|metric| (metric.id().into(), json!(metric.most())))
            .collect();
        let hours = (0..24).map(|hour| (hour.to_string(), json!(totals)));
        let numbered = |n: usize| format!("{n:04}{}", "\u{1f3b5}".repeat(31));
        json!({
            "day": day(number),
            "hours": hours.collect::<serde_json::Map<_, _>>(),
            "people": (0..100).map(|n| json!({
                "who": numbered(n), "name": name, "together": 86_400, "watched": 86_400,
                "viewed": 86_400,
            })).collect::<Vec<_>>(),
            "rooms": (0..30).map(|n| json!({
                "server": numbered(n), "server_name": name, "channel": n, "name": name,
                "together": 86_400,
            })).collect::<Vec<_>>(),
        })
    };
    let day: UsageDay = serde_json::from_value(full(0)).unwrap();
    day.check().unwrap();
    let days: Vec<Value> = (0..REPORT_DAYS as i64).map(full).collect();
    let size = serde_json::to_string(&days).unwrap().len();
    let answer = send(&server, &sam, &key, LAPTOP, days).await;
    assert_eq!(answer.status, StatusCode::OK, "{size} bytes");
    assert!(
        size > REPORT_BYTES / 4,
        "the limit is far off: {size} bytes"
    );

    let long = "x".repeat(REPORT_BYTES);
    let answer = send(&server, &sam, &key, LAPTOP, vec![json!(long)]).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn deleting_it_ends_the_agreement_on_every_computer() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let (kim, _) = server.sign_in("kim@example.com").await;
    let days = || vec![(day(0), json!({ "talk": 60 }))];
    let old = agree(&server, &sam).await;
    report(&server, &sam, &old, LAPTOP, days()).await;
    let kims = agree(&server, &kim).await;
    report(&server, &kim, &kims, LAPTOP, days()).await;

    let gone = server.delete("/v1/usage", &sam).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    assert_eq!(
        kept(&server, &sam).await,
        Usage {
            agreement: None,
            days: vec![]
        }
    );
    let late = report(&server, &sam, &old, DESKTOP, days()).await;
    assert_eq!(late.error(), "withdrawn");
    // Again is fine, and touches nobody else.
    assert_eq!(
        server.delete("/v1/usage", &sam).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(kept(&server, &kim).await.days.len(), 1);

    // Saying yes again is a new yes. The other computer's old key stays worthless.
    let new = agree(&server, &sam).await;
    assert_ne!(new, old);
    let late = report(&server, &sam, &old, DESKTOP, days()).await;
    assert_eq!(late.error(), "withdrawn");
}

#[tokio::test]
async fn deleting_the_account_takes_it_along() {
    let server = server();
    let (sam, id) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    report(
        &server,
        &sam,
        &key,
        LAPTOP,
        vec![(day(0), json!({ "talk": 60 }))],
    )
    .await;
    kept(&server, &sam).await;
    assert_eq!(
        server.delete("/v1/me", &sam).await.status,
        StatusCode::NO_CONTENT
    );
    let db = Connection::open(server.data_dir().join("flexspeak.sqlite")).unwrap();
    for table in ["usage_days", "usage_agreements", "users"] {
        let rows: i64 = db
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0, "{table}");
    }
    let hits: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM hits WHERE bucket IN (?1, ?2)",
            [format!("usage:{id}"), format!("usage-read:{id}")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hits, 0);
}

/// A request can be held open until the account it came from is gone, and the next account may
/// get the same number.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_held_past_the_accounts_end_changes_nothing() {
    use std::io::{Read, Write};
    let server = server();
    let address = server.listen().await;
    for path in ["usage/agree", "usage"] {
        let (sam, id) = server.sign_in("sam@example.com").await;
        let key = agree(&server, &sam).await;
        let body = match path {
            "usage" => json!({ "key": key, "device": LAPTOP, "days": [] }),
            _ => json!({ "terms": 1 }),
        }
        .to_string();
        let mut held = std::net::TcpStream::connect(address).unwrap();
        write!(
            held,
            "POST /v1/{path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {sam}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{{",
            body.len()
        )
        .unwrap();
        // Long enough for the session to be looked up.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        server.delete("/v1/me", &sam).await;
        let (kim, next) = server.sign_in("kim@example.com").await;
        assert_eq!(next, id);
        let agreed = agree(&server, &kim).await;
        held.write_all(&body.as_bytes()[1..]).unwrap();
        let mut answer = String::new();
        held.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 401 "), "{answer}");
        let kept = kept(&server, &kim).await;
        assert_eq!(kept.agreement.unwrap().key, agreed);
        assert_eq!(kept.days, []);
        server.delete("/v1/me", &kim).await;
    }
}

#[tokio::test]
async fn reading_too_often_is_slowed_down_and_leaves_sending_alone() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let read = async || server.get("/v1/usage", &sam).await.status;
    while read().await == StatusCode::OK {}
    assert_eq!(read().await, StatusCode::TOO_MANY_REQUESTS);
    let sent = report(&server, &sam, &key, LAPTOP, vec![]).await;
    assert_eq!(sent.status, StatusCode::OK, "{:?}", sent.body);
    server.clock.advance(3601);
    assert_eq!(read().await, StatusCode::OK);
}

#[tokio::test]
async fn a_runaway_app_is_slowed_down() {
    let server = server();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = agree(&server, &sam).await;
    let send = async || report(&server, &sam, &key, LAPTOP, vec![]).await.status;
    for _ in 1..60 {
        assert_eq!(send().await, StatusCode::OK);
    }
    assert_eq!(send().await, StatusCode::TOO_MANY_REQUESTS);
    server.clock.advance(3601);
    assert_eq!(send().await, StatusCode::OK);
}
