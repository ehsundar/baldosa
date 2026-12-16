//! `POST /internal/messages`: signed, checked, idempotent per (app, key, user). One database per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, internal_router},
    config::Config,
    migrate,
};
use messaging_client::{IDEMPOTENCY_HEADER, MessageRequest, PATH, signed_headers};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use uuid::Uuid;

/// `platform.invitation` may only be sent by `messaging`; for the HTTP path the test connects an app
/// of that name.
const SECRET: &str = "a-test-secret-for-messaging-requests";

async fn state(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    let config = Config::with_overrides(&format!(
        "[apps.messaging]\nsecret = \"{SECRET}\"\ntemplates = [\"platform.*\"]\n"
    ))
    .unwrap();
    AppState::new(config, pool.clone()).unwrap()
}

fn params() -> Map<String, Value> {
    json!({"inviter": Uuid::now_v7().to_string(), "join_url": "https://ehsandar.dev/"})
        .as_object()
        .unwrap()
        .clone()
}

async fn post(
    s: &AppState,
    app: &str,
    secret: &str,
    key: Option<&str>,
    body: &Value,
) -> (StatusCode, Value) {
    let bytes = serde_json::to_vec(body).unwrap();
    let mut req = Request::post(PATH).header("content-type", "application/json");
    let now = OffsetDateTime::now_utc().unix_timestamp();
    if let Ok(headers) = signed_headers(app, secret, &bytes, now) {
        for (k, v) in headers {
            req = req.header(k, v);
        }
    }
    if let Some(k) = key {
        req = req.header(IDEMPOTENCY_HEADER, k);
    }
    let res = internal_router(s.clone())
        .oneshot(req.body(Body::from(bytes)).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn requested(pool: &PgPool) -> Vec<(String, Value, bool)> {
    sqlx::query_as(
        "SELECT key, payload, available_at > published_at + interval '1 hour'
           FROM bus.messages WHERE topic = 'message.requested' ORDER BY published_at, id",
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
    let (status, v) = post(&s, "messaging", SECRET, Some("k1"), &req).await;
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
    let (status, again) = post(&s, "messaging", SECRET, Some("k1"), &req).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(again, v);
    assert_eq!(requested(&pool).await.len(), 2);

    // A key reused for another template is a conflict.
    sqlx::query("UPDATE messages SET template = 'platform.other' WHERE user_id = $1")
        .bind(ana)
        .execute(&pool)
        .await
        .unwrap();
    let (status, v) = post(&s, "messaging", SECRET, Some("k1"), &req).await;
    assert_eq!(
        (status, v["error"].as_str()),
        (StatusCode::CONFLICT, Some("idempotency_key_reused"))
    );

    // Later: not before send_at.
    let later = MessageRequest::new("platform.invitation", vec![ana], params())
        .send_at(OffsetDateTime::now_utc() + Duration::days(2));
    let (status, _) = post(&s, "messaging", SECRET, Some("k2"), &json!(later)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(requested(&pool).await.last().unwrap().2);
}

#[sqlx::test(migrations = false)]
async fn requests_are_signed_and_checked(pool: PgPool) {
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

    let (status, v) = post(&s, "messaging", "the-wrong-secret-entirely", Some("k"), &ok).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    refused(status, &v, "invalid_signature");
    let (status, _) = post(&s, "nobody", SECRET, Some("k"), &ok).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, v) = post(&s, "messaging", SECRET, None, &ok).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused(status, &v, "missing_idempotency_key");
    let (status, v) = post(
        &s,
        "messaging",
        SECRET,
        Some("k"),
        &json!({"template": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused(status, &v, "invalid");

    // Baldosa is connected (dev secret) but may not send platform templates.
    let baldosa = s.config.app("baldosa").unwrap().secret.clone();
    let (status, v) = post(&s, "baldosa", &baldosa, Some("k"), &ok).await;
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
        let (status, v) = post(&s, "messaging", SECRET, Some("k"), &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}: {v}");
        refused(status, &v, error);
    }
    let mut bad = params();
    bad.insert("join_url".into(), json!("https://evil.example/"));
    bad.insert("extra".into(), json!(1));
    let (status, v) = post(
        &s,
        "messaging",
        SECRET,
        Some("k"),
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
