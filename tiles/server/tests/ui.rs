//! UI API through the real router against Postgres (`tiles/docs/api.md` §3, `bui/docs/server-driven-ui.md`):
//! capability negotiation, `ETag` / 304, access, `update_required`, the M2 screens and actions.
#![allow(clippy::unwrap_used)]

mod common;

use common::{SignedInAs, sign_in};

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tiles::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
};
use tower::ServiceExt;
use uuid::Uuid;

fn config(dev_auth: bool) -> Config {
    let mut c = Config::defaults().unwrap();
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.dev_auth = dev_auth;
    c
}

fn app_with(pool: &PgPool, c: Config) -> Router {
    router(AppState::new(pool.clone(), c).unwrap()).unwrap()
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

fn screen(route: &str, cookie: Option<&str>) -> axum::http::request::Builder {
    let mut b = Request::get(format!("/v1/ui/screens{route}"))
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .header("baldosa-islands", "sign_in,tile_preview");
    if let Some(c) = cookie {
        b = b.signed_in_as(c);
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
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "web/0.1.0")
            .header("idempotency-key", Uuid::now_v7().to_string())
            .signed_in_as(cookie)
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
    bus::migrate(&pool).await.unwrap();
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
    bus::migrate(&pool).await.unwrap();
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
    assert!(
        r.headers[header::VARY]
            .to_str()
            .unwrap()
            .contains("Authorization")
    );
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
    bus::migrate(&pool).await.unwrap();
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
    bus::migrate(&pool).await.unwrap();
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
    let r = action(&app, "session.revoke_all", &cookie, json!({})).await;
    assert_eq!(r.status, StatusCode::UPGRADE_REQUIRED);
    assert_eq!(r.body["error"]["code"], "client_update_required");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sign_in_screen_keeps_a_safe_then_route(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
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
    bus::migrate(&pool).await.unwrap();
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
    assert_eq!(labels(&r.body["footer"]), ["Add your picture"]);
    assert_eq!(r.body["footer"][0]["action"]["type"], "sign_in");
    assert_eq!(
        r.body["footer"][0]["action"]["then"]["route"],
        "/content/new/tiles.ad?then=rental.choose_ad&x=0&y=0"
    );
    let r = get_screen(&app, "/tile/0/0/actions", Some(&member_cookie)).await;
    assert_eq!(labels(&r.body["footer"]), ["Put your picture here"]);

    // Occupied tile, addressed one world-width away: canonicalised to (3, -4).
    let r = get_screen(&app, "/tile/19/-4/actions", None).await;
    assert_eq!(r.body["route"], "/tile/3/-4/actions");
    assert_eq!(labels(&r.body["toolbar"]), ["Report"], "signed in or not");
    assert!(r.body.get("footer").is_none());
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&member_cookie)).await;
    assert_eq!(labels(&r.body["toolbar"]), ["Report"]);
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&owner_cookie)).await;
    assert_eq!(r.body["id"], "own_tile");
    assert_eq!(r.body["footer"][0]["label"], "Keep it up longer");
    assert_eq!(
        labels(&r.body["footer"][1]["children"]),
        ["Edit", "Take down"]
    );
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&admin_cookie)).await;
    assert_eq!(labels(&r.body["toolbar"]), ["Take it off the wall"]);

    // Paid for, but nothing on the wall yet: nobody is told to buy it, and its owner is told what to do.
    sqlx::query("UPDATE rentals SET listing_id = NULL WHERE x = 3 AND y = -4")
        .execute(&pool)
        .await
        .unwrap();
    for who in [None, Some(&member_cookie)] {
        let r = get_screen(&app, "/tile/3/-4/actions", who.map(|c| c.as_str())).await;
        assert_eq!(r.body["body"][0]["title"], "This tile is taken");
        assert!(r.body.get("footer").is_none());
    }
    let r = get_screen(&app, "/tile/3/-4/actions", Some(&owner_cookie)).await;
    assert_eq!(r.body["body"][0]["title"], "This tile is yours");
    assert_eq!(
        labels(&r.body["footer"]),
        ["Choose a picture", "Keep it longer", "Take down"]
    );

    let r = get_screen(&app, "/tile/x/0/actions", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn gallery_is_for_admins_or_dev(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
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
async fn actions_check_access_and_existence(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let app = app(&pool);
    let r = send(
        &app,
        Request::post("/v1/ui/actions/rental.create")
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
        Request::post("/v1/ui/actions/listing.report")
            .signed_in_as(&cookie)
            .body(Body::from("[1, 2]"))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

/// A stand-in for the identity service's internal API: records sign-out-everywhere calls.
async fn fake_identity(accept: bool) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::{extract::Path, http::HeaderMap, routing::post};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let router = Router::new().route(
        "/internal/users/{id}/sign-out",
        post(move |Path(id): Path<String>, headers: HeaderMap| {
            let log = log.clone();
            async move {
                let auth = headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                log.lock().unwrap().push(format!("{id} {auth}"));
                if accept {
                    StatusCode::OK
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    (format!("http://{addr}"), seen)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sign_out_everywhere_ends_every_platform_session(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (url, seen) = fake_identity(true).await;
    let mut c = Config::defaults().unwrap();
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.auth.identity_internal_url = url;
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let me = get_screen(&app, "/me", Some(&ana)).await;
    assert!(me.body.to_string().contains("Sign out everywhere"));
    let r = action(&app, "session.revoke_all", &ana, json!({})).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(r.body["then"]["type"], "sign_out");
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        [format!("{ana_id} Bearer dev-tiles-service-secret")]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sign_out_everywhere_reports_an_unavailable_identity_service(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (url, _) = fake_identity(false).await;
    let mut c = Config::defaults().unwrap();
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.auth.identity_internal_url = url;
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    let r = action(&app, "session.revoke_all", &ana, json!({})).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE, "{}", r.body);
}

async fn action_with_key(app: &Router, id: &str, cookie: &str, key: &str, body: Value) -> Resp {
    send(
        app,
        Request::post(format!("/v1/ui/actions/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", key)
            .signed_in_as(cookie)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_lost_response_retried_with_the_same_key_replays_the_result(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let app = app(&pool);
    common::world(&pool).await;
    let ben = common::user(&pool, "Ben").await;
    let image = common::ready_image(&pool, ben, "#3B82F6").await;
    let listing = common::placed_listing(&pool, ben, "Bakery", &[image], (3, -4)).await;
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    let body = json!({ "listing_id": listing.to_string(), "kind": "scam", "reason": "Spam" });
    let first = action_with_key(&app, "listing.report", &ana, "intent-1", body.clone()).await;
    assert_eq!(first.body["status"], "ok", "{}", first.body);
    // With the same key the retry gets the original answer.
    let retry = action_with_key(&app, "listing.report", &ana, "intent-1", body.clone()).await;
    assert_eq!(retry.status, StatusCode::OK);
    assert_eq!(retry.body, first.body);
    // A new intent (new key) runs again.
    let fresh = action_with_key(&app, "listing.report", &ana, "intent-2", body).await;
    assert_eq!(fresh.body["status"], "ok", "twice is as good as once");
    // Reusing a key with a different body is refused.
    let other =
        json!({ "listing_id": listing.to_string(), "kind": "other", "reason": "Something else" });
    let reused = action_with_key(&app, "listing.report", &ana, "intent-1", other).await;
    assert_eq!(reused.body["status"], "error");
    assert_eq!(reused.body["code"], "idempotency_key_reused");
    // Records expire: the sweeper removes them after the TTL.
    sqlx::query!("UPDATE action_idempotency SET created_at = now() - interval '2 days'")
        .execute(&pool)
        .await
        .unwrap();
    let swept = tiles::repo::idempotency::sweep(&pool, 86_400)
        .await
        .unwrap();
    assert_eq!(swept, 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_action_and_admin_screen_needs_its_permission(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let app = app(&pool);
    let as_user = |b: axum::http::request::Builder, perms: &'static str| {
        b.header("x-auth-user-id", common::uid("mod@example.com").to_string())
            .header("x-auth-email", "mod@example.com")
            .header("x-auth-permissions", perms)
    };
    let admin_screen = |perms: &'static str| {
        as_user(
            Request::get("/v1/ui/screens/admin")
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0"),
            perms,
        )
        .body(Body::empty())
        .unwrap()
    };
    assert_eq!(
        send(&app, admin_screen("")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, admin_screen("cms.admin.*")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, admin_screen("tiles.admin.*")).await.status,
        StatusCode::OK
    );
    // Losing the permission demotes on the next request (the cache compares permissions).
    assert_eq!(
        send(&app, admin_screen("")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(send(&app, admin_screen("*")).await.status, StatusCode::OK);

    // A customer-facing action without its permission: a banner, nothing done.
    let report = |perms: &'static str| {
        as_user(Request::post("/v1/ui/actions/listing.report"), perms)
            .header("baldosa-ui", "1.0")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"listing_id":"not-a-listing"}"#))
            .unwrap()
    };
    let refused = send(&app, report("tiles.rental.create")).await;
    assert_eq!(refused.status, StatusCode::OK);
    assert_eq!(refused.body["code"], "forbidden");
    let tried = send(&app, report("tiles.listing.report")).await;
    assert_ne!(tried.body["code"], "forbidden", "{}", tried.body);

    // Uploads are the CMS's now (ADR-0029): Baldosa has no media routes.
    let upload = as_user(Request::post("/v1/media/uploads"), "*")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"content_type":"image/jpeg","size_bytes":1000}"#,
        ))
        .unwrap();
    assert_eq!(send(&app, upload).await.status, StatusCode::NOT_FOUND);
}

/// Identity's `PATCH` and `DELETE /internal/users/{id}`; who has a role stays.
async fn fake_accounts(has_roles: bool) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::{extract::Path, routing::patch};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (renamed, deleted) = (seen.clone(), seen.clone());
    let router = Router::new().route(
        "/internal/users/{id}",
        patch(
            move |Path(id): Path<String>, axum::Json(b): axum::Json<Value>| async move {
                renamed
                    .lock()
                    .unwrap()
                    .push(format!("{id} is {}", b["name"]));
                StatusCode::NO_CONTENT
            },
        )
        .delete(move |Path(id): Path<String>| async move {
            if has_roles {
                return StatusCode::CONFLICT;
            }
            deleted.lock().unwrap().push(format!("{id} is gone"));
            StatusCode::NO_CONTENT
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    (format!("http://{addr}"), seen)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn people_change_their_name_and_delete_their_account(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    for has_roles in [false, true] {
        let (url, seen) = fake_accounts(has_roles).await;
        let mut c = Config::defaults().unwrap();
        c.auth.identity_internal_url = url;
        let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
        let (ana, id) = sign_in(&app, "ana@example.com").await;
        let r = action(&app, "account.rename", &ana, json!({ "name": "  " })).await;
        assert_eq!(r.body["status"], "invalid", "{}", r.body);
        let r = action(&app, "account.rename", &ana, json!({ "name": " Ana P. " })).await;
        assert_eq!(r.body["status"], "ok", "{}", r.body);
        let r = get_screen(&app, "/me/delete", Some(&ana)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.body.to_string().contains("Keep my account"));
        let r = action(&app, "account.delete", &ana, json!({})).await;
        let mut want = vec![format!("{id} is \"Ana P.\"")];
        if has_roles {
            assert_eq!(r.body["code"], "has_roles", "{}", r.body);
        } else {
            assert_eq!(r.body["then"]["type"], "sign_out", "{}", r.body);
            want.push(format!("{id} is gone"));
        }
        assert_eq!(*seen.lock().unwrap(), want);
    }
}
