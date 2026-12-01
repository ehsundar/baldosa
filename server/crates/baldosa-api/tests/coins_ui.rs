//! M3 screens and actions through the real router (`docs/06-api.md` §3, `docs/12-server-driven-ui.md`):
//! `/wallet`, `voucher.redeem`, the admin area and its actions, and idempotent actions.
#![allow(clippy::unwrap_used)]

mod common;

use std::net::SocketAddr;

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use baldosa_api::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
    ui::actions::wallet::REFUSED,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.dev_auth = true;
    c.auth.admin_emails = vec!["boss@example.com".into()];
    c
}

fn app_with(pool: &PgPool, c: Config) -> Router {
    router(AppState::new(pool.clone(), c)).unwrap()
}

fn app(pool: &PgPool) -> Router {
    app_with(pool, config())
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

async fn get_screen(app: &Router, route: &str, cookie: &str) -> Resp {
    send(
        app,
        Request::get(format!("/v1/ui/screens{route}"))
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "web/0.1.0")
            .header(header::COOKIE, cookie)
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
        .header(header::COOKIE, cookie);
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

async fn create_voucher(app: &Router, admin: &str, body: Value) -> (Uuid, String) {
    let r = action(app, "admin.voucher.create", admin, body).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    let route = r.body["then"]["route"].as_str().unwrap();
    let id: Uuid = route
        .trim_start_matches("/admin/vouchers/")
        .parse()
        .unwrap();
    let screen = get_screen(app, route, admin).await;
    (id, screen.body["title"].as_str().unwrap().to_owned())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn friends_redeem_a_voucher_and_see_coins_in_their_wallet(pool: PgPool) {
    let app = app(&pool);
    let (admin, _) = sign_in(&app, "boss@example.com").await;
    let (ana, _) = sign_in(&app, "ana@example.com").await;

    let w = get_screen(&app, "/wallet", &ana).await;
    assert_eq!(w.status, StatusCode::OK, "{}", w.body);
    assert_eq!(w.body["refresh"]["keys"], json!(["wallet"]));
    assert_eq!(w.body["body"][0]["children"][0]["amount"], 0);

    let (_, code) = create_voucher(
        &app,
        &admin,
        json!({ "code": "", "amount": 300, "max_redemptions": 20, "expires_on": "", "note": "family" }),
    )
    .await;
    assert_eq!(
        code.split('-').count(),
        3,
        "generated WORD-WORD-NNNN: {code}"
    );

    let r = action(
        &app,
        "voucher.redeem",
        &ana,
        json!({ "code": code.to_lowercase() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(has_key(&r, "wallet"));
    assert_eq!(
        r.body["toast"]["text"],
        format!("Redeemed {code}: +300 coins.")
    );

    let w = get_screen(&app, "/wallet", &ana).await;
    assert_eq!(w.body["body"][0]["children"][0]["amount"], 300);
    let history = find_list(&w.body, "history").unwrap();
    assert_eq!(history["rows"][0]["title"], format!("Voucher {code}"));
    assert_eq!(history["rows"][0]["trailing"]["value"]["value"], 300);

    let r = action(&app, "voucher.redeem", &ana, json!({ "code": code })).await;
    assert_eq!(r.body["status"], "invalid");
    assert_eq!(
        r.body["field_errors"]["code"],
        "You have already redeemed this code."
    );
    let r = action(
        &app,
        "voucher.redeem",
        &ana,
        json!({ "code": "NOPE-NOPE-1234" }),
    )
    .await;
    assert_eq!(r.body["field_errors"]["code"], REFUSED);
    let r = action(&app, "voucher.redeem", &ana, json!({ "code": "" })).await;
    assert_eq!(r.body["field_errors"]["code"], "Voucher code is required.");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn coin_actions_need_an_idempotency_key(pool: PgPool) {
    let app = app(&pool);
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    let r = action_keyed(
        &app,
        "voucher.redeem",
        &ana,
        None,
        json!({ "code": "ABCD" }),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = action_keyed(
        &app,
        "voucher.redeem",
        &ana,
        Some(&"k".repeat(500)),
        json!({}),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "too long");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn voucher_redemption_is_rate_limited(pool: PgPool) {
    let mut c = config();
    c.limits.rate.voucher_redeem_per_user.requests = 2;
    let app = app_with(&pool, c);
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    for _ in 0..2 {
        let r = action(
            &app,
            "voucher.redeem",
            &ana,
            json!({ "code": "GUESS-1234" }),
        )
        .await;
        assert_eq!(r.body["status"], "invalid");
    }
    let r = action(
        &app,
        "voucher.redeem",
        &ana,
        json!({ "code": "GUESS-1235" }),
    )
    .await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.body["error"]["code"], "rate_limited");
    assert!(r.headers.contains_key(header::RETRY_AFTER));
}

async fn redeem_from(app: &Router, cookie: &str, cf_ip: &str, code: &str) -> Resp {
    let req = Request::post("/v1/ui/actions/voucher.redeem")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-baldosa-client", "web")
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .header(header::COOKIE, cookie)
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("cf-connecting-ip", cf_ip)
        .extension(ConnectInfo(SocketAddr::from(([172, 18, 0, 5], 41_000))))
        .body(Body::from(json!({ "code": code }).to_string()))
        .unwrap();
    send(app, req).await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn voucher_redemption_is_rate_limited_per_client_address(pool: PgPool) {
    let mut c = config();
    c.limits.rate.voucher_redeem_per_ip.requests = 2;
    c.server.trust_cf_connecting_ip = true;
    let app = app_with(&pool, c);
    let mut members = Vec::new();
    for name in ["ana", "bo", "cy"] {
        members.push(sign_in(&app, &format!("{name}@example.com")).await.0);
    }
    // Two members behind one address use it up; a third account does not get fresh guesses.
    for (m, code) in members.iter().take(2).zip(["GUESS-1", "GUESS-2"]) {
        let r = redeem_from(&app, m, "203.0.113.7", code).await;
        assert_eq!(r.body["field_errors"]["code"], REFUSED, "{}", r.body);
    }
    let r = redeem_from(&app, &members[2], "203.0.113.7", "GUESS-3").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.headers.contains_key(header::RETRY_AFTER));
    let r = redeem_from(&app, &members[2], "198.51.100.1", "GUESS-3").await;
    assert_eq!(
        r.body["status"], "invalid",
        "another address has its own budget"
    );

    // Untrusted, the header is ignored: everyone shares the peer address.
    let mut c = config();
    c.limits.rate.voucher_redeem_per_ip.requests = 1;
    let app = app_with(&pool, c);
    let r = redeem_from(&app, &members[0], "203.0.113.8", "GUESS-4").await;
    assert_eq!(r.body["status"], "invalid");
    let r = redeem_from(&app, &members[1], "203.0.113.9", "GUESS-5").await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "forged header");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_grant_coins_with_a_memo(pool: PgPool) {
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

    let w = get_screen(&app, "/wallet", &ana).await;
    assert_eq!(w.body["body"][0]["children"][0]["amount"], 250);
    let row = &find_list(&w.body, "history").unwrap()["rows"][0];
    assert_eq!(row["title"], "Gift");
    assert!(
        row["subtitle"]
            .as_str()
            .unwrap()
            .ends_with("· Welcome, Ana!")
    );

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
    let app = app(&pool);
    let (admin, admin_id) = sign_in(&app, "boss@example.com").await;
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let (voucher, _) = create_voucher(
        &app,
        &admin,
        json!({ "code": "sol teja 4821", "amount": 10, "max_redemptions": 1, "expires_on": "2099-01-31" }),
    )
    .await;
    let routes = [
        "/admin".to_owned(),
        "/admin/users".to_owned(),
        "/admin/users?q=ana".to_owned(),
        format!("/admin/users/{ana_id}"),
        format!("/admin/users/{admin_id}"),
        "/admin/vouchers".to_owned(),
        "/admin/vouchers/new".to_owned(),
        format!("/admin/vouchers/{voucher}"),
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
    let r = get_screen(&app, &format!("/admin/vouchers/{voucher}"), &admin).await;
    assert_eq!(r.body["title"], "SOL-TEJA-4821");
    // Unknown ids and bad cursors are 404s.
    for route in [
        format!("/admin/users/{}", Uuid::now_v7()),
        "/admin/users/not-a-uuid".to_owned(),
        format!("/admin/vouchers/{}", Uuid::now_v7()),
        "/wallet?before=x".to_owned(),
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
async fn vouchers_are_created_validated_and_disabled(pool: PgPool) {
    let app = app(&pool);
    let (admin, _) = sign_in(&app, "boss@example.com").await;
    let (ana, _) = sign_in(&app, "ana@example.com").await;
    let r = action(
        &app,
        "admin.voucher.create",
        &admin,
        json!({ "code": "x", "amount": 10, "max_redemptions": 1 }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid");
    assert!(r.body["field_errors"]["code"].is_string());
    let r = action(
        &app,
        "admin.voucher.create",
        &admin,
        json!({ "amount": 10, "max_redemptions": 1, "expires_on": "2020-01-01" }),
    )
    .await;
    assert_eq!(
        r.body["field_errors"]["expires_on"],
        "The last day must not be in the past."
    );
    let r = action(
        &app,
        "admin.voucher.create",
        &admin,
        json!({ "amount": 10, "max_redemptions": 1, "expires_on": "2027-02-30" }),
    )
    .await;
    assert_eq!(
        r.body["field_errors"]["expires_on"],
        "Use a real date like 2027-01-31."
    );

    let (id, code) = create_voucher(
        &app,
        &admin,
        json!({ "code": "FIESTA", "amount": 10, "max_redemptions": 5 }),
    )
    .await;
    let r = action(
        &app,
        "admin.voucher.create",
        &admin,
        json!({ "code": "fiesta", "amount": 10, "max_redemptions": 5 }),
    )
    .await;
    assert_eq!(
        r.body["field_errors"]["code"],
        "That code is already in use."
    );

    let r = action(
        &app,
        "admin.voucher.disable",
        &admin,
        json!({ "voucher_id": id.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok");
    assert!(has_key(&r, "admin:vouchers") && has_key(&r, &format!("admin:vouchers:{id}")));
    let r = action(&app, "voucher.redeem", &ana, json!({ "code": code })).await;
    assert_eq!(
        r.body["field_errors"]["code"], REFUSED,
        "disabled reads like unknown"
    );
    let list = get_screen(&app, "/admin/vouchers", &admin).await;
    let rows = &find_list(&list.body, "vouchers").unwrap()["rows"];
    assert_eq!(rows[0]["trailing"]["text"], "Disabled");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_suspend_and_reactivate_members(pool: PgPool) {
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
        Request::post("/v1/auth/dev")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .body(Body::from(
                json!({ "email": "ana@example.com" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::FORBIDDEN,
        "suspended users cannot sign in"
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
async fn wallet_history_paginates(pool: PgPool) {
    let mut c = config();
    c.limits.api.list_page_size = 2;
    let app = app_with(&pool, c);
    let (admin, _) = sign_in(&app, "boss@example.com").await;
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    for amount in 1..=3 {
        let r = action(
            &app,
            "admin.grant",
            &admin,
            json!({ "user_id": ana_id.to_string(), "amount": amount, "memo": format!("g{amount}") }),
        )
        .await;
        assert_eq!(r.body["status"], "ok");
    }
    let w = get_screen(&app, "/wallet", &ana).await;
    let first = find_list(&w.body, "history").unwrap();
    assert_eq!(first["rows"].as_array().unwrap().len(), 2);
    assert_eq!(
        first["rows"][0]["trailing"]["value"]["value"], 3,
        "newest first"
    );
    let next = first["next"].as_str().unwrap();
    let page = get_screen(&app, next, &ana).await;
    assert_eq!(page.body["route"], next);
    let second = find_list(&page.body, "history").unwrap();
    assert_eq!(second["rows"].as_array().unwrap().len(), 1);
    assert_eq!(second["rows"][0]["trailing"]["value"]["value"], 1);
    assert!(second.get("next").is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn config_carries_pricing(pool: PgPool) {
    let app = app(&pool);
    let r = send(
        &app,
        Request::get("/v1/config").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(r.body["pricing"]["coins_per_day"], 10);
    assert_eq!(r.body["pricing"]["durations_days"], json!([7, 30, 90]));
    assert_eq!(r.body["pricing"]["grace_days"], 3);
}
