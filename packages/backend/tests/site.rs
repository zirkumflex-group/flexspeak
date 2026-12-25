//! The website: sessions in a cookie that only its own pages can use, its passkeys, the numbers
//! anyone sees, and the totals only admins do.

mod common;

use axum::http::{HeaderMap, Method, StatusCode};
use common::{Answer, CODE, ORIGIN, SITE, START, Server, SoftPasskey};
use flexspeak_api::usage::{Day, FIRST_DAY};
use flexspeak_backend::{admins, set_admin};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

/// How a browser marks a request from the website's own page.
const HERE: (&str, &str) = ("sec-fetch-site", "same-origin");

/// The cookie an answer sets, as `name=token`, with everything after it.
fn cookie(headers: &HeaderMap) -> Option<(String, String)> {
    let set = headers.get("set-cookie")?.to_str().unwrap();
    let (cookie, rest) = set.split_once("; ").unwrap();
    Some((cookie.into(), rest.into()))
}

/// Signs in on the website of a server with passkeys off; the cookie to send back.
async fn sign_in(server: &Server, email: &str) -> String {
    let (headers, answer) = finish(server, email, &[HERE]).await;
    assert_eq!(answer.status, StatusCode::OK, "{:?}", answer.body);
    cookie(&headers).unwrap().0
}

async fn finish(server: &Server, email: &str, headers: &[(&str, &str)]) -> (HeaderMap, Answer) {
    let started = server
        .post("/v1/login/start", None, json!({ "email": email }))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT);
    let body = json!({ "email": email, "code": CODE });
    server
        .with_headers(Method::POST, "/v1/site/login/finish", headers, Some(body))
        .await
}

async fn get(server: &Server, path: &str, cookie: &str) -> Answer {
    let headers = [HERE, ("cookie", cookie)];
    (server.with_headers(Method::GET, path, &headers, None).await).1
}

#[tokio::test]
async fn signing_in_leaves_the_session_in_a_cookie_no_script_can_read() {
    let server = Server::new(false);
    let (headers, answer) = finish(&server, "sam@example.com", &[HERE]).await;
    assert_eq!(answer.body["next"], "signed_in");
    assert_eq!(answer.body["me"]["email"], "sam@example.com");
    assert_eq!(answer.body["me"]["admin"], false);
    let (cookie, rest) = cookie(&headers).unwrap();
    assert_eq!(
        rest,
        "Path=/; Max-Age=2592000; HttpOnly; SameSite=Strict; Secure"
    );
    let token = cookie.strip_prefix("__Host-flexspeak=").unwrap();
    assert!(!answer.body.to_string().contains(token));

    // It opens the same doors as the app's session.
    let other = format!("theme=dark; {cookie}; x=y");
    for path in ["/v1/site/me", "/v1/me", "/v1/cans", "/v1/usage"] {
        assert_eq!(get(&server, path, &other).await.status, StatusCode::OK);
    }
    for wrong in ["", "__Host-flexspeak=", "__Host-flexspeak=made-up", token] {
        let refused = get(&server, "/v1/site/me", wrong).await;
        assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{wrong}");
    }
}

