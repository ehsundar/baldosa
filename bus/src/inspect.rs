//! Reading what happened: per-subscription counts, topics, messages, deliveries with their attempts,
//! a correlation id's timeline, schedules and the admin log, for the whole bus or one app (ADR-0034:
//! a message's app is its topic's first segment, `bus.messages.app`; a subscription's or schedule's is
//! its `app`). The admin screens are built on these; everything is also plain SQL in schema `bus`.

use serde_json::Value;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Error, names};

/// Deliveries per status for one subscription.
#[derive(Debug, Clone, PartialEq)]
pub struct SubscriptionStats {
    pub name: String,
    /// The app it belongs to (and runs in).
    pub app: String,
    pub pattern: String,
    /// `active`, `paused` or `retired`.
    pub status: String,
    pub max_attempts: i32,
    pub pending: i64,
    pub running: i64,
    pub failed: i64,
    pub dead: i64,
    pub done: i64,
    pub skipped: i64,
    /// The longest-waiting due delivery.
    pub oldest_due: Option<OffsetDateTime>,
    pub last_done: Option<OffsetDateTime>,
}

/// Every subscription, or `app`'s, with its deliveries per status.
pub async fn overview(pool: &PgPool, app: Option<&str>) -> Result<Vec<SubscriptionStats>, Error> {
    let rows = sqlx::query_as!(
        SubscriptionStats,
        r#"
        SELECT s.name, s.app, s.pattern, s.status, s.max_attempts,
               count(*) FILTER (WHERE d.status = 'pending') AS "pending!",
               count(*) FILTER (WHERE d.status = 'running') AS "running!",
               count(*) FILTER (WHERE d.status = 'failed') AS "failed!",
               count(*) FILTER (WHERE d.status = 'dead') AS "dead!",
               count(*) FILTER (WHERE d.status = 'done') AS "done!",
               count(*) FILTER (WHERE d.status = 'skipped') AS "skipped!",
               min(d.next_attempt_at) FILTER (WHERE d.status IN ('pending', 'failed')) AS oldest_due,
               max(d.finished_at) FILTER (WHERE d.status = 'done') AS last_done
        FROM bus.subscriptions s
        LEFT JOIN bus.deliveries d ON d.subscription = s.name
        WHERE ($1::text IS NULL OR s.app = $1)
        GROUP BY s.name
        ORDER BY s.status = 'retired', s.name
        "#,
        app
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// A topic seen within the retention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicStats {
    pub topic: String,
    pub messages: i64,
    pub last_published: OffsetDateTime,
}

/// Topics (every app's, or `app`'s own), most recently published first.
pub async fn topics(
    pool: &PgPool,
    app: Option<&str>,
    limit: i64,
) -> Result<Vec<TopicStats>, Error> {
    let rows = sqlx::query_as!(
        TopicStats,
        r#"
        SELECT topic, count(*) AS "messages!", max(published_at) AS "last_published!"
        FROM bus.messages
        WHERE ($2::text IS NULL OR app = $2)
        GROUP BY topic
        ORDER BY max(published_at) DESC
        LIMIT $1
        "#,
        limit,
        app
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// The statuses a delivery can have.
pub const STATUSES: [&str; 6] = ["pending", "running", "failed", "dead", "done", "skipped"];

fn check_status(s: &Option<String>) -> Result<(), Error> {
    match s {
        Some(s) if !STATUSES.contains(&s.as_str()) => Err(Error::InvalidName(s.clone())),
        _ => Ok(()),
    }
}

fn check_pattern(p: &Option<String>) -> Result<(), Error> {
    match p {
        Some(p) if !names::is_pattern(p) => Err(Error::InvalidName(p.clone())),
        _ => Ok(()),
    }
}

/// Which messages to list; every field narrows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageFilter {
    /// Published by this app (`bus.messages.app`).
    pub app: Option<String>,
    /// A topic or pattern (`order.*`).
    pub topic: Option<String>,
    pub key: Option<String>,
    pub correlation_id: Option<Uuid>,
    /// Messages with a delivery for this subscription…
    pub subscription: Option<String>,
    /// …and/or in this status.
    pub status: Option<String>,
    /// Older than this message (paging).
    pub before: Option<Uuid>,
}

/// A message in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: Uuid,
    pub topic: String,
    pub key: Option<String>,
    pub correlation_id: Uuid,
    pub published_at: OffsetDateTime,
    pub available_at: OffsetDateTime,
    /// One status per delivery, by subscription name.
    pub statuses: Vec<String>,
}

/// Messages, newest first.
pub async fn messages(
    pool: &PgPool,
    f: &MessageFilter,
    limit: i64,
) -> Result<Vec<MessageRow>, Error> {
    check_pattern(&f.topic)?;
    check_status(&f.status)?;
    let rows = sqlx::query_as!(
        MessageRow,
        r#"
        SELECT m.id, m.topic, m.key, m.correlation_id, m.published_at, m.available_at,
               coalesce((SELECT array_agg(d.status ORDER BY d.subscription)
                         FROM bus.deliveries d WHERE d.message_id = m.id), '{}') AS "statuses!"
        FROM bus.messages m
        WHERE ($1::text IS NULL OR bus.topic_matches($1, m.topic))
          AND ($2::text IS NULL OR m.key = $2)
          AND ($3::uuid IS NULL OR m.correlation_id = $3)
          AND ($4::text IS NULL AND $5::text IS NULL OR EXISTS (
              SELECT 1 FROM bus.deliveries d
              WHERE d.message_id = m.id
                AND ($4::text IS NULL OR d.subscription = $4)
                AND ($5::text IS NULL OR d.status = $5)))
          AND ($6::uuid IS NULL OR m.id < $6)
          AND ($8::text IS NULL OR m.app = $8)
        ORDER BY m.id DESC
        LIMIT $7
        "#,
        f.topic,
        f.key,
        f.correlation_id,
        f.subscription,
        f.status,
        f.before,
        limit,
        f.app,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// A delivery: one message for one subscription.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryRow {
    pub id: i64,
    pub message_id: Uuid,
    pub topic: String,
    pub subscription: String,
    pub key: Option<String>,
    pub status: String,
    pub attempts: i32,
    pub next_attempt_at: OffsetDateTime,
    pub last_error: Option<String>,
    pub result: Option<Value>,
    pub created_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
}

/// A message with its payload and deliveries.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageDetail {
    pub id: Uuid,
    pub topic: String,
    pub key: Option<String>,
    pub payload: Value,
    pub headers: Value,
    pub dedup_key: Option<String>,
    pub correlation_id: Uuid,
    pub causation_id: Option<Uuid>,
    pub published_at: OffsetDateTime,
    pub available_at: OffsetDateTime,
    pub deliveries: Vec<DeliveryRow>,
}

pub async fn message(pool: &PgPool, id: Uuid) -> Result<Option<MessageDetail>, Error> {
    let Some(m) = sqlx::query!(
        r#"
        SELECT id, topic, key, payload, headers, dedup_key, correlation_id, causation_id,
               published_at, available_at
        FROM bus.messages WHERE id = $1
        "#,
        id
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let deliveries = sqlx::query_as!(
        DeliveryRow,
        r#"
        SELECT d.id, d.message_id, m.topic, d.subscription, d.key, d.status, d.attempts,
               d.next_attempt_at, d.last_error, d.result, d.created_at, d.finished_at
        FROM bus.deliveries d JOIN bus.messages m ON m.id = d.message_id
        WHERE d.message_id = $1
        ORDER BY d.subscription
        "#,
        id
    )
    .fetch_all(pool)
    .await?;
    Ok(Some(MessageDetail {
        id: m.id,
        topic: m.topic,
        key: m.key,
        payload: m.payload,
        headers: m.headers,
        dedup_key: m.dedup_key,
        correlation_id: m.correlation_id,
        causation_id: m.causation_id,
        published_at: m.published_at,
        available_at: m.available_at,
        deliveries,
    }))
}

/// Which deliveries to list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryFilter {
    /// For this app's subscriptions (the consumer).
    pub app: Option<String>,
    pub subscription: Option<String>,
    pub status: Option<String>,
    /// A topic or pattern.
    pub topic: Option<String>,
    /// Older than this delivery (paging).
    pub before: Option<i64>,
}

/// Deliveries, newest first.
pub async fn deliveries(
    pool: &PgPool,
    f: &DeliveryFilter,
    limit: i64,
) -> Result<Vec<DeliveryRow>, Error> {
    check_pattern(&f.topic)?;
    check_status(&f.status)?;
    let rows = sqlx::query_as!(
        DeliveryRow,
        r#"
        SELECT d.id, d.message_id, m.topic, d.subscription, d.key, d.status, d.attempts,
               d.next_attempt_at, d.last_error, d.result, d.created_at, d.finished_at
        FROM bus.deliveries d
        JOIN bus.messages m ON m.id = d.message_id
        JOIN bus.subscriptions s ON s.name = d.subscription
        WHERE ($1::text IS NULL OR d.subscription = $1)
          AND ($2::text IS NULL OR d.status = $2)
          AND ($3::text IS NULL OR bus.topic_matches($3, m.topic))
          AND ($4::bigint IS NULL OR d.id < $4)
          AND ($6::text IS NULL OR s.app = $6)
        ORDER BY d.id DESC
        LIMIT $5
        "#,
        f.subscription,
        f.status,
        f.topic,
        f.before,
        limit,
        f.app,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// One run of a handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptRow {
    pub n: i32,
    pub started_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    /// `None` while running.
    pub outcome: Option<String>,
    pub error: Option<String>,
    pub worker: String,
}

/// A delivery with every attempt and its subscription's attempt cap.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryDetail {
    pub delivery: DeliveryRow,
    pub max_attempts: i32,
    pub subscription_status: String,
    pub attempts: Vec<AttemptRow>,
}

pub async fn delivery(pool: &PgPool, id: i64) -> Result<Option<DeliveryDetail>, Error> {
    let Some(d) = sqlx::query!(
        r#"
        SELECT d.id, d.message_id, m.topic, d.subscription, d.key, d.status, d.attempts,
               d.next_attempt_at, d.last_error, d.result, d.created_at, d.finished_at,
               s.max_attempts, s.status AS subscription_status
        FROM bus.deliveries d
        JOIN bus.messages m ON m.id = d.message_id
        JOIN bus.subscriptions s ON s.name = d.subscription
        WHERE d.id = $1
        "#,
        id
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let attempts = sqlx::query_as!(
        AttemptRow,
        r#"
        SELECT n, started_at, finished_at, outcome, error, worker
        FROM bus.attempts WHERE delivery_id = $1 ORDER BY n DESC
        "#,
        id
    )
    .fetch_all(pool)
    .await?;
    Ok(Some(DeliveryDetail {
        delivery: DeliveryRow {
            id: d.id,
            message_id: d.message_id,
            topic: d.topic,
            subscription: d.subscription,
            key: d.key,
            status: d.status,
            attempts: d.attempts,
            next_attempt_at: d.next_attempt_at,
            last_error: d.last_error,
            result: d.result,
            created_at: d.created_at,
            finished_at: d.finished_at,
        },
        max_attempts: d.max_attempts,
        subscription_status: d.subscription_status,
        attempts,
    }))
}

/// One line of a correlation id's story (the `bus.timeline` view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineRow {
    pub at: OffsetDateTime,
    pub message_id: Uuid,
    pub topic: String,
    pub causation_id: Option<Uuid>,
    pub delivery_id: Option<i64>,
    pub subscription: Option<String>,
    pub delivery_status: Option<String>,
    pub attempt: Option<i32>,
    pub outcome: Option<String>,
    pub error: Option<String>,
}

/// Everything that happened under `correlation_id`, oldest first.
pub async fn timeline(
    pool: &PgPool,
    correlation_id: Uuid,
    limit: i64,
) -> Result<Vec<TimelineRow>, Error> {
    let rows = sqlx::query_as!(
        TimelineRow,
        r#"
        SELECT at AS "at!", message_id AS "message_id!", topic AS "topic!", causation_id,
               delivery_id, subscription, delivery_status, attempt, outcome, error
        FROM bus.timeline
        WHERE correlation_id = $1
        ORDER BY at, message_id, delivery_id, attempt
        LIMIT $2
        "#,
        correlation_id,
        limit
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// A schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleRow {
    pub name: String,
    pub app: String,
    pub topic: String,
    pub payload: Value,
    pub every_secs: Option<i64>,
    pub run_at: Option<OffsetDateTime>,
    pub next_run_at: Option<OffsetDateTime>,
    pub last_run_at: Option<OffsetDateTime>,
    pub paused: bool,
    /// `code` or `runtime`.
    pub source: String,
}

/// Every schedule, or `app`'s.
pub async fn schedules(pool: &PgPool, app: Option<&str>) -> Result<Vec<ScheduleRow>, Error> {
    let rows = sqlx::query_as!(
        ScheduleRow,
        r#"
        SELECT name, app, topic, payload, every_secs, run_at, next_run_at, last_run_at, paused, source
        FROM bus.schedules
        WHERE ($1::text IS NULL OR app = $1)
        ORDER BY name
        "#,
        app
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn schedule(pool: &PgPool, name: &str) -> Result<Option<ScheduleRow>, Error> {
    let row = sqlx::query_as!(
        ScheduleRow,
        r#"
        SELECT name, app, topic, payload, every_secs, run_at, next_run_at, last_run_at, paused, source
        FROM bus.schedules WHERE name = $1
        "#,
        name
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// Something a person did by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: i64,
    pub at: OffsetDateTime,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub note: Option<String>,
}

/// The admin log, newest first.
pub async fn admin_log(
    pool: &PgPool,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<LogEntry>, Error> {
    let rows = sqlx::query_as!(
        LogEntry,
        r#"
        SELECT id, at, actor, action, target, note FROM bus.admin_log
        WHERE ($1::bigint IS NULL OR id < $1)
        ORDER BY id DESC LIMIT $2
        "#,
        before,
        limit
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// The apps that have subscriptions or schedules on the bus, by name.
pub async fn apps(pool: &PgPool) -> Result<Vec<String>, Error> {
    let rows = sqlx::query_scalar!(
        r#"
        SELECT app AS "app!" FROM bus.subscriptions
        UNION
        SELECT app FROM bus.schedules
        ORDER BY 1
        "#
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Whether the bus's tables answer (a health check).
pub async fn ping(pool: &PgPool) -> Result<(), Error> {
    sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM bus.subscriptions) AS "any!""#)
        .fetch_one(pool)
        .await?;
    Ok(())
}
