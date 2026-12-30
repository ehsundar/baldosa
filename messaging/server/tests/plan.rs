//! Planning and sending: `message-plan` (identity, copy, rendering, the inbox item, consent and caps)
//! and `dispatch-send.email` through the `dev` and `scripted` connectors, against a fake identity on a
//! local port. Also the admin's Messages and Outbox screens. One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Request, StatusCode},
    routing::get,
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    connectors::{Connectors, SendError, scripted::Scripted},
    copy::{self, SEEDS},
    jobs::{self, Services},
    migrate, requests,
    templates::Channel,
};
use messaging_client::MessageRequest;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

type People = Arc<Mutex<HashMap<Uuid, Value>>>;

const SERVICE_SECRET: &str = "dev-messaging-service-secret";

async fn fake_user(
    State(people): State<People>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, StatusCode> {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth != format!("Bearer {SERVICE_SECRET}") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    people
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

/// Identity on a local port, answering `GET /internal/users/{id}` from `people`.
async fn fake_identity(people: People) -> String {
    let app = Router::new()
        .route("/internal/users/{id}", get(fake_user))
        .with_state(people);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

fn person(email: &str, name: Option<&str>, signed_in: bool, status: &str) -> (Uuid, Value) {
    let id = Uuid::now_v7();
    (
        id,
        json!({
            "id": id, "email": email, "email_verified": signed_in, "name": name, "picture": null,
            "status": status, "created_at": 0, "roles": [], "origin": "invited",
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

    async fn invite(&self, key: &str, to: Uuid, inviter: Uuid) -> Uuid {
        let req = MessageRequest::new(
            "platform.invitation",
            vec![to],
            json!({"inviter": inviter.to_string(), "join_url": "https://baldosa.app/"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let s = &self.state;
        let mut tx = s.db.begin().await.unwrap();
        let q = requests::accept(
            &mut tx,
            &s.publisher,
            &s.config,
            &s.templates,
            "messaging",
            key,
            &req,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        q[0].message_id
    }

    /// Runs what is due, twice (planning publishes the sends).
    async fn settle(&self) {
        self.bus.drain().await.unwrap();
        self.bus.drain().await.unwrap();
    }

    async fn screen(&self, path: &str) -> String {
        let req = Request::get(format!("/v1/ui/screens{path}"))
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-permissions", "messaging.admin.view")
            .body(Body::empty())
            .unwrap();
        let res = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let b = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&b).into_owned();
        assert_eq!(status, StatusCode::OK, "{path}: {text}");
        text
    }
}

async fn world(pool: &PgPool, connectors: impl FnOnce(Connectors) -> Connectors) -> World {
    migrate(pool).await.unwrap();
    let people: People = Arc::default();
    let url = fake_identity(people.clone()).await;
    let config =
        Config::with_overrides(&format!("[identity]\ninternal_url = \"{url}\"\n")).unwrap();
    let state = AppState::new(config, pool.clone()).unwrap();
    let mut services = Services::new(state.config.clone(), state.templates.clone()).unwrap();
    services.connectors = connectors(services.connectors);
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    World { state, bus, people }
}

/// The seeded wording of platform.invitation, as if the CMS had sent it.
async fn copy(pool: &PgPool) {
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
}

async fn message(pool: &PgPool, id: Uuid) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, skip_reason FROM messages WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn email(pool: &PgPool, id: Uuid) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT status, reason FROM dispatches WHERE message_id = $1 AND channel = 'email'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn an_invitation_reaches_the_inbox_and_the_dev_outbox(pool: PgPool) {
    let w = world(&pool, |c| c).await;
    copy(&pool).await;
    let ana = w.add(person("ana.lopez@example.com", None, false, "active"));
    let ben = w.add(person("ben@example.com", Some("Ben Ortiz"), true, "active"));
    let id = w.invite("k1", ana, ben).await;
    w.settle().await;

    let (status, copy_rev): (String, Option<i32>) =
        sqlx::query_as("SELECT status, copy_rev FROM messages WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), copy_rev), ("planned", Some(1)));
    let (title, app, before, link): (String, String, bool, Option<String>) = sqlx::query_as(
        "SELECT title, app, before_sign_in, link FROM inbox_items WHERE message_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (title.as_str(), app.as_str(), before, link.as_deref()),
        (
            "Welcome to baldosa.app",
            "platform",
            true,
            Some("https://baldosa.app/")
        )
    );
    let (d, status, masked, connector, content): (Uuid, String, String, String, Option<Value>) =
        sqlx::query_as(
            "SELECT id, status, address_masked, connector, content FROM dispatches
              WHERE message_id = $1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (status.as_str(), masked.as_str(), connector.as_str()),
        ("sent", "a•••@example.com", "dev")
    );
    assert!(content.is_none(), "cleared once final");
    let kept: Value = sqlx::query_scalar("SELECT content FROM dev_outbox WHERE dispatch_id = $1")
        .bind(d)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept["subject"], "Ben Ortiz invited you to baldosa.app");
    assert!(
        kept["html"]
            .as_str()
            .unwrap()
            .contains("Accept the invitation")
    );

    // The admin.
    let overview = w.screen("/admin").await;
    assert!(overview.contains("email sent"), "{overview}");
    let list = w
        .screen("/admin/messages?template=platform.invitation")
        .await;
    assert!(list.contains(&id.to_string()), "{list}");
    let none = w.screen("/admin/messages?status=skipped").await;
    assert!(!none.contains(&id.to_string()));
    let detail = w.screen(&format!("/admin/messages/{id}")).await;
    assert!(
        detail.contains("Ben Ortiz") && detail.contains("a•••@example.com"),
        "{detail}"
    );
    let outbox = w.screen("/admin/outbox").await;
    assert!(outbox.contains("Ben Ortiz invited you"), "{outbox}");
    let item = w.screen(&format!("/admin/outbox/{d}")).await;
    assert!(item.contains("Open the HTML"), "{item}");
    // The link works by itself (a page load carries no sign-in), and only as it was signed.
    let link = item
        .split_once("/messaging/api/v1/admin/outbox/")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(l, _)| format!("/v1/admin/outbox/{l}"))
        .unwrap();
    let open = async |uri: String| {
        router(w.state.clone())
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    };
    let res = open(link.clone()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let b = res.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&b).contains("Ben Ortiz"));
    let later = link.replace("expires=", "expires=9");
    assert_eq!(open(later).await.status(), StatusCode::FORBIDDEN);
    let other = link.replace(&d.to_string(), &Uuid::now_v7().to_string());
    assert_eq!(open(other).await.status(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn invitations_follow_consent_and_caps(pool: PgPool) {
    let w = world(&pool, |c| c).await;
    copy(&pool).await;
    let ana = w.add(person("ana@example.com", None, false, "active"));
    let [ben, cat, dan] = ["ben", "cat", "dan"]
        .map(|n| w.add(person(&format!("{n}@example.com"), Some(n), true, "active")));
    let first = w.invite("k1", ana, ben).await;
    let again = w.invite("k2", ana, ben).await;
    let second = w.invite("k3", ana, cat).await;
    let third = w.invite("k4", ana, dan).await;
    // Someone who already signed in gets the inbox item only.
    let eve = w.add(person("eve@example.com", Some("Eve"), true, "active"));
    let signed_in = w.invite("k5", eve, ben).await;
    // Someone who turned invitations off.
    let fay = w.add(person("fay@example.com", None, false, "active"));
    sqlx::query(
        "INSERT INTO preferences (user_id, category, channel, enabled, source)
         VALUES ($1, 'invitation', 'email', false, 'unsubscribe')",
    )
    .bind(fay)
    .execute(&pool)
    .await
    .unwrap();
    let off = w.invite("k6", fay, ben).await;
    w.settle().await;

    assert_eq!(email(&pool, first).await.0, "sent");
    assert_eq!(
        email(&pool, again).await,
        (
            "skipped".into(),
            Some("already invited by the same person".into())
        )
    );
    assert_eq!(email(&pool, second).await.0, "sent");
    let (status, reason) = email(&pool, third).await;
    assert_eq!(status, "skipped");
    assert!(reason.unwrap().starts_with("invitation cap"));
    let (status, reason) = email(&pool, signed_in).await;
    assert_eq!(status, "skipped");
    assert!(reason.unwrap().contains("never signed in"));
    assert_eq!(
        email(&pool, off).await,
        (
            "skipped".into(),
            Some("turned off by the person (invitation, email)".into())
        )
    );
    // Every one of them is in the inbox.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM inbox_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 6);
}

#[sqlx::test(migrations = false)]
async fn planning_waits_for_copy_and_skips_who_it_cannot_reach(pool: PgPool) {
    let w = world(&pool, |c| c).await;
    copy(&pool).await;
    sqlx::query("UPDATE copies SET status = 'refused'")
        .execute(&pool)
        .await
        .unwrap();
    let ana = w.add(person("ana@example.com", None, false, "active"));
    let ben = w.add(person("ben@example.com", Some("Ben"), true, "active"));
    let sue = w.add(person("sue@example.com", None, true, "suspended"));
    let waiting = w.invite("k1", ana, ben).await;
    let unknown = w.invite("k2", Uuid::now_v7(), ben).await;
    let suspended = w.invite("k3", sue, ben).await;
    w.settle().await;

    // The CMS sent copy, but none that is valid: retried (still requested, nothing in the inbox).
    assert_eq!(message(&pool, waiting).await, ("requested".into(), None));
    let error: Option<String> = sqlx::query_scalar(
        "SELECT a.error FROM bus.attempts a JOIN bus.deliveries d ON d.id = a.delivery_id
          WHERE d.subscription = 'messaging.message-plan' AND d.message_id =
                (SELECT id FROM bus.messages WHERE dedup_key = $1)
          ORDER BY a.n DESC LIMIT 1",
    )
    .bind(format!("messaging:requested:{waiting}"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(error.unwrap().contains("no valid copy"));
    assert_eq!(
        message(&pool, unknown).await,
        (
            "skipped".into(),
            Some("identity does not know this person".into())
        )
    );
    assert_eq!(
        message(&pool, suspended).await,
        ("skipped".into(), Some("the person is suspended".into()))
    );
}

/// A sign-in link goes out before `cms seed` ran, no admin can read its code, and it is forgotten once it is sent.
#[sqlx::test(migrations = false)]
async fn a_code_to_an_address_goes_out_unseen_and_is_forgotten(pool: PgPool) {
    let scripted = Arc::new(Scripted::new("scripted", Channel::Email));
    let w = world(&pool, |c| c.with(scripted.clone())).await;
    let params = json!({
        "app": "Baldosa", "greeting": "Welcome back", "code": "482 913", "lasts": "15 minutes",
        "link": "https://baldosa.app/auth/email/open?t=x7Zk",
    });
    let request = MessageRequest::to_address(
        "identity.sign-in-link",
        "sam@example.com",
        params.as_object().cloned().unwrap(),
    );
    let s = &w.state;
    let mut tx = pool.begin().await.unwrap();
    let queued = requests::accept(
        &mut tx,
        &s.publisher,
        &s.config,
        &s.templates,
        "identity",
        "k1",
        &request,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let id = queued[0].message_id;
    let page = w.screen(&format!("/admin/messages/{id}")).await.to_string();
    assert!(page.contains("Not shown"), "{page}");
    assert!(
        !page.contains("482 913") && !page.contains("x7Zk"),
        "{page}"
    );

    w.settle().await;
    assert_eq!(email(&pool, id).await, ("sent".into(), None));
    let calls = scripted.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].address,
        messaging::connectors::Address::Email("sam@example.com".into())
    );
    let (address, params): (Option<String>, serde_json::Value) =
        sqlx::query_as("SELECT address, params FROM messages WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((address, params), (None, json!({})));
}

#[sqlx::test(migrations = false)]
async fn connector_outcomes_are_recorded(pool: PgPool) {
    let scripted = Arc::new(Scripted::new("scripted", Channel::Email));
    let w = world(&pool, |c| c.with(scripted.clone())).await;
    copy(&pool).await;
    let ben = w.add(person("ben@example.com", Some("Ben"), true, "active"));
    let [ana, cat] =
        ["ana", "cat"].map(|n| w.add(person(&format!("{n}@example.com"), None, false, "active")));

    scripted.then(Err(SendError::Permanent {
        reason: "the address does not exist".into(),
        suppress: true,
    }));
    let failed = w.invite("k1", ana, ben).await;
    w.settle().await;
    assert_eq!(
        email(&pool, failed).await,
        ("failed".into(), Some("the address does not exist".into()))
    );
    let calls = scripted.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].address,
        messaging::connectors::Address::Email("ana@example.com".into())
    );

    scripted.then(Err(SendError::Retry {
        reason: "429".into(),
        after: None,
    }));
    let later = w.invite("k2", cat, ben).await;
    w.settle().await;
    assert_eq!(
        email(&pool, later).await,
        ("queued".into(), None),
        "retried later"
    );
    let none: i64 = sqlx::query_scalar("SELECT count(*) FROM dev_outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(none, 0, "only the dev connector keeps an outbox");
}

#[sqlx::test(migrations = false)]
async fn a_channel_that_is_off_is_skipped(pool: PgPool) {
    let w = world(&pool, |c| c.without(Channel::Email)).await;
    copy(&pool).await;
    let ana = w.add(person("ana@example.com", None, false, "active"));
    let ben = w.add(person("ben@example.com", Some("Ben"), true, "active"));
    let id = w.invite("k1", ana, ben).await;
    w.settle().await;
    assert_eq!(message(&pool, id).await.0, "planned");
    assert_eq!(
        email(&pool, id).await,
        ("skipped".into(), Some("channel off".into()))
    );
}
