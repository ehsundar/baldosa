//! Requests for messages: `requests::accept` (checked, idempotent per (app, key, user)) and the
//! `messaging.requests` subscription taking `<app>.messaging.request` from the one bus. One database
//! per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::http::StatusCode;
use messaging::{
    app::AppState,
    config::Config,
    jobs, migrate,
    requests::{self, Refused},
};
use messaging_client::{Accepted, MessageRequest};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

async fn state(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    AppState::new(Config::defaults().unwrap(), pool.clone()).unwrap()
}

fn params() -> Map<String, Value> {
    json!({"inviter": Uuid::now_v7().to_string(), "join_url": "https://ehsandar.dev/"})
        .as_object()
        .unwrap()
        .clone()
}

/// `accept` as `app` with `key`, in its own transaction: `(status, body)` as the old HTTP answer was.
async fn post(s: &AppState, app: &str, key: &str, body: &Value) -> (StatusCode, Value) {
    let req: MessageRequest = match serde_json::from_value(body.clone()) {
        Ok(r) => r,
        Err(_) => return (StatusCode::BAD_REQUEST, json!({"error": "invalid"})),
    };
    let mut tx = s.db.begin().await.unwrap();
    match requests::accept(
        &mut tx,
        &s.publisher,
        &s.config,
        &s.templates,
        app,
        key,
        &req,
    )
    .await
    {
        Ok(messages) => {
            tx.commit().await.unwrap();
            (StatusCode::ACCEPTED, json!(Accepted { messages }))
        }
        Err(Refused { status, refusal }) => (status, json!(refusal)),
    }
}

