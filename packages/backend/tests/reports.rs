//! Problem reports: taken from anyone, once each, in small numbers, and gone after a while.

mod common;

use axum::http::{Method, StatusCode};
use common::{Answer, Server};
use rusqlite::Connection;
use serde_json::{Value, json};

const DEVICE: &str = "0123456789abcdef0123456789abcdef";

fn run(id: &str) -> Value {
    json!({
        "id": id, "day": "2026-12-24", "version": "0.1.0", "build": "178", "os": "Windows 11",
        "arch": "x86_64", "cpu": "Ryzen", "cores": 16, "memory_mb": 32000, "minutes": 90,
        "end": "crashed", "watches": 1, "shares": 0,
        "crash": {
            "code": "0xc0000005", "thread": "main", "place": "Flexspeak.exe+0x4a4d611",
            "stack": ["Flexspeak.exe+0x4a4d611"],
        },
    })
}

async fn send(server: &Server, ip: &str, device: &str, runs: Vec<Value>) -> Answer {
    let body = json!({ "device": device, "runs": runs });
    server
        .send(Method::POST, "/v1/reports", None, Some(ip), Some(body))
        .await
}

fn kept(server: &Server) -> Vec<Value> {
    let db = Connection::open(server.data_dir().join("flexspeak.sqlite")).unwrap();
    db.prepare("SELECT data FROM reports ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|data| serde_json::from_str(&data.unwrap()).unwrap())
        .collect()
}

#[tokio::test]
async fn a_report_is_kept_once_and_only_what_belongs_in_it() {
    let server = Server::new(false);
    let mut told = run("00000000000000aa");
    told["window_title"] = json!("a letter to Mara");
    let first = send(&server, "1.1.1.1", DEVICE, vec![told.clone()]).await;
    assert_eq!(first.status, StatusCode::NO_CONTENT, "{:?}", first.body);
    let again = send(
        &server,
        "1.1.1.1",
        DEVICE,
        vec![told, run("00000000000000bb")],
    )
    .await;
    assert_eq!(again.status, StatusCode::NO_CONTENT);
    assert_eq!(
        kept(&server),
        [run("00000000000000aa"), run("00000000000000bb")]
    );
}

#[tokio::test]
async fn what_isnt_a_report_is_turned_away() {
    let server = Server::new(false);
    let mut long = run("00000000000000aa");
    long["os"] = json!("x".repeat(1000));
    let mut unknown = run("00000000000000aa");
    unknown["end"] = json!("exploded");
    let many: Vec<Value> = (0..11).map(|n| run(&format!("{n:016x}"))).collect();
    for (device, runs) in [
        ("me", vec![run("00000000000000aa")]),
        (DEVICE, vec![run("aa")]),
        (DEVICE, vec![long]),
        (DEVICE, vec![unknown]),
        (DEVICE, vec![json!({})]),
        (DEVICE, many),
    ] {
        let answer = send(&server, "1.1.1.1", device, runs).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
        assert_eq!(answer.error(), "invalid");
    }
    let huge = send(
        &server,
        "1.1.1.1",
        DEVICE,
        vec![json!({ "id": "x".repeat(300_000) })],
    )
    .await;
    assert_eq!(huge.status, StatusCode::BAD_REQUEST);
    assert!(kept(&server).is_empty());
}

#[tokio::test]
async fn one_address_cant_flood_it_and_others_still_get_through() {
    let server = Server::new(false);
    // Runs count, not calls: three full reports, or thirty small ones.
    for call in 0..3 {
        let runs = (0..10).map(|n| run(&format!("{:016x}", call * 10 + n)));
        let answer = send(&server, "1.1.1.1", DEVICE, runs.collect()).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT);
    }
    let flood = send(&server, "1.1.1.1", DEVICE, vec![run("ffffffffffffffff")]).await;
    assert_eq!(flood.status, StatusCode::TOO_MANY_REQUESTS);
    let other = send(&server, "2.2.2.2", DEVICE, vec![run("ffffffffffffffff")]).await;
    assert_eq!(other.status, StatusCode::NO_CONTENT);
    server.clock.advance(3601);
    let later = send(&server, "1.1.1.1", DEVICE, vec![run("eeeeeeeeeeeeeeee")]).await;
    assert_eq!(later.status, StatusCode::NO_CONTENT);
    assert_eq!(kept(&server).len(), 32);

    // Another address of the same IPv6 network is the same caller.
    for n in 0..30 {
        let ip = format!("2001:db8:1:2::{n:x}");
        let answer = send(&server, &ip, DEVICE, vec![run("eeeeeeeeeeeeeeee")]).await;
        assert_eq!(answer.status, StatusCode::NO_CONTENT);
    }
    let again = vec![run("eeeeeeeeeeeeeeee")];
    let same = send(&server, "2001:db8:1:2:ffff::1", DEVICE, again.clone()).await;
    assert_eq!(same.status, StatusCode::TOO_MANY_REQUESTS);
    let next = send(&server, "2001:db8:1:3::1", DEVICE, again).await;
    assert_eq!(next.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_run_too_big_to_keep_is_left_out_alone() {
    let server = Server::new(false);
    let mut big = run("00000000000000aa");
    let codes = vec!["x".repeat(240); 60];
    big["problems"] = json!(vec![
        json!({ "what": "Watch", "codes": codes, "times": 1 });
        10
    ]);
    let answer = send(
        &server,
        "1.1.1.1",
        DEVICE,
        vec![big, run("00000000000000bb")],
    )
    .await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT);
    assert_eq!(kept(&server), [run("00000000000000bb")]);
}

#[tokio::test]
async fn reports_go_after_ninety_days() {
    let server = Server::new(false);
    send(&server, "1.1.1.1", DEVICE, vec![run("00000000000000aa")]).await;
    server.clock.advance(60 * 86_400);
    send(&server, "1.1.1.1", DEVICE, vec![run("00000000000000bb")]).await;
    server.clock.advance(30 * 86_400);
    // Any sign-in sweeps, as the server does by itself every ten minutes.
    server.sign_in("sam@example.com").await;
    assert_eq!(kept(&server), [run("00000000000000bb")]);
}
