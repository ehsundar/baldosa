//! HTTP integration tests: the real router against a fresh, migrated Postgres database per test.
#![allow(clippy::unwrap_used)]

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tiles::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
};
use tower::ServiceExt;

fn app(pool: PgPool) -> Router {
    router(AppState::new(pool, Config::defaults().unwrap()).unwrap()).unwrap()
}

async fn send(app: Router, req: Request<Body>) -> (StatusCode, header::HeaderMap, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, headers, body)
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn healthz_is_ok_with_a_database(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, _, body) = send(app(pool), get("/healthz")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, serde_json::json!({ "status": "ok" }));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn healthz_is_unavailable_when_the_database_is_gone(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let app = app(pool.clone());
    pool.close().await;
    let (status, _, body) = send(app, get("/healthz")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "unavailable");
    assert_eq!(body["error"]["message"], "Database unavailable.");
    assert_no_internals(&body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn readyz_is_unavailable_when_the_database_is_gone(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let app = app(pool.clone());
    pool.close().await;
    let (status, _, body) = send(app, get("/readyz")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["message"], "Database unavailable.");
    assert_no_internals(&body);
}

/// 5xx bodies must not carry driver errors, SQL or migration versions.
fn assert_no_internals(body: &Value) {
    let text = body.to_string().to_lowercase();
    for leak in [
        "sqlx",
        "pool",
        "postgres",
        "_sqlx_migrations",
        "relation",
        "version",
    ] {
        assert!(!text.contains(leak), "{leak:?} leaked in {body}");
    }
    let latest = tiles::db::latest_embedded_migration().to_string();
    assert!(
        !text.contains(&latest),
        "migration version leaked in {body}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn readyz_reports_the_applied_migration(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, _, body) = send(app(pool), get("/readyz")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ready");
    assert_eq!(body["migration"], tiles::db::latest_embedded_migration());
}

#[sqlx::test(migrations = false)]
async fn readyz_is_unavailable_before_migrations(pool: PgPool) {
    let (status, _, body) = send(app(pool), get("/readyz")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "unavailable");
    assert_eq!(body["error"]["message"], "Migrations pending.");
    assert_no_internals(&body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn config_publishes_client_limits_with_caching(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, headers, body) = send(app(pool), get("/v1/config")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=300");
    assert_eq!(body["bui_version"], bui::BUI_VERSION);
    assert_eq!(
        body["cdn_base_url"],
        "http://localhost:9000/baldosa-public/tiles"
    );
    assert_eq!(body["features"]["dev_auth"], false);
    assert_eq!(body["grid"]["chunk_size"], 32);
    assert_eq!(
        body["grid"]["lod_thresholds_px"],
        serde_json::json!([24, 96, 384])
    );
    assert_eq!(body["grid"]["zoom_out_floor_dp"], 4);
    assert_eq!(body["limits"]["images"]["per_listing"], 10);
    assert_eq!(body["limits"]["images"]["max_original_bytes"], 26_214_400);
    assert_eq!(body["limits"]["images"]["min_crop_px"], 256);
    assert_eq!(body["limits"]["text"]["title_max"], 80);
    assert_eq!(body["limits"]["rentals"]["max_days"], 365);
    assert_eq!(
        body["pricing"],
        serde_json::json!({ "coins_per_day": 1, "durations_days": [7, 30, 60], "grace_days": 3, "first_tile_days": 30 })
    );
    // Server-only caps stay private.
    assert!(body["limits"].get("coins").is_none());
    assert!(body["limits"]["images"].get("worker_concurrency").is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn openapi_is_served(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, _, body) = send(app(pool), get("/v1/openapi.json")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["openapi"].as_str().unwrap().starts_with("3."));
    assert!(body["paths"]["/v1/config"].is_object());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unknown_routes_use_the_error_shape(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, _, body) = send(app(pool), get("/v1/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");
    assert!(body["error"]["details"].is_object());
}

fn preflight(origin: &str) -> Request<Body> {
    Request::builder()
        .method(Method::OPTIONS)
        .uri("/v1/config")
        .header(header::ORIGIN, origin)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            "content-type,idempotency-key,baldosa-client",
        )
        .body(Body::empty())
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cors_allows_the_local_web_origin(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, headers, _) = send(app(pool), preflight("http://localhost:5173")).await;
    assert!(status.is_success());
    assert_eq!(
        headers[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_CREDENTIALS], "true");
    let allowed = headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap();
    assert!(allowed.contains("idempotency-key"));
    assert!(allowed.contains("baldosa-client"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cors_rejects_other_origins(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (_, headers, _) = send(app(pool), preflight("https://evil.example")).await;
    assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
}
