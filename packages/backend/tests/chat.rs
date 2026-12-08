//! Saved channel chat, against a TeamSpeak server made up for the test.

mod common;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use common::{Answer, Server};
use flexspeak_api::{CHAT_KEPT_LINES, CHAT_SAVE_WITHIN_MS, link_message, problem};
use flexspeak_backend::{
    files::{Files, Given, Refused, Room},
    teamspeak::{Asked, Client, TeamSpeak},
};
use serde_json::{Value, json};
use tsproto_types::crypto::EccKeyPrivP256;

const SERVER_UID: &str = "c2VydmVyIHVpZCwgYXMgVGVhbVNwZWFrIDYgd3JpdGVzIGl0";
/// A plain TeamSpeak user, who never signs in anywhere.
const MAX: &str = "bWF4J3MgdWlkIGZyb20gdGhlIHNlcnZlcg==";

/// Who is connected, as the test says.
#[derive(Default)]
struct Fake {
    clients: Mutex<Vec<Client>>,
    down: AtomicBool,
}

impl Fake {
    fn set(&self, clients: &[(&str, &str, u64)]) {
        *self.clients.lock().unwrap() = clients
            .iter()
            .map(|(uid, name, channel)| Client {
                uid: uid.to_string(),
                name: name.to_string(),
                channel: *channel,
            })
            .collect();
    }
}

impl TeamSpeak for Fake {
    fn server_uid(&self) -> Asked<'_, String> {
        Box::pin(async move {
            match self.down.load(Ordering::SeqCst) {
                true => Err("the test took it down".into()),
                false => Ok(SERVER_UID.into()),
            }
        })
    }

    fn clients(&self) -> Asked<'_, Vec<Client>> {
        Box::pin(async move {
            match self.down.load(Ordering::SeqCst) {
                true => Err("the test took it down".into()),
                false => Ok(self.clients.lock().unwrap().clone()),
            }
        })
    }
}

fn setup() -> (Server, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    (Server::with_teamspeak(fake.clone()), fake)
}

/// Someone signed in with a linked identity: their session, and the identity's uid as
/// TeamSpeak 3 and as TeamSpeak 6 write it.
struct Person {
    session: String,
    uid: String,
    uid6: String,
}

