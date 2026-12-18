//! The running bus: subscriptions and schedules declared in code, workers, wake-ups and the beat.

use std::{
    any::{Any, TypeId},
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use serde_json::Value;
use sqlx::{PgPool, postgres::PgListener};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use crate::{
    Config, Ctx, Delivered, Error, Handler, HandlerError, Limits, Outcome, Publisher, Retry, When,
    names, schedules,
};

/// The channel `bus.notify_deliveries()` notifies on commit.
const CHANNEL: &str = "bus";

struct Sub {
    pattern: String,
    retry: Retry,
    handler: Arc<dyn Handler>,
}

struct ScheduleDef {
    name: String,
    topic: String,
    payload: Value,
    when: When,
}

/// Declares subscriptions, schedules and state; [`Builder::build`] records them in the database.
pub struct Builder {
    pool: PgPool,
    app: String,
    config: Config,
    limits: Limits,
    subs: Vec<(String, Sub)>,
    schedules: Vec<ScheduleDef>,
    state: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

struct Inner {
    pool: PgPool,
    app: String,
    config: Config,
    limits: Limits,
    publisher: Publisher,
    subs: HashMap<String, Sub>,
    names: Vec<String>,
    state: crate::handler::State,
    wake: Notify,
    worker_prefix: String,
}

/// A built bus. Cheap to clone. Run it with [`Bus::run`].
#[derive(Clone)]
pub struct Bus {
    inner: Arc<Inner>,
}

impl Bus {
    /// Starts declaring app `app`'s part of the one bus on `pool` (migrated with [`crate::migrate`],
    /// ADR-0034). Its subscriptions and schedules are named `<app>.<name>`; it publishes only topics
    /// `<app>.…`; its workers claim only its own subscriptions' deliveries.
    pub fn builder(pool: PgPool, app: &str, config: Config, limits: Limits) -> Builder {
        Builder {
            pool,
            app: app.to_owned(),
            config,
            limits,
            subs: Vec::new(),
            schedules: Vec::new(),
            state: HashMap::new(),
        }
    }
}

impl Builder {
    /// State handlers read with [`Ctx::state`] (one value per type).
    #[must_use]
    pub fn state<T: Send + Sync + 'static>(mut self, value: T) -> Self {
        self.state.insert(TypeId::of::<T>(), Arc::new(value));
        self
    }

    /// Subscription `<app>.<name>` runs `handler` for every message whose topic matches `pattern`
    /// (any app's: `cms.document.*`; its own: `tiles.rentals.sweep`), retrying with the configured
    /// default policy.
    #[must_use]
    pub fn subscribe<H: Handler>(self, name: &str, pattern: &str, handler: H) -> Self {
        let retry = self.config.default_retry();
        self.subscribe_with(name, pattern, retry, handler)
    }

    /// [`Builder::subscribe`] with its own retry policy.
    #[must_use]
    pub fn subscribe_with<H: Handler>(
        mut self,
        name: &str,
        pattern: &str,
        retry: Retry,
        handler: H,
    ) -> Self {
        self.subs.push((
            format!("{}.{name}", self.app),
            Sub {
                pattern: pattern.to_owned(),
                retry,
                handler: Arc::new(handler),
            },
        ));
        self
    }

    /// Schedule `<app>.<name>` publishes `topic` (one of the app's own, payload `{}`) `when`.
    #[must_use]
    pub fn schedule(self, name: &str, topic: &str, when: impl Into<When>) -> Self {
        self.schedule_with(name, topic, Value::Object(Default::default()), when)
    }

    /// [`Builder::schedule`] with a payload.
    #[must_use]
    pub fn schedule_with(
        mut self,
        name: &str,
        topic: &str,
        payload: Value,
        when: impl Into<When>,
    ) -> Self {
        self.schedules.push(ScheduleDef {
            name: format!("{}.{name}", self.app),
            topic: topic.to_owned(),
            payload,
            when: when.into(),
        });
        self
    }

    /// Checks the declarations and records them: subscriptions are upserted (a retired one returns),
    /// subscriptions no longer declared are retired, code schedules are upserted and those no longer
    /// declared removed.
    pub async fn build(self) -> Result<Bus, Error> {
        self.config.validate()?;
        self.limits.validate()?;
        if !names::is_app(&self.app) {
            return Err(Error::InvalidName(self.app.clone()));
        }
        let max = self.limits.name_bytes;
        let mut seen = BTreeSet::new();
        for (name, sub) in &self.subs {
            if !names::is_name(name) || name.len() > max {
                return Err(Error::InvalidName(name.clone()));
            }
            if !names::is_pattern(&sub.pattern) || sub.pattern.len() > max {
                return Err(Error::InvalidName(sub.pattern.clone()));
            }
            sub.retry.validate()?;
            if !seen.insert(name.clone()) {
                return Err(Error::Duplicate(name.clone()));
            }
        }
        let mut seen = BTreeSet::new();
        for s in &self.schedules {
            if s.name.len() > max || s.topic.len() > max {
                return Err(Error::InvalidName(s.name.clone()));
            }
            if !names::owns(&self.app, &s.topic) {
                return Err(Error::NotOwner {
                    app: self.app.clone(),
                    topic: s.topic.clone(),
                });
            }
            if !seen.insert(s.name.clone()) {
                return Err(Error::Duplicate(s.name.clone()));
            }
        }

        let mut tx = self.pool.begin().await?;
        for (name, sub) in &self.subs {
            let base = i64::try_from(sub.retry.base.as_millis()).unwrap_or(i64::MAX);
            let max = i64::try_from(sub.retry.max.as_millis()).unwrap_or(i64::MAX);
            let attempts = i32::try_from(sub.retry.max_attempts).unwrap_or(i32::MAX);
            sqlx::query!(
                r#"
                INSERT INTO bus.subscriptions (name, pattern, retry_base_ms, retry_max_ms, max_attempts, app)
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (name) DO UPDATE SET
                    pattern = EXCLUDED.pattern,
                    retry_base_ms = EXCLUDED.retry_base_ms,
                    retry_max_ms = EXCLUDED.retry_max_ms,
                    max_attempts = EXCLUDED.max_attempts,
                    status = CASE WHEN bus.subscriptions.status = 'retired' THEN 'active'
                                  ELSE bus.subscriptions.status END,
                    updated_at = now()
                "#,
                name,
                sub.pattern,
                base,
                max,
                attempts,
                self.app,
            )
            .execute(&mut *tx)
            .await?;
        }
        let names: Vec<String> = self.subs.iter().map(|(n, _)| n.clone()).collect();
        let retired = sqlx::query!(
            r#"
            UPDATE bus.subscriptions SET status = 'retired', updated_at = now()
            WHERE app = $2 AND status <> 'retired' AND NOT (name = ANY($1))
            "#,
            &names,
            self.app,
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if retired > 0 {
            tracing::info!(retired, "retired subscriptions no longer declared");
        }
        for s in &self.schedules {
            schedules::upsert(
                &mut tx, &self.app, &s.name, &s.topic, &s.payload, s.when, "code",
            )
            .await?;
        }
        let declared: Vec<String> = self.schedules.iter().map(|s| s.name.clone()).collect();
        sqlx::query!(
            "DELETE FROM bus.schedules WHERE app = $2 AND source = 'code' AND NOT (name = ANY($1))",
            &declared,
            self.app,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        let suffix = Uuid::now_v7().simple().to_string();
        let worker_prefix = format!(
            "{}-{}",
            std::process::id(),
            suffix.get(suffix.len() - 6..).unwrap_or_default()
        );
        Ok(Bus {
            inner: Arc::new(Inner {
                publisher: Publisher::new(&self.app, self.limits.clone()),
                pool: self.pool,
                app: self.app,
                config: self.config,
                limits: self.limits,
                subs: self.subs.into_iter().collect(),
                names,
                state: Arc::new(self.state),
                wake: Notify::new(),
                worker_prefix,
            }),
        })
    }
}

/// A claimed delivery.
struct Claimed {
    delivered: Delivered,
}

/// How a run that did not finish ended (the attempt's `outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Retry,
    Fatal,
    Timeout,
    Panic,
}

impl Failure {
    fn outcome(self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::Fatal => "fatal",
            Self::Timeout => "timeout",
            Self::Panic => "panic",
        }
    }
}

impl Bus {
    /// A publisher for this app's topics, with this bus's limits.
    pub fn publisher(&self) -> Publisher {
        self.inner.publisher.clone()
    }

    pub fn pool(&self) -> &PgPool {
        &self.inner.pool
    }

    /// Runs the workers, the `LISTEN` wake-ups and the beat until `shutdown` turns `true` (or its sender
    /// is dropped). Workers finish the delivery in hand before returning.
    pub async fn run(self, shutdown: watch::Receiver<bool>) {
        let mut tasks = tokio::task::JoinSet::new();
        if !self.inner.names.is_empty() {
            tasks.spawn(listen(self.inner.clone(), shutdown.clone()));
            for n in 0..self.inner.config.workers {
                tasks.spawn(worker(self.inner.clone(), n, shutdown.clone()));
            }
        }
        tasks.spawn(beat(self.inner.clone(), shutdown));
        tracing::info!(
            subscriptions = self.inner.names.len(),
            workers = self.inner.config.workers,
            "bus running"
        );
        while let Some(r) = tasks.join_next().await {
            if let Err(e) = r {
                tracing::error!(error = %e, "bus task failed");
            }
        }
        tracing::info!("bus stopped");
    }

    /// One beat (schedules, expired leases, pruning if `prune`), as the leader would run it; `false`
    /// when another process holds the beat. For tests and tools: [`Bus::run`] beats by itself.
    pub async fn beat_once(&self, prune: bool) -> Result<bool, Error> {
        lead(&self.inner, prune).await
    }

    /// Handles the deliveries due when it starts, one after another, returning how many ran; a retry
    /// it schedules is left for later. For tests and tools: [`Bus::run`] does this continuously.
    pub async fn drain(&self) -> Result<usize, Error> {
        let worker = format!("{}-drain", self.inner.worker_prefix);
        let cutoff = sqlx::query_scalar!(r#"SELECT now() AS "now!""#)
            .fetch_one(&self.inner.pool)
            .await?;
        let mut n = 0;
        while let Some(c) = claim(&self.inner, &worker, Some(cutoff)).await? {
            process(&self.inner, c).await;
            n += 1;
        }
        Ok(n)
    }
}

async fn stopped(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn listen(inner: Arc<Inner>, mut stop: watch::Receiver<bool>) {
    let beat = Duration::from_millis(inner.config.beat_ms);
    loop {
        let mut listener = match PgListener::connect_with(&inner.pool).await {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, "bus listener cannot connect; the beat covers");
                tokio::select! {
                    () = tokio::time::sleep(beat) => continue,
                    () = stopped(&mut stop) => return,
                }
            }
        };
        if let Err(e) = listener.listen(CHANNEL).await {
            tracing::warn!(error = %e, "bus listener cannot LISTEN; the beat covers");
            tokio::select! {
                () = tokio::time::sleep(beat) => continue,
                () = stopped(&mut stop) => return,
            }
        }
        loop {
            tokio::select! {
                r = listener.recv() => match r {
                    Ok(_) => inner.wake.notify_waiters(),
                    Err(e) => {
                        tracing::warn!(error = %e, "bus listener lost its connection");
                        break;
                    }
                },
                () = stopped(&mut stop) => return,
            }
        }
    }
}

async fn worker(inner: Arc<Inner>, n: u32, mut stop: watch::Receiver<bool>) {
    let id = format!("{}-{n}", inner.worker_prefix);
    loop {
        if *stop.borrow() {
            return;
        }
        // Registered before looking, so a wake-up between the look and the wait is not lost.
        let notified = inner.wake.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        match claim(&inner, &id, None).await {
            Ok(Some(c)) => {
                process(&inner, c).await;
                continue;
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, worker = %id, "bus claim failed"),
        }
        tokio::select! {
            () = notified => {}
            () = stopped(&mut stop) => return,
        }
    }
}

/// Claims the next due delivery (due by `cutoff` when given, else now).
async fn claim(
    inner: &Inner,
    worker: &str,
    cutoff: Option<time::OffsetDateTime>,
) -> Result<Option<Claimed>, Error> {
    let lease = i64::try_from(inner.config.lease_secs).unwrap_or(i64::MAX);
    let row = sqlx::query!(
        r#"
        WITH claimed AS (
            UPDATE bus.deliveries d
            SET status = 'running', attempts = d.attempts + 1,
                locked_until = now() + make_interval(secs => $2::float8), locked_by = $3
            WHERE d.id = (
                SELECT c.id
                FROM bus.deliveries c
                JOIN bus.subscriptions s ON s.name = c.subscription
                WHERE c.status IN ('pending', 'failed')
                  AND c.next_attempt_at <= coalesce($4, now())
                  AND s.status = 'active'
                  AND c.subscription = ANY($1)
                  AND (c.key IS NULL OR NOT EXISTS (
                      SELECT 1 FROM bus.deliveries e
                      WHERE e.subscription = c.subscription AND e.key = c.key AND e.id < c.id
                        AND e.status NOT IN ('done', 'skipped')))
                ORDER BY c.next_attempt_at, c.id
                LIMIT 1
                FOR UPDATE OF c SKIP LOCKED)
            RETURNING d.id, d.message_id, d.subscription, d.attempts
        ), attempt AS (
            INSERT INTO bus.attempts (delivery_id, n, worker)
            SELECT id, attempts, $3 FROM claimed
        )
        SELECT c.id AS "id!", c.subscription AS "subscription!", c.attempts AS "attempts!",
               m.id AS "message_id!", m.topic AS "topic!", m.key, m.payload AS "payload!",
               m.headers AS "headers!", m.correlation_id AS "correlation_id!", m.causation_id,
               m.published_at AS "published_at!"
        FROM claimed c JOIN bus.messages m ON m.id = c.message_id
        "#,
        &inner.names,
        lease as f64,
        worker,
        cutoff,
    )
    .fetch_optional(&inner.pool)
    .await?;
    Ok(row.map(|r| Claimed {
        delivered: Delivered {
            delivery_id: r.id,
            subscription: r.subscription,
            attempt: r.attempts,
            message_id: r.message_id,
            topic: r.topic,
            key: r.key,
            payload: r.payload,
            headers: r.headers,
            correlation_id: r.correlation_id,
            causation_id: r.causation_id,
            published_at: r.published_at,
        },
    }))
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

async fn process(inner: &Arc<Inner>, c: Claimed) {
    let d = c.delivered;
    let (id, attempt) = (d.delivery_id, d.attempt);
    let span = tracing::info_span!(
        "bus.handle",
        delivery_id = id,
        message_id = %d.message_id,
        correlation_id = %d.correlation_id,
        subscription = %d.subscription,
        topic = %d.topic,
        attempt
    );
    let _enter = span.enter();
    let Some(sub) = inner.subs.get(&d.subscription) else {
        // Cannot happen: claims are limited to this process's subscriptions.
        return;
    };
    let retry = sub.retry;
    let tx = match inner.pool.begin().await {
        Ok(tx) => tx,
        Err(e) => {
            fail(inner, retry, id, attempt, Failure::Retry, e.to_string()).await;
            return;
        }
    };
    let ctx = Ctx {
        tx,
        pool: inner.pool.clone(),
        publisher: inner.publisher.clone(),
        state: inner.state.clone(),
        message_id: d.message_id,
        correlation_id: d.correlation_id,
    };
    let handler = sub.handler.clone();
    let started = std::time::Instant::now();
    // Its own task, so a panic is caught and a timeout can stop it; the transaction rolls back when
    // the task is dropped.
    let mut task = tokio::spawn(async move {
        let mut ctx = ctx;
        let r = handler.call(&mut ctx, &d).await;
        (ctx, r)
    });
    let timeout = Duration::from_secs(inner.config.handler_timeout_secs);
    let joined = tokio::select! {
        r = &mut task => Some(r),
        () = tokio::time::sleep(timeout) => {
            task.abort();
            None
        }
    };
    let ms = started.elapsed().as_millis();
    match joined {
        None => {
            tracing::warn!(ms, "handler timed out");
            let msg = format!("timed out after {}s", timeout.as_secs());
            fail(inner, retry, id, attempt, Failure::Timeout, msg).await;
        }
        Some(Err(e)) => {
            tracing::error!(error = %e, "handler panicked");
            fail(
                inner,
                retry,
                id,
                attempt,
                Failure::Panic,
                format!("panicked: {e}"),
            )
            .await;
        }
        Some(Ok((ctx, Err(e)))) => {
            let _ = ctx.tx.rollback().await;
            let kind = match e {
                HandlerError::Retry(_) => Failure::Retry,
                HandlerError::Fatal(_) => Failure::Fatal,
            };
            tracing::warn!(error = %e, ms, "handler failed");
            fail(inner, retry, id, attempt, kind, e.to_string()).await;
        }
        Some(Ok((ctx, Ok(outcome)))) => match finish(inner, ctx, id, attempt, outcome).await {
            Ok(true) => tracing::debug!(ms, "handled"),
            Ok(false) => {
                tracing::warn!("delivery was taken back (lease expired) before it finished")
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not commit the handler's work");
                fail(
                    inner,
                    retry,
                    id,
                    attempt,
                    Failure::Retry,
                    format!("commit failed: {e}"),
                )
                .await;
            }
        },
    }
}

/// Marks the delivery done or skipped in the handler's transaction and commits; `false` when the
/// delivery was no longer this worker's (its work is rolled back).
async fn finish(
    inner: &Inner,
    mut ctx: Ctx,
    id: i64,
    attempt: i32,
    outcome: Outcome,
) -> Result<bool, Error> {
    let (status, result, note) = match outcome {
        Outcome::Done(v) => ("done", v, None),
        Outcome::Skip(reason) => {
            let reason = truncate(reason, inner.limits.error_bytes);
            (
                "skipped",
                Some(serde_json::json!({ "skipped": reason })),
                Some(reason),
            )
        }
    };
    let n = sqlx::query!(
        r#"
        UPDATE bus.deliveries
        SET status = $3, result = $4, last_error = NULL, locked_until = NULL, locked_by = NULL,
            finished_at = now()
        WHERE id = $1 AND status = 'running' AND attempts = $2
        "#,
        id,
        attempt,
        status,
        result,
    )
    .execute(&mut *ctx.tx)
    .await?
    .rows_affected();
    if n == 0 {
        ctx.tx.rollback().await?;
        return Ok(false);
    }
    sqlx::query!(
        r#"
        UPDATE bus.attempts SET finished_at = now(), outcome = $3, error = $4
        WHERE delivery_id = $1 AND n = $2
        "#,
        id,
        attempt,
        status,
        note,
    )
    .execute(&mut *ctx.tx)
    .await?;
    ctx.tx.commit().await?;
    Ok(true)
}

/// Records a run that did not finish: `failed` with a back-off, or `dead` when fatal or out of attempts.
async fn fail(inner: &Inner, retry: Retry, id: i64, attempt: i32, kind: Failure, error: String) {
    let error = truncate(error, inner.limits.error_bytes);
    let out_of_attempts = u32::try_from(attempt).unwrap_or(u32::MAX) >= retry.max_attempts;
    let dead = kind == Failure::Fatal || out_of_attempts;
    let status = if dead { "dead" } else { "failed" };
    let wait = retry
        .backoff(u32::try_from(attempt).unwrap_or(u32::MAX), id)
        .as_secs_f64();
    let r: Result<(), sqlx::Error> = async {
        let mut tx = inner.pool.begin().await?;
        sqlx::query!(
            r#"
            UPDATE bus.deliveries
            SET status = $3, next_attempt_at = now() + make_interval(secs => $4::float8),
                last_error = $5, locked_until = NULL, locked_by = NULL,
                finished_at = CASE WHEN $3 = 'dead' THEN now() END
            WHERE id = $1 AND status = 'running' AND attempts = $2
            "#,
            id,
            attempt,
            status,
            wait,
            error,
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            r#"
            UPDATE bus.attempts SET finished_at = now(), outcome = $3, error = $4
            WHERE delivery_id = $1 AND n = $2 AND outcome IS NULL
            "#,
            id,
            attempt,
            kind.outcome(),
            error,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
    .await;
    match r {
        Ok(()) if dead => tracing::error!(error = %error, "delivery is dead"),
        Ok(()) => {}
        // The lease expires and the beat puts it back.
        Err(e) => tracing::warn!(error = %e, "could not record the failure"),
    }
}

async fn beat(inner: Arc<Inner>, mut stop: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(Duration::from_millis(inner.config.beat_ms));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let prune_every = Duration::from_secs(inner.config.prune_every_secs);
    let mut last_prune = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            () = stopped(&mut stop) => return,
        }
        let prune = last_prune.elapsed() >= prune_every;
        match lead(&inner, prune).await {
            Ok(true) if prune => last_prune = tokio::time::Instant::now(),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "bus beat failed"),
        }
        if inner.names.is_empty() {
            continue;
        }
        match due(&inner).await {
            Ok(true) => inner.wake.notify_waiters(),
            Ok(false) => {}
            Err(e) => tracing::warn!(error = %e, "bus due check failed"),
        }
    }
}

async fn due(inner: &Inner) -> Result<bool, Error> {
    let due = sqlx::query_scalar!(
        r#"
        SELECT EXISTS (
            SELECT 1 FROM bus.deliveries d JOIN bus.subscriptions s ON s.name = d.subscription
            WHERE d.status IN ('pending', 'failed') AND d.next_attempt_at <= now()
              AND s.status = 'active' AND d.subscription = ANY($1)
        ) AS "due!"
        "#,
        &inner.names,
    )
    .fetch_one(&inner.pool)
    .await?;
    Ok(due)
}

/// The leader's part of a beat, in one transaction holding the beat's advisory lock.
async fn lead(inner: &Inner, prune: bool) -> Result<bool, Error> {
    let mut tx = inner.pool.begin().await?;
    // One leader per app: it fires the app's schedules. Expired leases and pruning are everyone's, so
    // whichever app beats does them (pruning under its own lock).
    let leader = sqlx::query_scalar!(
        r#"SELECT pg_try_advisory_xact_lock(hashtext('bus.beat.' || $1)) AS "leader!""#,
        inner.app,
    )
    .fetch_one(&mut *tx)
    .await?;
    if !leader {
        return Ok(false);
    }
    fire_schedules(inner, &mut tx).await?;
    release_leases(&mut tx).await?;
    if prune
        && sqlx::query_scalar!(
            r#"SELECT pg_try_advisory_xact_lock(hashtext('bus.prune')) AS "pruner!""#
        )
        .fetch_one(&mut *tx)
        .await?
    {
        prune_old(inner, &mut tx).await?;
    }
    tx.commit().await?;
    Ok(true)
}

async fn fire_schedules(inner: &Inner, tx: &mut sqlx::PgConnection) -> Result<(), Error> {
    let batch = i64::from(inner.config.batch_size);
    let due = sqlx::query!(
        r#"
        SELECT name, topic, payload, next_run_at AS "next_run_at!"
        FROM bus.schedules
        WHERE app = $2 AND NOT paused AND next_run_at <= now()
        ORDER BY next_run_at
        LIMIT $1
        FOR UPDATE SKIP LOCKED
        "#,
        batch,
        inner.app,
    )
    .fetch_all(&mut *tx)
    .await?;
    for s in due {
        let msg = crate::Message::new(s.topic.clone(), s.payload)
            .dedup(format!(
                "schedule:{}:{}",
                s.name,
                s.next_run_at.unix_timestamp_nanos() / 1_000_000
            ))
            .header("schedule", s.name.clone());
        let published = inner.publisher.publish(&mut *tx, msg).await?;
        sqlx::query!(
            r#"
            UPDATE bus.schedules SET
                last_run_at = now(),
                next_run_at = CASE
                    WHEN every_secs IS NULL THEN NULL
                    ELSE next_run_at + make_interval(secs => (every_secs * (floor(
                        extract(epoch FROM now() - next_run_at) / every_secs) + 1))::float8)
                END
            WHERE name = $1
            "#,
            s.name,
        )
        .execute(&mut *tx)
        .await?;
        tracing::debug!(schedule = %s.name, topic = %s.topic, message_id = %published.id, "schedule fired");
    }
    Ok(())
}

async fn release_leases(tx: &mut sqlx::PgConnection) -> Result<(), Error> {
    let released = sqlx::query!(
        r#"
        WITH expired AS (
            UPDATE bus.deliveries d SET
                status = CASE WHEN d.attempts >= s.max_attempts THEN 'dead' ELSE 'failed' END,
                next_attempt_at = now(),
                last_error = 'lease expired',
                locked_until = NULL, locked_by = NULL,
                finished_at = CASE WHEN d.attempts >= s.max_attempts THEN now() END
            FROM bus.subscriptions s
            WHERE s.name = d.subscription AND d.status = 'running' AND d.locked_until < now()
            RETURNING d.id, d.attempts
        )
        UPDATE bus.attempts a SET outcome = 'lease_expired', error = 'lease expired', finished_at = now()
        FROM expired e
        WHERE a.delivery_id = e.id AND a.n = e.attempts AND a.outcome IS NULL
        "#
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if released > 0 {
        tracing::warn!(released, "released deliveries whose lease expired");
    }
    Ok(())
}

async fn prune_old(inner: &Inner, tx: &mut sqlx::PgConnection) -> Result<(), Error> {
    let days = i32::try_from(inner.config.retention_days).unwrap_or(i32::MAX);
    let batch = i64::from(inner.config.batch_size);
    let messages = sqlx::query!(
        r#"
        DELETE FROM bus.messages WHERE id IN (
            SELECT m.id FROM bus.messages m
            WHERE m.published_at < now() - make_interval(days => $1)
              AND NOT EXISTS (
                  SELECT 1 FROM bus.deliveries d
                  WHERE d.message_id = m.id
                    AND (d.status NOT IN ('done', 'skipped')
                         OR d.finished_at >= now() - make_interval(days => $1)))
            LIMIT $2)
        "#,
        days,
        batch,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query!(
        "DELETE FROM bus.admin_log WHERE at < now() - make_interval(days => $1)",
        days
    )
    .execute(&mut *tx)
    .await?;
    if messages > 0 {
        tracing::debug!(messages, "pruned old bus messages");
    }
    Ok(())
}
