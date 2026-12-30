//! "Write to us" (messaging/docs/messaging.md §8a) and messages to an address (§3): the form as a host app's
//! mount sees it, what is kept, the copy, the word to whoever answers, and the answer. One database per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    connectors::Address,
    contact,
    copy::{self, SEEDS},
    jobs::{self, Services},
    migrate, requests,
};
use messaging_client::MessageRequest;
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const MEMBER: &str = "tiles.contact.send";

async fn state(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    for (id, file) in SEEDS {
        sqlx::query(
            "INSERT INTO copies (document_id, rev, template, fields, status)
             VALUES ($1, 1, $2, $3, 'valid')",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(json!(copy::parse_seed(file).unwrap()))
        .execute(pool)
        .await
        .unwrap();
    }
    AppState::new(Config::defaults().unwrap(), pool.clone()).unwrap()
}

async fn call(s: &AppState, req: Request<Body>) -> (StatusCode, Value) {
    let res = router(s.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn send(s: &AppState, user: Option<Uuid>, key: &str, params: Value) -> Value {
    let mut b = Request::post("/v1/mounts/tiles/ui/actions/contact.send")
        .header("content-type", "application/json")
        .header("user-agent", "Test/1.0 (a phone)")
        .header("idempotency-key", key);
    if let Some(u) = user {
        b = b
            .header("x-auth-user-id", u.to_string())
            .header("x-auth-email", "leila@example.com")
            .header("x-auth-permissions", MEMBER);
    }
    let (status, v) = call(s, b.body(Body::from(params.to_string())).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    v
}

async fn admin(s: &AppState, action: &str, params: Value) -> Value {
    let (status, v) = call(
        s,
        Request::post(format!("/v1/ui/actions/{action}"))
            .header("content-type", "application/json")
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-permissions", "messaging.admin.*")
            .body(Body::from(params.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    v
}

async fn waiting(s: &AppState, permissions: &str) -> (StatusCode, Value) {
    let req = Request::get("/v1/ui/screens/admin/waiting")
        .header("x-auth-user-id", Uuid::now_v7().to_string())
        .header("x-auth-session-id", Uuid::now_v7().to_string())
        .header("x-auth-email", "boss@example.com")
        .header("x-auth-permissions", permissions);
    call(s, req.body(Body::empty()).unwrap()).await
}

async fn templates(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT template FROM messages ORDER BY requested_at, id")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_person_writes_and_gets_a_copy(pool: PgPool) {
    let s = state(&pool).await;
    let user = Uuid::now_v7();
    let words = json!({"message": "Can I put two tiles\nside by side?", "device": true, "about": "/my-tiles"});
    let v = send(&s, Some(user), "k1", words.clone()).await;
    assert_eq!(v["status"], "replace", "{v}");
    assert!(v.to_string().contains("leila@example.com"), "{v}");
    // Once, however often it arrives.
    send(&s, Some(user), "k1", words).await;

    let kept = contact::list(&pool, 10).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].body, "Can I put two tiles\nside by side?");
    assert_eq!(kept[0].user_id, Some(user));
    assert_eq!(kept[0].email, None);
    assert_eq!(kept[0].about.as_deref(), Some("/my-tiles"));
    assert_eq!(kept[0].device.as_deref(), Some("Test/1.0 (a phone)"));
    assert_eq!(templates(&pool).await, ["platform.contact-copy"]);
    // Whoever answers is told, without the words.
    let told: Value = sqlx::query_scalar(
        "SELECT payload FROM bus.messages WHERE topic = 'messaging.messaging.request'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(told["to_role"], "admin");
    assert!(!told.to_string().contains("side by side"), "{told}");

    assert_eq!(contact::forget(&pool, user).await.unwrap(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_visitor_is_answered_at_the_address_they_left(pool: PgPool) {
    let s = state(&pool).await;
    let services = Services::new(s.config.clone(), s.templates.clone()).unwrap();
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    let v = send(
        &s,
        None,
        "k1",
        json!({"message": "Hello", "email": "nobody"}),
    )
    .await;
    assert_eq!(v["status"], "invalid", "{v}");
    let v = send(
        &s,
        None,
        "k2",
        json!({"message": "Hello", "email": "sam@example.com", "device": false, "about": "https://elsewhere.test"}),
    )
    .await;
    assert_eq!(v["status"], "replace", "{v}");
    assert!(
        templates(&pool).await.is_empty(),
        "no copy to an address anybody can type"
    );
    let c = contact::list(&pool, 10).await.unwrap().remove(0);
    assert_eq!(
        (c.email.as_deref(), c.device, c.about),
        (Some("sam@example.com"), None, None)
    );

    // Baldosa's "Today" shows messaging's own list of who waits.
    let (status, waiting) = waiting(&s, "messaging.admin.*").await;
    assert_eq!(status, StatusCode::OK, "{waiting}");
    let link = format!("/admin/~messaging/contact/{}", c.id);
    assert!(waiting.to_string().contains(&link), "{waiting}");
    let (status, _) = self::waiting(&s, "tiles.admin.*").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let done = json!({"id": c.id.to_string(), "answer": "Hello Sam.\n1. Yes *really*"});
    let v = admin(&s, "admin.contact.answer", done.clone()).await;
    assert_eq!(v["status"], "ok", "{v}");
    let again = admin(&s, "admin.contact.answer", done).await;
    assert_eq!(again["code"], "answered", "{again}");
    let (_, none) = self::waiting(&s, "messaging.admin.*").await;
    assert!(
        none.to_string().contains("No messages are waiting"),
        "{none}"
    );

    // It goes out to the address, and nothing remembers the address after that.
    // Planned, sent.
    for _ in 0..4 {
        bus.drain().await.unwrap();
    }
    let (user, address): (Uuid, Option<String>) = sqlx::query_as(
        "SELECT user_id, address FROM messages WHERE template = 'platform.contact-answer'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(user, requests::nobody("sam@example.com"));
    assert_eq!(address, None);
    let (hash, status): (Vec<u8>, String) =
        sqlx::query_as("SELECT address_hash, status FROM dispatches WHERE channel = 'email'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "sent");
    assert_eq!(hash, Address::Email("sam@example.com".into()).hash());
    let html: String = sqlx::query_scalar("SELECT content->>'html' FROM dev_outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(html.contains("Hello Sam.<br />\n1. Yes *really*"), "{html}");
    let inbox: i64 = sqlx::query_scalar("SELECT count(*) FROM inbox_items WHERE user_id = $1")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(inbox, 0);
}

#[sqlx::test(migrations = false)]
async fn a_visitor_writes_a_few_times_a_day(pool: PgPool) {
    let s = state(&pool).await;
    let n = s.config.limits.messaging.contact.visitors.requests;
    for i in 0..=n {
        let v = send(
            &s,
            None,
            &format!("k{i}"),
            json!({"message": "Hello", "email": "sam@example.com"}),
        )
        .await;
        if i < n {
            assert_eq!(v["status"], "replace", "{v}");
        } else {
            assert_eq!(v["code"], "rate_limited", "{v}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn only_some_templates_go_to_an_address(pool: PgPool) {
    let s = state(&pool).await;
    let mut tx = pool.begin().await.unwrap();
    let mut accept = async |template: &str, address: &str| {
        let mut params = Map::new();
        params.insert("answer".into(), json!("Hi"));
        params.insert(
            "contact_url".into(),
            json!("https://baldosa.app/tiles/contact"),
        );
        requests::accept(
            &mut tx,
            &s.publisher,
            &s.config,
            &s.templates,
            "messaging",
            &format!("{template}:{address}"),
            &MessageRequest::to_address(template, address, params),
        )
        .await
        .map(|_| ())
        .map_err(|r| r.refusal.error)
    };
    for bad in ["nobody", "a@b", "a b@c.de", "a@b.c\r\nBcc: x@y.z", "@b.c"] {
        assert_eq!(
            accept("platform.contact-answer", bad).await.unwrap_err(),
            "bad_recipients"
        );
    }
    assert_eq!(
        accept("platform.contact-copy", "sam@example.com")
            .await
            .unwrap_err(),
        "bad_recipients"
    );
    accept("platform.contact-answer", "sam@example.com")
        .await
        .unwrap();
}

/// What identity asks for when somebody signs in by email (`identity/src/email.rs`), word for word.
#[sqlx::test(migrations = false)]
async fn a_sign_in_link_goes_to_the_address_it_was_asked_for(pool: PgPool) {
    let s = state(&pool).await;
    let params = json!({
        "app": "Baldosa",
        "greeting": "Welcome to Baldosa",
        "link": "https://baldosa.app/auth/email/open?t=x7Zk",
        "code": "482 913",
        "lasts": "15 minutes",
    });
    let mut tx = pool.begin().await.unwrap();
    let queued = requests::accept(
        &mut tx,
        &s.publisher,
        &s.config,
        &s.templates,
        "identity",
        "sign-in:1",
        &MessageRequest::to_address(
            "identity.sign-in-link",
            "sam@example.com",
            params.as_object().cloned().unwrap(),
        ),
    )
    .await
    .map_err(|r| r.refusal.message)
    .unwrap();
    assert_eq!(queued.len(), 1);
}