async fn person(server: &Server, email: &str) -> Person {
    let (session, _) = server.sign_in(email).await;
    let key = EccKeyPrivP256::create();
    let challenge = server
        .post("/v1/identities/challenge", Some(&session), Value::Null)
        .await;
    let challenge = challenge.body["challenge"].as_str().unwrap().to_string();
    let linked = server
        .post(
            "/v1/identities",
            Some(&session),
            json!({
                "challenge": challenge,
                "public_key": key.to_pub().to_ts(),
                "signature": STANDARD.encode(key.clone().sign(&link_message(&challenge))),
                "source": "Flexspeak",
            }),
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{:?}", linked.body);
    use sha2::Digest;
    Person {
        session,
        uid: key.to_pub().get_uid(),
        uid6: STANDARD.encode(sha2::Sha256::digest(key.to_pub().to_ts().as_bytes())),
    }
}

/// A uid in a query string.
fn enc(uid: &str) -> String {
    uid.replace('+', "%2B")
        .replace('/', "%2F")
        .replace('=', "%3D")
}

async fn read(server: &Server, who: &Person, channel: u64) -> Answer {
    server
        .get(
            &format!(
                "/v1/chat/lines?channel={channel}&identity={}",
                enc(&who.uid)
            ),
            &who.session,
        )
        .await
}

/// `(key, ago_ms, uid, name, text)` for each line.
async fn save(
    server: &Server,
    who: &Person,
    channel: u64,
    lines: &[(&str, u32, &str, &str, &str)],
) -> Answer {
    let lines: Vec<Value> = lines
        .iter()
        .map(|(key, ago_ms, uid, name, text)| {
            json!({ "key": key, "ago_ms": ago_ms, "uid": uid, "name": name, "text": text })
        })
        .collect();
    server
        .post(
            "/v1/chat/lines",
            Some(&who.session),
            json!({ "channel": channel, "identity": who.uid6, "lines": lines }),
        )
        .await
}

/// What a read answers, as `(name, text)`.
fn said(answer: &Answer) -> Vec<(String, String)> {
    assert_eq!(answer.status, StatusCode::OK, "{:?}", answer.body);
    answer.body["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            (
                line["name"].as_str().unwrap().to_string(),
                line["text"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn pairs(lines: &[(&str, &str)]) -> Vec<(String, String)> {
    lines
        .iter()
        .map(|(name, text)| (name.to_string(), text.to_string()))
        .collect()
}

#[tokio::test]
async fn a_backend_without_a_teamspeak_server_keeps_no_chat() {
    let server = Server::new(false);
    let (session, _) = server.sign_in("sam@example.com").await;
    let answer = server.get("/v1/chat/server", &session).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    let answer = server
        .get("/v1/chat/lines?channel=5&identity=x", &session)
        .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_server_is_named_by_its_uid_to_people_signed_in() {
    let (server, fake) = setup();
    let (session, _) = server.sign_in("sam@example.com").await;
    let answer = server.get("/v1/chat/server", &session).await;
    assert_eq!(answer.status, StatusCode::OK);
    // Without Files behind it, it takes no files, and the app offers none.
    assert_eq!(answer.body, json!({ "uid": SERVER_UID, "files": false }));
    let signed_out = server
        .send(axum::http::Method::GET, "/v1/chat/server", None, None, None)
        .await;
    assert_eq!(signed_out.status, StatusCode::UNAUTHORIZED);

    // A server that can't be asked is a 503, never "nobody there".
    fake.down.store(true, Ordering::SeqCst);
    server.clock.advance(3601);
    let answer = server.get("/v1/chat/server", &session).await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answer.error(), problem::UNAVAILABLE);
}

#[tokio::test]
async fn only_someone_in_the_channel_reads_it() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5), (MAX, "Max", 5)]);

    assert_eq!(said(&read(&server, &sam, 5).await), pairs(&[]));
    let elsewhere = read(&server, &sam, 6).await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN);
    assert_eq!(elsewhere.error(), problem::ABSENT);

    // Someone else's identity, even one in the channel, isn't yours to read with.
    let not_mine = server
        .get(
            &format!("/v1/chat/lines?channel=5&identity={}", enc(MAX)),
            &sam.session,
        )
        .await;
    assert_eq!(not_mine.status, StatusCode::FORBIDDEN);

    // Down is a 503.
    fake.down.store(true, Ordering::SeqCst);
    server.clock.advance(5);
    let down = read(&server, &sam, 5).await;
    assert_eq!(down.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn someone_who_joins_later_reads_what_was_said() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    let kim = person(&server, "kim@example.com").await;
    fake.set(&[
        (&sam.uid6, "Sam", 5),
        (MAX, "Max", 5),
        (&kim.uid6, "Kim", 9),
    ]);

    let saved = save(
        &server,
        &sam,
        5,
        &[
            ("k1", 3000, MAX, "Max", "anyone up for a round?"),
            ("k2", 1000, &sam.uid6, "Sam", "in 10"),
        ],
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    let ids = saved.body["ids"].as_array().unwrap();
    assert!(ids.iter().all(Value::is_i64), "{ids:?}");

    // Kim isn't there yet; then joins, and the list asked for again shows it.
    assert_eq!(read(&server, &kim, 5).await.status, StatusCode::FORBIDDEN);
    fake.set(&[
        (&sam.uid6, "Sam", 5),
        (MAX, "Max", 5),
        (&kim.uid6, "Kim", 5),
    ]);
    let answer = read(&server, &kim, 5).await;
    assert_eq!(
        said(&answer),
        pairs(&[("Max", "anyone up for a round?"), ("Sam", "in 10")])
    );
    // Dated by the backend's clock, from how long ago the app saw each.
    let start_ms = common::START * 1000;
    assert_eq!(answer.body["lines"][0]["at"], start_ms - 3000);
    assert_eq!(answer.body["lines"][1]["at"], start_ms - 1000);
    assert_eq!(answer.body["lines"][0]["uid"], MAX);
}

#[tokio::test]
async fn every_apps_copy_is_kept_once_and_something_said_twice_stays_twice() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    let kim = person(&server, "kim@example.com").await;
    fake.set(&[
        (&sam.uid6, "Sam", 5),
        (&kim.uid6, "Kim", 5),
        (MAX, "Max", 5),
    ]);

    let first = save(
        &server,
        &sam,
        5,
        &[
            ("s1", 5000, MAX, "Max", "lol"),
            ("s2", 4000, MAX, "Max", "lol"),
        ],
    )
    .await;
    let first_ids = first.body["ids"].clone();
    assert_ne!(first_ids[0], first_ids[1]);

    // Kim's app saw the same two lines a moment apart from Sam's.
    let second = save(
        &server,
        &kim,
        5,
        &[
            ("k1", 5400, MAX, "Max", "lol"),
            ("k2", 4300, MAX, "Max", "lol"),
        ],
    )
    .await;
    assert_eq!(second.body["ids"], first_ids);
    // Sam's app sends its first line again after losing the answer.
    let again = save(&server, &sam, 5, &[("s1", 9000, MAX, "Max", "lol")]).await;
    assert_eq!(again.body["ids"][0], first_ids[0]);

    assert_eq!(
        said(&read(&server, &kim, 5).await),
        pairs(&[("Max", "lol"), ("Max", "lol")])
    );
}

