//! A misconfigured part does not stop the store: the service starts, healthz answers, the broken part
//! fails with a clear error when used, and everything else works. One database per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use store::{
    app::{AppState, internal_router, router},
    config::Config,
    migrate, seed, signing,
};
use tower::ServiceExt;
use uuid::Uuid;

/// Production, with the dev payment provider, an app with a weak secret, a broken coin factor and a pull
/// lag shorter than a handler may run. `good` is a healthy-looking second app.
fn broken() -> Config {
    Config::with_overrides(
        r#"
        environment = "production"
        [payments]
        provider = "dev"
        [coins.per_major_unit]
        eur = "-1"
        [subscribers.tiles]
        internal_url = "http://127.0.0.1:9/internal/store"
        secret = "short"
        [subscribers.good]
        internal_url = "http://127.0.0.1:9/internal/store"
        secret = "a-long-enough-secret-for-production"
        [catalogue]
        from_repo = false
        "#,
    )
    .unwrap()
}

fn stripe_without_keys() -> Config {
    Config::with_overrides("[payments]\nprovider = \"stripe\"\n").unwrap()
}

async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn as_user(
    b: axum::http::request::Builder,
    user: Uuid,
    perms: &str,
) -> axum::http::request::Builder {
    b.header("x-auth-user-id", user.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", perms)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", "web/0.1.0")
}

async fn screen(
    c: &Config,
    pool: &PgPool,
    user: Uuid,
    perms: &str,
    route: &str,
) -> (StatusCode, Value) {
    let req = as_user(Request::get(format!("/v1/ui/screens{route}")), user, perms)
        .body(Body::empty())
        .unwrap();
    send(router(AppState::new(c.clone(), pool.clone())), req).await
}

async fn act(
    c: &Config,
    pool: &PgPool,
    user: Uuid,
    perms: &str,
    action: &str,
    body: Value,
) -> Value {
    let req = as_user(
        Request::post(format!("/v1/ui/actions/{action}")),
        user,
        perms,
    )
    .header("idempotency-key", Uuid::now_v7().to_string())
    .header("content-type", "application/json")
    .body(Body::from(body.to_string()))
    .unwrap();
    let (s, v) = send(router(AppState::new(c.clone(), pool.clone())), req).await;
    assert_eq!(s, StatusCode::OK, "{action}: {v}");
    v
}

async fn internal(c: &Config, pool: &PgPool, sub: &str, secret: &str, path: &str) -> StatusCode {
    let t = time::OffsetDateTime::now_utc().unix_timestamp();
    let req = Request::get(path)
        .header(signing::SUBSCRIBER_HEADER, sub)
        .header(
            signing::SIGNATURE_HEADER,
            signing::sign_request(secret, t, "GET", path, b""),
        )
        .body(Body::empty())
        .unwrap();
    send(internal_router(AppState::new(c.clone(), pool.clone())), req)
        .await
        .0
}

#[sqlx::test(migrations = false)]
async fn a_broken_part_fails_alone(pool: PgPool) {
    let c = broken();
    assert!(c.problems().len() >= 3, "{:?}", c.problems());
    migrate(&pool).await.unwrap();
    // The store starts: seed (refreshing subscribers) and healthz work.
    let report = seed::run(&AppState::new(c.clone(), pool.clone()))
        .await
        .unwrap();
    assert!(report.contains("tiles"), "{report}");
    // The repository's catalogue may hide its plans; this test opens a product.
    sqlx::query("UPDATE plans SET visible = true")
        .execute(&pool)
        .await
        .unwrap();
    let (s, _) = send(
        router(AppState::new(c.clone(), pool.clone())),
        Request::get("/healthz").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // Payments are off: no Pay with money, checkout refused clearly.
    let member = Uuid::now_v7();
    let (s, page) = screen(&c, &pool, member, "store.shop.*", "/products/coins-100").await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert!(
        !page.to_string().contains("shop.checkout") && page.to_string().contains("unavailable"),
        "{page}"
    );
    let r = act(
        &c,
        &pool,
        member,
        "store.shop.*",
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "usd", "consent": true }),
    )
    .await;
    assert_eq!(r["code"], "payments_unavailable", "{r}");

    // The misconfigured app: unhealthy, its products not savable, its calls refused. The other app's
    // calls still work.
    let healthy: bool = sqlx::query_scalar!("SELECT healthy FROM subscribers WHERE id = 'tiles'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!healthy);
    let path = format!("/internal/wallet/users/{member}");
    assert_eq!(
        internal(&c, &pool, "tiles", "short", &path).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        internal(
            &c,
            &pool,
            "good",
            "a-long-enough-secret-for-production",
            &path
        )
        .await,
        StatusCode::OK
    );
    let admin = Uuid::now_v7();
    let save = |json: Value| {
        act(
            &c,
            &pool,
            admin,
            "store.admin.*",
            "admin.product.save",
            json!({ "json": json.to_string() }),
        )
    };
    let r = save(json!({ "sku": "pass", "plan": "coins", "name": "Pass", "prices": { "usd": 100 },
                        "grants": [ { "type": "tiles.tile_pass", "quantity": 1, "params": { "days": 30 } } ] }))
    .await;
    assert!(
        r["status"] == "invalid" && r.to_string().contains("configuration problem"),
        "{r}"
    );
    // The broken coin factor only refuses auto prices from that currency.
    let r = save(json!({ "sku": "c-eur", "plan": "coins", "name": "C", "prices": { "eur": 100, "coin": "auto:eur" },
                        "grants": [ { "type": "wallet.coins", "quantity": 1 } ] }))
    .await;
    assert_eq!(r["status"], "invalid", "{r}");
    let r = save(
        json!({ "sku": "c-usd", "plan": "coins", "name": "C", "prices": { "usd": 100 },
                        "grants": [ { "type": "wallet.coins", "quantity": 1 } ] }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");

    // The admin sees why.
    let (_, overview) = screen(&c, &pool, admin, "store.admin.*", "/admin").await;
    let text = overview.to_string();
    assert!(
        text.contains("Configuration problems") && text.contains("Payments unavailable"),
        "{text}"
    );
    assert!(text.contains("App tiles switched off"), "{text}");
}

#[sqlx::test(migrations = false)]
async fn stripe_without_keys_turns_payments_off_only(pool: PgPool) {
    let c = stripe_without_keys();
    assert!(!c.payments_available());
    migrate(&pool).await.unwrap();
    seed::run(&AppState::new(c.clone(), pool.clone()))
        .await
        .unwrap();
    // The repository's catalogue may hide its plans; this test opens a product.
    sqlx::query("UPDATE plans SET visible = true")
        .execute(&pool)
        .await
        .unwrap();
    let req = Request::post("/webhooks/stripe")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(
        send(router(AppState::new(c.clone(), pool.clone())), req)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let member = Uuid::now_v7();
    let r = act(
        &c,
        &pool,
        member,
        "store.shop.*",
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "usd", "consent": true }),
    )
    .await;
    assert_eq!(r["code"], "payments_unavailable", "{r}");
    // Browsing and the wallet work.
    assert_eq!(
        screen(&c, &pool, member, "store.shop.*", "/").await.0,
        StatusCode::OK
    );
    assert_eq!(
        screen(&c, &pool, member, "store.wallet.*", "/wallet")
            .await
            .0,
        StatusCode::OK
    );
}
