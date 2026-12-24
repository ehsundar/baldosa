//! The store, installs and the bucket (mosaic/docs/apps.md), against a real Postgres and MinIO.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::{Mosaic, World, mosaic};
use media::storage::ObjectStore;
use mosaic::{
    MIGRATOR,
    apps::{self, Published},
    jobs,
    package::{self, Checked},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// The timer, as another version or with another name.
fn timer(world: &World, version: i32, name: &str) -> Checked {
    let app = mosaic::builtin::ALL
        .iter()
        .find(|a| a.json.contains("\"id\": \"timer\""))
        .unwrap();
    let mut json: Value = serde_json::from_str(app.json).unwrap();
    json["version"] = json!(version);
    json["name"] = json!(name);
    package::check(
        &json.to_string(),
        app.icon,
        false,
        &world.state.config.limits.apps,
    )
    .unwrap()
}

/// Topics mosaic has published, in order, without those of `skip`.
async fn events(db: &PgPool, topic: &str) -> Vec<Value> {
    sqlx::query_scalar("SELECT payload FROM bus.messages WHERE topic = $1 ORDER BY id")
        .bind(topic)
        .fetch_all(db)
        .await
        .unwrap()
}

/// A request of the store on the device: its own header, and what the gateway adds for the person.
async fn store(
    w: &World,
    d: &Mosaic,
    user: Uuid,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    w.send(
        Request::builder()
            .method(method)
            .uri(format!("/v1/device/ui{path}"))
            .header("x-mosaic-device", format!("{}:{}", d.hardware_id, d.secret))
            .header("x-mosaic-api", "1")
            .header("x-auth-user-id", user.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", "mosaic.store.*")
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "mosaic/1.0.0")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn sync(w: &World, d: &Mosaic, body: Value) -> Value {
    let (status, answer) = w.device(d, "POST", "/v1/device/apps", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["apps"].clone()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_app_goes_from_the_store_to_the_device_and_away(db: PgPool) {
    let w = World::new(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    apps::publish_builtin(&w.state).await.unwrap();

    // The store needs an owner.
    w.code(&d).await;
    let (status, body) = store(&w, &d, ana, "GET", "/screens/", json!({})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("not_paired"))
    );
    let route = w.pair(ana, &d).await;

    // It offers what can be installed, not the system's own apps.
    let (status, home) = store(&w, &d, ana, "GET", "/screens/", json!({})).await;
    let home = home.to_string();
    assert_eq!(status, StatusCode::OK);
    assert!(
        home.contains("Timer") && !home.contains("Settings") && !home.contains("Installed"),
        "{home}"
    );
    let (status, _) = store(&w, &d, ana, "GET", "/screens/apps/settings", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, page) = store(&w, &d, ana, "GET", "/screens/apps/timer", json!({})).await;
    assert!(page.to_string().contains("store.install"), "{page}");

    // Getting it twice is getting it once, and the device is told to fetch it.
    for _ in 0..2 {
        let (_, r) = store(
            &w,
            &d,
            ana,
            "POST",
            "/actions/store.install",
            json!({ "app": "timer" }),
        )
        .await;
        assert_eq!(r["status"], "ok", "{r}");
        assert_eq!(r["then"]["action_id"], "system.apps.install");
        assert_eq!(r["then"]["params"]["id"], "timer");
    }
    let installed = events(&w.db, "mosaic.app.installed").await;
    assert_eq!(installed.len(), 1);
    assert_eq!(
        (&installed[0]["app_id"], &installed[0]["user_id"]),
        (&json!("timer"), &json!(ana))
    );

    // The device follows the list and reports what it runs.
    assert_eq!(
        sync(&w, &d, json!({ "installed": {} })).await,
        json!(["timer"])
    );
    for _ in 0..2 {
        assert_eq!(
            sync(&w, &d, json!({ "installed": { "timer": 1 } })).await,
            json!(["timer"])
        );
    }
    let updated = events(&w.db, "mosaic.app.updated").await;
    assert_eq!(updated.len(), 1);
    assert_eq!(
        (&updated[0]["from"], &updated[0]["to"]),
        (&Value::Null, &json!(1))
    );
    let (_, page) = store(&w, &d, ana, "GET", "/screens/apps/timer", json!({})).await;
    assert!(page.to_string().contains("system.apps.open"), "{page}");
    assert!(w.screen(ana, &route).await.1.contains("Version 1"));

    // Deleted on the device while it was offline: the server hears of it later.
    assert_eq!(
        sync(
            &w,
            &d,
            json!({ "installed": {}, "removed": ["timer", "never_there"] })
        )
        .await,
        json!([])
    );
    let gone = events(&w.db, "mosaic.app.uninstalled").await;
    assert_eq!((gone.len(), &gone[0]["reason"]), (1, &json!("removed")));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_do_not_pass_to_the_next_owner(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    apps::publish_builtin(&w.state).await.unwrap();
    w.pair(ana, &d).await;
    store(
        &w,
        &d,
        ana,
        "POST",
        "/actions/store.install",
        json!({ "app": "timer" }),
    )
    .await;

    // Ben is signed in, but this is not his device.
    let (status, _) = store(
        &w,
        &d,
        ben,
        "POST",
        "/actions/store.install",
        json!({ "app": "counter" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Let go and taken back: still there. Unpaired, the device keeps what it has and is told nothing.
    w.device(&d, "DELETE", "/v1/device/pairing", json!({}))
        .await;
    let (status, _) = w
        .device(&d, "POST", "/v1/device/apps", json!({ "installed": {} }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.pair(ana, &d).await;
    assert_eq!(
        sync(&w, &d, json!({ "installed": {} })).await,
        json!(["timer"])
    );

    w.device(&d, "DELETE", "/v1/device/pairing", json!({}))
        .await;
    w.pair(ben, &d).await;
    assert_eq!(
        sync(&w, &d, json!({ "installed": { "timer": 1 } })).await,
        json!([])
    );

    assert_eq!(events(&w.db, "mosaic.device.registered").await.len(), 1);
    assert_eq!(events(&w.db, "mosaic.device.paired").await.len(), 3);
    let released = events(&w.db, "mosaic.device.released").await;
    assert_eq!((released.len(), &released[0]["user_id"]), (2, &json!(ana)));
    let gone = events(&w.db, "mosaic.app.uninstalled").await;
    assert_eq!((gone.len(), &gone[0]["reason"]), (1, &json!("new_owner")));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_bucket_follows_the_store(db: PgPool) {
    let w = World::new(db).await;
    let mut config = (*w.state.config).clone();
    config.environment = mosaic::config::Environment::Production;
    config.storage.s3.access_key_id = "a-real-key".into(); // only to be "on"; the client is made already
    let production = mosaic::app::AppState {
        config: config.into(),
        ..w.state.clone()
    };
    let bus = jobs::build(&w.state).await.unwrap();
    let key = w.state.config.package_key("timer", "app.json");
    let stored = async || {
        w.state
            .bucket
            .get(&key)
            .await
            .unwrap()
            .map(|b| serde_json::from_slice::<Value>(&b).unwrap())
    };

    assert_eq!(
        apps::publish(&production, &timer(&w, 1, "Timer"), false)
            .await
            .unwrap(),
        Published::Yes
    );
    bus.drain().await.unwrap();
    assert_eq!(stored().await.unwrap()["name"], "Timer");
    let icon = w.state.config.package_key("timer", "icon.png");
    assert!(
        w.state
            .bucket
            .get(&icon)
            .await
            .unwrap()
            .unwrap()
            .starts_with(b"\x89PNG")
    );

    // The same again does nothing; other contents need another version.
    let again = apps::publish(&production, &timer(&w, 1, "Timer"), false)
        .await
        .unwrap();
    assert_eq!(again, Published::Unchanged);
    let changed = apps::publish(&production, &timer(&w, 1, "Clock"), false)
        .await
        .unwrap();
    assert_eq!(changed, Published::Refused { current: 1 });
    assert_eq!(events(&w.db, "mosaic.app.published").await.len(), 1);

    apps::publish(&production, &timer(&w, 2, "Clock"), false)
        .await
        .unwrap();
    bus.drain().await.unwrap();
    assert_eq!(stored().await.unwrap()["version"], 2);

    // Withdrawn: out of the bucket, and off the devices at their next request.
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    store(
        &w,
        &d,
        ana,
        "POST",
        "/actions/store.install",
        json!({ "app": "timer" }),
    )
    .await;
    assert!(apps::withdraw(&production, "timer").await.unwrap());
    assert!(!apps::withdraw(&production, "timer").await.unwrap());
    bus.drain().await.unwrap();
    assert_eq!(stored().await, None);
    assert_eq!(
        sync(&w, &d, json!({ "installed": { "timer": 2 } })).await,
        json!([])
    );

    w.state
        .bucket
        .delete_prefix(&w.state.config.storage.key_prefix)
        .await
        .unwrap();
}
