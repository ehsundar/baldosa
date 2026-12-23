//! Pairing through the HTTP API (mosaic/docs/pairing.md), against a real Postgres (one database per test)
//! and a stand-in for identity's internal API.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{Request, StatusCode},
    routing::{delete, get, post},
};
use http_body_util::BodyExt;
use mosaic::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Live sessions of the stand-in for identity.
type Sessions = Arc<Mutex<Vec<Uuid>>>;

async fn identity() -> (String, Sessions) {
    let sessions = Sessions::default();
    let app = Router::new()
        .route(
            "/internal/sessions",
            post(async |State(s): State<Sessions>| {
                let id = Uuid::now_v7();
                s.lock().unwrap().push(id);
                (StatusCode::CREATED, Json(json!({ "id": id })))
            }),
        )
        .route(
            "/internal/sessions/{id}/token",
            post(async |State(s): State<Sessions>, Path(id): Path<Uuid>| {
                if s.lock().unwrap().contains(&id) {
                    Ok(Json(
                        json!({ "access_token": format!("t-{id}"), "expires_in": 900 }),
                    ))
                } else {
                    Err(StatusCode::NOT_FOUND)
                }
            }),
        )
        .route(
            "/internal/sessions/{id}",
            delete(async |State(s): State<Sessions>, Path(id): Path<Uuid>| {
                s.lock().unwrap().retain(|x| *x != id);
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/internal/users/{id}",
            get(async || Json(json!({ "email": "ana@example.com", "name": "Ana" }))),
        )
        .with_state(sessions.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, sessions)
}

struct World {
    app: Router,
    db: PgPool,
    sessions: Sessions,
}

struct Mosaic {
    hardware_id: &'static str,
    secret: String,
}

fn mosaic(hardware_id: &'static str, secret: char) -> Mosaic {
    Mosaic {
        hardware_id,
        secret: secret.to_string().repeat(64),
    }
}

impl World {
    async fn new(db: PgPool) -> Self {
        let (url, sessions) = identity().await;
        let mut config = Config::defaults().unwrap();
        config.identity.internal_url = url;
        let app = router(AppState::new(config, db.clone()).unwrap());
        Self { app, db, sessions }
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, Value) {
        let r = self.app.clone().oneshot(req).await.unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn register(&self, d: &Mosaic) -> (StatusCode, Value) {
        let body = json!({ "hardware_id": d.hardware_id, "secret": d.secret, "firmware": "1.0" });
        self.send(
            Request::post("/v1/devices")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    /// The code a newly registered device shows.
    async fn code(&self, d: &Mosaic) -> String {
        let (status, body) = self.register(d).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["code"].as_str().unwrap().to_owned()
    }

    async fn device(
        &self,
        d: &Mosaic,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.send(
            Request::builder()
                .method(method)
                .uri(path)
                .header("x-mosaic-device", format!("{}:{}", d.hardware_id, d.secret))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    async fn enter(&self, d: &Mosaic, digits: &str) -> (StatusCode, Value) {
        self.device(d, "POST", "/v1/device/pairing", json!({ "digits": digits }))
            .await
    }

    async fn act(&self, user: Uuid, action: &str, body: Value) -> Value {
        let (status, result) = self
            .send(
                Request::post(format!("/v1/ui/actions/{action}"))
                    .header("x-auth-user-id", user.to_string())
                    .header("x-auth-email", "ana@example.com")
                    .header("x-auth-permissions", "mosaic.devices.*")
                    .header("baldosa-ui", "1.3")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{action}: {result}");
        result
    }

    async fn screen(&self, user: Uuid, route: &str) -> (StatusCode, String) {
        let (status, body) = self
            .send(
                Request::get(format!("/v1/ui/screens{route}"))
                    .header("x-auth-user-id", user.to_string())
                    .header("x-auth-email", "ana@example.com")
                    .header("baldosa-ui", "1.3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        (status, body.to_string())
    }

    /// Types the device's code on the website; returns the route of the page with the digits, and them.
    async fn start(&self, user: Uuid, code: &str) -> (String, String) {
        let r = self.act(user, "devices.add", json!({ "code": code })).await;
        assert_eq!(r["status"], "ok", "{r}");
        let route = r["then"]["route"].as_str().unwrap().to_owned();
        let digits: String = sqlx::query_scalar("SELECT digits FROM pairings WHERE user_id = $1")
            .bind(user)
            .fetch_one(&self.db)
            .await
            .unwrap();
        let (_, page) = self.screen(user, &route).await;
        assert!(
            page.contains(&format!("{} {}", &digits[..3], &digits[3..])),
            "{page}"
        );
        (route, digits)
    }

    async fn pair(&self, user: Uuid, d: &Mosaic) -> String {
        let code = self.code(d).await;
        let (route, digits) = self.start(user, &code).await;
        let (status, body) = self.enter(d, &digits).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["owner"], "Ana");
        route
    }
}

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
