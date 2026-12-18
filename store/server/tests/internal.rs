//! The internal API apps call (store/docs/store-contract.md "App → store"), signed over method, path and
//! body: holds, app grants, the event pull endpoint and signature checks. One database per test; a fake
//! app `demo` (applies everything) and a second app `other` that only calls in.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/demo.rs"]
mod demo;

use std::sync::{Arc, OnceLock};

use axum::{
    Json, Router,
    body::Body,
    http::{Request, StatusCode},
    routing::{get, post},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use store::{
    app::{AppState, internal_router, router},
    config::{Config, SubscriberConfig},
    jobs, migrate, seed, signing,
};
use tower::ServiceExt;
use uuid::Uuid;

const DEMO_SECRET: &str = "demo-secret";
const OTHER_SECRET: &str = "other-secret";

fn app_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        let app = Router::new()
            .route(
                "/internal/store/grant-types",
                get(|| async {
                    Json(json!([{ "type": "demo.badge", "name": "Badge", "params_schema": { "type": "object" } }]))
                }),
            )
            .route(
                "/internal/store/grants/describe",
                post(|Json(b): Json<Value>| async move {
                    let n = b["grants"].as_array().unwrap().len();
                    Json(Value::Array(vec![json!({ "title": "Badges", "lines": [] }); n]))
                }),
            );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tokio::runtime::Runtime::new().unwrap().block_on(async move {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(l.local_addr().unwrap()).unwrap();
                axum::serve(l, app).await.unwrap();
            });
        });
        format!("http://{}/internal/store", rx.recv().unwrap())
    })
}

fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    // Tests make their own products through the admin editor.
    c.catalogue.from_repo = false;
    c.limits.events.pull_lag_secs = 0;
    c.limits.wallet.hold_ttl_secs = 1;
    c.subscribers.clear();
    for (id, url, secret) in [
        ("demo", app_url().to_owned(), DEMO_SECRET),
        (
            "other",
            "http://127.0.0.1:9/internal/store".to_owned(),
            OTHER_SECRET,
        ),
    ] {
        c.subscribers.insert(
            id.into(),
            SubscriberConfig {
                internal_url: url,
                secret: secret.into(),
                app: String::new(),
            },
        );
    }
    c
}

async fn setup(pool: &PgPool) {
    migrate(pool).await.unwrap();
    seed::run(&AppState::new(config(), pool.clone()))
        .await
        .unwrap();
    jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
}

/// The fake app applies every grant.
fn demo_answer(_: &str, _: &Value) -> Result<Value, bus::HandlerError> {
    Ok(json!({ "status": "applied", "summary": "ok" }))
}

async fn drain(pool: &PgPool) {
    let bus = jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
    let demo = demo::build(pool, &config(), demo_answer, 25).await;
    while bus.drain().await.unwrap() + demo.drain().await.unwrap() > 0 {}
}

/// A signed call as `sub`, signed at `t` over `signed_path` (normally the path called).
#[allow(clippy::too_many_arguments)]
async fn call_signed(
    pool: &PgPool,
    c: Config,
    sub: &str,
    secret: &str,
    method: &str,
    path: &str,
    signed_path: &str,
    t: i64,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let raw = body.map(|b| b.to_string()).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(signing::SUBSCRIBER_HEADER, sub)
        .header(
            signing::SIGNATURE_HEADER,
            signing::sign_request(secret, t, method, signed_path, raw.as_bytes()),
        )
        .header("content-type", "application/json")
        .body(Body::from(raw))
        .unwrap();
    let resp = internal_router(AppState::new(c, pool.clone()))
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

async fn call(
    pool: &PgPool,
    sub: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let secret = if sub == "demo" {
        DEMO_SECRET
    } else {
        OTHER_SECRET
    };
    call_signed(pool, config(), sub, secret, method, path, path, now(), body).await
}

async fn grant(pool: &PgPool, user: Uuid, amount: i64, key: &str) -> (StatusCode, Value) {
    call(
        pool,
        "demo",
        "POST",
        "/internal/wallet/grants",
        Some(json!({ "user_id": user, "amount": amount, "kind": "welcome", "idempotency_key": key, "memo": "hi" })),
    )
    .await
}

#[sqlx::test(migrations = false)]
async fn app_grants_are_idempotent_per_key(pool: PgPool) {
    setup(&pool).await;
    let ana = Uuid::now_v7();
    let (s, first) = grant(&pool, ana, 50, "w1").await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(first["balance_after"], 50);
    let (_, again) = grant(&pool, ana, 50, "w1").await;
    assert_eq!(again["transfer_id"], first["transfer_id"]);
    assert_eq!(grant(&pool, ana, 60, "w1").await.0, StatusCode::CONFLICT);
    let (s, _) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/grants",
        Some(json!({ "user_id": ana, "amount": 1, "kind": "spend", "idempotency_key": "x" })),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, b) = call(
        &pool,
        "other",
        "GET",
        &format!("/internal/wallet/users/{ana}"),
        None,
    )
    .await;
    assert_eq!(b, json!({ "balance": 50 }));
    let (_, b) = call(
        &pool,
        "other",
        "GET",
        &format!("/internal/wallet/users/{}", Uuid::now_v7()),
        None,
    )
    .await;
    assert_eq!(b, json!({ "balance": 0 }));
}

