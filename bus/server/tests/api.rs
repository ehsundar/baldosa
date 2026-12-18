//! The `bus` app's API against real Postgres (`sqlx::test`, one database per test, as `bus_dev`): health,
//! the Bus section and its permissions, one app's part of the bus, and the actions.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use bus::{Bus, Ctx, Delivered, HandlerError, HandlerResult, Message, Outcome};
use bus_app::{
    config::Config,
    web::{AppState, router},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

fn bus_config() -> bus::Config {
    bus::Config {
        workers: 1,
        beat_ms: 100,
        lease_secs: 30,
        handler_timeout_secs: 2,
        batch_size: 100,
        retry_base_ms: 1,
        retry_max_ms: 10,
        max_attempts: 1,
    }
}

fn limits() -> bus::Limits {
    bus::Limits {
        payload_bytes: 1024,
        headers_bytes: 1024,
        name_bytes: 100,
        key_bytes: 100,
        error_bytes: 200,
    }
}

async fn ok(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    Ok(Outcome::Done(None))
}

async fn fail(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    Err(HandlerError::Fatal("no".into()))
}

/// Two apps on one bus: `shop` publishes an order, `wall` fails to handle it (dead at once).
struct World {
    app: axum::Router,
    pool: PgPool,
    correlation: Uuid,
    dead: i64,
}

async fn world(pool: PgPool) -> World {
    bus::migrate(&pool).await.unwrap();
    let shop = Bus::builder(pool.clone(), "shop", bus_config(), limits())
        .subscribe("fulfil", "shop.order.paid", ok)
        .schedule("sweep", "shop.sweep", bus::Every::secs(60))
        .build()
        .await
        .unwrap();
    let wall = Bus::builder(pool.clone(), "wall", bus_config(), limits())
        .subscribe("grants", "shop.order.*", fail)
        .schedule("tidy", "wall.tidy", bus::Every::secs(60))
        .build()
        .await
        .unwrap();
    let correlation = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    shop.publisher()
        .publish(
            &mut tx,
            Message::new("shop.order.paid", json!({ "order": 1 })).correlation(correlation),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    shop.drain().await.unwrap();
    wall.drain().await.unwrap();
    let dead: i64 = sqlx::query_scalar("SELECT id FROM bus.deliveries WHERE status = 'dead'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let state = AppState {
        config: Arc::new(Config::defaults().unwrap()),
        db: pool.clone(),
    };
    World {
        app: router(state),
        pool,
        correlation,
        dead,
    }
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned())),
    )
}

fn get(path: &str, permissions: Option<&str>) -> Request<Body> {
    let mut req = Request::builder().uri(path);
    if let Some(p) = permissions {
        req = req
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-permissions", p);
    }
    req.body(Body::empty()).unwrap()
}

fn post(path: &str, permissions: &str, body: Value, csrf: bool) -> Request<Body> {
    let mut req = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("x-auth-user-id", Uuid::now_v7().to_string())
        .header("x-auth-permissions", permissions);
    if csrf {
        req = req.header("x-baldosa-client", "test");
    }
    req.body(Body::from(body.to_string())).unwrap()
}

