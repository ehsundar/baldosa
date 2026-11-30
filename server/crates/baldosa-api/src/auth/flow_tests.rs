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

fn config() -> Config {
    let mut config = Config::defaults().unwrap();
    config.auth.google_client_ids = vec![AUDIENCE.to_owned()];
    config.auth.admin_emails = vec!["boss@example.com".to_owned()];
    config
}

fn app_with(pool: &PgPool, config: Config) -> Router {
    router(AppState::with_google(pool.clone(), config, verifier())).unwrap()
}

fn app(pool: &PgPool) -> Router {
    app_with(pool, config())
}

async fn call(app: &Router, req: Request<Body>) -> (StatusCode, Option<String>, Value) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, cookie, body)
}

async fn google(app: &Router, body: Value) -> (StatusCode, Option<String>, Value) {
    call(
        app,
        Request::post("/v1/auth/google")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap(),
    )
    .await
}

/// A fresh nonce from `POST /v1/auth/nonce`, as the web sign-in island fetches it.
async fn nonce(app: &Router) -> String {
    let (status, _, body) = call(
        app,
        Request::post("/v1/auth/nonce")
            .header("x-baldosa-client", "web")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["expires_at"].is_string());
    body["nonce"].as_str().unwrap().to_owned()
}

/// A web sign-in body: a token for `sub` / `email` bound to a fresh server nonce.
async fn web_sign_in(app: &Router, sub: &str, email: &str) -> Value {
    let n = nonce(app).await;
    let mut c = claims(sub, email);
    c["nonce"] = n.clone().into();
    json!({ "id_token": sign(KID, &c), "nonce": n, "client": "web" })
}

fn cookie_pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn google_sign_in_creates_then_finds_the_user(pool: PgPool) {
    let app = app(&pool);
    let n = nonce(&app).await;
    let mut c = claims("google-1", "ana@example.com");
    c["picture"] = "https://lh3.googleusercontent.com/a/ana".into();
    c["nonce"] = n.clone().into();
    let token = sign(KID, &c);
    let (status, cookie, body) = google(
        &app,
        json!({ "id_token": token, "nonce": n, "client": "web" }),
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

    // iOS needs no nonce (GoogleSignIn-iOS mints a token without one).
    let ios_token = sign(KID, &claims("google-1", "ana@example.com"));
    let (status, cookie, again) =
        google(&app, json!({ "id_token": ios_token, "client": "ios" })).await;
    assert_eq!(status, StatusCode::OK, "{again}");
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
    let body = web_sign_in(&app, "google-boss", "boss@example.com").await;
    let (status, _, body) = google(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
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
    let n = nonce(&app).await;
    let mut c = claims("g", "a@example.com");
    c["email_verified"] = false.into();
    c["nonce"] = n.clone().into();
    let (status, _, body) = google(
        &app,
        json!({ "id_token": sign(KID, &c), "nonce": n, "client": "web" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "unauthenticated");
    // The token's nonce differs from the one sent.
    let mut c = claims("g", "a@example.com");
    c["nonce"] = "another".into();
    let n = nonce(&app).await;
    let (status, _, _) = google(
        &app,
        json!({ "id_token": sign(KID, &c), "nonce": n, "client": "web" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "nonce mismatch");
    let good = sign(KID, &claims("g", "a@example.com"));
    let (status, _, _) = google(&app, json!({ "id_token": good, "client": "android" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown client kind");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn web_sign_in_requires_a_nonce(pool: PgPool) {
    let app = app(&pool);
    let token = sign(KID, &claims("g", "a@example.com"));
    let (status, _, body) = google(&app, json!({ "id_token": token, "client": "web" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_request");
    // A nonce we never issued (client-generated, or another site's) is refused.
    let mut c = claims("g", "a@example.com");
    c["nonce"] = "made-up".into();
    let (status, _, _) = google(
        &app,
        json!({ "id_token": sign(KID, &c), "nonce": "made-up", "client": "web" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The nonce endpoint is a write: it needs the CSRF header.
    let (status, _, _) = call(
        &app,
        Request::post("/v1/auth/nonce").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_replayed_token_and_nonce_are_refused(pool: PgPool) {
    let app = app(&pool);
    let body = web_sign_in(&app, "google-1", "ana@example.com").await;
    let (status, _, first) = google(&app, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, cookie, again) = google(&app, body.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{again}");
    assert!(cookie.is_none());
    // Nor can the nonce-bound token be replayed as a native sign-in without its nonce.
    let (status, _, _) = google(
        &app,
        json!({ "id_token": body["id_token"], "client": "ios" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let sessions: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM sessions"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_nonce_is_refused(pool: PgPool) {
    let app = app(&pool);
    let body = web_sign_in(&app, "google-1", "ana@example.com").await;
    sqlx::query!(
        "UPDATE auth_nonces SET created_at = now() - interval '2 hours', expires_at = now() - interval '1 hour'"
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, _, resp) = google(&app, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{resp}");
    // Issuing a new nonce purges expired ones.
    nonce(&app).await;
    let left: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM auth_nonces WHERE expires_at <= now()"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_first_sign_ins_for_one_subject_make_one_user(pool: PgPool) {
    let app = app(&pool);
    let a = web_sign_in(&app, "google-new", "new@example.com").await;
    let b = web_sign_in(&app, "google-new", "new@example.com").await;
    let ((sa, _, ra), (sb, _, rb)) = tokio::join!(google(&app, a), google(&app, b));
    assert_eq!((sa, sb), (StatusCode::OK, StatusCode::OK), "{ra} {rb}");
    assert_eq!(ra["user"]["id"], rb["user"]["id"]);
    let users: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM users"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn suspended_users_cannot_sign_in_with_google(pool: PgPool) {
    let app = app(&pool);
    let (status, _, _) = google(&app, web_sign_in(&app, "g-ana", "ana@example.com").await).await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query!("UPDATE users SET status = 'suspended'")
        .execute(&pool)
        .await
        .unwrap();
    let (status, cookie, body) =
        google(&app, web_sign_in(&app, "g-ana", "ana@example.com").await).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "forbidden");
    assert!(cookie.is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn dropping_an_admin_email_demotes_existing_sessions(pool: PgPool) {
    let app = app(&pool);
    let (status, cookie, body) =
        google(&app, web_sign_in(&app, "g-boss", "boss@example.com").await).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"]["role"], "admin");
    let cookie = cookie_pair(&cookie.unwrap());
    let gallery = |app: &Router| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            call(
                &app,
                Request::get("/v1/ui/screens/dev/gallery")
                    .header(header::COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .0
        }
    };
    assert_eq!(gallery(&app).await, StatusCode::OK);

    // The email leaves auth.admin_emails and the app is rebuilt (a restart with new config), before
    // any start-up sync: the stored role alone no longer makes an admin.
    let mut demoted = config();
    demoted.auth.admin_emails.clear();
    let app = app_with(&pool, demoted.clone());
    assert_eq!(gallery(&app).await, StatusCode::FORBIDDEN);
    let (_, _, me) = call(
        &app,
        Request::get("/v1/auth/session")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(me["user"]["role"], "member");

    // The start-up sync writes it down too.
    super::sync_roles(&pool, &demoted).await.unwrap();
    let role: String = sqlx::query_scalar!("SELECT role FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "member");
    // …and listing the email again promotes the (Google-verified) user at start-up.
    super::sync_roles(&pool, &config()).await.unwrap();
    let role: String = sqlx::query_scalar!("SELECT role FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(role, "admin");
}