async fn requested(pool: &PgPool) -> Vec<(String, Value, bool)> {
    sqlx::query_as(
        "SELECT key, payload, available_at > published_at + interval '1 hour'
           FROM bus.messages WHERE topic = 'messaging.message.requested' ORDER BY published_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_request_makes_one_message_per_person_once(pool: PgPool) {
    let s = state(&pool).await;
    let (ana, ben) = (Uuid::now_v7(), Uuid::now_v7());
    let corr = Uuid::now_v7();
    let req = json!(
        MessageRequest::new("platform.invitation", vec![ana, ben, ana], params()).correlation(corr)
    );
    let (status, v) = post(&s, "messaging", "k1", &req).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{v}");
    let ids: Vec<(String, String)> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["user_id"].as_str().unwrap().to_owned(),
                m["message_id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(ids.len(), 2, "a repeated recipient counts once");
    type Row = (Uuid, String, String, Option<String>, Option<Uuid>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT user_id, category, status, inviter, correlation_id FROM messages ORDER BY user_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| r.1 == "invitation" && r.2 == "requested" && r.4 == Some(corr))
    );
    assert!(rows.iter().all(|r| r.3.is_some()), "the inviter is kept");
    let bus = requested(&pool).await;
    assert_eq!(bus.len(), 2);
    for (key, payload, delayed) in &bus {
        let (user, id) = ids.iter().find(|(u, _)| u == key).unwrap();
        assert_eq!(payload["message_id"].as_str(), Some(id.as_str()), "{user}");
        assert!(!delayed);
    }

    // The same key again: the same ids, nothing new.
    let (status, again) = post(&s, "messaging", "k1", &req).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(again, v);
    assert_eq!(requested(&pool).await.len(), 2);

    // A key reused for another template is a conflict.
    sqlx::query("UPDATE messages SET template = 'platform.other' WHERE user_id = $1")
        .bind(ana)
        .execute(&pool)
        .await
        .unwrap();
    let (status, v) = post(&s, "messaging", "k1", &req).await;
    assert_eq!(
        (status, v["error"].as_str()),
        (StatusCode::CONFLICT, Some("idempotency_key_reused"))
    );

    // Later: not before send_at.
    let later = MessageRequest::new("platform.invitation", vec![ana], params())
        .send_at(OffsetDateTime::now_utc() + Duration::days(2));
    let (status, _) = post(&s, "messaging", "k2", &json!(later)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(requested(&pool).await.last().unwrap().2);
}

#[sqlx::test(migrations = false)]
async fn requests_are_checked(pool: PgPool) {
    let s = state(&pool).await;
    let ana = Uuid::now_v7();
    let ok = json!(MessageRequest::new(
        "platform.invitation",
        vec![ana],
        params()
    ));
    let refused = |status: StatusCode, v: &Value, error: &str| {
        assert_eq!((status, v["error"].as_str()), (status, Some(error)), "{v}");
    };

    // Baldosa (`tiles`) is listed but may not send platform templates.
    let (status, v) = post(&s, "tiles", "k", &ok).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    refused(status, &v, "template_not_allowed");

    let cases = [
        (
            json!(MessageRequest::new("platform.nope", vec![ana], params())),
            "unknown_template",
        ),
        (
            json!(MessageRequest::new("platform.invitation", vec![], params())),
            "bad_recipients",
        ),
        (
            json!(MessageRequest::new(
                "platform.invitation",
                (0..101).map(|_| Uuid::now_v7()).collect(),
                params()
            )),
            "bad_recipients",
        ),
        (
            json!(
                MessageRequest::new("platform.invitation", vec![ana], params())
                    .send_at(OffsetDateTime::now_utc() + Duration::days(61))
            ),
            "send_at_too_late",
        ),
        (
            json!({"template": "platform.invitation", "to": [ana],
                   "params": {"inviter": "x".repeat(9000), "join_url": "https://ehsandar.dev/"}}),
            "params_too_large",
        ),
    ];
    for (body, error) in cases {
        let (status, v) = post(&s, "messaging", "k", &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}: {v}");
        refused(status, &v, error);
    }
    let mut bad = params();
    bad.insert("join_url".into(), json!("https://evil.example/"));
    bad.insert("extra".into(), json!(1));
    let (status, v) = post(
        &s,
        "messaging",
        "k",
        &json!(MessageRequest::new("platform.invitation", vec![ana], bad)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    refused(status, &v, "invalid_params");
    assert_eq!(v["problems"].as_array().unwrap().len(), 2, "{v}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0, "nothing refused is stored");
}

/// Publishes `req` as `app` would, on the one bus.
async fn publish(pool: &PgPool, s: &AppState, app: &str, req: &MessageRequest) -> Uuid {
    let publisher = bus::Publisher::new(app, s.config.limits.bus.clone());
    let mut tx = pool.begin().await.unwrap();
    let p = publisher
        .publish(&mut tx, messaging_client::request(app, req))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    p.id
}

async fn delivery(pool: &PgPool, message: Uuid) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT status, last_error FROM bus.deliveries
          WHERE message_id = $1 AND subscription = 'messaging.requests'",
    )
    .bind(message)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn apps_ask_on_the_one_bus(pool: PgPool) {
    let s = state(&pool).await;
    let bus = jobs::build(
        pool.clone(),
        jobs::Services::new(s.config.clone(), s.templates.clone()).unwrap(),
    )
    .await
    .unwrap();
    let ana = Uuid::now_v7();
    let invite = MessageRequest::new("platform.invitation", vec![ana], params());

    // Messaging's own request: accepted once, keyed by the bus message id.
    let ok = publish(&pool, &s, "messaging", &invite).await;
    // An app not allowed the template, and an app not listed at all: dead, with the reason.
    let not_allowed = publish(&pool, &s, "tiles", &invite).await;
    let unknown = publish(&pool, &s, "finexito", &invite).await;
    bus.drain().await.unwrap();

    let (status, _) = delivery(&pool, ok).await;
    assert_eq!(status, "done");
    let key: String = sqlx::query_scalar("SELECT idempotency_key FROM messages WHERE user_id = $1")
        .bind(ana)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(key, ok.to_string());
    let (status, error) = delivery(&pool, not_allowed).await;
    assert_eq!(status, "dead");
    assert!(error.unwrap().contains("template_not_allowed"));
    let (status, error) = delivery(&pool, unknown).await;
    assert_eq!(status, "dead");
    assert!(error.unwrap().contains("finexito may not request messages"));
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
}
