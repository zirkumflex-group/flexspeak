//! The app's calls, on a server with passkeys off and a fixed sign-in code.

mod common;

use axum::http::{Method, StatusCode};
use base64::{Engine, engine::general_purpose::STANDARD};
use common::{CODE, Server};
use flexspeak_api::{
    CAFFEINE_REACH, CAFFEINE_UIDS, Cans, LEGACY_LINK_PREFIX, Leaderboard, link_message,
    monster::{Ranking, Rarity, Standing},
    points::{self, Month},
};
use serde_json::{Value, json};
use tsproto_types::crypto::EccKeyPrivP256;

#[tokio::test]
async fn signing_in_with_a_code_makes_an_account() {
    let server = Server::new();
    let finished = server.code_sign_in("  Sam@Example.com ").await;
    assert_eq!(finished.status, StatusCode::OK, "{:?}", finished.body);
    assert_eq!(finished.body["next"], "signed_in");
    let me = &finished.body["me"];
    // Others see the name, so it has nothing of the address in it.
    assert_eq!(me["name"], format!("User {}", me["id"]));
    assert_eq!(me["needs_name"], true);
    assert_eq!(me["email"], "sam@example.com");
    assert_eq!(me["hidden"], false);
    assert_eq!(me["imported"], false);
    assert_eq!(me["identities"], json!([]));
    let session = finished.body["session"].as_str().unwrap();

    let got = server.get("/v1/me", session).await;
    assert_eq!(got.status, StatusCode::OK);
    assert_eq!(&got.body, me);

    // A second sign-in finds the same account.
    server.clock.advance(61);
    let (_, id) = server.sign_in("sam@example.com").await;
    assert_eq!(id, me["id"].as_i64().unwrap());

    assert_eq!(
        server.delete("/v1/session", session).await.status,
        StatusCode::NO_CONTENT
    );
    let after = server.get("/v1/me", session).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
    assert_eq!(after.error(), "signed_out");
}

