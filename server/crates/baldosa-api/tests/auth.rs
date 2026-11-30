//! Auth flows through the real router against Postgres (`docs/07-auth.md`): dev sign-in, cookies and
//! bearer tokens, the CSRF rule, sliding sessions, the per-user cap, sign-out and suspension.
//! Google ID token verification is covered by unit tests with a local key (`auth::google`) and by
//! `auth::flow_tests` (Google sign-in end to end with a mock JWKS).
#![allow(clippy::unwrap_used)]

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use baldosa_api::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

fn config(dev_auth: bool) -> Config {
    let mut c = Config::defaults().unwrap();
    c.dev_auth = dev_auth;
    c.auth.admin_emails = vec!["boss@example.com".into()];
    c
}

fn app(pool: &PgPool, config: Config) -> Router {
    router(AppState::new(pool.clone(), config)).unwrap()
}

struct Resp {
    status: StatusCode,
    headers: header::HeaderMap,
    body: Value,
}

async fn send(app: &Router, req: Request<Body>) -> Resp {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Resp {
        status,
        headers,
        body,
    }
}

/// A JSON POST with the CSRF header, as the web client sends it.
fn post(uri: &str) -> axum::http::request::Builder {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-baldosa-client", "web")
}

fn json_body(v: &Value) -> Body {
    Body::from(serde_json::to_vec(v).unwrap())
}

async fn dev_sign_in(app: &Router, body: Value) -> Resp {
    send(app, post("/v1/auth/dev").body(json_body(&body)).unwrap()).await
}

