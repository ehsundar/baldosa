//! Google sign-in end to end through the router, with a locally generated key and a mock JWKS.
#![allow(clippy::unwrap_used)]

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use super::google::test_support::{AUDIENCE, KID, claims, sign, verifier};
use crate::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
};

fn app(pool: &PgPool) -> Router {
    let mut config = Config::defaults().unwrap();
    config.auth.google_client_ids = vec![AUDIENCE.to_owned()];
    config.auth.admin_emails = vec!["boss@example.com".to_owned()];
    router(AppState::with_google(pool.clone(), config, verifier())).unwrap()
}

async fn google(app: &Router, body: Value) -> (StatusCode, Option<String>, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::post("/v1/auth/google")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-baldosa-client", "web")
                .body(Body::from(serde_json::to_vec(&body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, cookie, serde_json::from_slice(&bytes).unwrap())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn google_sign_in_creates_then_finds_the_user(pool: PgPool) {
    let app = app(&pool);
    let mut c = claims("google-1", "ana@example.com");
    c["picture"] = "https://lh3.googleusercontent.com/a/ana".into();
    c["nonce"] = "n1".into();
    let token = sign(KID, &c);
    let (status, cookie, body) = google(
        &app,
        json!({ "id_token": token, "nonce": "n1", "client": "web" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(cookie.unwrap().starts_with("baldosa_session="));
    assert_eq!(body["user"]["display_name"], "Test Person");
    assert_eq!(body["user"]["role"], "member");
    assert_eq!(
        body["user"]["avatar_url"],
        "https://lh3.googleusercontent.com/a/ana"
    );
    assert!(body.get("session_token").is_none());

    let (_, cookie, again) = google(&app, json!({ "id_token": token, "client": "ios" })).await;
    assert_eq!(again["user"]["id"], body["user"]["id"]);
    assert!(cookie.is_none());
    assert!(again["session_token"].as_str().unwrap().len() >= 43);
    let users: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM users"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn google_sign_in_links_a_dev_user_and_applies_admin_emails(pool: PgPool) {
    sqlx::query!(
        "INSERT INTO users (id, email, display_name) VALUES ($1, 'Boss@example.com', 'Boss')",
        uuid::Uuid::now_v7()
    )
    .execute(&pool)
    .await
    .unwrap();
    let app = app(&pool);
    let token = sign(KID, &claims("google-boss", "boss@example.com"));
    let (status, _, body) = google(&app, json!({ "id_token": token, "client": "web" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"]["role"], "admin");
    assert_eq!(
        body["user"]["display_name"], "Boss",
        "the user's own name is kept"
    );
    let sub: Option<String> = sqlx::query_scalar!("SELECT google_sub FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sub.as_deref(), Some("google-boss"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn bad_tokens_are_unauthenticated(pool: PgPool) {
    let app = app(&pool);
    let mut c = claims("g", "a@example.com");
    c["email_verified"] = false.into();
    let (status, _, body) =
        google(&app, json!({ "id_token": sign(KID, &c), "client": "web" })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "unauthenticated");
    let good = sign(KID, &claims("g", "a@example.com"));
    let (status, _, _) = google(
        &app,
        json!({ "id_token": good, "nonce": "expected", "client": "web" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "nonce mismatch");
    let (status, _, _) = google(&app, json!({ "id_token": good, "client": "android" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown client kind");
}