#[tokio::test]
async fn calls_need_a_session() {
    let server = Server::new();
    for (method, path) in [
        (Method::GET, "/v1/me"),
        (Method::GET, "/v1/cans"),
        (Method::GET, "/v1/leaderboard"),
        (Method::POST, "/v1/identities/challenge"),
        (Method::POST, "/v1/caffeine"),
    ] {
        let answer = server.send(method, path, None, None, None).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(answer.error(), "signed_out");
    }
    let made_up = server.get("/v1/me", "made-up").await;
    assert_eq!(made_up.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn health_and_unknown_routes() {
    let server = Server::new();
    let health = server.send(Method::GET, "/health", None, None, None).await;
    assert_eq!(health.status, StatusCode::OK);
    let nothing = server
        .send(Method::GET, "/v1/nothing", None, None, None)
        .await;
    assert_eq!(nothing.status, StatusCode::NOT_FOUND);
    assert_eq!(nothing.error(), "not_found");
    let bad = server
        .post(
            "/v1/login/start",
            None,
            json!({ "email": "not an address" }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.error(), "invalid");
    let broken = server.post("/v1/login/start", None, json!({})).await;
    assert_eq!(broken.status, StatusCode::BAD_REQUEST);
    assert_eq!(broken.error(), "invalid");
}

#[tokio::test]
async fn wrong_codes_count_down_then_cancel_the_code() {
    let server = Server::new();
    let email = "sam@example.com";
    server
        .post("/v1/login/start", None, json!({ "email": email }))
        .await;
    for left in (0..5).rev() {
        let wrong = server
            .post(
                "/v1/login/finish",
                None,
                json!({ "email": email, "code": "000000" }),
            )
            .await;
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
        assert_eq!(wrong.error(), "wrong_code");
        assert_eq!(wrong.body["tries_left"], left);
    }
    let right_too_late = server
        .post(
            "/v1/login/finish",
            None,
            json!({ "email": email, "code": CODE }),
        )
        .await;
    assert_eq!(right_too_late.status, StatusCode::GONE);
    assert_eq!(right_too_late.error(), "expired");
}

#[tokio::test]
async fn a_code_runs_out_after_ten_minutes() {
    let server = Server::new();
    let email = "sam@example.com";
    server
        .post("/v1/login/start", None, json!({ "email": email }))
        .await;
    server.clock.advance(10 * 60 + 1);
    let late = server
        .post(
            "/v1/login/finish",
            None,
            json!({ "email": email, "code": CODE }),
        )
        .await;
    assert_eq!(late.status, StatusCode::GONE);

    // A code never asked for is the same as one that ran out.
    let never = server
        .post(
            "/v1/login/finish",
            None,
            json!({ "email": "kim@example.com", "code": CODE }),
        )
        .await;
    assert_eq!(never.status, StatusCode::GONE);

    // A code is used once.
    let (_, _) = server.sign_in("lee@example.com").await;
    let reused = server
        .post(
            "/v1/login/finish",
            None,
            json!({ "email": "lee@example.com", "code": CODE }),
        )
        .await;
    assert_eq!(reused.status, StatusCode::GONE);
}

#[tokio::test]
async fn codes_are_rate_limited_by_address_and_network_address() {
    let server = Server::new();
    let start = |email: &'static str, ip: &'static str| {
        let server = &server;
        async move {
            server
                .send(
                    Method::POST,
                    "/v1/login/start",
                    None,
                    Some(ip),
                    Some(json!({ "email": email })),
                )
                .await
        }
    };
    assert_eq!(
        start("sam@example.com", "10.0.0.1").await.status,
        StatusCode::NO_CONTENT
    );
    let soon = start("sam@example.com", "10.0.0.1").await;
    assert_eq!(soon.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(soon.error(), "slow_down");
    for _ in 0..4 {
        server.clock.advance(61);
        assert_eq!(
            start("sam@example.com", "10.0.0.1").await.status,
            StatusCode::NO_CONTENT
        );
    }
    server.clock.advance(61);
    assert_eq!(
        start("sam@example.com", "10.0.0.1").await.status,
        StatusCode::TOO_MANY_REQUESTS,
        "a sixth code in an hour"
    );
    server.clock.advance(3600);
    assert_eq!(
        start("sam@example.com", "10.0.0.1").await.status,
        StatusCode::NO_CONTENT
    );

    // Twenty codes from one network address in an hour, then no more from there.
    let emails: Vec<&'static str> = (0..21)
        .map(|i| &*Box::leak(format!("person{i}@example.com").into_boxed_str()))
        .collect();
    for email in &emails[..20] {
        assert_eq!(
            start(email, "10.0.0.2").await.status,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        start(emails[20], "10.0.0.2").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        start(emails[20], "10.0.0.3").await.status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn sessions_last_thirty_days_from_their_last_use() {
    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;
    let day = 24 * 3600;
    server.clock.advance(29 * day);
    assert_eq!(server.get("/v1/me", &session).await.status, StatusCode::OK);
    server.clock.advance(29 * day);
    assert_eq!(server.get("/v1/me", &session).await.status, StatusCode::OK);
    server.clock.advance(30 * day + 1);
    assert_eq!(
        server.get("/v1/me", &session).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn names_and_hiding_can_change() {
    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;
    let patched = server
        .send(
            Method::PATCH,
            "/v1/me",
            Some(&session),
            None,
            Some(json!({ "name": "  Sam M  " })),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK);
    assert_eq!(patched.body["name"], "Sam M");
    assert_eq!(patched.body["needs_name"], false);
    assert_eq!(patched.body["hidden"], false);
    let hidden = server
        .send(
            Method::PATCH,
            "/v1/me",
            Some(&session),
            None,
            Some(json!({ "hidden": true })),
        )
        .await;
    assert_eq!(hidden.body["name"], "Sam M");
    assert_eq!(hidden.body["hidden"], true);
    for bad in ["", "   ", &"x".repeat(33), "sam@example.com", "a\nb"] {
        let refused = server
            .send(
                Method::PATCH,
                "/v1/me",
                Some(&session),
                None,
                Some(json!({ "name": bad })),
            )
            .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{bad:?}");
    }
}

#[tokio::test]
async fn a_username_belongs_to_one_account() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, kim_id) = server.sign_in("kim@example.com").await;
    let call = async |session: &str, name: &str| {
        let body = json!({ "name": name });
        server
            .send(Method::PATCH, "/v1/me", Some(session), None, Some(body))
            .await
    };
    assert_eq!(call(&sam, "Jörg").await.status, StatusCode::OK);
    for taken in ["Jörg", " JÖRG "] {
        let refused = call(&kim, taken).await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{taken:?}");
        assert_eq!(refused.error(), "taken");
    }
    let me = server.get("/v1/me", &kim).await;
    assert_eq!(me.body["name"], format!("User {kim_id}"));
    // Its own, in other capitals, isn't taken; and one given up is free again.
    assert_eq!(call(&sam, "jörg").await.status, StatusCode::OK);
    assert_eq!(call(&sam, "Sam").await.status, StatusCode::OK);
    assert_eq!(call(&kim, "Jörg").await.status, StatusCode::OK);
}

#[tokio::test]
async fn adding_and_removing_cans() {
    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;

    let first = server.add_can(&session, "mango-loco", "k1").await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);
    assert_eq!(first.body["id"], 1);
    assert_eq!(first.body["flavour"], "mango-loco");
    assert_eq!(first.body["at"], common::START);
    assert_eq!(first.body["legacy"], false);
    let rarity: Rarity = serde_json::from_value(first.body["rarity"].clone()).unwrap();
    assert!(Rarity::ALL.contains(&rarity));

    // Sending the same key again returns the same can and adds nothing.
    server.clock.advance(5);
    let again = server.add_can(&session, "mango-loco", "k1").await;
    assert_eq!(again.body, first.body);
    let listed = server.get("/v1/cans", &session).await;
    assert_eq!(listed.body["cans"], json!([first.body]));

    let second = server.add_can(&session, "original", "k2").await;
    assert_eq!(second.body["id"], 2);
    assert_eq!(
        server.delete("/v1/cans/2", &session).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        server.delete("/v1/cans/2", &session).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server.delete("/v1/cans/99", &session).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server.delete("/v1/cans/abc", &session).await.status,
        StatusCode::NOT_FOUND
    );

    // A removed can's number isn't given again.
    let third = server.add_can(&session, "original", "k3").await;
    assert_eq!(third.body["id"], 3);
    let listed = server.get("/v1/cans", &session).await;
    let ids: Vec<i64> = listed.body["cans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 3]);

    let unknown = server.add_can(&session, "pumpkin-spice", "k4").await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.error(), "invalid");

    // Someone else's numbers start from 1, and they can't remove this person's cans.
    server.clock.advance(61);
    let (other, _) = server.sign_in("kim@example.com").await;
    assert_eq!(server.add_can(&other, "original", "k1").await.body["id"], 1);
    assert_eq!(
        server.delete("/v1/cans/3", &other).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        server.get("/v1/cans", &session).await.body["cans"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn adding_is_limited_to_ten_cans_a_minute() {
    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;
    for i in 0..10 {
        let added = server.add_can(&session, "original", &format!("k{i}")).await;
        assert_eq!(added.status, StatusCode::OK);
    }
    let too_many = server.add_can(&session, "original", "k10").await;
    assert_eq!(too_many.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(too_many.error(), "slow_down");
    // A retry of a can already added still answers.
    assert_eq!(
        server.add_can(&session, "original", "k3").await.status,
        StatusCode::OK
    );
    server.clock.advance(61);
    assert_eq!(
        server.add_can(&session, "original", "k10").await.body["id"],
        11
    );
}

#[tokio::test]
async fn an_import_happens_once_and_isnt_counted() {
    let server = Server::new();
    let (session, user) = server.sign_in("sam@example.com").await;
    let added = server.add_can(&session, "original", "k1").await;

    let cans = json!({ "cans": [
        { "flavour": "ultra-gold", "at": common::START - 200, "rarity": "legendary", "seed": 7 },
        { "flavour": "khaotic", "at": common::START - 300, "rarity": "mythic", "seed": 8 },
    ]});
    let imported = server
        .post("/v1/cans/import", Some(&session), cans.clone())
        .await;
    assert_eq!(imported.status, StatusCode::OK, "{:?}", imported.body);
    assert_eq!(imported.body, json!({ "imported": 2 }));
    assert_eq!(server.get("/v1/me", &session).await.body["imported"], true);

    let again = server.post("/v1/cans/import", Some(&session), cans).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error(), "taken");

    // Oldest first; legacy cans keep the card they came with and get the next numbers.
    let listed = server.get("/v1/cans", &session).await.body["cans"].clone();
    assert_eq!(
        listed,
        json!([
            { "id": 2, "flavour": "khaotic", "at": common::START - 300, "rarity": "mythic", "seed": 8, "legacy": true },
            { "id": 3, "flavour": "ultra-gold", "at": common::START - 200, "rarity": "legendary", "seed": 7, "legacy": true },
            added.body,
        ])
    );
    assert_eq!(
        server.add_can(&session, "original", "k2").await.body["id"],
        4
    );

    // The leaderboard counts only the server's own two cans.
    let board = server.get("/v1/leaderboard?by=flavours", &session).await;
    let row = &board.body["rows"][0];
    assert_eq!(row["user"], user);
    assert_eq!(row["standing"]["flavours"], 1);
    let server_rolled: Vec<Rarity> = listed
        .as_array()
        .unwrap()
        .iter()
        .chain([&server.get("/v1/cans", &session).await.body["cans"][3]])
        .filter(|c| c["legacy"] == false)
        .map(|c| serde_json::from_value(c["rarity"].clone()).unwrap())
        .collect();
    let expected = Standing::count(server_rolled.iter().map(|r| ("original", *r)));
    assert_eq!(row["standing"]["legendary"], expected.legendary);
    assert_eq!(row["standing"]["cards"], expected.cards);
    // Nor is there a point for a card that came with its rarity.
    let months: Vec<points::MonthScore> = serde_json::from_value(row["months"].clone()).unwrap();
    assert_eq!(months.iter().flat_map(|month| month.cans.0).sum::<u32>(), 2);
}

#[tokio::test]
async fn an_import_is_checked() {
    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;
    let bad_flavour = json!({ "cans": [
        { "flavour": "pumpkin-spice", "at": common::START - 10, "rarity": "common", "seed": 1 },
    ]});
    let refused = server
        .post("/v1/cans/import", Some(&session), bad_flavour)
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let can =
        json!({ "flavour": "original", "at": common::START - 10, "rarity": "common", "seed": 1 });
    let too_many = json!({ "cans": vec![can; 5001] });
    let refused = server
        .post("/v1/cans/import", Some(&session), too_many)
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    // A refused import doesn't use up the one import.
    assert_eq!(server.get("/v1/me", &session).await.body["imported"], false);
    let empty = server
        .post("/v1/cans/import", Some(&session), json!({ "cans": [] }))
        .await;
    assert_eq!(empty.body["imported"], 0);
}

#[tokio::test]
async fn the_flavours_can_be_added_to_and_corrected_while_the_server_runs() {
    use flexspeak_api::tracker::{Item, Items, Tracker};
    use flexspeak_backend::{items, put_item, remove_item};

    let server = Server::new();
    let (session, _) = server.sign_in("sam@example.com").await;
    let dir = server.data_dir();
    let monster = Tracker::Monster;
    let path = "/v1/trackers/monster/items";
    let built_in = monster.built_in();
    let listed = async || -> Vec<Item> {
        let answer = server.get(path, &session).await;
        serde_json::from_value::<Items>(answer.body).unwrap().items
    };
    assert_eq!(listed().await, built_in);
    let unknown = server.get("/v1/trackers/tea/items", &session).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let nobody = server.send(Method::GET, path, None, None, None).await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);

    let teal = Item {
        id: "ultra-teal".into(),
        name: "Ultra Teal".into(),
        line: "Ultra".into(),
        palette: [0x062a2c, 0x12c4c4, 0xb0fff6, 0x0a5a6a],
        aliases: vec!["Teal Zero".into()],
    };
    let refused = server.add_can(&session, "ultra-teal", "k1").await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    put_item(&dir, monster, &teal).unwrap();
    let list = listed().await;
    assert_eq!(list.len(), built_in.len() + 1);
    assert_eq!(list.last(), Some(&teal));
    assert_eq!(items(&dir, monster).unwrap(), list);

    // One that is there is corrected where it stands, and goes back when that is taken off.
    let mut original = built_in[0].clone();
    original.aliases.push("The Green One".into());
    put_item(&dir, monster, &original).unwrap();
    assert_eq!(listed().await[0], original);
    remove_item(&dir, monster, &original.id).unwrap();
    assert_eq!(listed().await[0], built_in[0]);
    assert!(remove_item(&dir, monster, &original.id).is_err());

    // What nobody could show, or tell from another, isn't taken.
    let mut twin = teal.clone();
    twin.id = "teal-again".into();
    assert!(put_item(&dir, monster, &twin).is_err());
    assert!(remove_item(&dir, monster, "teal-again").is_err());

    let added = server.add_can(&session, "ultra-teal", "k1").await;
    assert_eq!(added.status, StatusCode::OK, "{:?}", added.body);
    assert_eq!(added.body["flavour"], "ultra-teal");
    assert!(
        remove_item(&dir, monster, "ultra-teal").is_err(),
        "someone has one"
    );
    assert_eq!(listed().await.last(), Some(&teal));
}

#[tokio::test]
async fn the_leaderboard_ranks_collections_and_leaves_out_hidden_people() {
    let server = Server::new();
    let mut people = Vec::new();
    for email in [
        "ann@example.com",
        "bob@example.com",
        "cat@example.com",
        "dan@example.com",
    ] {
        people.push(server.sign_in(email).await);
        server.clock.advance(61);
    }
    let [(ann, ann_id), (bob, bob_id), (cat, cat_id), (dan, dan_id)] = &people[..] else {
        unreachable!()
    };
    for (i, flavour) in ["original", "khaotic", "nitro"].iter().enumerate() {
        server.add_can(ann, flavour, &format!("a{i}")).await;
        server.add_can(cat, flavour, &format!("c{i}")).await;
    }
    for i in 0..5 {
        server.add_can(bob, "original", &format!("b{i}")).await;
    }
    // Dan's four flavours would lead, but Dan is hidden.
    for (i, flavour) in ["original", "khaotic", "nitro", "lo-carb"]
        .iter()
        .enumerate()
    {
        server.add_can(dan, flavour, &format!("d{i}")).await;
    }
    server
        .send(
            Method::PATCH,
            "/v1/me",
            Some(dan),
            None,
            Some(json!({ "hidden": true })),
        )
        .await;

    let board = server.get("/v1/leaderboard?by=flavours", bob).await;
    assert_eq!(board.status, StatusCode::OK);
    let rows = board.body["rows"].as_array().unwrap();
    let order: Vec<i64> = rows.iter().map(|r| r["user"].as_i64().unwrap()).collect();
    // Ann and Cat tie on three flavours; Ann's account is older.
    assert_eq!(order, [*ann_id, *cat_id, *bob_id]);
    let you: Vec<bool> = rows.iter().map(|r| r["you"].as_bool().unwrap()).collect();
    assert_eq!(you, [false, false, true]);
    assert_eq!(rows[0]["name"], format!("User {ann_id}"));
    // Nor does an address get out any other way, to anyone.
    assert!(!board.body.to_string().contains("ann"));
    assert!(!board.body.to_string().contains('@'));
    assert_eq!(rows[2]["standing"]["flavours"], 1);

    // Every standing matches the person's own cans.
    for (session, id) in [(ann, ann_id), (bob, bob_id), (cat, cat_id)] {
        let cans = server.get("/v1/cans", session).await.body["cans"].clone();
        let cans: Vec<(String, Rarity)> = cans
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["flavour"].as_str().unwrap().to_string(),
                    serde_json::from_value(c["rarity"].clone()).unwrap(),
                )
            })
            .collect();
        let expected = Standing::count(cans.iter().map(|(f, r)| (f.as_str(), *r)));
        let row = rows.iter().find(|r| r["user"] == *id).unwrap();
        assert_eq!(
            serde_json::from_value::<Standing>(row["standing"].clone()).unwrap(),
            expected
        );
    }

    let board = server.get("/v1/leaderboard?by=collection", ann).await;
    let scores: Vec<i64> = board.body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["standing"]["cards"].as_i64().unwrap())
        .collect();
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "{scores:?}");
    let bad = server.get("/v1/leaderboard?by=cans", ann).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Hidden people are off the board and closed to others, but not to themselves.
    let hidden = server.get(&format!("/v1/users/{dan_id}/cans"), ann).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.error(), "not_found");
    let own = server.get(&format!("/v1/users/{dan_id}/cans"), dan).await;
    assert_eq!(own.status, StatusCode::OK);
    assert_eq!(own.body["cans"].as_array().unwrap().len(), 4);
    let dan_board = server.get("/v1/leaderboard", dan).await;
    assert!(
        dan_board.body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["you"] == false)
    );
}

#[tokio::test]
async fn points_count_every_can_in_its_month() {
    let server = Server::new();
    let (ann, ann_id) = server.sign_in("ann@example.com").await;
    server.clock.advance(61);
    let (bob, bob_id) = server.sign_in("bob@example.com").await;
    let day = 24 * 3600;
    // Ann has four cans of one flavour a day, Bob two.
    for n in 0..40 {
        for i in 0..4 {
            server.add_can(&ann, "original", &format!("a{n}-{i}")).await;
        }
        for i in 0..2 {
            server.add_can(&bob, "original", &format!("b{n}-{i}")).await;
        }
        server.clock.advance(day);
    }
    let now = Month::of(common::START + 61 + 40 * day);

    // By month unless asked for another.
    let board = server.get("/v1/leaderboard", &bob).await;
    let board: Leaderboard = serde_json::from_value(board.body).unwrap();
    let row = |user: i64| board.rows.iter().find(|row| row.user == user).unwrap();
    for (session, user, had) in [(&ann, ann_id, 160), (&bob, bob_id, 80)] {
        let cans = server.get("/v1/cans", session).await.body;
        let cans: Cans = serde_json::from_value(cans).unwrap();
        assert_eq!(row(user).months, points::months(&cans.cans));
        // Also those of the same flavour on the same day.
        let counted: u32 = row(user).months.iter().flat_map(|m| m.cans.0).sum();
        assert_eq!(counted, had);
        assert!(row(user).months.len() >= 2);
    }
    let scores = |by| board.rows.iter().map(move |row| row.score(by, now));
    assert!(scores(Ranking::Month).is_sorted_by(|a, b| a >= b));

    let board = server.get("/v1/leaderboard?by=total", &bob).await;
    let board: Leaderboard = serde_json::from_value(board.body).unwrap();
    let mut scores = board.rows.iter().map(|row| row.score(Ranking::Total, now));
    assert!(scores.next() >= scores.next());
}

#[tokio::test]
async fn another_persons_collection() {
    let server = Server::new();
    let (sam, sam_id) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let first = server.add_can(&sam, "original", "k1").await.body;
    server.add_can(&sam, "nitro", "k2").await;
    server.delete("/v1/cans/2", &sam).await;
    let third = server.add_can(&sam, "khaotic", "k3").await.body;

    let board = server.get(&format!("/v1/users/{sam_id}/cans"), &kim).await;
    assert_eq!(board.status, StatusCode::OK);
    assert_eq!(
        board.body,
        json!({ "user": sam_id, "name": format!("User {sam_id}"), "cans": [first, third] })
    );
    assert_eq!(
        server.get("/v1/users/9999/cans", &kim).await.status,
        StatusCode::NOT_FOUND
    );
}

/// An app from before the backend's rename signs the old prefix, and still links.
#[tokio::test]
async fn an_older_app_signing_the_old_prefix_still_links() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = EccKeyPrivP256::create();
    let challenge = server
        .post("/v1/identities/challenge", Some(&sam), Value::Null)
        .await
        .body["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let old = format!("{LEGACY_LINK_PREFIX}{challenge}");
    let linked = link_with(&server, &sam, &key, &challenge, old.as_bytes()).await;
    assert_eq!(linked.status, StatusCode::OK);
}

/// Links a new TeamSpeak identity to the account; the answer and the key.
async fn link(server: &Server, session: &str, key: &EccKeyPrivP256) -> common::Answer {
    let challenge = server
        .post("/v1/identities/challenge", Some(session), Value::Null)
        .await;
    assert_eq!(challenge.status, StatusCode::OK);
    let challenge = challenge.body["challenge"].as_str().unwrap();
    link_with(server, session, key, challenge, &link_message(challenge)).await
}

async fn link_with(
    server: &Server,
    session: &str,
    key: &EccKeyPrivP256,
    challenge: &str,
    signed: &[u8],
) -> common::Answer {
    let signature = key.clone().sign(signed);
    server
        .post(
            "/v1/identities",
            Some(session),
            json!({
                "challenge": challenge,
                "public_key": key.to_pub().to_ts(),
                "signature": STANDARD.encode(signature),
                "source": "Flexspeak",
            }),
        )
        .await
}

#[tokio::test]
async fn linking_a_teamspeak_identity() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let key = EccKeyPrivP256::create();
    let linked = link(&server, &sam, &key).await;
    assert_eq!(linked.status, StatusCode::OK, "{:?}", linked.body);
    let identities = linked.body["identities"].as_array().unwrap();
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0]["uid"], key.to_pub().get_uid());
    assert_eq!(identities[0]["source"], "Flexspeak");
    assert_eq!(identities[0]["linked_at"], common::START);
    assert_eq!(
        server.get("/v1/me", &sam).await.body["identities"],
        linked.body["identities"]
    );

    // Linking it again is harmless.
    let again = link(&server, &sam, &key).await;
    assert_eq!(again.body["identities"].as_array().unwrap().len(), 1);

    // Unlinking.
    let uid = key.to_pub().get_uid();
    let unlinked = server
        .post("/v1/identities/unlink", Some(&sam), json!({ "uid": uid }))
        .await;
    assert_eq!(unlinked.status, StatusCode::OK);
    assert_eq!(unlinked.body["identities"], json!([]));
    let gone = server
        .post("/v1/identities/unlink", Some(&sam), json!({ "uid": uid }))
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_challenge_works_once_for_its_own_account_and_runs_out() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let key = EccKeyPrivP256::create();
    let challenge = server
        .post("/v1/identities/challenge", Some(&sam), Value::Null)
        .await
        .body["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let message = link_message(&challenge);

    // Someone else's challenge doesn't work, and doesn't use it up.
    let theirs = link_with(&server, &kim, &key, &challenge, &message).await;
    assert_eq!(theirs.status, StatusCode::GONE);

    // A bad signature fails and uses the challenge up.
    let bad = link_with(&server, &sam, &key, &challenge, b"something else").await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.error(), "invalid");
    let reused = link_with(&server, &sam, &key, &challenge, &message).await;
    assert_eq!(reused.status, StatusCode::GONE);
    assert_eq!(reused.error(), "expired");

    let challenge = server
        .post("/v1/identities/challenge", Some(&sam), Value::Null)
        .await
        .body["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    server.clock.advance(5 * 60 + 1);
    let late = link_with(&server, &sam, &key, &challenge, &link_message(&challenge)).await;
    assert_eq!(late.status, StatusCode::GONE);

    // A key signed by another key's owner doesn't match.
    let challenge = server
        .post("/v1/identities/challenge", Some(&sam), Value::Null)
        .await
        .body["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let other = EccKeyPrivP256::create();
    let forged = server
        .post(
            "/v1/identities",
            Some(&sam),
            json!({
                "challenge": challenge,
                "public_key": key.to_pub().to_ts(),
                "signature": STANDARD.encode(other.sign(&link_message(&challenge))),
                "source": "Flexspeak",
            }),
        )
        .await;
    assert_eq!(forged.status, StatusCode::BAD_REQUEST);

    // A private key is refused.
    let challenge = server
        .post("/v1/identities/challenge", Some(&sam), Value::Null)
        .await
        .body["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let private = server
        .post(
            "/v1/identities",
            Some(&sam),
            json!({
                "challenge": challenge,
                "public_key": key.to_ts(),
                "signature": STANDARD.encode(key.clone().sign(&link_message(&challenge))),
                "source": "Flexspeak",
            }),
        )
        .await;
    assert_eq!(private.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_identity_belongs_to_one_account() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let key = EccKeyPrivP256::create();
    assert_eq!(link(&server, &sam, &key).await.status, StatusCode::OK);
    let taken = link(&server, &kim, &key).await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert_eq!(taken.error(), "taken");

    server
        .post(
            "/v1/identities/unlink",
            Some(&sam),
            json!({ "uid": key.to_pub().get_uid() }),
        )
        .await;
    assert_eq!(link(&server, &kim, &key).await.status, StatusCode::OK);
}

async fn caffeine(server: &Server, session: &str, uids: &[&str]) -> common::Answer {
    server
        .post("/v1/caffeine", Some(session), json!({ "uids": uids }))
        .await
}

#[tokio::test]
async fn caffeine_comes_from_the_recent_cans_behind_each_linked_uid() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let (laptop, desktop) = (EccKeyPrivP256::create(), EccKeyPrivP256::create());
    assert_eq!(link(&server, &sam, &laptop).await.status, StatusCode::OK);
    assert_eq!(link(&server, &sam, &desktop).await.status, StatusCode::OK);
    let (laptop, desktop) = (laptop.to_pub().get_uid(), desktop.to_pub().get_uid());

    // A legacy can counts; one from before the reach doesn't.
    let hour_ago = common::START - 3600;
    let cans = json!({ "cans": [
        { "flavour": "khaotic", "at": common::START - CAFFEINE_REACH - 3600, "rarity": "common", "seed": 1 },
        { "flavour": "ultra-gold", "at": hour_ago, "rarity": "common", "seed": 2 },
    ]});
    let imported = server.post("/v1/cans/import", Some(&sam), cans).await;
    assert_eq!(imported.status, StatusCode::OK, "{:?}", imported.body);
    let now = server.add_can(&sam, "original", "k1").await.body["at"].clone();
    server.clock.advance(5);
    let removed = server.add_can(&sam, "nitro", "k2").await.body["id"].clone();
    server.delete(&format!("/v1/cans/{removed}"), &sam).await;

    let levels = caffeine(&server, &kim, &[&desktop, "unknown", &laptop, &desktop]).await;
    assert_eq!(levels.status, StatusCode::OK, "{:?}", levels.body);
    assert_eq!(
        levels.body,
        json!({ "people": [
            { "uid": desktop, "opened": [hour_ago, now] },
            { "uid": laptop, "opened": [hour_ago, now] },
        ]})
    );

    // Past the reach the person is still there, with nothing left.
    server.clock.advance(CAFFEINE_REACH);
    let later = caffeine(&server, &kim, &[&laptop]).await;
    assert_eq!(
        later.body,
        json!({ "people": [{ "uid": laptop, "opened": [] }] })
    );
}

/// The uid a TeamSpeak 6 server shows for this key: base64 of the SHA-256 of its public key.
fn ts6_uid(key: &EccKeyPrivP256) -> String {
    use sha2::Digest;
    STANDARD.encode(sha2::Sha256::digest(key.to_pub().to_ts().as_bytes()))
}

#[tokio::test]
async fn caffeine_knows_people_by_the_uid_a_teamspeak_6_server_shows() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let key = EccKeyPrivP256::create();
    assert_eq!(link(&server, &sam, &key).await.status, StatusCode::OK);
    let at = server.add_can(&sam, "original", "k1").await.body["at"].clone();
    let (ts3, ts6) = (key.to_pub().get_uid(), ts6_uid(&key));
    assert_ne!(ts3, ts6);
    let levels = caffeine(&server, &kim, &[&ts6, &ts3]).await;
    assert_eq!(
        levels.body,
        json!({ "people": [
            { "uid": ts6, "opened": [at] },
            { "uid": ts3, "opened": [at] },
        ]})
    );
}

#[tokio::test]
async fn caffeine_leaves_out_hidden_people_but_not_yourself() {
    let server = Server::new();
    let (dan, _) = server.sign_in("dan@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    let (dan_key, kim_key) = (EccKeyPrivP256::create(), EccKeyPrivP256::create());
    link(&server, &dan, &dan_key).await;
    link(&server, &kim, &kim_key).await;
    let (dan_uid, kim_uid) = (dan_key.to_pub().get_uid(), kim_key.to_pub().get_uid());
    let at = server.add_can(&dan, "original", "k1").await.body["at"].clone();
    server
        .send(
            Method::PATCH,
            "/v1/me",
            Some(&dan),
            None,
            Some(json!({ "hidden": true })),
        )
        .await;

    let seen_by_kim = caffeine(&server, &kim, &[&dan_uid, &kim_uid]).await;
    assert_eq!(
        seen_by_kim.body,
        json!({ "people": [{ "uid": kim_uid, "opened": [] }] })
    );
    let seen_by_dan = caffeine(&server, &dan, &[&dan_uid]).await;
    assert_eq!(
        seen_by_dan.body,
        json!({ "people": [{ "uid": dan_uid, "opened": [at] }] })
    );
}

#[tokio::test]
async fn a_caffeine_query_is_limited_in_size() {
    let server = Server::new();
    let (sam, _) = server.sign_in("sam@example.com").await;
    let empty = caffeine(&server, &sam, &[]).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.body, json!({ "people": [] }));
    let uids = vec!["someone"; CAFFEINE_UIDS + 1];
    let too_many = caffeine(&server, &sam, &uids).await;
    assert_eq!(too_many.status, StatusCode::BAD_REQUEST);
    assert_eq!(too_many.error(), "invalid");
    let uids = vec!["someone"; CAFFEINE_UIDS];
    assert_eq!(caffeine(&server, &sam, &uids).await.status, StatusCode::OK);
}

#[tokio::test]
async fn deleting_the_account_removes_everything() {
    let server = Server::new();
    let (sam, sam_id) = server.sign_in("sam@example.com").await;
    server.clock.advance(61);
    let (kim, _) = server.sign_in("kim@example.com").await;
    server.add_can(&sam, "original", "k1").await;
    server
        .post("/v1/cans/import", Some(&sam), json!({ "cans": [] }))
        .await;
    let key = EccKeyPrivP256::create();
    link(&server, &sam, &key).await;

    assert_eq!(
        server.delete("/v1/me", &sam).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        server.get("/v1/me", &sam).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        server
            .get(&format!("/v1/users/{sam_id}/cans"), &kim)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let board = server.get("/v1/leaderboard", &kim).await;
    assert_eq!(board.body["rows"].as_array().unwrap().len(), 1);
    // The identity is free again.
    assert_eq!(link(&server, &kim, &key).await.status, StatusCode::OK);

    // Signing in with the address again starts a new, empty account.
    let (again, again_id) = server.sign_in("sam@example.com").await;
    assert_ne!(again_id, sam_id);
    let me = server.get("/v1/me", &again).await.body;
    assert_eq!(me["imported"], false);
    assert_eq!(me["identities"], json!([]));
    assert_eq!(server.get("/v1/cans", &again).await.body["cans"], json!([]));
    assert_eq!(server.add_can(&again, "original", "k1").await.body["id"], 1);
}
