//! Pairing through the HTTP API (mosaic/docs/pairing.md), against a real Postgres (one database per test)
//! and a stand-in for identity's internal API.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::{Mosaic, World, mosaic};
use mosaic::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn other_digits(digits: &str) -> String {
    format!("{:06}", (digits.parse::<u32>().unwrap() + 1) % 1_000_000)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn both_sides_are_needed_and_the_device_gets_tokens(db: PgPool) {
    let w = World::new(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    let code = w.code(&d).await;

    // Digits mean nothing before someone starts on the website, and there is no token before pairing.
    let (status, body) = w.enter(&d, "123456").await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("no_pairing"))
    );
    let (status, _) = w.device(&d, "POST", "/v1/device/token", json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The code is forgiving: any case, with or without the dash.
    let (route, digits) = w.start(ana, &code.to_lowercase().replace('-', " ")).await;
    let (_, body) = w.enter(&d, &other_digits(&digits)).await;
    assert_eq!(body["error"]["code"], "wrong_digits");
    assert!(w.sessions.lock().unwrap().is_empty());
    let (status, body) = w.enter(&d, &digits).await;
    assert_eq!((status, &body["owner"]), (StatusCode::OK, &json!("Ana")));

    let (status, token) = w.device(&d, "POST", "/v1/device/token", json!({})).await;
    assert_eq!(
        (status, &token["expires_in"]),
        (StatusCode::OK, &json!(900))
    );
    assert!(w.screen(ana, "/").await.1.contains("mosaic 9d98"));
    assert_eq!(w.screen(ana, &route).await.0, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_belongs_to_one_person_until_released(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    let route = w.pair(ana, &d).await;
    let code = w.code(&d).await;

    // Neither Ben nor Ana can add it again, and Ben sees nothing of it.
    for (user, reason) in [(ben, "someone else"), (ana, "yours already")] {
        let r = w.act(user, "devices.add", json!({ "code": code })).await;
        assert_eq!(r["status"], "invalid");
        assert!(
            r["field_errors"]["code"].as_str().unwrap().contains(reason),
            "{r}"
        );
    }
    let (_, page) = w.screen(ben, &route).await;
    assert!(
        page.contains("no longer works") && !page.contains("9d98"),
        "{page}"
    );
    let id = route.rsplit('/').next().unwrap();
    let (status, _) = w
        .send(
            Request::post("/v1/ui/actions/devices.remove")
                .header("x-auth-user-id", ben.to_string())
                .header("x-auth-email", "ben@example.com")
                .header("x-auth-permissions", "mosaic.devices.*")
                .body(Body::from(json!({ "id": id }).to_string()))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Ana removes it: its session ends at once, and Ben can have it.
    w.act(ana, "devices.remove", json!({ "id": id })).await;
    assert!(w.sessions.lock().unwrap().is_empty());
    let (status, _) = w.device(&d, "POST", "/v1/device/token", json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.pair(ben, &d).await;
    assert!(!w.screen(ana, "/").await.1.contains("9d98"));

    // The device itself can let go too.
    let (status, _) = w
        .device(&d, "DELETE", "/v1/device/pairing", json!({}))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(w.sessions.lock().unwrap().is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_same_hardware_is_registered_once(db: PgPool) {
    let w = World::new(db).await;
    let ana = Uuid::now_v7();
    let (d, erased) = (mosaic("c49e7e1d9d98", 'a'), mosaic("c49e7e1d9d98", 'b'));
    let code = w.code(&d).await;
    assert_eq!(w.code(&d).await, code, "a restart keeps the code");

    // Erased while unpaired: the same row with a new secret and code, and an unfinished pairing is void.
    let (_, digits) = w.start(ana, &code).await;
    assert_ne!(w.code(&erased).await, code);
    let (_, body) = w.enter(&erased, &digits).await;
    assert_eq!(body["error"]["code"], "no_pairing");
    assert_eq!(w.enter(&d, &digits).await.0, StatusCode::UNAUTHORIZED);

    // Paired: nobody can take its place, not even with the right hardware id.
    w.pair(ana, &erased).await;
    let (status, body) = w.register(&d).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("device_paired"))
    );
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM devices")
        .fetch_one(&w.db)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn digits_run_out(db: PgPool) {
    let w = World::new(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    let code = w.code(&d).await;

    let (_, digits) = w.start(ana, &code).await;
    let wrong = other_digits(&digits);
    for attempt in 1..=5 {
        let (_, body) = w.enter(&d, &wrong).await;
        let want = if attempt < 5 {
            "wrong_digits"
        } else {
            "pairing_ended"
        };
        assert_eq!(body["error"]["code"], want, "attempt {attempt}");
    }
    assert_eq!(w.enter(&d, &digits).await.1["error"]["code"], "no_pairing");

    let (route, digits) = w.start(ana, &code).await;
    sqlx::query("UPDATE pairings SET expires_at = now() - interval '1 second'")
        .execute(&w.db)
        .await
        .unwrap();
    assert!(w.screen(ana, &route).await.1.contains("no longer works"));
    assert_eq!(
        w.enter(&d, &digits).await.1["error"]["code"],
        "pairing_ended"
    );
}

/// Two people race for one device, and the device sends its digits twice: exactly one pairing.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_race_has_one_winner(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    let code = w.code(&d).await;
    w.start(ana, &code).await;
    let (_, digits) = w.start(ben, &code).await; // replaces Ana's
    let (a, b) = tokio::join!(w.enter(&d, &digits), w.enter(&d, &digits));
    let won = [a.0, b.0].iter().filter(|s| **s == StatusCode::OK).count();
    assert_eq!((won, w.sessions.lock().unwrap().len()), (1, 1));
    let owner: Uuid = sqlx::query_scalar("SELECT owner_id FROM devices")
        .fetch_one(&w.db)
        .await
        .unwrap();
    assert_eq!(owner, ben);
}

/// "Sign out everywhere" and suspension end the session at identity; the pairing follows.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_session_that_ended_ends_the_pairing(db: PgPool) {
    let w = World::new(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    w.sessions.lock().unwrap().clear();
    let (status, body) = w.device(&d, "POST", "/v1/device/token", json!({})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("not_paired"))
    );
    assert_eq!(
        w.device(&d, "GET", "/v1/device", json!({})).await.1["owner"],
        Value::Null
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn strangers_get_nothing(db: PgPool) {
    let w = World::new(db).await;
    let (d, imposter) = (mosaic("c49e7e1d9d98", 'a'), mosaic("c49e7e1d9d98", 'c'));
    w.code(&d).await;
    for (method, path) in [("GET", "/v1/device"), ("POST", "/v1/device/token")] {
        assert_eq!(
            w.device(&imposter, method, path, json!({})).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    for path in ["/v1/ui/screens/", "/v1/device"] {
        let req = Request::get(path).body(Body::empty()).unwrap();
        assert_eq!(w.send(req).await.0, StatusCode::UNAUTHORIZED);
    }
    let bad = Mosaic {
        hardware_id: "not-hardware",
        secret: "short".into(),
    };
    assert_eq!(w.register(&bad).await.0, StatusCode::BAD_REQUEST);
}

/// For the device's time zone (mosaic/docs/time.md). Cloudflare says where a request is from.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_learns_which_country_it_is_in(db: PgPool) {
    let w = World::new(db).await;
    for (header, expected) in [
        (Some("GB"), json!("GB")),
        (Some("XX"), Value::Null),
        (Some("T1"), Value::Null),
        (Some("gb; x"), Value::Null),
        (None, Value::Null),
    ] {
        let mut request = Request::post("/v1/devices").header("content-type", "application/json");
        if let Some(country) = header {
            request = request.header("cf-ipcountry", country);
        }
        let body = json!({ "hardware_id": "c49e7e1d9d98", "secret": "a".repeat(64) });
        let (status, answer) = w
            .send(request.body(Body::from(body.to_string())).unwrap())
            .await;
        assert_eq!((status, &answer["country"]), (StatusCode::OK, &expected));
    }
}

/// ADR-0070: a deleted account leaves its devices to nobody, and only its own.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deleted_account_lets_go_of_its_devices(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben) = (Uuid::now_v7(), Uuid::now_v7());
    let (hers, his) = (mosaic("c49e7e1d9d98", 'a'), mosaic("c49e7e1d9d99", 'b'));
    w.pair(ana, &hers).await;
    w.pair(ben, &his).await;
    let bus = mosaic::jobs::build(&w.state).await.unwrap();
    let mut c = w.db.acquire().await.unwrap();
    bus::Publisher::new("identity", w.state.config.limits.bus.clone())
        .publish(
            &mut c,
            bus::Message::new("identity.user.erased", json!({ "user_id": ana }))
                .key(ana.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    bus.drain().await.unwrap();
    let owners: Vec<Uuid> =
        sqlx::query_scalar("SELECT owner_id FROM devices WHERE owner_id IS NOT NULL")
            .fetch_all(&w.db)
            .await
            .unwrap();
    assert_eq!(owners, [ben]);
}
