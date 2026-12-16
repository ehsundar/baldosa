//! Identity's events: `POST /internal/identity/events` (signature, once per event) and `people-sync`
//! (an invited person gets `platform.invitation` end to end, through planning to the dev outbox; an erased
//! person is forgotten), against a fake identity on a local port. One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{Request, StatusCode},
    routing::get,
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, internal_router},
    config::Config,
    copy::{self, SEEDS},
    jobs::{self, Services},
    migrate, people,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

type People = Arc<Mutex<HashMap<Uuid, Value>>>;

const PATH: &str = "/internal/identity/events";
const EVENTS_SECRET: &str = "dev-messaging-identity-secret";

async fn fake_user(
    State(people): State<People>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, StatusCode> {
    people
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

fn person(email: &str, name: Option<&str>, signed_in: bool) -> (Uuid, Value) {
    let id = Uuid::now_v7();
    (
        id,
        json!({
            "id": id, "email": email, "email_verified": signed_in, "name": name, "picture": null,
            "status": "active", "created_at": 0, "roles": [], "origin": "invited",
            "first_sign_in_at": if signed_in { Some("2026-01-01T00:00:00Z") } else { None },
        }),
    )
}

struct World {
    state: AppState,
    bus: bus::Bus,
    people: People,
}

impl World {
    fn add(&self, (id, p): (Uuid, Value)) -> Uuid {
        self.people.lock().unwrap().insert(id, p);
        id
    }

    /// Identity's delivery of one event, signed with `secret`.
    async fn deliver(
        &self,
        secret: &str,
        id: Uuid,
        topic: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let body =
            serde_json::to_vec(&json!({ "id": id, "topic": topic, "payload": payload })).unwrap();
        let sig = bui_server::signing::sign(
            secret,
            OffsetDateTime::now_utc().unix_timestamp(),
            "POST",
            PATH,
            &body,
        )
        .unwrap();
        let req = Request::post(PATH)
            .header(people::SIGNATURE_HEADER, sig)
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let res = internal_router(self.state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn created(&self, user: Uuid, origin: &str, app: Option<&str>, by: Option<Uuid>) {
        let (status, body) = self
            .deliver(
                EVENTS_SECRET,
                Uuid::now_v7(),
                "user.created",
                json!({
                    "user_id": user, "origin": origin, "created_by_app": app,
                    "created_by_user": by, "signed_in": origin == "sign_in",
                }),
            )
            .await;
        assert_eq!(
            (status, &body["status"]),
            (StatusCode::OK, &json!("accepted"))
        );
    }

    /// Runs what is due until nothing is left: the event, the request, the plan, the send.
    async fn settle(&self) {
        for _ in 0..4 {
            self.bus.drain().await.unwrap();
        }
    }
}

async fn world(pool: &PgPool) -> World {
    migrate(pool).await.unwrap();
    let people: People = Arc::default();
    let app = Router::new()
        .route("/internal/users/{id}", get(fake_user))
        .with_state(people.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let config =
        Config::with_overrides(&format!("[identity]\ninternal_url = \"http://{addr}\"\n")).unwrap();
    let state = AppState::new(config, pool.clone()).unwrap();
    let services = Services::new(state.config.clone(), state.templates.clone()).unwrap();
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    // The seeded wording of platform.invitation, as if the CMS had sent it.
    let (_, file) = SEEDS
        .iter()
        .find(|(id, _)| *id == "platform.invitation")
        .unwrap();
    sqlx::query(
        "INSERT INTO copies (document_id, rev, template, fields, status)
         VALUES ($1, 1, 'platform.invitation', $2, 'valid')",
    )
    .bind(Uuid::now_v7())
    .bind(json!(copy::parse_seed(file).unwrap()))
    .execute(pool)
    .await
    .unwrap();
    World { state, bus, people }
}

async fn count(pool: &PgPool, sql: &'static str, user: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn identity_events_are_signed_and_accepted_once(pool: PgPool) {
    let w = world(&pool).await;
    let payload = json!({ "user_id": Uuid::now_v7() });
    let id = Uuid::now_v7();

    let (status, body) = w
        .deliver("not-the-secret", id, "user.erased", payload.clone())
        .await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::UNAUTHORIZED, &json!("invalid_signature"))
    );

    let (status, body) = w
        .deliver(EVENTS_SECRET, id, "user.erased", payload.clone())
        .await;
    assert_eq!(
        (status, &body["status"]),
        (StatusCode::OK, &json!("accepted"))
    );
    let (status, body) = w
        .deliver(EVENTS_SECRET, id, "user.erased", payload.clone())
        .await;
    assert_eq!(
        (status, &body["status"]),
        (StatusCode::OK, &json!("duplicate"))
    );
    let (_, body) = w
        .deliver(EVENTS_SECRET, Uuid::now_v7(), "user.first_sign_in", payload)
        .await;
    assert_eq!(body["status"], "ignored");

    let topics: Vec<(String, String)> =
        sqlx::query_as("SELECT topic, dedup_key FROM bus.messages WHERE topic LIKE 'identity.%'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        topics,
        vec![(people::USER_ERASED.to_owned(), format!("identity:{id}"))]
    );

    // With the link switched off (an empty secret), identity is asked to come back later.
    let off = AppState::new(
        Config::with_overrides("[identity]\nevents_secret = \"\"\n").unwrap(),
        pool.clone(),
    )
    .unwrap();
    let w = World { state: off, ..w };
    let (status, _) = w
        .deliver(EVENTS_SECRET, Uuid::now_v7(), "user.erased", json!({}))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrations = false)]
async fn an_invited_person_gets_the_invitation_end_to_end(pool: PgPool) {
    let w = world(&pool).await;
    let ana = w.add(person("ana.lopez@example.com", None, false));
    let ben = w.add(person("ben@example.com", Some("Ben Ortiz"), true));
    let cleo = w.add(person("cleo@example.com", None, true));
    let dan = w.add(person("dan@example.com", None, false));

    w.created(ana, "invited", Some("baldosa"), Some(ben)).await;
    // Signed in on their own, or invited by nobody (identity's CLI): no invitation.
    w.created(cleo, "sign_in", None, None).await;
    w.created(dan, "invited", Some("platform"), None).await;
    w.settle().await;

    let rows: Vec<(Uuid, String, String, Value, Option<String>, String)> = sqlx::query_as(
        "SELECT user_id, template, app, params, inviter, status FROM messages ORDER BY requested_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (user, template, app, params, inviter, status) = &rows[0];
    assert_eq!(
        (*user, template.as_str(), app.as_str(), status.as_str()),
        (ana, "platform.invitation", "messaging", "planned")
    );
    assert_eq!(inviter.as_deref(), Some(ben.to_string().as_str()));
    assert_eq!(params["join_url"], "https://ehsandar.dev/baldosa/");

    let (title, link): (String, Option<String>) =
        sqlx::query_as("SELECT title, link FROM inbox_items WHERE user_id = $1")
            .bind(ana)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (title.as_str(), link.as_deref()),
        (
            "Welcome to ehsandar.dev",
            Some("https://ehsandar.dev/baldosa/")
        )
    );
    let (masked, content): (String, Value) = sqlx::query_as(
        "SELECT o.address_masked, o.content FROM dev_outbox o
           JOIN dispatches d ON d.id = o.dispatch_id
           JOIN messages m ON m.id = d.message_id
          WHERE m.user_id = $1",
    )
    .bind(ana)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(masked, "a•••@example.com");
    assert_eq!(content["subject"], "Ben Ortiz invited you to ehsandar.dev");

    // Re-delivered by identity under a new bus message: still one invitation (key invitation:<id>).
    w.created(ana, "invited", Some("baldosa"), Some(ben)).await;
    w.settle().await;
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM messages WHERE user_id = $1",
            ana
        )
        .await,
        1
    );

    // Each people-sync outcome is on the bus, for the admin.
    let skips: Vec<String> = sqlx::query_scalar(
        "SELECT d.last_error FROM bus.deliveries d WHERE d.subscription = 'people-sync'
            AND d.last_error IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(skips.is_empty(), "{skips:?}");
}

#[sqlx::test(migrations = false)]
async fn an_erased_person_is_forgotten(pool: PgPool) {
    let w = world(&pool).await;
    let ana = w.add(person("ana.lopez@example.com", None, false));
    let ben = w.add(person("ben@example.com", Some("Ben Ortiz"), true));
    w.created(ana, "invited", Some("baldosa"), Some(ben)).await;
    w.settle().await;
    sqlx::query(
        "INSERT INTO preferences (user_id, category, channel, enabled, source)
         VALUES ($1, 'marketing', 'email', true, 'settings')",
    )
    .bind(ana)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM inbox_items WHERE user_id = $1",
            ana
        )
        .await,
        1
    );

    // The inviter goes first: the invitation stays, without their name.
    let (_, body) = w
        .deliver(
            EVENTS_SECRET,
            Uuid::now_v7(),
            "user.erased",
            json!({ "user_id": ben }),
        )
        .await;
    assert_eq!(body["status"], "accepted");
    w.settle().await;
    let inviter: Option<String> =
        sqlx::query_scalar("SELECT inviter FROM messages WHERE user_id = $1")
            .bind(ana)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(inviter, None);

    w.deliver(
        EVENTS_SECRET,
        Uuid::now_v7(),
        "user.erased",
        json!({ "user_id": ana }),
    )
    .await;
    w.settle().await;
    for sql in [
        "SELECT count(*) FROM messages WHERE user_id = $1",
        "SELECT count(*) FROM inbox_items WHERE user_id = $1",
        "SELECT count(*) FROM preferences WHERE user_id = $1",
    ] {
        assert_eq!(count(&pool, sql, ana).await, 0, "{sql}");
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM dev_outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
