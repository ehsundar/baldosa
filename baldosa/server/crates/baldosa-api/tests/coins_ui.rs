//! Coin screens and actions through the real router (`docs/06-api.md` §3,
//! `docs/12-server-driven-ui.md`), against the fake store wallet: `/wallet`, admin grants, the admin
//! area and its actions, and idempotent actions.
#![allow(clippy::unwrap_used)]

mod common;

use common::{SignedInAs, fake_wallet, sign_in};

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

/// The test's configuration, with its fake wallet ([`fake_wallet::start_current`]).
fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.store.internal_url = fake_wallet::current().url;
    c.dev_auth = true;
    c.auth.admin_emails = vec!["boss@example.com".into()];
    c
}

fn app(pool: &PgPool) -> Router {
    router(AppState::new(pool.clone(), config()).unwrap()).unwrap()
}

struct Resp {
    status: StatusCode,
    body: Value,
}

async fn send(app: &Router, req: Request<Body>) -> Resp {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Resp { status, body }
}

async fn get_screen(app: &Router, route: &str, cookie: &str) -> Resp {
    send(
        app,
        Request::get(format!("/v1/ui/screens{route}"))
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "web/0.1.0")
            .signed_in_as(cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

async fn action_keyed(
    app: &Router,
    id: &str,
    cookie: &str,
    key: Option<&str>,
    body: Value,
) -> Resp {
    let mut b = Request::post(format!("/v1/ui/actions/{id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-baldosa-client", "web")
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .signed_in_as(cookie);
    if let Some(k) = key {
        b = b.header("idempotency-key", k);
    }
    send(app, b.body(Body::from(body.to_string())).unwrap()).await
}

async fn action(app: &Router, id: &str, cookie: &str, body: Value) -> Resp {
    action_keyed(app, id, cookie, Some(&Uuid::now_v7().to_string()), body).await
}

fn has_key(r: &Resp, key: &str) -> bool {
    r.body["invalidate"]
        .as_array()
        .is_some_and(|a| a.contains(&json!(key)))
}

/// The first `list` component with this id anywhere in the screen.
fn find_list<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
    if v.get("type") == Some(&json!("list")) && v.get("id") == Some(&json!(id)) {
        return Some(v);
    }
    match v {
        Value::Array(a) => a.iter().find_map(|c| find_list(c, id)),
        Value::Object(o) => o.values().find_map(|c| find_list(c, id)),
        _ => None,
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn coin_actions_need_an_idempotency_key(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    let (admin, _) = sign_in(&app, "boss@example.com").await;
    let (_, ana_id) = sign_in(&app, "ana@example.com").await;
    let grant = json!({ "user_id": ana_id.to_string(), "amount": 5, "memo": "x" });
    let r = action_keyed(&app, "admin.grant", &admin, None, grant.clone()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = action_keyed(&app, "admin.grant", &admin, Some(&"k".repeat(500)), grant).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "too long");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_grant_coins_with_a_memo(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let wallet = fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    let (admin, _) = sign_in(&app, "boss@example.com").await;
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;

    let grant = json!({ "user_id": ana_id.to_string(), "amount": 250, "memo": "Welcome, Ana!" });
    let r = action(&app, "admin.grant", &ana, grant.clone()).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "members cannot grant");

    let key = Uuid::now_v7().to_string();
    let r = action_keyed(&app, "admin.grant", &admin, Some(&key), grant.clone()).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(has_key(&r, &format!("admin:users:{ana_id}")) && has_key(&r, "admin:audit"));
    // A lost response retried with the same key replays; no second grant.
    let again = action_keyed(&app, "admin.grant", &admin, Some(&key), grant.clone()).await;
    assert_eq!(again.body, r.body);
    // The same key with another body is refused.
    let mut other = grant.clone();
    other["amount"] = json!(1);
    let r = action_keyed(&app, "admin.grant", &admin, Some(&key), other).await;
    assert_eq!(r.body["status"], "error");
    assert_eq!(r.body["code"], "idempotency_key_reused");

    // Granted once, in the platform wallet, with its memo.
    assert_eq!(wallet.balance(ana_id), 250);
    assert_eq!(wallet.state.lock().unwrap().grants.len(), 1);
    let w = get_screen(&app, "/wallet", &ana).await;
    assert_eq!(w.body["body"][0]["children"][0]["amount"], 250);

    // Form rules from [limits.coins].
    let max = Config::defaults().unwrap().limits.coins.admin_grant_max;
    let r = action(
        &app,
        "admin.grant",
        &admin,
        json!({ "user_id": ana_id.to_string(), "amount": max + 1, "memo": "x" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid");
    assert!(r.body["field_errors"]["amount"].is_string());
    let r = action(
        &app,
        "admin.grant",
        &admin,
        json!({ "user_id": ana_id.to_string(), "amount": 5, "memo": "" }),
    )
    .await;
    assert_eq!(r.body["field_errors"]["memo"], "Memo is required.");
    let r = action(
        &app,
        "admin.grant",
        &admin,
        json!({ "user_id": Uuid::now_v7().to_string(), "amount": 5, "memo": "x" }),
    )
    .await;
    assert_eq!(r.body["code"], "not_found");

    // The admin screens show it.
    let u = get_screen(&app, &format!("/admin/users/{ana_id}"), &admin).await;
    assert_eq!(u.status, StatusCode::OK, "{}", u.body);
    assert_eq!(u.body["body"][0]["items"][4]["value"]["value"], 250);
    let audit = get_screen(&app, "/admin/audit", &admin).await;
    let rows = &find_list(&audit.body, "audit").unwrap()["rows"];
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["title"], "Granted coins");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admin_screens_are_admin_only_and_valid(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    let (admin, admin_id) = sign_in(&app, "boss@example.com").await;
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let routes = [
        "/admin".to_owned(),
        "/admin/users".to_owned(),
        "/admin/users?q=ana".to_owned(),
        format!("/admin/users/{ana_id}"),
        format!("/admin/users/{admin_id}"),
        "/admin/wallet".to_owned(),
        "/admin/audit".to_owned(),
    ];
    for route in &routes {
        let r = get_screen(&app, route, &admin).await;
        assert_eq!(r.status, StatusCode::OK, "{route}: {}", r.body);
        assert_eq!(
            get_screen(&app, route, &ana).await.status,
            StatusCode::FORBIDDEN,
            "{route}"
        );
    }
    let r = get_screen(&app, "/admin/users?q=ana", &admin).await;
    let rows = &find_list(&r.body, "users").unwrap()["rows"];
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["subtitle"], "ana@example.com");
    // Baldosa has no voucher screens: vouchers are the store's.
    assert_eq!(
        get_screen(&app, "/admin/vouchers", &admin).await.status,
        StatusCode::NOT_FOUND
    );
    // Unknown ids and bad cursors are 404s.
    for route in [
        format!("/admin/users/{}", Uuid::now_v7()),
        "/admin/users/not-a-uuid".to_owned(),
    ] {
        assert_eq!(
            get_screen(&app, &route, &admin).await.status,
            StatusCode::NOT_FOUND,
            "{route}"
        );
    }
    // Search queries longer than `limits.api.search_query_max` characters are 404s too.
    let max = config().limits.api.search_query_max as usize;
    let r = get_screen(
        &app,
        &format!("/admin/users?q={}", "%C3%B1".repeat(max)),
        &admin,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "at the cap (in characters)");
    let r = get_screen(
        &app,
        &format!("/admin/users?q={}", "a".repeat(max + 1)),
        &admin,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "over the cap");
    // /me links to the wallet for everyone and the admin area for admins.
    let me = get_screen(&app, "/me", &ana).await.body.to_string();
    assert!(me.contains("\"/wallet\"") && !me.contains("\"/admin\""));
    let me = get_screen(&app, "/me", &admin).await.body.to_string();
    assert!(me.contains("\"/admin\""));
    // Search navigates to the results in place.
    let r = action(&app, "admin.user.search", &admin, json!({ "q": " Ana P " })).await;
    assert_eq!(r.body["then"]["route"], "/admin/users?q=Ana%20P");
    assert_eq!(r.body["then"]["presentation"], "replace");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_suspend_and_reactivate_members(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    let (admin, admin_id) = sign_in(&app, "boss@example.com").await;
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let r = action(
        &app,
        "admin.user.suspend",
        &admin,
        json!({ "user_id": admin_id.to_string() }),
    )
    .await;
    assert_eq!(r.body["code"], "self_suspension");
    let r = action(
        &app,
        "admin.user.suspend",
        &admin,
        json!({ "user_id": ana_id.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(
        get_screen(&app, "/wallet", &ana).await.status,
        StatusCode::UNAUTHORIZED
    );
    let r = send(
        &app,
        Request::get("/v1/auth/session")
            .signed_in_as(&ana)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::UNAUTHORIZED,
        "suspended users browse as visitors"
    );
    let r = action(
        &app,
        "admin.user.reactivate",
        &admin,
        json!({ "user_id": ana_id.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok");
    sign_in(&app, "ana@example.com").await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn config_carries_pricing(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    let r = send(
        &app,
        Request::get("/v1/config").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(r.body["pricing"]["coins_per_day"], 1);
    assert_eq!(r.body["pricing"]["durations_days"], json!([7, 30, 60]));
    assert_eq!(r.body["pricing"]["grace_days"], 3);
}