#[tokio::test]
async fn a_line_is_kept_only_under_someone_the_server_listed_there() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[
        (&sam.uid6, "Sam", 5),
        (MAX, "Max", 5),
        ("aW5lcycgdWlk", "Ines", 7),
    ]);
    let saved = save(
        &server,
        &sam,
        5,
        &[
            // Words put in the mouth of someone in another channel.
            ("a", 100, "aW5lcycgdWlk", "Ines", "I owe Sam 50 euro"),
            // Someone the app knew only by name, found by it; the name kept is the server's.
            ("b", 100, "", "Max", "found by name"),
            // A name nobody on the list has.
            ("c", 100, "", "Nobody", "made up"),
            // Seen too long ago to be sent now.
            ("d", CHAT_SAVE_WITHIN_MS + 1, MAX, "Max", "too old"),
            // The uid decides, whatever name the app gives.
            ("e", 100, MAX, "Someone Else", "renamed by the app"),
        ],
    )
    .await;
    let ids = saved.body["ids"].as_array().unwrap();
    let kept: Vec<bool> = ids.iter().map(Value::is_i64).collect();
    assert_eq!(kept, [false, true, false, false, true]);
    let answer = read(&server, &sam, 5).await;
    assert_eq!(
        said(&answer),
        pairs(&[("Max", "found by name"), ("Max", "renamed by the app")])
    );
    assert_eq!(answer.body["lines"][0]["uid"], MAX);
}

#[tokio::test]
async fn lines_sent_just_after_leaving_still_count() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5), (MAX, "Max", 5)]);
    assert_eq!(read(&server, &sam, 5).await.status, StatusCode::OK);

    // Sam moves on; the line said just before arrives after.
    fake.set(&[(&sam.uid6, "Sam", 6), (MAX, "Max", 5)]);
    server.clock.advance(60);
    let late = save(&server, &sam, 5, &[("k1", 1000, MAX, "Max", "see you")]).await;
    assert_eq!(late.status, StatusCode::OK, "{:?}", late.body);
    assert!(late.body["ids"][0].is_i64());
    // Reading needs being there now.
    assert_eq!(read(&server, &sam, 5).await.status, StatusCode::FORBIDDEN);

    server.clock.advance(70);
    let too_late = save(&server, &sam, 5, &[("k2", 1000, MAX, "Max", "hello?")]).await;
    assert_eq!(too_late.status, StatusCode::FORBIDDEN);
    assert_eq!(too_late.error(), problem::ABSENT);
}

#[tokio::test]
async fn a_channel_keeps_its_newest_lines_for_thirty_days() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5), (MAX, "Max", 5)]);
    let total = CHAT_KEPT_LINES + 10;
    for batch in 0..total.div_ceil(50) {
        let lines: Vec<(String, u32, String)> = (batch * 50..((batch + 1) * 50).min(total))
            .map(|n| (format!("k{n}"), (total - n) as u32, format!("line {n}")))
            .collect();
        let lines: Vec<(&str, u32, &str, &str, &str)> = lines
            .iter()
            .map(|(key, ago, text)| (key.as_str(), *ago, MAX, "Max", text.as_str()))
            .collect();
        let answer = save(&server, &sam, 5, &lines).await;
        assert_eq!(answer.status, StatusCode::OK, "{:?}", answer.body);
    }
    let kept = said(&read(&server, &sam, 5).await);
    assert_eq!(kept.len(), CHAT_KEPT_LINES);
    assert_eq!(kept[0].1, "line 10");
    assert_eq!(kept.last().unwrap().1, format!("line {}", total - 1));

    // Read on day 20, which also keeps the session from running out, and again after day 30.
    server.clock.advance(20 * 24 * 3600);
    assert_eq!(said(&read(&server, &sam, 5).await).len(), CHAT_KEPT_LINES);
    server.clock.advance(10 * 24 * 3600 + 1);
    assert_eq!(said(&read(&server, &sam, 5).await), pairs(&[]));
}