/// `baldosa_session=<token>` from a sign-in response.
fn session_cookie(r: &Resp) -> String {
    let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

fn get_with_cookie(uri: &str, cookie: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn dev_sign_in_is_not_routed_when_off(pool: PgPool) {
    let app = app(&pool, config(false));
    let r = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.body["error"]["code"], "not_found");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn dev_sign_in_sets_an_http_only_cookie_and_the_session_resolves(pool: PgPool) {
    let app = app(&pool, config(true));
    let r = dev_sign_in(
        &app,
        json!({ "email": "ana@example.com", "display_name": "Ana" }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["user"]["display_name"], "Ana");
    assert_eq!(r.body["user"]["role"], "member");
    assert!(
        r.body.get("session_token").is_none(),
        "web never sees the token"
    );
    let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.starts_with("baldosa_session="));
    for attr in ["HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=2592000"] {
        assert!(set.contains(attr), "{attr} missing in {set}");
    }
    assert!(
        !set.contains("Secure"),
        "development cookies work over http"
    );

    let cookie = session_cookie(&r);
    let me = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["user"]["email"], "ana@example.com");

    // Only the hash is stored.
    let token = cookie.trim_start_matches("baldosa_session=");
    let stored: Vec<u8> = sqlx::query_scalar!("SELECT token_hash FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored.len(), 32);
    assert_ne!(stored, token.as_bytes());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn native_clients_get_a_bearer_token(pool: PgPool) {
    let app = app(&pool, config(true));
    let r = dev_sign_in(&app, json!({ "email": "bo@example.com", "client": "ios" })).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.get(header::SET_COOKIE).is_none());
    let token = r.body["session_token"].as_str().unwrap().to_owned();
    let me = send(
        &app,
        Request::get("/v1/auth/session")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(me.status, StatusCode::OK);
    // Bearer writes need no CSRF header.
    let out = send(
        &app,
        Request::post("/v1/auth/logout")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    let me = send(
        &app,
        Request::get("/v1/auth/session")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admin_role_comes_from_config_or_the_dev_hint(pool: PgPool) {
    let app = app(&pool, config(true));
    let boss = dev_sign_in(&app, json!({ "email": "Boss@Example.com" })).await;
    assert_eq!(boss.body["user"]["role"], "admin");
    let hinted = dev_sign_in(&app, json!({ "email": "dev@example.com", "admin": true })).await;
    assert_eq!(hinted.body["user"]["role"], "admin");
    // Signing in again without the hint: the role follows config again.
    let again = dev_sign_in(&app, json!({ "email": "dev@example.com" })).await;
    assert_eq!(again.body["user"]["role"], "member");
    assert_eq!(again.body["user"]["id"], hinted.body["user"]["id"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn session_requires_sign_in(pool: PgPool) {
    let app = app(&pool, config(true));
    let r = send(
        &app,
        Request::get("/v1/auth/session")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.body["error"]["code"], "unauthenticated");
    // A dead cookie is anonymous and gets cleared.
    let r = send(
        &app,
        get_with_cookie("/v1/auth/session", "baldosa_session=bogus"),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.contains("Max-Age=0"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn writes_without_bearer_need_the_csrf_header(pool: PgPool) {
    let app = app(&pool, config(true));
    let signed = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let cookie = session_cookie(&signed);
    // A cross-site form post: cookie, no custom header.
    let r = send(
        &app,
        Request::post("/v1/auth/logout")
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.body["error"]["code"], "forbidden");
    // Login CSRF too: sign-in without the header is refused.
    let r = send(
        &app,
        Request::post("/v1/auth/dev")
            .header(header::CONTENT_TYPE, "application/json")
            .body(json_body(&json!({ "email": "mallory@example.com" })))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // The session survived the forged sign-out.
    let me = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn logout_ends_the_session_and_clears_the_cookie(pool: PgPool) {
    let app = app(&pool, config(true));
    let signed = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let cookie = session_cookie(&signed);
    for path in ["/v1/auth/logout", "/v1/auth/sign-out"] {
        let r = send(
            &app,
            Request::post(path)
                .header(header::COOKIE, &cookie)
                .header("x-baldosa-client", "web")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{path} is idempotent");
        let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(set.starts_with("baldosa_session=;") && set.contains("Max-Age=0"));
    }
    let me = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    let n: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM sessions"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sessions_per_user_are_capped_oldest_first(pool: PgPool) {
    let mut c = config(true);
    c.limits.api.sessions_per_user = 2;
    let app = app(&pool, c);
    let mut cookies = Vec::new();
    for _ in 0..3 {
        let r = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
        cookies.push(session_cookie(&r));
    }
    let n: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM sessions"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 2);
    let oldest = send(&app, get_with_cookie("/v1/auth/session", &cookies[0])).await;
    assert_eq!(oldest.status, StatusCode::UNAUTHORIZED);
    let newest = send(&app, get_with_cookie("/v1/auth/session", &cookies[2])).await;
    assert_eq!(newest.status, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sessions_slide_and_resend_the_cookie(pool: PgPool) {
    let app = app(&pool, config(true));
    let signed = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let cookie = session_cookie(&signed);
    // Fresh session: no renewal, no cookie.
    let r = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert!(r.headers.get(header::SET_COOKIE).is_none());
    // Last renewed two hours ago, expiring soon: the next use extends it and re-sends the cookie.
    sqlx::query!(
        "UPDATE sessions SET last_seen_at = now() - interval '2 hours', expires_at = now() + interval '1 day'"
    )
    .execute(&pool)
    .await
    .unwrap();
    // A new router: no cached look-up from before the update.
    let app = self::app(&pool, config(true));
    let r = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(&cookie)
    );
    let days: f64 = sqlx::query_scalar!(
        r#"SELECT EXTRACT(EPOCH FROM expires_at - now())::float8 / 86400 AS "d!" FROM sessions"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(days > 29.9, "expiry moved to ~30 days, got {days}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn suspended_users_cannot_sign_in_and_lose_their_sessions(pool: PgPool) {
    let app = app(&pool, config(true));
    let signed = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let cookie = session_cookie(&signed);
    sqlx::query!("UPDATE users SET status = 'suspended'")
        .execute(&pool)
        .await
        .unwrap();
    let r = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let app = self::app(&pool, config(true));
    let me = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn malformed_bodies_use_the_error_shape(pool: PgPool) {
    let app = app(&pool, config(true));
    let r = send(
        &app,
        post("/v1/auth/dev").body(Body::from("{not json")).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.body["error"]["code"], "invalid_request");
    let r = dev_sign_in(&app, json!({ "email": "nope" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // Google sign-in is not configured in tests: 503, not a crash.
    let r = send(
        &app,
        post("/v1/auth/google")
            .body(json_body(&json!({ "id_token": "x", "client": "web" })))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn config_publishes_the_web_client_id(pool: PgPool) {
    let mut c = config(false);
    c.auth.google_web_client_id = Some("web-id.apps.googleusercontent.com".into());
    let app = app(&pool, c);
    let r = send(
        &app,
        Request::get("/v1/config").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(
        r.body["auth"]["google_web_client_id"],
        "web-id.apps.googleusercontent.com"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_first_live_session_cookie_wins(pool: PgPool) {
    let app = app(&pool, config(true));
    let signed = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let cookie = session_cookie(&signed);
    // A tossed (unknown) cookie of the same name first, the real one second.
    let both = format!("baldosa_session=tossed; {cookie}");
    let me = send(&app, get_with_cookie("/v1/auth/session", &both)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.body["user"]["email"], "ana@example.com");
    assert!(
        me.headers.get(header::SET_COOKIE).is_none(),
        "a live session is not cleared"
    );
    // Only dead ones: anonymous, and the cookie is cleared.
    let me = send(
        &app,
        get_with_cookie("/v1/auth/session", "baldosa_session=a; baldosa_session=b"),
    )
    .await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    assert!(me.headers.get(header::SET_COOKIE).is_some());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn production_host_only_sessions_use_the_host_prefixed_cookie(pool: PgPool) {
    // The router does not re-validate config, so the dev endpoint can mint a session here.
    let mut c = config(true);
    c.environment = baldosa_api::config::Environment::Production;
    let app = app(&pool, c);
    let r = dev_sign_in(&app, json!({ "email": "ana@example.com" })).await;
    let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.starts_with("__Host-baldosa_session="), "{set}");
    assert!(set.contains("; Secure") && set.contains("Path=/") && !set.contains("Domain="));
    let cookie = session_cookie(&r);
    let token = cookie.trim_start_matches("__Host-baldosa_session=");
    let me = send(&app, get_with_cookie("/v1/auth/session", &cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    // A plain-named cookie (which a sibling subdomain could set) is ignored.
    let plain = format!("baldosa_session={token}");
    let me = send(&app, get_with_cookie("/v1/auth/session", &plain)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    assert!(me.headers.get(header::SET_COOKIE).is_none());
}
