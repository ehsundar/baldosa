//! The bus against real Postgres (`sqlx::test`, one database per test; DATABASE_URL names a role that
//! may create databases, e.g. the dev `bus` database).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use bus::{
    Bus, Config, Ctx, Delivered, Every, HandlerError, HandlerResult, Limits, Message, Once,
    Outcome, Retry, inspect, ops,
};
use serde_json::json;
use sqlx::PgPool;
use tokio::sync::watch;

/// The app these tests publish and subscribe as: topics `shop.…`, subscriptions `shop.<name>`.
const APP: &str = "shop";

fn config() -> Config {
    Config {
        workers: 2,
        beat_ms: 100,
        lease_secs: 30,
        handler_timeout_secs: 2,
        batch_size: 100,
        retry_base_ms: 1,
        retry_max_ms: 10,
        max_attempts: 3,
    }
}

fn upkeep(pool: &PgPool) -> bus::Upkeep {
    bus::Upkeep::new(
        pool.clone(),
        bus::UpkeepConfig {
            beat_ms: 100,
            retention_days: 30,
            prune_every_secs: 60,
            batch_size: 100,
        },
    )
    .unwrap()
}

fn limits() -> Limits {
    Limits {
        payload_bytes: 1024,
        headers_bytes: 1024,
        name_bytes: 100,
        key_bytes: 100,
        error_bytes: 200,
    }
}

async fn setup(pool: &PgPool) {
    bus::migrate(pool).await.unwrap();
    sqlx::query("CREATE TABLE effects (id serial PRIMARY KEY, what text NOT NULL)")
        .execute(pool)
        .await
        .unwrap();
}

async fn publish(pool: &PgPool, msg: Message) -> bus::Published {
    let mut tx = pool.begin().await.unwrap();
    let p = bus::Publisher::new(APP, limits())
        .publish(&mut tx, msg)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    p
}

