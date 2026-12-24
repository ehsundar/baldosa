//! Notifications for devices (mosaic/docs/notifications.md), against a real Postgres: the bus on one side, the
//! device's requests on the other.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::StatusCode;
use bus::{Bus, Message};
use common::{Mosaic, World, mosaic};
use mosaic::{
    MIGRATOR, jobs,
    notifications::{self, Audience, Notification, Sound},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// The launcher and one app that people install.
async fn world(db: PgPool) -> (World, Bus) {
    let w = World::new(db).await;
    for (id, system) in [("home", true), ("timer", false)] {
        for statement in [
            "INSERT INTO apps (id, system) VALUES ($1, $2)",
            "INSERT INTO app_versions (app_id, version, kind, name, summary, api, permissions, package, icon, source)
             SELECT id, 1, 'json', id, '', 1, '{}', '{}', '', '' FROM apps WHERE id = $1 AND system = $2",
            "UPDATE apps SET version = 1, published_at = now() WHERE id = $1 AND system = $2",
        ] {
            sqlx::query(statement)
                .bind(id)
                .bind(system)
                .execute(&w.db)
                .await
                .unwrap();
        }
    }
    let bus = jobs::build(&w.state).await.unwrap();
    (w, bus)
}

fn titled(title: &str) -> Notification {
    Notification {
        app: "home".into(),
        route: "/".into(),
        title: title.into(),
        text: String::new(),
        sound: Sound::Notice,
    }
}

/// What messaging publishes for a person.
async fn message(w: &World, dispatch: Uuid, user: Uuid, notification: Value) {
    let messaging = bus::Publisher::new("messaging", w.state.config.limits.bus.clone());
    let payload = json!({ "dispatch_id": dispatch, "user_id": user, "notification": notification });
    let mut tx = w.db.begin().await.unwrap();
    let published = messaging
        .publish(&mut tx, Message::new("messaging.device.notify", payload))
        .await
        .unwrap();
    assert_eq!(published.deliveries, 1);
    tx.commit().await.unwrap();
}

/// Status, result and error of the newest delivery of a subscription.
async fn delivery(w: &World, subscription: &str) -> (String, Option<Value>, Option<String>) {
    sqlx::query_as(
        "SELECT status, result, last_error FROM bus.deliveries WHERE subscription = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(subscription)
    .fetch_one(&w.db)
    .await
    .unwrap()
}

async fn poll(w: &World, d: &Mosaic, report: Value) -> Vec<Value> {
    let (status, body) = w
        .device(d, "POST", "/v1/device/notifications", report)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        (&body["poll_secs"], &body["battery_poll_secs"]),
        (&json!(30), &json!(120))
    );
    body["notifications"].as_array().unwrap().clone()
}

async fn titles(w: &World, d: &Mosaic) -> Vec<String> {
    let waiting = poll(w, d, json!({})).await;
    let title = |n: &Value| n["title"].as_str().unwrap().to_owned();
    waiting.iter().map(title).collect()
}

async fn device_id(w: &World, d: &Mosaic) -> Uuid {
    sqlx::query_scalar("SELECT id FROM devices WHERE hardware_id = $1")
        .bind(d.hardware_id)
        .fetch_one(&w.db)
        .await
        .unwrap()
}

async fn ask(w: &World, bus: &Bus, title: &str, to: Audience) {
    notifications::request(&w.state, &titled(title), &to, None)
        .await
        .unwrap();
    bus.drain().await.unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_message_is_repeated_until_shown_and_its_opening_is_told_once(db: PgPool) {
    let (w, bus) = world(db).await;
    let (ana, d, other) = (
        Uuid::now_v7(),
        mosaic("c49e7e1d9d98", 'a'),
        mosaic("c49e7e1d9d99", 'b'),
    );
    w.pair(ana, &d).await;
    w.code(&other).await;
    let dispatch = Uuid::now_v7();
    let sent = json!({
        "app": "timer", "route": "/start/5", "title": "Tea?", "text": "Five minutes.", "sound": "up"
    });
    message(&w, dispatch, ana, sent.clone()).await;
    bus.drain().await.unwrap();
    assert_eq!(delivery(&w, "mosaic.notifications").await.1, Some(json!(1)));

    let waiting = poll(&w, &d, json!({})).await;
    let id = waiting[0]["id"].clone();
    let mut expected = sent;
    expected["id"] = id.clone();
    assert_eq!(waiting, [expected]);
    assert_eq!(id.as_str().unwrap().as_bytes()[14], b'7', "a UUID v7: {id}");
    // Until the device says it was shown. Another device cannot say so.
    assert!(
        poll(&w, &other, json!({ "shown": [id], "opened": [id] }))
            .await
            .is_empty()
    );
    assert_eq!(poll(&w, &d, json!({})).await, waiting);
    let shown = json!({ "shown": [id, Uuid::now_v7()] });
    assert!(poll(&w, &d, shown.clone()).await.is_empty());

    let at = async || -> (Option<OffsetDateTime>, Option<OffsetDateTime>) {
        sqlx::query_as("SELECT shown_at, opened_at FROM notifications")
            .fetch_one(&w.db)
            .await
            .unwrap()
    };
    let first = at().await;
    assert!(first.0.is_some() && first.1.is_none());
    poll(&w, &d, shown).await;
    assert_eq!(at().await, first, "only the first time counts");

    // Opened later, and reported twice
    for _ in 0..2 {
        poll(&w, &d, json!({ "opened": [id] })).await;
    }
    let last = at().await;
    assert!(last.0 == first.0 && last.1.is_some());
    let events: Vec<(String, Value)> = sqlx::query_as(
        "SELECT key, payload FROM bus.messages WHERE topic = 'mosaic.notification.opened'",
    )
    .fetch_all(&w.db)
    .await
    .unwrap();
    let device = device_id(&w, &d).await;
    let payload = json!({
        "notification_id": id, "device_id": device, "user_id": ana, "app_id": "timer", "request_id": dispatch
    });
    assert_eq!(events, [(device.to_string(), payload)]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn opened_implies_shown(db: PgPool) {
    let (w, bus) = world(db).await;
    let d = mosaic("c49e7e1d9d98", 'a');
    w.code(&d).await;
    ask(&w, &bus, "Hello", Audience::Everyone(true)).await;
    let id = poll(&w, &d, json!({})).await[0]["id"].clone();
    assert!(poll(&w, &d, json!({ "opened": [id] })).await.is_empty());
    // Nobody owns the device, so nobody opened it
    let user: Value = sqlx::query_scalar(
        "SELECT payload->'user_id' FROM bus.messages WHERE topic = 'mosaic.notification.opened'",
    )
    .fetch_one(&w.db)
    .await
    .unwrap();
    assert_eq!(user, Value::Null);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_oldest_come_first_a_few_at_a_time_and_not_after_they_expire(db: PgPool) {
    let (w, bus) = world(db).await;
    let d = mosaic("c49e7e1d9d98", 'a');
    w.code(&d).await;
    for n in 1..=7 {
        ask(&w, &bus, &n.to_string(), Audience::Everyone(true)).await;
    }
    let waiting = poll(&w, &d, json!({})).await;
    let shown: Vec<_> = waiting.iter().map(|n| n["id"].clone()).collect();
    assert_eq!(titles(&w, &d).await, ["1", "2", "3", "4", "5"]);
    poll(&w, &d, json!({ "shown": shown })).await;
    assert_eq!(titles(&w, &d).await, ["6", "7"]);

    let lives: bool = sqlx::query_scalar(
        "SELECT bool_and(expires_at = created_at + interval '3 days') FROM notifications",
    )
    .fetch_one(&w.db)
    .await
    .unwrap();
    assert!(lives);
    sqlx::query("UPDATE notifications SET expires_at = now() WHERE title = '6'")
        .execute(&w.db)
        .await
        .unwrap();
    assert_eq!(titles(&w, &d).await, ["7"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_persons_messages_do_not_pass_to_the_next_owner(db: PgPool) {
    let (w, bus) = world(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    let private =
        json!({ "app": "home", "route": "/", "title": "For Ana", "text": "", "sound": "notice" });
    message(&w, Uuid::now_v7(), ana, private.clone()).await;
    ask(
        &w,
        &bus,
        "For the device",
        Audience::Devices(vec![device_id(&w, &d).await]),
    )
    .await;
    assert_eq!(titles(&w, &d).await, ["For Ana", "For the device"]);

    let release = async || {
        w.device(&d, "DELETE", "/v1/device/pairing", json!({}))
            .await
    };
    release().await;
    assert_eq!(titles(&w, &d).await, ["For the device"]);
    w.pair(ben, &d).await;
    assert_eq!(titles(&w, &d).await, ["For the device"]);

    // Ana has no device now: nothing to do, which is no error
    message(&w, Uuid::now_v7(), ana, private).await;
    bus.drain().await.unwrap();
    let (status, result, _) = delivery(&w, "mosaic.notifications").await;
    assert_eq!((status.as_str(), result), ("done", Some(json!(0))));

    // It still waits if she gets the device back
    release().await;
    w.pair(ana, &d).await;
    assert_eq!(titles(&w, &d).await, ["For Ana", "For the device"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_message_that_comes_twice_is_one_notification(db: PgPool) {
    let (w, bus) = world(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    let dispatch = Uuid::now_v7();
    let n = json!({ "app": "home", "route": "/", "title": "Once" });
    for _ in 0..2 {
        message(&w, dispatch, ana, n.clone()).await;
    }
    ask(&w, &bus, "Twice", Audience::Everyone(true)).await;
    // The same delivery again, as an admin replays it
    sqlx::query(
        "UPDATE bus.deliveries SET status = 'pending', next_attempt_at = now(), finished_at = NULL
          WHERE subscription = 'mosaic.notifications-fan-out'",
    )
    .execute(&w.db)
    .await
    .unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    let (status, result, _) = delivery(&w, "mosaic.notifications-fan-out").await;
    assert_eq!((status.as_str(), result), ("done", Some(json!(0))));
    assert_eq!(titles(&w, &d).await, ["Once", "Twice"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_audience_reaches_its_devices(db: PgPool) {
    let (w, bus) = world(db).await;
    let (ana, ben) = (Uuid::now_v7(), Uuid::now_v7());
    let (a, b, c) = (
        mosaic("c49e7e1d9d98", 'a'),
        mosaic("c49e7e1d9d99", 'b'),
        mosaic("c49e7e1d9d9a", 'c'),
    );
    w.pair(ana, &a).await;
    w.pair(ben, &b).await;
    let code = w.code(&c).await;
    sqlx::query("INSERT INTO installs (device_id, app_id, user_id) VALUES ($1, 'timer', $2)")
        .bind(device_id(&w, &b).await)
        .bind(ben)
        .execute(&w.db)
        .await
        .unwrap();

    // Codes are forgiving, and an unknown one stops everything
    let codes = [code.to_lowercase().replace('-', "")];
    let devices = notifications::devices_with_codes(&w.db, &codes)
        .await
        .unwrap();
    assert_eq!(devices, [device_id(&w, &c).await]);
    let unknown = [code, "AAAA-AAAA".to_owned()];
    assert!(
        notifications::devices_with_codes(&w.db, &unknown)
            .await
            .is_err()
    );

    ask(&w, &bus, "devices", Audience::Devices(devices)).await;
    ask(&w, &bus, "users", Audience::Users(vec![ana, ben])).await;
    ask(&w, &bus, "app", Audience::App("timer".into())).await;
    ask(&w, &bus, "system app", Audience::App("home".into())).await;
    ask(&w, &bus, "everyone", Audience::Everyone(true)).await;
    ask(&w, &bus, "nobody", Audience::Everyone(false)).await;
    assert_eq!(titles(&w, &a).await, ["users", "system app", "everyone"]);
    assert_eq!(
        titles(&w, &b).await,
        ["users", "app", "system app", "everyone"]
    );
    assert_eq!(titles(&w, &c).await, ["devices", "system app", "everyone"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn what_breaks_the_rules_is_dead_at_once_and_says_why(db: PgPool) {
    let (w, bus) = world(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    for (field, value, reason) in [
        ("title", json!(""), "the title has 1 to 60"),
        ("title", json!("a".repeat(61)), "not 61"),
        ("text", json!("a".repeat(181)), "at most 180"),
        ("route", json!("start"), "does not begin with `/`"),
        ("app", json!("glass"), "no app \"glass\" published"),
        ("sound", json!("gong"), "unknown variant `gong`"),
    ] {
        let mut n = json!({ "app": "home", "route": "/", "title": "Hello" });
        n[field] = value;
        message(&w, Uuid::now_v7(), ana, n).await;
        bus.drain().await.unwrap();
        let (status, _, error) = delivery(&w, "mosaic.notifications").await;
        let error = error.unwrap();
        assert!(
            status == "dead" && error.contains(reason),
            "{status}: {error}"
        );
    }

    // mosaic's own are refused before they are published, also for an app out of the store
    sqlx::query("UPDATE apps SET version = NULL, published_at = NULL WHERE id = 'timer'")
        .execute(&w.db)
        .await
        .unwrap();
    let mut about_timer = titled("Hello");
    about_timer.app = "timer".into();
    for (n, to) in [
        (about_timer, Audience::Everyone(true)),
        (titled("Hello"), Audience::App("timer".into())),
        (titled(""), Audience::Everyone(true)),
    ] {
        let refused = notifications::request(&w.state, &n, &to, None).await;
        assert!(refused.is_err(), "{n:?}");
    }
    assert!(titles(&w, &d).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_scheduled_one_waits_on_the_bus(db: PgPool) {
    let (w, bus) = world(db).await;
    let d = mosaic("c49e7e1d9d98", 'a');
    let at = (OffsetDateTime::now_utc() + Duration::hours(2))
        .replace_nanosecond(0)
        .unwrap();
    let everyone = Audience::Everyone(true);
    let id = notifications::request(&w.state, &titled("Later"), &everyone, Some(at))
        .await
        .unwrap();
    let available: OffsetDateTime =
        sqlx::query_scalar("SELECT available_at FROM bus.messages WHERE id = $1")
            .bind(id)
            .fetch_one(&w.db)
            .await
            .unwrap();
    assert_eq!(available, at);
    assert_eq!(bus.drain().await.unwrap(), 0);

    // A device that is new by then gets it as well
    w.code(&d).await;
    assert!(titles(&w, &d).await.is_empty());
    sqlx::query("UPDATE bus.deliveries SET next_attempt_at = now() WHERE message_id = $1")
        .bind(id)
        .execute(&w.db)
        .await
        .unwrap();
    bus.drain().await.unwrap();
    assert_eq!(titles(&w, &d).await, ["Later"]);
    let request: Uuid = sqlx::query_scalar("SELECT request_id FROM notifications")
        .fetch_one(&w.db)
        .await
        .unwrap();
    assert_eq!(request, id);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_history_ends_after_thirty_days(db: PgPool) {
    let (w, bus) = world(db).await;
    let d = mosaic("c49e7e1d9d98", 'a');
    w.code(&d).await;
    for (title, days) in [("old", 31), ("recent", 29)] {
        ask(&w, &bus, title, Audience::Everyone(true)).await;
        sqlx::query(
            "UPDATE notifications SET created_at = now() - make_interval(days => $2) WHERE title = $1",
        )
        .bind(title)
        .bind(days)
        .execute(&w.db)
        .await
        .unwrap();
    }
    // The schedule is due
    sqlx::query(
        "UPDATE bus.schedules SET next_run_at = now() WHERE name = 'mosaic.notifications-prune'",
    )
    .execute(&w.db)
    .await
    .unwrap();
    bus.beat_once().await.unwrap();
    bus.drain().await.unwrap();
    let (status, result, _) = delivery(&w, "mosaic.notifications-prune").await;
    assert_eq!((status.as_str(), result), ("done", Some(json!(1))));
    let left: Vec<String> = sqlx::query_scalar("SELECT title FROM notifications")
        .fetch_all(&w.db)
        .await
        .unwrap();
    assert_eq!(left, ["recent"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_request_needs_a_device_and_has_limits(db: PgPool) {
    let (w, _bus) = world(db).await;
    let d = mosaic("c49e7e1d9d98", 'a');
    let path = "/v1/device/notifications";
    let (status, body) = w.device(&d, "POST", path, json!({})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::UNAUTHORIZED, &json!("unknown_device"))
    );
    w.code(&d).await;
    for (n, expected) in [(32, StatusCode::OK), (33, StatusCode::BAD_REQUEST)] {
        let ids: Vec<_> = (0..n).map(|_| Uuid::now_v7()).collect();
        for list in ["shown", "opened"] {
            let (status, body) = w.device(&d, "POST", path, json!({ list: ids })).await;
            assert_eq!(status, expected, "{body}");
        }
    }
}