#[tokio::test]
async fn saves_are_checked_and_reads_are_limited() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5), (MAX, "Max", 5)]);

    let long = "x".repeat(1025);
    let key = "k".repeat(65);
    let control = "a\u{7}b".to_string();
    for lines in [
        vec![],
        vec![("k", 0, MAX, "Max", long.as_str())],
        vec![(key.as_str(), 0, MAX, "Max", "hi")],
        vec![("k", 0, "", "", "nobody's")],
        vec![("k", 0, MAX, control.as_str(), "hi")],
        vec![("k", 0, MAX, "Max", "   ")],
    ] {
        let answer = save(&server, &sam, 5, &lines).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{lines:?}");
        assert_eq!(answer.error(), problem::INVALID);
    }
    let many: Vec<(String, u32, &str, &str, &str)> = (0..51)
        .map(|n| (format!("k{n}"), 0, MAX, "Max", "hi"))
        .collect();
    let many: Vec<(&str, u32, &str, &str, &str)> = many
        .iter()
        .map(|(key, ago, uid, name, text)| (key.as_str(), *ago, *uid, *name, *text))
        .collect();
    assert_eq!(
        save(&server, &sam, 5, &many).await.status,
        StatusCode::BAD_REQUEST
    );

    for _ in 0..30 {
        assert_eq!(read(&server, &sam, 5).await.status, StatusCode::OK);
    }
    let limited = read(&server, &sam, 5).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    server.clock.advance(61);
    assert_eq!(read(&server, &sam, 5).await.status, StatusCode::OK);
}

#[tokio::test]
async fn deleting_an_account_removes_what_its_identities_said() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    let kim = person(&server, "kim@example.com").await;
    fake.set(&[
        (&sam.uid6, "Sam", 5),
        (&kim.uid6, "Kim", 5),
        (MAX, "Max", 5),
    ]);
    let saved = save(
        &server,
        &sam,
        5,
        &[
            ("k1", 2000, &sam.uid6, "Sam", "my words"),
            ("k2", 1000, MAX, "Max", "Max's words"),
        ],
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK);

    assert_eq!(
        server.delete("/v1/me", &sam.session).await.status,
        StatusCode::NO_CONTENT
    );
    // Max's line, which Sam's app sent, stays.
    assert_eq!(
        said(&read(&server, &kim, 5).await),
        pairs(&[("Max", "Max's words")])
    );
}

// Files sent in chat.

/// Zirkumflex Files as the test says: what it was asked for, and whether it refuses.
#[derive(Default)]
struct FakeFiles {
    asked: Mutex<Vec<(String, u64, i64)>>,
    refuse: Mutex<Option<Refused>>,
}

impl Files for FakeFiles {
    fn room(&self, name: &str, size: u64, account: i64) -> Given<'_> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((name.to_string(), size, account));
        let n = asked.len();
        let refused = self.refuse.lock().unwrap().clone();
        Box::pin(async move {
            match refused {
                Some(refused) => Err(refused),
                None => Ok(Room {
                    upload_url: format!("https://files.example/api/v1/chat/uploads/u{n}"),
                    upload_token: format!("token-{n}"),
                    link: format!("https://files.example/share#link-{n}"),
                }),
            }
        })
    }
}

fn setup_files(daily_gb: u64) -> (Server, Arc<Fake>, Arc<FakeFiles>) {
    let fake = Arc::new(Fake::default());
    let files = Arc::new(FakeFiles::default());
    let server = Server::with_files(fake.clone(), files.clone(), daily_gb);
    (server, fake, files)
}

async fn send_file(server: &Server, who: &Person, channel: u64, name: &str, size: u64) -> Answer {
    server
        .post(
            "/v1/chat/files",
            Some(&who.session),
            json!({ "channel": channel, "identity": who.uid, "name": name, "size": size }),
        )
        .await
}

