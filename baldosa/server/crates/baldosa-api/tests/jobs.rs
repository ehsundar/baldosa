//! Background work on the bus (`baldosa_api::jobs`, `docs/21-bus.md`): the sweepers are schedules
//! whose handlers run on the bus, and the bus's admin screens are mounted under `/admin/bus`.
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use baldosa_api::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
    jobs,
};
use common::*;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

fn config() -> Config {
    Config::defaults().unwrap()
}

async fn schedules(pool: &PgPool) -> Vec<(String, String, Option<i64>)> {
    bus::inspect::schedules(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.topic, s.every_secs))
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_sweepers_are_bus_schedules(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let c = config();
    let bus = jobs::build(pool.clone(), &c).await.unwrap();
    assert_eq!(
        schedules(&pool).await,
        [
            (
                "idempotency-sweep".to_owned(),
                jobs::IDEMPOTENCY_SWEEP.to_owned(),
                Some(c.limits.api.idempotency_sweep_secs as i64)
            ),
            (
                "rentals-sweep".to_owned(),
                jobs::RENTALS_SWEEP.to_owned(),
                Some(c.sweeper.interval_secs as i64)
            ),
            (
                "tile-images-sweep".to_owned(),
                baldosa_api::ads::SWEEP.to_owned(),
                Some(c.cms.render_sweep_secs as i64)
            ),
            (
                "wallet-reconcile".to_owned(),
                baldosa_api::wallet::RECONCILE.to_owned(),
                Some(c.limits.store.reconcile_secs as i64)
            ),
        ]
    );

    // An ended rental: the next rentals.sweep moves it to grace.
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    placed_listing(&pool, ana, "Bakery", &[image], (3, 1)).await;
    age_rentals(&pool, 31).await;
    sqlx::query("UPDATE bus.schedules SET next_run_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(bus.beat_once(false).await.unwrap());
    assert!(bus.drain().await.unwrap() >= 2);
    let status = sqlx::query_scalar!("SELECT status FROM rentals")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "grace");
    let done = bus::inspect::deliveries(
        &pool,
        &bus::inspect::DeliveryFilter {
            subscription: Some("rentals-sweep".into()),
            ..Default::default()
        },
        10,
    )
    .await
    .unwrap();
    assert_eq!(done[0].status, "done");
    assert_eq!(done[0].result.as_ref().unwrap()["ended"], json!(1));

    // Disabling the sweeper removes its schedule.
    let mut off = config();
    off.sweeper.enabled = false;
    jobs::build(pool.clone(), &off).await.unwrap();
    let names: Vec<_> = schedules(&pool).await.into_iter().map(|s| s.0).collect();
    assert_eq!(
        names,
        ["idempotency-sweep", "tile-images-sweep", "wallet-reconcile"]
    );
}

async fn get(app: &axum::Router, route: &str, perms: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::get(format!("/v1/ui/screens{route}"))
                .header("x-auth-user-id", uid("mod@example.com").to_string())
                .header("x-auth-email", "mod@example.com")
                .header("x-auth-permissions", perms)
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_bus_admin_screens_are_mounted_for_admins(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    jobs::build(pool.clone(), &config()).await.unwrap();
    let app = router(AppState::new(pool.clone(), config()).unwrap()).unwrap();
    for route in [
        "/admin/bus",
        "/admin/bus/messages?topic=rentals.%2A",
        "/admin/bus/deliveries?status=dead",
        "/admin/bus/schedules",
        "/admin/bus/schedules/rentals-sweep",
        "/admin/bus/log",
    ] {
        let (status, body) = get(&app, route, "baldosa.admin.*").await;
        assert_eq!(status, StatusCode::OK, "{route}: {body}");
    }
    assert_eq!(
        get(&app, "/admin/bus/messages?status=nope", "baldosa.admin.*")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/admin/bus/deliveries/999", "baldosa.admin.*")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/admin/bus", MEMBER_PERMISSIONS).await.0,
        StatusCode::FORBIDDEN
    );
}