#[sqlx::test(migrations = false)]
async fn holds_are_placed_captured_released_and_expired(pool: PgPool) {
    setup(&pool).await;
    let ana = Uuid::now_v7();
    grant(&pool, ana, 100, "w").await;
    let hold = |key: &str, amount: i64| json!({ "user_id": ana, "amount": amount, "idempotency_key": key, "memo": "tile" });
    let (s, h1) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/holds",
        Some(hold("h1", 30)),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{h1}");
    assert_eq!(h1["balance_after"], 70);
    // The same key again: the same hold. A different amount under it: 409.
    let (_, again) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/holds",
        Some(hold("h1", 30)),
    )
    .await;
    assert_eq!(again["hold_id"], h1["hold_id"]);
    assert_eq!(
        call(
            &pool,
            "demo",
            "POST",
            "/internal/wallet/holds",
            Some(hold("h1", 31))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (s, poor) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/holds",
        Some(hold("h2", 1_000)),
    )
    .await;
    assert_eq!(
        (s, poor["error"].clone()),
        (StatusCode::PAYMENT_REQUIRED, json!("insufficient_funds"))
    );

    let id1 = h1["hold_id"].as_str().unwrap().to_owned();
    // Another app's hold does not exist for this one.
    let (s, _) = call(
        &pool,
        "other",
        "POST",
        &format!("/internal/wallet/holds/{id1}/capture"),
        Some(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, c) = call(
        &pool,
        "demo",
        "POST",
        &format!("/internal/wallet/holds/{id1}/capture"),
        Some(json!({})),
    )
    .await;
    assert_eq!((s, c), (StatusCode::OK, json!({ "status": "captured" })));
    let (_, c) = call(
        &pool,
        "demo",
        "POST",
        &format!("/internal/wallet/holds/{id1}/capture"),
        Some(json!({})),
    )
    .await;
    assert_eq!(c, json!({ "status": "captured" }));
    let (s, r) = call(
        &pool,
        "demo",
        "POST",
        &format!("/internal/wallet/holds/{id1}/release"),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (s, r["error"].clone()),
        (StatusCode::CONFLICT, json!("hold_captured"))
    );

    // Released by hand, and by expiry.
    let (_, h3) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/holds",
        Some(hold("h3", 10)),
    )
    .await;
    let id3 = h3["hold_id"].as_str().unwrap().to_owned();
    let (_, r) = call(
        &pool,
        "demo",
        "POST",
        &format!("/internal/wallet/holds/{id3}/release"),
        Some(json!({})),
    )
    .await;
    assert_eq!(r, json!({ "status": "released" }));
    let (_, h4) = call(
        &pool,
        "demo",
        "POST",
        "/internal/wallet/holds",
        Some(hold("h4", 20)),
    )
    .await;
    let id4 = h4["hold_id"].as_str().unwrap().to_owned();
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    drain(&pool).await;
    // The expiry won: a late capture fails loudly. The captured hold stayed captured.
    let (s, c) = call(
        &pool,
        "demo",
        "POST",
        &format!("/internal/wallet/holds/{id4}/capture"),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (s, c["error"].clone()),
        (StatusCode::CONFLICT, json!("hold_released"))
    );
    let (_, b) = call(
        &pool,
        "demo",
        "GET",
        &format!("/internal/wallet/users/{ana}"),
        None,
    )
    .await;
    assert_eq!(b, json!({ "balance": 70 }));
    let (_, check) = call(&pool, "demo", "GET", "/internal/wallet/check", None).await;
    assert_eq!(check["ok"], true, "{check}");
    assert_eq!(check["spent"], 30, "{check}");
}