async fn status(pool: &PgPool, delivery: i64) -> (String, i32) {
    sqlx::query_as("SELECT status, attempts FROM bus.deliveries WHERE id = $1")
        .bind(delivery)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn deliveries_of(pool: &PgPool, message: uuid::Uuid) -> Vec<(i64, String, String)> {
    sqlx::query_as(
        "SELECT id, subscription, status FROM bus.deliveries WHERE message_id = $1 ORDER BY subscription",
    )
    .bind(message)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn effects(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT what FROM effects ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// Makes every waiting retry due now (instead of sleeping through the back-off).
async fn make_due(pool: &PgPool) {
    sqlx::query(
        "UPDATE bus.deliveries SET next_attempt_at = now() WHERE status IN ('pending', 'failed')",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn record(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    sqlx::query("INSERT INTO effects (what) VALUES ($1)")
        .bind(format!("{}:{}", msg.subscription, msg.topic))
        .execute(ctx.tx())
        .await?;
    Ok(Outcome::done_with(json!({ "seen": msg.topic })))
}

async fn noop(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    Ok(Outcome::done())
}

/// Writes, then fails: the write must not survive.
async fn write_then_fail(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    sqlx::query("INSERT INTO effects (what) VALUES ('should roll back')")
        .execute(ctx.tx())
        .await?;
    Err(HandlerError::retry("downstream unavailable"))
}

async fn fatal(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    Err(HandlerError::fatal("bad payload"))
}

async fn chain(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let order: u64 = msg.payload_as::<serde_json::Value>()?["order"]
        .as_u64()
        .unwrap_or_default();
    ctx.publish(Message::new("shop.grant.issued", json!({ "order": order })))
        .await?;
    Ok(Outcome::done())
}

async fn slow(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    tokio::time::sleep(Duration::from_secs(10)).await;
    Ok(Outcome::done())
}

async fn panics(_: &mut Ctx, _: &Delivered) -> HandlerResult {
    panic!("handler bug");
}

async fn skip_other_apps(_: &mut Ctx, msg: &Delivered) -> HandlerResult {
    Ok(Outcome::Skip(format!("{} is not ours", msg.topic)))
}

#[derive(Debug)]
struct Greeting(&'static str);

async fn uses_state(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let g = ctx.state::<Greeting>().map(|g| g.0).unwrap_or("none");
    sqlx::query("INSERT INTO effects (what) VALUES ($1)")
        .bind(g)
        .execute(ctx.tx())
        .await?;
    Ok(Outcome::done())
}

#[sqlx::test(migrations = false)]
async fn sql_and_rust_topic_matching_agree(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let patterns = [
        "grant.*",
        "order.#",
        "#",
        "*.paid",
        "order.paid",
        "*",
        "a.*.c",
    ];
    let topics = [
        "grant.issued",
        "grant",
        "order",
        "order.paid",
        "order.paid.late",
        "a.b.c",
        "x",
    ];
    for p in patterns {
        for t in topics {
            let sql: bool = sqlx::query_scalar("SELECT bus.topic_matches($1, $2)")
                .bind(p)
                .bind(t)
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(sql, bus::topic_matches(p, t), "{p} ~ {t}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn migrations_are_repeatable_and_kept_apart(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    bus::migrate(&pool).await.unwrap();
    let versions: i64 = sqlx::query_scalar("SELECT count(*) FROM bus.schema_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(versions, 3);
    let app_table: Option<String> =
        sqlx::query_scalar("SELECT to_regclass('public._sqlx_migrations')::text")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(app_table, None);
}

#[sqlx::test(migrations = false)]
async fn a_superseding_message_skips_the_waiting_ones_of_its_key(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("index", "shop.index.rebuild", record)
        .build()
        .await
        .unwrap();
    let rebuild = || {
        Message::new("shop.index.rebuild", json!({}))
            .key("index")
            .supersede()
    };
    let first = publish(&pool, rebuild()).await;
    let second = publish(&pool, rebuild()).await;
    // Another key, and a message of another topic with the same key, are left alone.
    let other_key = publish(
        &pool,
        Message::new("shop.index.rebuild", json!({}))
            .key("other")
            .supersede(),
    )
    .await;
    let third = publish(&pool, rebuild()).await;

    let status_of = |m: bus::Published| {
        let pool = pool.clone();
        async move { deliveries_of(&pool, m.id).await[0].2.clone() }
    };
    assert_eq!(status_of(first).await, "skipped");
    assert_eq!(status_of(second).await, "skipped");
    assert_eq!(status_of(other_key).await, "pending");
    assert_eq!(status_of(third).await, "pending");
    let d = deliveries_of(&pool, first.id).await;
    let detail = inspect::delivery(&pool, d[0].0).await.unwrap().unwrap();
    assert_eq!(
        detail.delivery.result,
        Some(json!({ "superseded_by": second.id }))
    );

    // One run per key; a delivery already running or done is never superseded.
    assert_eq!(bus.drain().await.unwrap(), 2);
    let fourth = publish(&pool, rebuild()).await;
    assert_eq!(status_of(third).await, "done");
    assert_eq!(status_of(fourth).await, "pending");
}

#[sqlx::test(migrations = false)]
async fn publish_fans_out_to_matching_subscriptions_and_dedups(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("fulfil", "shop.order.paid", record)
        .subscribe("audit", "shop.order.#", record)
        .subscribe("grants", "shop.grant.*", record)
        .build()
        .await
        .unwrap();

    let first = publish(
        &pool,
        Message::new("shop.order.paid", json!({ "order": 1 })).dedup("order.paid:1"),
    )
    .await;
    assert!(!first.duplicate);
    assert_eq!(first.deliveries, 2);
    let again = publish(
        &pool,
        Message::new("shop.order.paid", json!({ "order": 1 })).dedup("order.paid:1"),
    )
    .await;
    assert!(again.duplicate);
    assert_eq!(again.id, first.id);
    assert_eq!(again.deliveries, 0);

    // Nothing is published when the caller rolls back.
    let mut tx = pool.begin().await.unwrap();
    bus.publisher()
        .publish(&mut tx, Message::new("shop.order.paid", json!({})))
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    assert_eq!(bus.drain().await.unwrap(), 2);
    assert_eq!(
        effects(&pool).await,
        ["shop.audit:shop.order.paid", "shop.fulfil:shop.order.paid"]
    );
    let d = deliveries_of(&pool, first.id).await;
    assert!(d.iter().all(|(_, _, s)| s == "done"), "{d:?}");
    let detail = inspect::delivery(&pool, d[0].0).await.unwrap().unwrap();
    assert_eq!(
        detail.delivery.result,
        Some(json!({ "seen": "shop.order.paid" }))
    );
    assert_eq!(detail.attempts.len(), 1);
    assert_eq!(detail.attempts[0].outcome.as_deref(), Some("done"));
}

#[sqlx::test(migrations = false)]
async fn limits_and_names_are_enforced(pool: PgPool) {
    setup(&pool).await;
    let p = bus::Publisher::new(APP, limits());
    let mut conn = pool.acquire().await.unwrap();
    let big = json!({ "x": "a".repeat(2000) });
    assert!(matches!(
        p.publish(&mut conn, Message::new("shop.t", big)).await,
        Err(bus::Error::TooLarge {
            what: "payload",
            ..
        })
    ));
    assert!(matches!(
        p.publish(&mut conn, Message::new("shop.order.*", json!({})))
            .await,
        Err(bus::Error::InvalidName(_))
    ));
    let dup = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("a", "shop.x", noop)
        .subscribe("a", "shop.y", noop)
        .build()
        .await;
    assert!(matches!(dup, Err(bus::Error::Duplicate(_))));
    let bad = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("a", "shop.x.#.y", noop)
        .build()
        .await;
    assert!(matches!(bad, Err(bus::Error::InvalidName(_))));
    let mut c = config();
    c.handler_timeout_secs = c.lease_secs;
    assert!(
        Bus::builder(pool.clone(), APP, c, limits())
            .build()
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn a_failing_handler_rolls_back_retries_and_dies(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("flaky", "shop.job", write_then_fail)
        .build()
        .await
        .unwrap();
    let m = publish(&pool, Message::new("shop.job", json!({}))).await;
    let id = deliveries_of(&pool, m.id).await[0].0;

    for attempt in 1..=3 {
        make_due(&pool).await;
        assert_eq!(bus.drain().await.unwrap(), 1, "attempt {attempt}");
    }
    assert_eq!(status(&pool, id).await, ("dead".to_owned(), 3));
    assert!(
        effects(&pool).await.is_empty(),
        "a failed handler's writes roll back"
    );
    let d = inspect::delivery(&pool, id).await.unwrap().unwrap();
    assert_eq!(
        d.delivery.last_error.as_deref(),
        Some("downstream unavailable")
    );
    assert_eq!(
        d.attempts
            .iter()
            .map(|a| a.outcome.clone().unwrap())
            .collect::<Vec<_>>(),
        ["retry", "retry", "retry"]
    );
    // Dead: never claimed again by itself.
    make_due(&pool).await;
    assert_eq!(bus.drain().await.unwrap(), 0);

    // Replay gives it one more run.
    assert!(
        ops::replay(&pool, "admin-1", id, Some("fixed downstream"))
            .await
            .unwrap()
    );
    assert!(
        !ops::replay(&pool, "admin-1", id, None).await.unwrap(),
        "already pending"
    );
    assert_eq!(bus.drain().await.unwrap(), 1);
    assert_eq!(status(&pool, id).await, ("dead".to_owned(), 4));

    assert!(
        ops::skip(&pool, "admin-1", id, Some("not needed"))
            .await
            .unwrap()
    );
    assert_eq!(status(&pool, id).await.0, "skipped");
    let log = inspect::admin_log(&pool, None, 10).await.unwrap();
    assert_eq!(
        log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
        ["skip", "replay"]
    );
}

#[sqlx::test(migrations = false)]
async fn fatal_errors_die_at_once_and_bulk_replay_revives_them(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("strict", "shop.job.*", fatal)
        .build()
        .await
        .unwrap();
    for t in ["shop.job.a", "shop.job.b", "shop.job.c"] {
        publish(&pool, Message::new(t, json!({}))).await;
    }
    assert_eq!(bus.drain().await.unwrap(), 3);
    let stats = inspect::overview(&pool, None).await.unwrap();
    assert_eq!((stats[0].name.as_str(), stats[0].dead), ("shop.strict", 3));

    let filter = inspect::DeliveryFilter {
        status: Some("dead".into()),
        topic: Some("shop.job.a".into()),
        ..Default::default()
    };
    assert_eq!(
        ops::replay_matching(&pool, "admin-1", &filter)
            .await
            .unwrap(),
        1
    );
    let all = inspect::DeliveryFilter {
        status: Some("dead".into()),
        ..Default::default()
    };
    assert_eq!(
        ops::replay_matching(&pool, "admin-1", &all).await.unwrap(),
        2
    );
    let done = inspect::DeliveryFilter {
        status: Some("done".into()),
        ..Default::default()
    };
    assert!(ops::replay_matching(&pool, "admin-1", &done).await.is_err());
}

#[sqlx::test(migrations = false)]
async fn handlers_publish_in_their_transaction_with_causation(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("fulfil", "shop.order.paid", chain)
        .subscribe("wallet", "shop.grant.issued", record)
        .build()
        .await
        .unwrap();
    let order = uuid::Uuid::now_v7();
    let m = publish(
        &pool,
        Message::new("shop.order.paid", json!({ "order": 7 })).correlation(order),
    )
    .await;
    assert_eq!(bus.drain().await.unwrap(), 1);
    // The message the handler published is handled by the next pass.
    assert_eq!(bus.drain().await.unwrap(), 1);
    assert_eq!(effects(&pool).await, ["shop.wallet:shop.grant.issued"]);

    let story = inspect::timeline(&pool, order, 100).await.unwrap();
    let topics: Vec<_> = story.iter().map(|r| r.topic.as_str()).collect();
    assert_eq!(topics, ["shop.order.paid", "shop.grant.issued"]);
    assert_eq!(story[1].causation_id, Some(m.id));
    let listed = inspect::messages(
        &pool,
        &inspect::MessageFilter {
            correlation_id: Some(order),
            topic: Some("shop.grant.*".into()),
            ..Default::default()
        },
        10,
    )
    .await
    .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].statuses, ["done"]);
}

#[sqlx::test(migrations = false)]
async fn a_dead_delivery_blocks_its_key_until_skipped(pool: PgPool) {
    setup(&pool).await;
    let _ = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("per-user", "shop.user.#", fatal)
        .build()
        .await
        .unwrap();
    let first = publish(&pool, Message::new("shop.user.a", json!({})).key("ana")).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("per-user", "shop.user.#", fatal)
        .build()
        .await
        .unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    let first_d = deliveries_of(&pool, first.id).await[0].0;
    assert_eq!(status(&pool, first_d).await.0, "dead");

    // Rebuild with a handler that works: Ana's next message waits behind the dead one, Bo's does not.
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("per-user", "shop.user.#", record)
        .build()
        .await
        .unwrap();
    let second = publish(&pool, Message::new("shop.user.b", json!({})).key("ana")).await;
    publish(&pool, Message::new("shop.user.c", json!({})).key("bo")).await;
    assert_eq!(bus.drain().await.unwrap(), 1);
    assert_eq!(effects(&pool).await, ["shop.per-user:shop.user.c"]);

    ops::skip(&pool, "admin-1", first_d, None).await.unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    assert_eq!(deliveries_of(&pool, second.id).await[0].2, "done");
}

#[sqlx::test(migrations = false)]
async fn delayed_messages_wait(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("later", "shop.remind", record)
        .build()
        .await
        .unwrap();
    publish(
        &pool,
        Message::new("shop.remind", json!({})).delay(Duration::from_secs(3600)),
    )
    .await;
    let soon = time::OffsetDateTime::now_utc() + time::Duration::hours(2);
    publish(&pool, Message::new("shop.remind", json!({})).at(soon)).await;
    assert_eq!(bus.drain().await.unwrap(), 0);
    make_due(&pool).await;
    assert_eq!(bus.drain().await.unwrap(), 2);
}

#[sqlx::test(migrations = false)]
async fn schedules_fire_once_per_tick_and_advance(pool: PgPool) {
    setup(&pool).await;
    let at = time::OffsetDateTime::now_utc() + time::Duration::hours(1);
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("sweeper", "shop.rentals.sweep", record)
        .subscribe("once", "shop.hello", record)
        .schedule("rentals-sweep", "shop.rentals.sweep", Every::secs(60))
        .schedule_with(
            "say-hello",
            "shop.hello",
            json!({ "to": "world" }),
            Once::at(at),
        )
        .build()
        .await
        .unwrap();
    // Not due yet.
    assert!(bus.beat_once().await.unwrap());
    assert_eq!(bus.drain().await.unwrap(), 0);

    // Three periods late: one run, the next one in the future (no catching up).
    sqlx::query("UPDATE bus.schedules SET next_run_at = now() - interval '150 seconds' WHERE name = 'shop.rentals-sweep'")
        .execute(&pool)
        .await
        .unwrap();
    bus.beat_once().await.unwrap();
    bus.beat_once().await.unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    let s = inspect::schedule(&pool, "shop.rentals-sweep")
        .await
        .unwrap()
        .unwrap();
    let next = s.next_run_at.unwrap() - time::OffsetDateTime::now_utc();
    assert!(
        next > time::Duration::ZERO && next <= time::Duration::seconds(60),
        "{next}"
    );

    // Run now, pause, resume.
    assert!(
        ops::run_schedule_now(&pool, "admin-1", "shop.say-hello")
            .await
            .unwrap()
    );
    bus.beat_once().await.unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    let once = inspect::schedule(&pool, "shop.say-hello")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        once.next_run_at, None,
        "a once schedule is finished after it runs"
    );
    assert!(
        ops::set_schedule_paused(&pool, "admin-1", "shop.rentals-sweep", true)
            .await
            .unwrap()
    );
    assert!(
        !ops::run_schedule_now(&pool, "admin-1", "shop.rentals-sweep")
            .await
            .unwrap()
    );
    assert!(
        ops::set_schedule_paused(&pool, "admin-1", "shop.rentals-sweep", false)
            .await
            .unwrap()
    );

    // Code schedules no longer declared go away; run-time ones stay.
    let mut conn = pool.acquire().await.unwrap();
    bus::schedules::schedule(
        &mut conn,
        APP,
        "remind-ana",
        "shop.hello",
        json!({}),
        Once::at(at),
    )
    .await
    .unwrap();
    drop(conn);
    let _ = Bus::builder(pool.clone(), APP, config(), limits())
        .build()
        .await
        .unwrap();
    let names: Vec<_> = inspect::schedules(&pool, None)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["shop.remind-ana"]);
    let mut conn = pool.acquire().await.unwrap();
    assert!(
        bus::schedules::unschedule(&mut conn, APP, "remind-ana")
            .await
            .unwrap()
    );
}

#[sqlx::test(migrations = false)]
async fn expired_leases_are_released_by_the_beat(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("worker", "shop.job", record)
        .build()
        .await
        .unwrap();
    let m = publish(&pool, Message::new("shop.job", json!({}))).await;
    let id = deliveries_of(&pool, m.id).await[0].0;
    // A worker claimed it and died.
    sqlx::query(
        "UPDATE bus.deliveries SET status = 'running', attempts = 1, locked_until = now() - interval '1 second' WHERE id = $1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO bus.attempts (delivery_id, n, worker) VALUES ($1, 1, 'gone')")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    // The bus app's upkeep releases it; an app's own beat does not.
    bus.beat_once().await.unwrap();
    assert_eq!(status(&pool, id).await, ("running".to_owned(), 1));
    assert!(upkeep(&pool).once(false).await.unwrap());
    assert_eq!(status(&pool, id).await, ("failed".to_owned(), 1));
    assert_eq!(bus.drain().await.unwrap(), 1);
    let d = inspect::delivery(&pool, id).await.unwrap().unwrap();
    assert_eq!(
        d.attempts
            .iter()
            .map(|a| a.outcome.clone().unwrap())
            .collect::<Vec<_>>(),
        ["done", "lease_expired"]
    );
}

#[sqlx::test(migrations = false)]
async fn timeouts_and_panics_are_retried(pool: PgPool) {
    setup(&pool).await;
    let mut c = config();
    c.handler_timeout_secs = 1;
    let bus = Bus::builder(pool.clone(), APP, c, limits())
        .subscribe("slow", "shop.slow", slow)
        .subscribe("buggy", "shop.buggy", panics)
        .build()
        .await
        .unwrap();
    let a = publish(&pool, Message::new("shop.slow", json!({}))).await;
    let b = publish(&pool, Message::new("shop.buggy", json!({}))).await;
    assert_eq!(bus.drain().await.unwrap(), 2);
    let a = inspect::delivery(&pool, deliveries_of(&pool, a.id).await[0].0)
        .await
        .unwrap()
        .unwrap();
    let b = inspect::delivery(&pool, deliveries_of(&pool, b.id).await[0].0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (a.delivery.status.as_str(), a.attempts[0].outcome.as_deref()),
        ("failed", Some("timeout"))
    );
    assert_eq!(
        (b.delivery.status.as_str(), b.attempts[0].outcome.as_deref()),
        ("failed", Some("panic"))
    );
}

#[sqlx::test(migrations = false)]
async fn skips_paused_and_retired_subscriptions(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .state(Greeting("hola"))
        .subscribe("other-app", "shop.grant.*", skip_other_apps)
        .subscribe("stateful", "shop.grant.*", uses_state)
        .subscribe_with(
            "old",
            "shop.grant.*",
            Retry::exponential(Duration::from_secs(1), Duration::from_secs(2)).max_attempts(5),
            noop,
        )
        .build()
        .await
        .unwrap();
    assert!(
        ops::set_subscription_paused(&pool, "admin-1", "shop.stateful", true)
            .await
            .unwrap()
    );
    let m = publish(&pool, Message::new("shop.grant.issued", json!({}))).await;
    assert_eq!(
        bus.drain().await.unwrap(),
        2,
        "paused subscriptions queue but do not run"
    );
    assert_eq!(
        deliveries_of(&pool, m.id)
            .await
            .iter()
            .map(|d| d.2.as_str())
            .collect::<Vec<_>>(),
        ["done", "skipped", "pending"]
    );
    ops::set_subscription_paused(&pool, "admin-1", "shop.stateful", false)
        .await
        .unwrap();
    assert_eq!(bus.drain().await.unwrap(), 1);
    assert_eq!(effects(&pool).await, ["hola"]);

    // `old` is no longer declared: retired, and new messages skip it.
    let _ = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("stateful", "shop.grant.*", uses_state)
        .build()
        .await
        .unwrap();
    let stats = inspect::overview(&pool, None).await.unwrap();
    let old = stats.iter().find(|s| s.name == "shop.old").unwrap();
    assert_eq!(old.status, "retired");
    let m = publish(&pool, Message::new("shop.grant.issued", json!({}))).await;
    assert_eq!(deliveries_of(&pool, m.id).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn old_finished_messages_are_pruned_but_dead_ones_kept(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("ok", "shop.ok", noop)
        .subscribe("bad", "shop.bad", fatal)
        .build()
        .await
        .unwrap();
    publish(&pool, Message::new("shop.ok", json!({}))).await;
    publish(&pool, Message::new("shop.bad", json!({}))).await;
    publish(&pool, Message::new("shop.nobody.listens", json!({}))).await;
    bus.drain().await.unwrap();
    sqlx::query("UPDATE bus.messages SET published_at = now() - interval '40 days'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE bus.deliveries SET finished_at = now() - interval '40 days'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(upkeep(&pool).once(true).await.unwrap());
    let left: Vec<String> = sqlx::query_scalar("SELECT topic FROM bus.messages")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, ["shop.bad"]);
}

#[sqlx::test(migrations = false)]
async fn run_handles_messages_as_they_are_committed(pool: PgPool) {
    setup(&pool).await;
    let bus = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("live", "shop.live", record)
        .build()
        .await
        .unwrap();
    let (stop, shutdown) = watch::channel(false);
    let running = tokio::spawn(bus.clone().run(shutdown));
    // Let the listener start, then publish: LISTEN (or the beat) wakes a worker.
    tokio::time::sleep(Duration::from_millis(200)).await;
    publish(&pool, Message::new("shop.live", json!({}))).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while effects(&pool).await.is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "not handled in time"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .unwrap()
        .unwrap();
}

#[cfg(feature = "admin")]
mod admin {
    use super::*;
    use bui::{ActionResult, FormValue, Params, validate::Policy};

    fn policy() -> Policy {
        Policy {
            max_document_bytes: 100_000,
            insecure_media_hosts: Vec::new(),
        }
    }

    fn params(pairs: &[(&str, &str)]) -> Params {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), FormValue::Text((*v).to_owned())))
            .collect()
    }

    fn ok_toast(r: &ActionResult) -> bool {
        matches!(r, ActionResult::Ok { .. })
    }

    #[sqlx::test(migrations = false)]
    async fn every_screen_renders_a_valid_document_and_actions_work(pool: PgPool) {
        setup(&pool).await;
        let bus = Bus::builder(pool.clone(), APP, config(), limits())
            .subscribe("fulfil", "shop.order.paid", chain)
            .subscribe("wallet", "shop.grant.issued", fatal)
            .schedule("rentals-sweep", "shop.rentals.sweep", Every::secs(60))
            .build()
            .await
            .unwrap();
        let order = uuid::Uuid::now_v7();
        let m = publish(
            &pool,
            Message::new("shop.order.paid", json!({ "order": 1 }))
                .key("ana")
                .correlation(order),
        )
        .await;
        bus.drain().await.unwrap();
        bus.drain().await.unwrap();
        let dead: i64 = sqlx::query_scalar("SELECT id FROM bus.deliveries WHERE status = 'dead'")
            .fetch_one(&pool)
            .await
            .unwrap();

        let screens = vec![
            bus::admin::overview(&pool, None, 10).await.unwrap(),
            bus::admin::messages(&pool, &Default::default(), 1)
                .await
                .unwrap(),
            bus::admin::messages(
                &pool,
                &inspect::MessageFilter {
                    correlation_id: Some(order),
                    ..Default::default()
                },
                20,
            )
            .await
            .unwrap(),
            bus::admin::message(&pool, m.id).await.unwrap().unwrap(),
            bus::admin::deliveries(
                &pool,
                &inspect::DeliveryFilter {
                    status: Some("dead".into()),
                    subscription: Some("shop.wallet".into()),
                    ..Default::default()
                },
                20,
            )
            .await
            .unwrap(),
            bus::admin::delivery(&pool, dead).await.unwrap().unwrap(),
            bus::admin::timeline(&pool, order, 100).await.unwrap(),
            bus::admin::schedules(&pool, None).await.unwrap(),
            bus::admin::schedule(&pool, "shop.rentals-sweep")
                .await
                .unwrap()
                .unwrap(),
            bus::admin::log(&pool, None, 20).await.unwrap(),
        ];
        for s in &screens {
            s.validate(&policy())
                .unwrap_or_else(|e| panic!("{}: {e:?}", s.route));
        }
        // A private message says that it is one, not what is in it.
        let secret = publish(
            &pool,
            Message::new("shop.order.paid", json!({ "code": "482913" })).private(),
        )
        .await;
        let page = bus::admin::message(&pool, secret.id)
            .await
            .unwrap()
            .unwrap();
        let page = serde_json::to_string(&page).unwrap();
        assert!(
            page.contains("Private:") && !page.contains("482913"),
            "{page}"
        );
        assert!(
            bus::admin::message(&pool, uuid::Uuid::nil())
                .await
                .unwrap()
                .is_none()
        );
        let overview = serde_json::to_string(&screens[0]).unwrap();
        assert!(overview.contains("1 dead"), "{overview}");

        // Filters navigate; bad input is reported on the field.
        let r = bus::admin::action(
            &pool,
            "admin-1",
            bus::admin::actions::MESSAGES_FILTER,
            &params(&[("topic", "order.*"), ("status", "any")]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            serde_json::to_string(&r)
                .unwrap()
                .contains("/admin/messages?topic=order.%2A")
        );
        let r = bus::admin::action(
            &pool,
            "admin-1",
            bus::admin::actions::MESSAGES_FILTER,
            &params(&[("topic", "a.#.b")]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(r, ActionResult::Invalid { .. }));

        // Retry what failed, then skip it.
        let r = bus::admin::action(
            &pool,
            "admin-1",
            bus::admin::actions::REPLAY_MATCHING,
            &params(&[("status", "dead"), ("subscription", "shop.wallet")]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(ok_toast(&r));
        assert_eq!(status(&pool, dead).await.0, "pending");
        let r = bus::admin::action(
            &pool,
            "admin-1",
            bus::admin::actions::SKIP,
            &params(&[("delivery_id", &dead.to_string())]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(ok_toast(&r));
        let r = bus::admin::action(
            &pool,
            "admin-1",
            bus::admin::actions::REPLAY,
            &params(&[("delivery_id", &dead.to_string())]),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            matches!(r, ActionResult::Error { .. }),
            "a skipped delivery cannot be replayed"
        );

        for (id, p) in [
            (
                bus::admin::actions::SUBSCRIPTION_PAUSE,
                ("subscription", "shop.wallet"),
            ),
            (
                bus::admin::actions::SUBSCRIPTION_RESUME,
                ("subscription", "shop.wallet"),
            ),
            (
                bus::admin::actions::SCHEDULE_RUN,
                ("schedule", "shop.rentals-sweep"),
            ),
            (
                bus::admin::actions::SCHEDULE_PAUSE,
                ("schedule", "shop.rentals-sweep"),
            ),
            (
                bus::admin::actions::SCHEDULE_RESUME,
                ("schedule", "shop.rentals-sweep"),
            ),
        ] {
            let r = bus::admin::action(&pool, "admin-1", id, &params(&[p]))
                .await
                .unwrap()
                .unwrap();
            assert!(ok_toast(&r), "{id}");
            r.validate(&policy()).unwrap();
        }
        assert!(
            bus::admin::action(&pool, "admin-1", "admin.other", &Params::new())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(inspect::admin_log(&pool, None, 100).await.unwrap().len(), 7);
    }
}

/// One bus for every app (ADR-0034): another app's topic reaches a subscriber with no HTTP in between,
/// each app keeps its own declarations, and nobody publishes another app's topics.
#[sqlx::test(migrations = false)]
async fn two_apps_share_one_bus(pool: PgPool) {
    setup(&pool).await;
    let shop = Bus::builder(pool.clone(), APP, config(), limits())
        .subscribe("fulfil", "shop.order.paid", record)
        .schedule("sweep", "shop.sweep", Every::secs(60))
        .build()
        .await
        .unwrap();
    let wall = Bus::builder(pool.clone(), "wall", config(), limits())
        .subscribe("grants", "shop.order.*", record)
        .schedule("sweep", "wall.sweep", Every::secs(60))
        .build()
        .await
        .unwrap();

    // Declaring one app's part leaves the other's alone.
    let stats = inspect::overview(&pool, None).await.unwrap();
    let mut subs: Vec<_> = stats
        .iter()
        .map(|s| (s.name.as_str(), s.status.as_str()))
        .collect();
    subs.sort_unstable();
    assert_eq!(subs, [("shop.fulfil", "active"), ("wall.grants", "active")]);
    let mut schedules: Vec<_> = inspect::schedules(&pool, None)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    schedules.sort_unstable();
    assert_eq!(schedules, ["shop.sweep", "wall.sweep"]);

    // A shop message fans out to both apps; each app's workers take only their own deliveries.
    let m = publish(&pool, Message::new("shop.order.paid", json!({})).dedup("1")).await;
    assert_eq!(m.deliveries, 2);
    assert_eq!(wall.drain().await.unwrap(), 1);
    assert_eq!(effects(&pool).await, ["wall.grants:shop.order.paid"]);
    assert_eq!(shop.drain().await.unwrap(), 1);

    // One app's part of the bus: its subscriptions, schedules and topics; a message is its publisher's,
    // a delivery its consumer's.
    assert_eq!(inspect::apps(&pool).await.unwrap(), ["shop", "wall"]);
    let wall_subs: Vec<_> = inspect::overview(&pool, Some("wall"))
        .await
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.app))
        .collect();
    assert_eq!(wall_subs, [("wall.grants".to_owned(), "wall".to_owned())]);
    let shop_schedules: Vec<_> = inspect::schedules(&pool, Some("shop"))
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(shop_schedules, ["shop.sweep"]);
    assert!(
        inspect::topics(&pool, Some("wall"), 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        inspect::topics(&pool, Some("shop"), 10)
            .await
            .unwrap()
            .len(),
        1
    );
    let by = |app: &str| inspect::MessageFilter {
        app: Some(app.to_owned()),
        ..Default::default()
    };
    assert_eq!(
        inspect::messages(&pool, &by("shop"), 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        inspect::messages(&pool, &by("wall"), 10)
            .await
            .unwrap()
            .is_empty()
    );
    let delivered: Vec<_> = inspect::deliveries(
        &pool,
        &inspect::DeliveryFilter {
            app: Some("wall".into()),
            ..Default::default()
        },
        10,
    )
    .await
    .unwrap()
    .into_iter()
    .map(|d| d.subscription)
    .collect();
    assert_eq!(delivered, ["wall.grants"]);

    // Dedup keys are each app's own.
    let again = publish(&pool, Message::new("shop.order.paid", json!({})).dedup("1")).await;
    assert!(again.duplicate);
    let mut tx = pool.begin().await.unwrap();
    let wall_publisher = wall.publisher();
    let theirs = wall_publisher
        .publish(&mut tx, Message::new("wall.thing", json!({})).dedup("1"))
        .await
        .unwrap();
    assert!(!theirs.duplicate);

    // Nobody publishes, or schedules, another app's topics.
    assert!(matches!(
        wall_publisher
            .publish(&mut tx, Message::new("shop.order.paid", json!({})))
            .await,
        Err(bus::Error::NotOwner { .. })
    ));
    drop(tx);
    assert!(matches!(
        Bus::builder(pool.clone(), "wall", config(), limits())
            .schedule("steal", "shop.sweep", Every::secs(60))
            .build()
            .await,
        Err(bus::Error::NotOwner { .. })
    ));
}
