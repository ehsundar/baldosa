//! The public API: health, the admin section and the admin screens' permissions, and the bus screens.
//! One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, internal_router, router},
    config::Config,
    jobs, migrate,
};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn state(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    let s = AppState::new(Config::defaults().unwrap(), pool.clone()).unwrap();
    jobs::build(
        pool.clone(),
        jobs::Services::new(s.config.clone(), s.templates.clone()).unwrap(),
    )
    .await
    .unwrap();
    s
}

async fn get(app: axum::Router, path: &str, permissions: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::builder().uri(path);
    if let Some(p) = permissions {
        req = req
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-permissions", p);
    }
    let res = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned())),
    )
}

#[sqlx::test(migrations = false)]
async fn health_on_both_listeners(pool: PgPool) {
    let s = state(&pool).await;
    assert_eq!(
        get(router(s.clone()), "/healthz", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(internal_router(s), "/healthz", None).await.0,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn the_admin_needs_its_permission(pool: PgPool) {
    let s = state(&pool).await;
    let (status, _) = get(router(s.clone()), "/v1/ui/screens/admin", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = get(
        router(s.clone()),
        "/v1/ui/screens/admin",
        Some("cms.admin.*"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, screen) = get(
        router(s.clone()),
        "/v1/ui/screens/admin",
        Some("messaging.admin.*"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{screen}");
    assert_eq!(screen["route"], "/admin");
    let (status, _) = get(router(s), "/v1/ui/screens/inbox", Some("messaging.admin.*")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn the_admin_section_and_the_bus_screens(pool: PgPool) {
    let s = state(&pool).await;
    let (status, section) = get(router(s.clone()), "/v1/admin", Some("messaging.admin.view")).await;
    assert_eq!(status, StatusCode::OK);
    let routes: Vec<&str> = section["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["route"].as_str().unwrap())
        .collect();
    assert!(routes.contains(&"/admin/bus"), "{section}");
    for path in [
        "/admin/bus",
        "/admin/bus/schedules",
        "/admin/bus/deliveries",
        "/admin/bus/log",
    ] {
        let (status, screen) = get(
            router(s.clone()),
            &format!("/v1/ui/screens{path}"),
            Some("messaging.admin.view"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {screen}");
    }
    let (status, screen) = get(
        router(s),
        "/v1/ui/screens/admin/bus/schedules/messaging.idempotency-sweep",
        Some("messaging.admin.view"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{screen}");
}
