//! UI API through the real router against Postgres (`docs/06-api.md` §3, `docs/12-server-driven-ui.md`):
//! capability negotiation, `ETag` / 304, access, `update_required`, the M2 screens and actions.
#![allow(clippy::unwrap_used)]

mod common;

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
use uuid::Uuid;

fn config(dev_auth: bool) -> Config {
    let mut c = Config::defaults().unwrap();
    c.dev_auth = dev_auth;
    c.auth.admin_emails = vec!["boss@example.com".into()];
    c
}

fn app_with(pool: &PgPool, c: Config) -> Router {
    router(AppState::new(pool.clone(), c)).unwrap()
}

fn app(pool: &PgPool) -> Router {
    app_with(pool, config(true))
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

/// Signs in through the dev endpoint; returns `(cookie, user id)`.
async fn sign_in(app: &Router, email: &str) -> (String, Uuid) {
    let r = send(
        app,
        Request::post("/v1/auth/dev")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .body(Body::from(json!({ "email": email }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let set = r.headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    (
        set.split(';').next().unwrap().to_owned(),
        r.body["user"]["id"].as_str().unwrap().parse().unwrap(),
    )
}

fn screen(route: &str, cookie: Option<&str>) -> axum::http::request::Builder {
    let mut b = Request::get(format!("/v1/ui/screens{route}"))
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .header("baldosa-islands", "sign_in,tile_preview");
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    b
}

async fn get_screen(app: &Router, route: &str, cookie: Option<&str>) -> Resp {
    send(app, screen(route, cookie).body(Body::empty()).unwrap()).await
}

async fn action(app: &Router, id: &str, cookie: &str, body: Value) -> Resp {
    send(
        app,
        Request::post(format!("/v1/ui/actions/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "web/0.1.0")
            .header("idempotency-key", Uuid::now_v7().to_string())
            .header(header::COOKIE, cookie)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn labels(components: &Value) -> Vec<String> {
    components
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| c["label"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn theme_is_cached_by_etag(pool: PgPool) {
    let app = app(&pool);
    let r = send(
        &app,
        Request::get("/v1/ui/theme").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["coin"]["symbol"], "¢");
    let etag = r.headers.get(header::ETAG).unwrap().clone();
    let again = send(
        &app,
        Request::get("/v1/ui/theme")
            .header(header::IF_NONE_MATCH, etag)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn me_needs_sign_in_and_is_etag_cached(pool: PgPool) {
    let app = app(&pool);
    let r = get_screen(&app, "/me", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.body["error"]["code"], "unauthenticated");

    let (cookie, _) = sign_in(&app, "ana@example.com").await;
    let r = get_screen(&app, "/me", Some(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body["id"], "me");
    assert_eq!(r.body["route"], "/me");
    assert_eq!(r.headers[header::CACHE_CONTROL], "private, no-cache");
    assert!(r.headers[header::VARY].to_str().unwrap().contains("Cookie"));
    let etag = r.headers.get(header::ETAG).unwrap().clone();
    let again = send(
        &app,
        screen("/me", Some(&cookie))
            .header(header::IF_NONE_MATCH, etag)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn capability_headers_are_negotiated(pool: PgPool) {
    let app = app(&pool);
    // Declared island: the native sign-in buttons.
    let r = get_screen(&app, "/sign-in", None).await;
    assert_eq!(r.body["body"][2]["type"], "native");
    // No islands declared: the fallback banner instead.
    let r = send(
        &app,
        Request::get("/v1/ui/screens/sign-in")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["body"][2]["type"], "banner");
    // Malformed version: 400.
    let r = send(
        &app,
        Request::get("/v1/ui/screens/sign-in")
            .header("baldosa-ui", "one")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.body["error"]["code"], "invalid_request");
    // Unknown route: 404.
    let r = get_screen(&app, "/nowhere", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn old_clients_get_update_required(pool: PgPool) {
    let mut c = config(true);
    c.public.min_client_versions.web = "1.0.0".into();
    let app = app_with(&pool, c);
    let r = get_screen(&app, "/me", None).await;
    assert_eq!(r.status, StatusCode::OK, "even before auth");
    assert_eq!(r.body["id"], "update_required");
    let (cookie, _) = {
        let fresh = app_with(&pool, config(true));
        sign_in(&fresh, "ana@example.com").await
    };
    let r = action(
        &app,
        "profile.update",
        &cookie,
        json!({ "display_name": "X" }),
    )
    .await;
    assert_eq!(r.status, StatusCode::UPGRADE_REQUIRED);
    assert_eq!(r.body["error"]["code"], "client_update_required");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sign_in_screen_keeps_a_safe_then_route(pool: PgPool) {
    let app = app(&pool);
    let r = get_screen(&app, "/sign-in?then=%2Frent%2F3%2F-4", None).await;
    assert_eq!(r.body["route"], "/sign-in?then=/rent/3/-4");
    assert_eq!(r.body["body"][2]["props"]["then"]["route"], "/rent/3/-4");
    // Not a route (external URL): dismiss instead.
    let r = get_screen(&app, "/sign-in?then=https://evil.example", None).await;
    assert_eq!(r.body["body"][2]["props"]["then"]["type"], "dismiss");
    // Protocol-relative and backslash routes (open redirects in browsers): dismiss as well.
    for then in [
        "//evil.example",
        "/%5Cevil",
        "%2F%2Fevil.example",
        "/%09/evil.example",
    ] {
        let r = get_screen(&app, &format!("/sign-in?then={then}"), None).await;
        assert_eq!(r.status, StatusCode::OK, "{then}");
        assert_eq!(r.body["route"], "/sign-in", "{then}");
        assert_eq!(
            r.body["body"][2]["props"]["then"]["type"], "dismiss",
            "{then}"
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn tile_actions_depend_on_the_viewer(pool: PgPool) {
    common::world(&pool).await;
    let app = app(&pool);
    let (owner_cookie, owner) = sign_in(&app, "owner@example.com").await;
    let (member_cookie, _) = sign_in(&app, "member@example.com").await;
    let (admin_cookie, _) = sign_in(&app, "boss@example.com").await;
    let image = common::ready_image(&pool, owner, "#3B82F6").await;
    common::placed_listing(&pool, owner, "Bakery", &[image], (3, -4)).await;

    // Empty tile.
    let r = get_screen(&app, "/tile/0/0/actions", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(labels(&r.body["footer"]), ["Sign in to rent"]);
    assert_eq!(r.body["footer"][0]["action"]["type"], "sign_in");
    let r = get_screen(&app, "/tile/0/0/actions", Some(&member_cookie)).await;
    assert_eq!(labels(&r.body["footer"]), ["Rent this tile"]);

    // Occupied tile, addressed one world-width away: canonicalised to (3, -4).
    let r = get_screen(&app, "/tile/19/-4/actions", None).await;
    assert_eq!(r.body["route"], "/tile/3/-4/actions");
    assert!(r.body.get("toolbar").is_none() && r.body.get("footer").is_none());
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&member_cookie)).await;
    assert_eq!(labels(&r.body["toolbar"]), ["Report"]);
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&owner_cookie)).await;
    assert_eq!(labels(&r.body["toolbar"]), ["Edit listing"]);
    assert_eq!(labels(&r.body["footer"]), ["Renew"]);
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&admin_cookie)).await;
    assert_eq!(labels(&r.body["toolbar"]), ["Hide listing"]);

    let r = get_screen(&app, "/tile/x/0/actions", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn gallery_is_for_admins_or_dev(pool: PgPool) {
    let dev = app(&pool);
    let (member, _) = sign_in(&dev, "ana@example.com").await;
    let (admin, _) = sign_in(&dev, "boss@example.com").await;
    let r = get_screen(&dev, "/dev/gallery", None).await;
    assert_eq!(r.status, StatusCode::OK, "anyone while dev_auth is on");
    let r = get_screen(&dev, "/dev/gallery/component.text", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["route"], "/dev/gallery/component.text");

    let prod_like = app_with(&pool, config(false));
    assert_eq!(
        get_screen(&prod_like, "/dev/gallery", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get_screen(&prod_like, "/dev/gallery", Some(&member))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_screen(&prod_like, "/dev/gallery", Some(&admin))
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn profile_update_validates_and_republishes_tiles(pool: PgPool) {
    common::world(&pool).await;
    let app = app(&pool);
    let (cookie, user) = sign_in(&app, "ana@example.com").await;
    let image = common::ready_image(&pool, user, "#3B82F6").await;
    let listing = common::placed_listing(&pool, user, "Bakery", &[image], (3, -4)).await;
    sqlx::query!("DELETE FROM publish_jobs")
        .execute(&pool)
        .await
        .unwrap();

    let max = Config::defaults().unwrap().limits.text.display_name_max as usize;
    let r = action(
        &app,
        "profile.update",
        &cookie,
        json!({ "display_name": "x".repeat(max + 1) }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["status"], "invalid");
    assert_eq!(
        r.body["field_errors"]["display_name"],
        format!("Display name must be {max} characters or fewer.")
    );
    let r = action(
        &app,
        "profile.update",
        &cookie,
        json!({ "display_name": "   " }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid");
    assert_eq!(
        r.body["field_errors"]["display_name"],
        "Display name is required."
    );

    let r = action(
        &app,
        "profile.update",
        &cookie,
        json!({ "display_name": "  Ana P.  " }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(
        r.body["invalidate"]
            .as_array()
            .unwrap()
            .contains(&json!("me"))
    );
    assert!(r.body["published"]["chunk:0,-1"].is_i64());
    let name: String = sqlx::query_scalar!("SELECT display_name FROM users WHERE id = $1", user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "Ana P.");
    // The owner name is in the tile document: the listing is republished in the same transaction.
    let jobs: Vec<String> =
        sqlx::query_scalar!("SELECT kind || ':' || key FROM publish_jobs ORDER BY kind")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .flatten()
            .collect();
    assert!(jobs.contains(&format!("listing:{listing}")), "{jobs:?}");
    // The cached session sees the new name at once.
    let me = send(
        &app,
        Request::get("/v1/auth/session")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(me.body["user"]["display_name"], "Ana P.");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn actions_check_access_and_existence(pool: PgPool) {
    let app = app(&pool);
    let r = send(
        &app,
        Request::post("/v1/ui/actions/profile.update")
            .header("x-baldosa-client", "web")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let (cookie, _) = sign_in(&app, "ana@example.com").await;
    let r = action(&app, "rental.nonexistent", &cookie, json!({})).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "unknown action ids are 404"
    );
    // Admin actions are 403 for members.
    let r = action(&app, "admin.listing.hide", &cookie, json!({})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = send(
        &app,
        Request::post("/v1/ui/actions/profile.update")
            .header("x-baldosa-client", "web")
            .header(header::COOKIE, &cookie)
            .body(Body::from("[1, 2]"))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sessions_can_be_revoked_one_or_all(pool: PgPool) {
    let app = app(&pool);
    let (laptop, _) = sign_in(&app, "ana@example.com").await;
    let (phone, _) = sign_in(&app, "ana@example.com").await;
    let phone_session: Uuid =
        sqlx::query_scalar!("SELECT id FROM sessions ORDER BY created_at DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();

    // /me lists both; the current one is marked.
    let me = get_screen(&app, "/me", Some(&laptop)).await;
    assert!(me.body.to_string().contains("This device"));
    assert!(me.body.to_string().contains(&phone_session.to_string()));

    let r = action(
        &app,
        "session.revoke",
        &laptop,
        json!({ "session_id": phone_session.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok");
    assert_eq!(
        get_screen(&app, "/me", Some(&phone)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let r = action(
        &app,
        "session.revoke",
        &laptop,
        json!({ "session_id": phone_session.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "error");
    assert_eq!(r.body["code"], "session_not_found");

    let r = action(&app, "session.revoke_all", &laptop, json!({})).await;
    assert_eq!(r.body["status"], "ok");
    assert_eq!(r.body["then"]["type"], "sign_out");
    assert_eq!(
        get_screen(&app, "/me", Some(&laptop)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

async fn action_with_key(app: &Router, id: &str, cookie: &str, key: &str, body: Value) -> Resp {
    send(
        app,
        Request::post(format!("/v1/ui/actions/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .header("idempotency-key", key)
            .header(header::COOKIE, cookie)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_lost_response_retried_with_the_same_key_replays_the_result(pool: PgPool) {
    let app = app(&pool);
    let (laptop, _) = sign_in(&app, "ana@example.com").await;
    sign_in(&app, "ana@example.com").await;
    let phone: Uuid =
        sqlx::query_scalar!("SELECT id FROM sessions ORDER BY created_at DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let body = json!({ "session_id": phone.to_string() });
    let first = action_with_key(&app, "session.revoke", &laptop, "intent-1", body.clone()).await;
    assert_eq!(first.body["status"], "ok", "{}", first.body);
    // The retry would now say "already ended"; with the same key it gets the original answer.
    let retry = action_with_key(&app, "session.revoke", &laptop, "intent-1", body.clone()).await;
    assert_eq!(retry.status, StatusCode::OK);
    assert_eq!(retry.body, first.body);
    // A new intent (new key) runs again.
    let fresh = action_with_key(&app, "session.revoke", &laptop, "intent-2", body).await;
    assert_eq!(fresh.body["code"], "session_not_found");
    // Reusing a key with a different body is refused.
    let other = json!({ "session_id": Uuid::now_v7().to_string() });
    let reused = action_with_key(&app, "session.revoke", &laptop, "intent-1", other).await;
    assert_eq!(reused.body["status"], "error");
    assert_eq!(reused.body["code"], "idempotency_key_reused");
    // Keys are per action: the same key on another action is independent.
    let r = action_with_key(
        &app,
        "profile.update",
        &laptop,
        "intent-1",
        json!({ "display_name": "Ana" }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    // Records expire: the sweeper removes them after the TTL.
    sqlx::query!("UPDATE action_idempotency SET created_at = now() - interval '2 days'")
        .execute(&pool)
        .await
        .unwrap();
    let swept = baldosa_api::repo::idempotency::sweep(&pool, 86_400)
        .await
        .unwrap();
    assert_eq!(swept, 3);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn revoking_another_users_session_is_not_found(pool: PgPool) {
    let app = app(&pool);
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    let (bo, bo_id) = sign_in(&app, "bo@example.com").await;
    let bo_session: Uuid = sqlx::query_scalar!("SELECT id FROM sessions WHERE user_id = $1", bo_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let r = action(
        &app,
        "session.revoke",
        &ana,
        json!({ "session_id": bo_session.to_string() }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["status"], "error");
    assert_eq!(r.body["code"], "session_not_found");
    // Bo is still signed in.
    let still: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM sessions WHERE id = $1"#,
        bo_session
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(still, 1);
    assert_eq!(
        get_screen(&app, "/me", Some(&bo)).await.status,
        StatusCode::OK
    );
}