#[sqlx::test(migrations = false)]
async fn signatures_bind_method_path_body_and_time(pool: PgPool) {
    setup(&pool).await;
    let body = json!({ "user_id": Uuid::now_v7(), "amount": 5, "kind": "welcome", "idempotency_key": "k" });
    let path = "/internal/wallet/grants";
    let ok = call_signed(
        &pool,
        config(),
        "demo",
        DEMO_SECRET,
        "POST",
        path,
        path,
        now(),
        Some(body.clone()),
    )
    .await;
    assert_eq!(ok.0, StatusCode::OK, "{}", ok.1);
    for (secret, signed_path, t) in [
        ("wrong", path, now()),
        (DEMO_SECRET, path, now() - 1_000),
        // Signed for another endpoint: cannot be replayed here.
        (DEMO_SECRET, "/internal/wallet/holds", now()),
    ] {
        let (s, _) = call_signed(
            &pool,
            config(),
            "demo",
            secret,
            "POST",
            path,
            signed_path,
            t,
            Some(body.clone()),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{secret} {signed_path} {t}");
    }
    let (s, _) = call_signed(
        &pool,
        config(),
        "nobody",
        DEMO_SECRET,
        "POST",
        path,
        path,
        now(),
        Some(body.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // A client cannot claim to be verified.
    let req = Request::post(path)
        .header("x-store-verified-subscriber", "demo")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = internal_router(AppState::new(config(), pool.clone()))
        .oneshot(req)
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn the_event_feed_is_scoped_paged_and_lagged(pool: PgPool) {
    setup(&pool).await;
    // A product of `demo`, bought with coins.
    let admin = Uuid::now_v7();
    let member = Uuid::now_v7();
    let ui = |who: Uuid, perms: &'static str, action: &str, body: Value| {
        Request::post(format!("/v1/ui/actions/{action}"))
            .header("x-auth-user-id", who.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", perms)
            .header("x-baldosa-client", "web")
            .header("baldosa-client", "web/0.1.0")
            .header("idempotency-key", Uuid::now_v7().to_string())
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let product = json!({ "sku": "badge", "plan": "coins", "name": "Badge",
                          "prices": { "usd": 200, "coin": 10 }, "grants": [ { "type": "demo.badge", "quantity": 1 } ] });
    for req in [
        ui(
            admin,
            "store.admin.*",
            "admin.product.save",
            json!({ "json": product.to_string() }),
        ),
        // The member exists once they act.
        ui(
            member,
            "store.shop.*",
            "shop.buy_with_coins",
            json!({ "sku": "nope" }),
        ),
    ] {
        router(AppState::new(config(), pool.clone()))
            .oneshot(req)
            .await
            .unwrap();
    }
    grant(&pool, member, 25, "w").await;
    let resp = router(AppState::new(config(), pool.clone()))
        .oneshot(ui(
            member,
            "store.shop.*",
            "shop.buy_with_coins",
            json!({ "sku": "badge" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    drain(&pool).await;

    let (s, page) = call(
        &pool,
        "demo",
        "GET",
        "/internal/events?subscriber=demo",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["events"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["events"][0]["topic"], "store.grant.issued");
    let next = page["next"].as_str().unwrap().to_owned();
    let (_, rest) = call(
        &pool,
        "demo",
        "GET",
        &format!("/internal/events?subscriber=demo&after={next}"),
        None,
    )
    .await;
    assert_eq!(rest["events"], json!([]));
    assert_eq!(rest["next"], json!(next));
    // Only one's own events; nothing for `other`.
    assert_eq!(
        call(
            &pool,
            "other",
            "GET",
            "/internal/events?subscriber=demo",
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, none) = call(
        &pool,
        "other",
        "GET",
        "/internal/events?subscriber=other",
        None,
    )
    .await;
    assert_eq!(none["events"], json!([]));
    // Events younger than the lag are not listed yet.
    let mut lagged = config();
    lagged.limits.events.pull_lag_secs = 3_600;
    let path = "/internal/events?subscriber=demo";
    let (_, young) = call_signed(
        &pool,
        lagged,
        "demo",
        DEMO_SECRET,
        "GET",
        path,
        path,
        now(),
        None,
    )
    .await;
    assert_eq!(young["events"], json!([]));
}