#[tokio::test]
async fn a_visit_keeps_the_session_going_and_a_month_without_one_ends_it() {
    let server = Server::new(false);
    let cookie = sign_in(&server, "sam@example.com").await;
    for _ in 0..3 {
        server.clock.advance(29 * 86_400);
        let headers = [HERE, ("cookie", cookie.as_str())];
        let (headers, me) = server
            .with_headers(Method::GET, "/v1/site/me", &headers, None)
            .await;
        assert_eq!(me.status, StatusCode::OK);
        // The browser is told to keep it as long again.
        let (again, rest) = self::cookie(&headers).unwrap();
        assert_eq!(again, cookie);
        assert!(rest.contains("Max-Age=2592000"), "{rest}");
    }
    server.clock.advance(31 * 86_400);
    let late = get(&server, "/v1/site/me", &cookie).await;
    assert_eq!(late.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_cookie_counts_only_when_the_website_itself_asks() {
    let server = Server::new(false);
    let cookie = sign_in(&server, "sam@example.com").await;
    let with = |method: Method, headers: Vec<(&'static str, &'static str)>| {
        let (server, cookie) = (&server, &cookie);
        async move {
            let mut headers = headers;
            headers.push(("cookie", cookie.as_str()));
            let body = (method == Method::PATCH).then(|| json!({ "hidden": true }));
            let answer = server.with_headers(method, "/v1/me", &headers, body).await;
            answer.1.status
        }
    };
    let (yes, no) = (StatusCode::OK, StatusCode::UNAUTHORIZED);
    for (headers, read, change) in [
        (vec![HERE], yes, yes),
        // Another name under the same domain, another site, an address typed in.
        (vec![("sec-fetch-site", "same-site")], no, no),
        (vec![("sec-fetch-site", "cross-site")], no, no),
        (vec![("sec-fetch-site", "none")], no, no),
        // The origin can't talk it round.
        (
            vec![("sec-fetch-site", "same-site"), ("origin", SITE)],
            no,
            no,
        ),
        // Browsers from before that header.
        (vec![("origin", SITE)], yes, yes),
        (vec![("origin", ORIGIN)], no, no),
        (vec![("origin", "null")], no, no),
        (vec![], yes, no),
    ] {
        assert_eq!(
            with(Method::GET, headers.clone()).await,
            read,
            "{headers:?}"
        );
        let changed = with(Method::PATCH, headers.clone()).await;
        assert_eq!(changed, change, "{headers:?}");
    }
}

#[tokio::test]
async fn another_page_cannot_sign_anyone_in_or_out() {
    let server = Server::new(false);
    for from in [
        vec![],
        vec![("sec-fetch-site", "same-site")],
        vec![("origin", "https://evil.example")],
    ] {
        let (headers, refused) = finish(&server, "sam@example.com", &from).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{from:?}");
        assert!(headers.get("set-cookie").is_none());
        server.clock.advance(61);
    }
    let cookie = sign_in(&server, "sam@example.com").await;
    let leave = |from: (&'static str, &'static str)| {
        let headers = [from, ("cookie", cookie.as_str())];
        let server = &server;
        async move {
            server
                .with_headers(Method::DELETE, "/v1/site/session", &headers, None)
                .await
        }
    };
    let (headers, refused) = leave(("sec-fetch-site", "cross-site")).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(headers.get("set-cookie").is_none());
    assert_eq!(
        get(&server, "/v1/site/me", &cookie).await.status,
        StatusCode::OK
    );

    let (headers, left) = leave(HERE).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);
    let (gone, rest) = self::cookie(&headers).unwrap();
    assert_eq!(gone, "__Host-flexspeak=");
    assert!(rest.contains("Max-Age=0"), "{rest}");
    assert_eq!(
        get(&server, "/v1/site/me", &cookie).await.status,
        StatusCode::UNAUTHORIZED
    );
}

/// Runs a ticket's passkey step on `origin`; how the server liked it.
async fn step(
    server: &Server,
    ticket: &str,
    origin: &'static str,
    passkey: Option<&mut SoftPasskey>,
) -> (StatusCode, Option<SoftPasskey>) {
    let options = server
        .post("/v1/passkeys/options", None, json!({ "ticket": ticket }))
        .await;
    let public_key = &options.body["publicKey"];
    let (made, credential) = match passkey {
        Some(passkey) => {
            passkey.origin = origin;
            (None, passkey.get(public_key))
        }
        None => {
            let (made, credential) = SoftPasskey::create_on(origin, public_key);
            (Some(made), credential)
        }
    };
    let done = server
        .post(
            "/v1/passkeys/finish",
            None,
            json!({ "ticket": ticket, "credential": credential }),
        )
        .await;
    (done.status, made)
}

#[tokio::test]
async fn passkeys_work_on_the_website_and_in_the_apps_page_alike() {
    let server = Server::new(true);
    let (headers, first) = finish(&server, "sam@example.com", &[HERE]).await;
    assert_eq!(first.body["next"], "passkey");
    assert!(headers.get("set-cookie").is_none());
    let ticket = first.body["ticket"].as_str().unwrap();
    let poll = async |ticket: &str| {
        let body = Some(json!({ "ticket": ticket }));
        server
            .with_headers(Method::POST, "/v1/site/login/poll", &[HERE], body)
            .await
    };
    assert_eq!(poll(ticket).await.1.body, json!({ "status": "pending" }));

    // Made on the website.
    let (status, passkey) = step(&server, ticket, SITE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let mut passkey = passkey.unwrap();
    let (headers, done) = poll(ticket).await;
    assert_eq!(done.body["status"], "done");
    assert!(done.body.get("session").is_none());
    let (cookie, _) = cookie(&headers).unwrap();
    assert_eq!(
        get(&server, "/v1/site/me", &cookie).await.body["email"],
        "sam@example.com"
    );

    // Used by the app, then on the website, and nowhere else.
    for (origin, status) in [
        (ORIGIN, StatusCode::NO_CONTENT),
        (SITE, StatusCode::NO_CONTENT),
        ("https://evil.example", StatusCode::BAD_REQUEST),
        ("https://sub.flexspeak.example", StatusCode::BAD_REQUEST),
    ] {
        let begun = server.post("/v1/login/passkey", None, Value::Null).await;
        let ticket = begun.body["ticket"].as_str().unwrap();
        let (answered, _) = step(&server, ticket, origin, Some(&mut passkey)).await;
        assert_eq!(answered, status, "{origin}");
    }
    let related = server.get("/.well-known/webauthn", "").await;
    assert_eq!(related.body, json!({ "origins": [SITE] }));
}

#[tokio::test]
async fn without_a_website_there_are_no_such_calls() {
    let server = Server::without_site();
    let (session, _) = server.sign_in("sam@example.com").await;
    for path in [
        "/v1/site/me",
        "/v1/site/numbers",
        "/v1/site/overview",
        "/download",
        "/.well-known/webauthn",
    ] {
        let answer = server.get(path, &session).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
    }
    let cookie = format!("__Host-flexspeak={session}");
    let refused = get(&server, "/v1/me", &cookie).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

/// The server's database, for putting in what would take weeks to happen.
fn database(server: &Server) -> Connection {
    Connection::open(server.data_dir().join("flexspeak.sqlite")).unwrap()
}

/// `count` accounts made at `at`; their ids.
fn accounts(db: &Connection, count: usize, at: i64) -> Vec<i64> {
    (0..count)
        .map(|n| {
            db.execute(
                "INSERT INTO users (email, name, created_at, roll_key, handle)
                 VALUES (?1, ?1, ?2, x'00', ?1)",
                params![format!("someone-{at}-{n}@example.com"), at],
            )
            .unwrap();
            db.last_insert_rowid()
        })
        .collect()
}

/// A day with somebody, in an hour each of being connected and `talk` seconds of talking.
fn counted(db: &Connection, user: i64, day: Day, device: &str, hours: &[u8], talk: u64) {
    let hours: serde_json::Map<String, Value> = (hours.iter())
        .map(|hour| {
            let totals = json!({ "connected": 3600, "talk": talk, "crowd": 9, "monologue": 77 });
            (hour.to_string(), totals)
        })
        .collect();
    let counted = json!({
        "day": day, "hours": hours,
        "people": [{ "who": "ann=", "name": "Annabel", "together": 1, "watched": 0, "viewed": 0 }],
        "rooms": [{ "server": "s=", "server_name": "Hideout", "channel": 1, "name": "Attic",
                    "together": 1 }],
    });
    db.execute(
        "INSERT INTO usage_days (user_id, day, device, received_at, counted)
         VALUES (?1, ?2, ?3, 0, ?4)",
        params![user, day.to_string(), device, counted.to_string()],
    )
    .unwrap();
}

async fn numbers(server: &Server) -> Value {
    let (headers, answer) = server
        .with_headers(Method::GET, "/v1/site/numbers", &[], None)
        .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "public, max-age=300");
    answer.body
}

/// The most hours a day has here: none is in two of them.
const ALL_DAY: [u8; 24] = {
    let mut hours = [0; 24];
    let mut hour = 0;
    while hour < 24 {
        hours[hour] = hour as u8;
        hour += 1;
    }
    hours
};

#[tokio::test]
async fn a_number_shows_once_it_is_worth_showing() {
    let server = Server::new(false);
    server.clock.advance(1_801_396_800 - START);
    let db = database(&server);
    assert_eq!(numbers(&server).await, json!({}));

    let people = accounts(&db, 24, START);
    let can = |number: i64| {
        db.execute(
            "INSERT INTO cans (user_id, number, flavour, at, rarity, seed, created_at)
             VALUES (?1, ?2, 'original', ?3, 'common', 0, ?3)",
            params![people[0], number, START],
        )
        .unwrap();
    };
    (1..=99).for_each(can);
    // 21 days and nights of one person, 504 hours: that is one person's number.
    for day in 0..21 {
        counted(&db, people[0], FIRST_DAY.plus(day), "a", &ALL_DAY, 0);
    }
    server.clock.advance(300);
    assert_eq!(numbers(&server).await, json!({}));

    accounts(&db, 1, START + 1);
    can(100);
    counted(&db, people[1], FIRST_DAY, "a", &[20], 0);
    counted(&db, people[2], FIRST_DAY, "a", &[20], 0);
    // What was added up is kept for a few minutes.
    assert_eq!(numbers(&server).await, json!({}));
    server.clock.advance(300);
    assert_eq!(
        numbers(&server).await,
        json!({ "people": 25, "hours": 500, "cans": 100 })
    );
    // More people only show in steps, and removed cans don't count.
    accounts(&db, 104, START + 2);
    db.execute("UPDATE cans SET removed_at = 1 WHERE number = 100", [])
        .unwrap();
    server.clock.advance(300);
    assert_eq!(
        numbers(&server).await,
        json!({ "people": 120, "hours": 500 })
    );
}

#[tokio::test]
async fn totals_are_for_admins_only() {
    let server = Server::new(false);
    let cookie = sign_in(&server, "sam@example.com").await;
    let (app, _) = server.sign_in("kim@example.com").await;
    let overview = "/v1/site/overview";
    let nobody = server.get(overview, "made-up").await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        get(&server, overview, &cookie).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        server.get(overview, &app).await.status,
        StatusCode::FORBIDDEN
    );

    let dir = server.data_dir();
    assert!(!set_admin(&dir, "nobody@example.com", true).unwrap());
    assert!(set_admin(&dir, " Sam@example.com ", true).unwrap());
    assert_eq!(admins(&dir).unwrap(), ["sam@example.com"]);
    assert_eq!(get(&server, overview, &cookie).await.status, StatusCode::OK);
    assert_eq!(
        get(&server, "/v1/site/me", &cookie).await.body["admin"],
        true
    );
    // Being one opens nobody else's account, and can be taken back.
    assert_eq!(
        server.get(overview, &app).await.status,
        StatusCode::FORBIDDEN
    );
    assert!(set_admin(&dir, "sam@example.com", false).unwrap());
    assert!(admins(&dir).unwrap().is_empty());
    assert_eq!(
        get(&server, overview, &cookie).await.status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn the_totals_add_everyone_up_and_name_nobody() {
    let server = Server::new(false);
    // Noon on 2027-01-02, a Saturday. 2026-12-31 is the last day that is over everywhere.
    server.clock.advance(1_798_891_200 - START);
    let cookie = sign_in(&server, "sam@example.com").await;
    set_admin(&server.data_dir(), "sam@example.com", true).unwrap();
    let db = database(&server);
    let people = accounts(&db, 3, 1_798_891_200 - 2 * 86_400);
    let day = |text: &str| text.parse::<Day>().unwrap();
    let (thursday, wednesday) = (day("2026-12-31"), day("2026-12-30"));
    for (n, user) in people.iter().enumerate() {
        counted(&db, *user, thursday, "a", &[20, 21], 60);
        if n < 2 {
            counted(&db, *user, wednesday, "a", &[2], 60);
        }
    }
    // A second computer in the same hour doesn't make it longer.
    counted(&db, people[0], thursday, "b", &[21], 60);
    db.execute("INSERT INTO site_downloads VALUES ('2026-12-30', 4)", [])
        .unwrap();

    let answer = get(&server, "/v1/site/overview", &cookie).await;
    let text = answer.body.to_string();
    for name in ["someone", "sam@", "Annabel", "ann=", "Hideout", "Attic"] {
        assert!(!text.contains(name), "{name}");
    }
    let overview = answer.body;
    assert_eq!(
        overview["accounts"],
        json!({ "all": 4, "counted": 0, "day": 1, "week": 1, "month": 1 })
    );
    assert_eq!(overview["counted_to"], "2026-12-31");
    let row = |day: &str| {
        let days = overview["days"].as_array().unwrap();
        days.iter().find(|row| row["day"] == day).unwrap().clone()
    };
    assert_eq!(
        row("2026-12-30"),
        // Two people: how many there were, and no more.
        json!({ "day": "2026-12-30", "signups": 0, "downloads": 4, "cans": 0, "people": 2 })
    );
    assert_eq!(
        row("2026-12-31"),
        json!({
            "day": "2026-12-31", "signups": 3, "downloads": 0, "cans": 0, "people": 3,
            // Seven reported hours in six real ones, and nothing that is one person's record.
            "totals": { "connected": 6 * 3600, "talk": 7 * 60 },
        })
    );
    // Every day up to today is there, with nothing in it if nothing was.
    let days = overview["days"].as_array().unwrap();
    assert_eq!(days.len(), 4);
    assert_eq!(days[3]["day"], "2027-01-02");
    assert_eq!(days[3]["signups"], 1);
    // Thursday is the week's fourth day.
    let week = overview["week"].as_array().unwrap();
    assert_eq!(week.len(), 7);
    assert_eq!(week[3][20], 3 * 3600);
    assert_eq!(week[2][2], 2 * 3600);
    assert_eq!(week[4][20], 0);
}

#[tokio::test]
async fn problem_reports_are_counted_by_kind() {
    let server = Server::new(false);
    server.clock.advance(1_798_891_200 - START);
    let cookie = sign_in(&server, "sam@example.com").await;
    set_admin(&server.data_dir(), "sam@example.com", true).unwrap();
    let run = |id: u64, day: &str, build: &str, end: &str| {
        json!({
            "id": format!("{id:016x}"), "day": day, "version": "0.1.0", "build": build,
            "os": "Windows 11", "arch": "x86_64", "cpu": "Ryzen", "cores": 16,
            "memory_mb": 32000, "minutes": 9, "end": end, "watches": 0, "shares": 0,
        })
    };
    let crash = |mut run: Value| {
        run["crash"] = json!({ "code": "panic", "thread": "main", "place": "client.rs:12" });
        run
    };
    let trouble = |mut run: Value| {
        run["problems"] = json!([{ "what": "StreamWatch", "codes": ["os error 5"], "times": 3 }]);
        run
    };
    let (laptop, desktop) = ("0".repeat(32), "1".repeat(32));
    for (device, runs) in [
        (
            &laptop,
            vec![
                crash(run(1, "2027-01-01", "180", "crashed")),
                crash(trouble(run(2, "2027-01-01", "181", "crashed"))),
                // From a clock that is a century ahead, or somebody's idea of fun.
                crash(run(3, "2127-01-01", "999", "crashed")),
            ],
        ),
        (
            &desktop,
            vec![
                trouble(run(4, "2027-01-02", "179", "quit")),
                run(5, "2027-01-02", "dev", "vanished"),
            ],
        ),
    ] {
        let sent = server
            .post(
                "/v1/reports",
                None,
                json!({ "device": device, "runs": runs }),
            )
            .await;
        assert_eq!(sent.status, StatusCode::NO_CONTENT, "{:?}", sent.body);
    }
    let overview = get(&server, "/v1/site/overview", &cookie).await.body;
    assert_eq!(
        overview["reports"],
        json!({
            "days": [
                { "day": "2027-01-01", "crashed": 2, "vanished": 0, "troubled": 0 },
                { "day": "2027-01-02", "crashed": 0, "vanished": 1, "troubled": 1 },
            ],
            "crashes": [
                { "what": "client.rs:12", "code": "panic", "runs": 2, "computers": 1, "build": 181 },
            ],
            "problems": [
                { "what": "StreamWatch", "code": "os error 5", "runs": 2, "computers": 2,
                  "build": 181 },
            ],
        })
    );
    // Under three people, no pattern.
    assert!(overview.get("week").is_none());
}

#[tokio::test]
async fn the_download_leads_to_the_newest_release_and_is_counted_once_an_hour() {
    let server = Server::new(false);
    let download = async |method: Method, ip: &str| {
        let headers = [("x-forwarded-for", ip)];
        let (headers, answer) = server
            .with_headers(method, "/download", &headers, None)
            .await;
        assert_eq!(answer.status, StatusCode::FOUND);
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(
            headers["location"],
            "https://github.com/zirkumflex-group/flexspeak/releases/latest/download/\
             Flexspeak-windows-x64.zip"
        );
    };
    let count = || -> i64 {
        database(&server)
            .query_row("SELECT SUM(count) FROM site_downloads", [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    download(Method::GET, "1.2.3.4").await;
    download(Method::GET, "1.2.3.4").await;
    download(Method::HEAD, "5.6.7.8").await;
    assert_eq!(count(), 1);
    // One home on IPv6 is one network, whichever address it uses.
    download(Method::GET, "2001:db8:1:2::1").await;
    download(Method::GET, "2001:db8:1:2:ffff::9").await;
    assert_eq!(count(), 2);
    server.clock.advance(3601);
    download(Method::GET, "1.2.3.4").await;
    assert_eq!(count(), 3);
}

#[tokio::test]
async fn nothing_keeps_a_private_answer() {
    let server = Server::new(false);
    let cookie = sign_in(&server, "sam@example.com").await;
    for path in ["/v1/me", "/v1/usage", "/v1/site/me"] {
        let headers = [HERE, ("cookie", cookie.as_str())];
        let (headers, _) = server.with_headers(Method::GET, path, &headers, None).await;
        assert_eq!(headers["cache-control"], "no-store", "{path}");
    }
}