#[sqlx::test(migrations = false)]
async fn health_and_the_section(pool: PgPool) {
    let w = world(pool).await;
    assert_eq!(send(&w.app, get("/healthz", None)).await.0, StatusCode::OK);
    assert_eq!(
        send(&w.app, get("/v1/admin", None)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&w.app, get("/v1/admin", Some("store.admin.*")))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, section) = send(&w.app, get("/v1/admin", Some("bus.admin.view"))).await;
    assert_eq!(status, StatusCode::OK, "{section}");
    assert_eq!(section["app"], "bus");
    let routes: Vec<&str> = section["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["route"].as_str().unwrap())
        .collect();
    assert!(routes.contains(&"/admin/messages"), "{section}");
}

#[sqlx::test(migrations = false)]
async fn the_screens_need_their_permission_and_filter_by_app(pool: PgPool) {
    let w = world(pool).await;
    assert_eq!(
        send(&w.app, get("/v1/ui/screens/admin", None)).await.0,
        StatusCode::UNAUTHORIZED
    );
    // An app's own admin permissions open nothing here.
    assert_eq!(
        send(&w.app, get("/v1/ui/screens/admin", Some("store.admin.*")))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let view = Some("bus.admin.view");
    let (status, overview) = send(&w.app, get("/v1/ui/screens/admin", view)).await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    let all = overview.to_string();
    assert!(
        all.contains("shop.fulfil") && all.contains("wall.grants"),
        "{all}"
    );
    assert!(all.contains("1 dead"), "{all}");

    // One app: its subscriptions only.
    let (status, wall) = send(&w.app, get("/v1/ui/screens/admin?app=shop", view)).await;
    assert_eq!(status, StatusCode::OK);
    let wall = wall.to_string();
    assert!(
        wall.contains("shop.fulfil") && !wall.contains("wall.grants"),
        "{wall}"
    );

    for path in [
        "/admin/messages?app=shop",
        "/admin/messages?app=wall",
        "/admin/deliveries?app=wall&status=dead",
        "/admin/schedules",
        "/admin/schedules?app=wall",
        "/admin/schedules/wall.tidy",
        "/admin/log",
        &format!("/admin/timeline/{}", w.correlation),
        &format!("/admin/deliveries/{}", w.dead),
    ] {
        let (status, screen) = send(&w.app, get(&format!("/v1/ui/screens{path}"), view)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {screen}");
    }
    // A message is its publisher's; a delivery its consumer's.
    let (_, shop_messages) =
        send(&w.app, get("/v1/ui/screens/admin/messages?app=shop", view)).await;
    assert!(shop_messages.to_string().contains("shop.order.paid"));
    let (_, wall_messages) =
        send(&w.app, get("/v1/ui/screens/admin/messages?app=wall", view)).await;
    assert!(!wall_messages.to_string().contains("shop.order.paid"));
    let (_, timeline) = send(
        &w.app,
        get(
            &format!("/v1/ui/screens/admin/timeline/{}", w.correlation),
            view,
        ),
    )
    .await;
    let story = timeline.to_string();
    assert!(
        story.contains("shop.fulfil") && story.contains("wall.grants"),
        "{story}"
    );

    for path in [
        "/admin?app=Not%20an%20app",
        "/admin/messages?status=nope",
        "/admin/nothing",
        "/admin/schedules/nobody.nothing",
        "/elsewhere",
    ] {
        let (status, _) = send(&w.app, get(&format!("/v1/ui/screens{path}"), view)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[sqlx::test(migrations = false)]
async fn actions_need_their_permission_and_the_csrf_header(pool: PgPool) {
    let w = world(pool).await;
    let replay = "/v1/ui/actions/admin.bus.replay";
    let body = json!({ "delivery_id": w.dead.to_string() });
    let (status, _) = send(&w.app, post(replay, "bus.admin.*", body.clone(), false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, r) = send(&w.app, post(replay, "bus.admin.view", body.clone(), true)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r["code"], "forbidden", "{r}");
    let (status, _) = send(
        &w.app,
        post("/v1/ui/actions/admin.other", "bus.admin.*", json!({}), true),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, r) = send(&w.app, post(replay, "bus.admin.bus.replay", body, true)).await;
    assert_eq!(status, StatusCode::OK, "{r}");
    let delivery_status: String =
        sqlx::query_scalar("SELECT status FROM bus.deliveries WHERE id = $1")
            .bind(w.dead)
            .fetch_one(&w.pool)
            .await
            .unwrap();
    assert_eq!(delivery_status, "pending");

    // Filtering by app navigates with it.
    let (status, r) = send(
        &w.app,
        post(
            "/v1/ui/actions/admin.bus.deliveries.filter",
            "bus.admin.*",
            json!({ "app": "wall", "status": "any" }),
            true,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(r.to_string().contains("/admin/deliveries?app=wall"), "{r}");
}
