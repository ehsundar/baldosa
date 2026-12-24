//! When devices are up (mosaic/docs/boot.md), against a real Postgres.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::StatusCode;
use common::{World, mosaic};
use mosaic::{MIGRATOR, activity};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_start_lasts_as_long_as_the_device_asks(db: PgPool) {
    let w = World::new(db).await;
    let d = mosaic("aabbccddeeff", 'a');
    let start = json!({ "model": "box", "firmware": "21", "api": 3, "reason": "power_on" });
    let (status, _) = w
        .device(&d, "POST", "/v1/device/starts", start.clone())
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "it has to register first");
    w.code(&d).await;
    let (status, _) = w.device(&d, "POST", "/v1/device/starts", start).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let recent = activity::recent(&w.db, 300, 10).await.unwrap();
    assert_eq!((recent.len(), recent[0].online), (1, true));
    assert_eq!(recent[0].firmware, "21");
    assert_eq!(recent[0].reason.as_deref(), Some("power_on"));

    // Two older starts, and a device that was silent for ten minutes
    for sql in [
        "INSERT INTO device_starts (id, device_id, model, firmware, api, reason, started_at, seen_at)
         SELECT gen_random_uuid(), id, 'box', '20', 3, 'crash', now() - interval '1 day', now() - interval '1 day' FROM devices",
        "UPDATE devices SET last_seen_at = now() - interval '10 minutes'",
        "UPDATE device_starts SET started_at = started_at - interval '20 minutes', seen_at = seen_at - interval '10 minutes'",
    ] {
        sqlx::query(sql).execute(&w.db).await.unwrap();
    }
    assert!(!activity::recent(&w.db, 300, 10).await.unwrap()[0].online);
    let poll = || w.device(&d, "POST", "/v1/device/notifications", json!({}));
    assert_eq!(poll().await.0, StatusCode::OK);
    assert!(activity::recent(&w.db, 300, 10).await.unwrap()[0].online);
    let fresh = "SELECT count(*) FROM device_starts WHERE seen_at > now() - interval '1 minute'";
    let count: i64 = sqlx::query_scalar(fresh).fetch_one(&w.db).await.unwrap();
    assert_eq!(count, 1, "only the last start goes on");

    sqlx::query(
        "UPDATE device_starts SET seen_at = now() - interval '91 days' WHERE reason = 'crash'",
    )
    .execute(&w.db)
    .await
    .unwrap();
    let mut connection = w.db.acquire().await.unwrap();
    assert_eq!(activity::prune(&mut connection, 90).await.unwrap(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_start_says_only_what_it_may(db: PgPool) {
    let w = World::new(db).await;
    let d = mosaic("aabbccddeeff", 'a');
    w.code(&d).await;
    let send = |body| w.device(&d, "POST", "/v1/device/starts", body);
    let long = json!({ "model": "x".repeat(41), "firmware": "21", "api": 3, "reason": "crash" });
    assert_eq!(send(long).await.0, StatusCode::BAD_REQUEST);
    let undone = json!({ "model": "box", "firmware": "20", "api": 3, "reason": "crash", "failed_update": "21" });
    assert_eq!(send(undone).await.0, StatusCode::NO_CONTENT);
    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM bus.messages WHERE topic = 'mosaic.device.started'",
    )
    .fetch_one(&w.db)
    .await
    .unwrap();
    assert_eq!(payload["failed_update"], "21");
}