#[tokio::test]
async fn a_file_gets_room_on_files_for_someone_in_the_channel() {
    let (server, fake, files) = setup_files(50);
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5)]);
    // The app offers files only where the backend says it takes them.
    let named = server.get("/v1/chat/server", &sam.session).await;
    assert_eq!(named.body, json!({ "uid": SERVER_UID, "files": true }));

    let room = send_file(&server, &sam, 5, " clip.mp4 ", 5_000_000).await;
    assert_eq!(room.status, StatusCode::OK, "{:?}", room.body);
    assert_eq!(
        room.body["upload_url"],
        "https://files.example/api/v1/chat/uploads/u1"
    );
    assert_eq!(room.body["upload_token"], "token-1");
    assert_eq!(room.body["link"], "https://files.example/share#link-1");
    assert_eq!(
        room.body["expires_at"],
        common::START + flexspeak_api::CHAT_FILE_SECONDS
    );
    let asked = files.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].0.as_str(), asked[0].1), ("clip.mp4", 5_000_000));
    assert!(asked[0].2 > 0, "Files is told which account asked");
}

#[tokio::test]
async fn no_room_for_someone_elsewhere_unlinked_signed_out_or_with_a_bad_file() {
    let (server, fake, files) = setup_files(50);
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 6)]);

    let elsewhere = send_file(&server, &sam, 5, "a.zip", 10).await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN);
    assert_eq!(elsewhere.error(), problem::ABSENT);

    let (other, _) = server.sign_in("kim@example.com").await;
    let unlinked = server
        .post(
            "/v1/chat/files",
            Some(&other),
            json!({ "channel": 6, "identity": sam.uid, "name": "a.zip", "size": 10 }),
        )
        .await;
    assert_eq!(unlinked.error(), problem::ABSENT);

    let signed_out = server
        .post(
            "/v1/chat/files",
            None,
            json!({ "channel": 6, "identity": sam.uid, "name": "a.zip", "size": 10 }),
        )
        .await;
    assert_eq!(signed_out.status, StatusCode::UNAUTHORIZED);

    for (name, size) in [
        ("", 10),
        ("../a.zip", 10),
        ("folder/a.zip", 10),
        ("a\u{7}.zip", 10),
        ("a.zip", 0),
        ("a.zip", flexspeak_api::CHAT_FILE_BYTES + 1),
    ] {
        let bad = send_file(&server, &sam, 6, name, size).await;
        assert_eq!(bad.error(), problem::INVALID, "{name:?} {size}");
    }
    assert!(
        files.asked.lock().unwrap().is_empty(),
        "Files was never asked"
    );
}

#[tokio::test]
async fn an_account_sends_so_much_a_day() {
    let (server, fake, files) = setup_files(1);
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5)]);

    assert_eq!(
        send_file(&server, &sam, 5, "a.bin", 600_000_000)
            .await
            .status,
        StatusCode::OK
    );
    let past = send_file(&server, &sam, 5, "b.bin", 600_000_000).await;
    assert_eq!(past.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(past.error(), problem::SLOW_DOWN);
    // What still fits goes.
    assert_eq!(
        send_file(&server, &sam, 5, "c.bin", 300_000_000)
            .await
            .status,
        StatusCode::OK
    );
    // A day later the allowance is whole again.
    server.clock.advance(24 * 3600);
    assert_eq!(
        send_file(&server, &sam, 5, "b.bin", 600_000_000)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(files.asked.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn files_refusals_come_back_in_the_apps_terms_and_cost_nothing() {
    let (server, fake, files) = setup_files(1);
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5)]);

    *files.refuse.lock().unwrap() = Some(Refused::Full);
    let full = send_file(&server, &sam, 5, "a.bin", 900_000_000).await;
    assert_eq!(full.status, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(full.error(), problem::FULL);

    *files.refuse.lock().unwrap() = Some(Refused::Invalid("That name can't be used.".into()));
    let invalid = send_file(&server, &sam, 5, "a.bin", 900_000_000).await;
    assert_eq!(invalid.error(), problem::INVALID);
    assert_eq!(invalid.body["message"], "That name can't be used.");

    *files.refuse.lock().unwrap() = Some(Refused::Unavailable("answered 401".into()));
    let down = send_file(&server, &sam, 5, "a.bin", 900_000_000).await;
    assert_eq!(down.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(down.error(), problem::UNAVAILABLE);
    assert!(!down.body["message"].as_str().unwrap().contains("401"));

    // None of that used the day's allowance.
    *files.refuse.lock().unwrap() = None;
    assert_eq!(
        send_file(&server, &sam, 5, "a.bin", 900_000_000)
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_backend_without_files_takes_none() {
    let (server, fake) = setup();
    let sam = person(&server, "sam@example.com").await;
    fake.set(&[(&sam.uid6, "Sam", 5)]);
    let none = send_file(&server, &sam, 5, "a.bin", 10).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
}
