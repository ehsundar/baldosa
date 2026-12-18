//! Schedules: a message published every N seconds, or once at a time, fired by the beat.
//!
//! Code schedules are declared with [`crate::Builder::schedule`]; the functions here create
//! schedules at run time (e.g. "remind at 09:00"), which stay until [`unschedule`]d.

use std::time::Duration;

use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::{Error, names};

/// Every `n` seconds; the first run is one period after the schedule is first declared. Missed runs
/// (the app was down) are not caught up: the next run is the next whole period after now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every(pub Duration);

impl Every {
    pub fn secs(n: u64) -> Self {
        Self(Duration::from_secs(n))
    }
}

/// Once at a time (a run in the past fires at the next beat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Once(pub OffsetDateTime);

impl Once {
    pub fn at(t: OffsetDateTime) -> Self {
        Self(t)
    }
}

/// When a schedule runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Every(Every),
    Once(Once),
}

impl From<Every> for When {
    fn from(e: Every) -> Self {
        Self::Every(e)
    }
}

impl From<Once> for When {
    fn from(o: Once) -> Self {
        Self::Once(o)
    }
}

impl When {
    pub(crate) fn parts(self) -> Result<(Option<i64>, Option<OffsetDateTime>), Error> {
        match self {
            Self::Every(Every(d)) => {
                let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
                if secs == 0 {
                    return Err(Error::Config(
                        "a schedule's period must be at least a second".into(),
                    ));
                }
                Ok((Some(secs), None))
            }
            Self::Once(Once(t)) => Ok((None, Some(t))),
        }
    }
}

pub(crate) async fn upsert(
    conn: &mut PgConnection,
    app: &str,
    name: &str,
    topic: &str,
    payload: &Value,
    when: When,
    source: &str,
) -> Result<(), Error> {
    if !names::is_name(name) {
        return Err(Error::InvalidName(name.to_owned()));
    }
    if !names::is_topic(topic) {
        return Err(Error::InvalidName(topic.to_owned()));
    }
    if !names::owns(app, name) {
        return Err(Error::InvalidName(name.to_owned()));
    }
    if !names::owns(app, topic) {
        return Err(Error::NotOwner {
            app: app.to_owned(),
            topic: topic.to_owned(),
        });
    }
    let (every, run_at) = when.parts()?;
    // A changed period or time restarts the schedule; otherwise its next run is kept.
    sqlx::query!(
        r#"
        INSERT INTO bus.schedules (name, topic, payload, every_secs, run_at, next_run_at, source, app)
        VALUES ($1, $2, $3, $4::bigint, $5::timestamptz,
                coalesce($5::timestamptz, now() + make_interval(secs => $4::bigint::float8)), $6, $7)
        ON CONFLICT (name) DO UPDATE SET
            topic = EXCLUDED.topic,
            payload = EXCLUDED.payload,
            source = EXCLUDED.source,
            next_run_at = CASE
                WHEN bus.schedules.every_secs IS NOT DISTINCT FROM EXCLUDED.every_secs
                     AND bus.schedules.run_at IS NOT DISTINCT FROM EXCLUDED.run_at
                THEN bus.schedules.next_run_at
                ELSE EXCLUDED.next_run_at END,
            every_secs = EXCLUDED.every_secs,
            run_at = EXCLUDED.run_at,
            updated_at = CASE
                WHEN (bus.schedules.topic, bus.schedules.payload, bus.schedules.every_secs, bus.schedules.run_at)
                     IS NOT DISTINCT FROM (EXCLUDED.topic, EXCLUDED.payload, EXCLUDED.every_secs, EXCLUDED.run_at)
                THEN bus.schedules.updated_at ELSE now() END
        "#,
        name,
        topic,
        payload,
        every,
        run_at,
        source,
        app,
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Creates or replaces app `app`'s run-time schedule `<app>.<name>`: publish `topic` (one of the app's
/// own) with `payload` `when`.
pub async fn schedule(
    conn: &mut PgConnection,
    app: &str,
    name: &str,
    topic: &str,
    payload: Value,
    when: impl Into<When>,
) -> Result<(), Error> {
    let name = format!("{app}.{name}");
    upsert(conn, app, &name, topic, &payload, when.into(), "runtime").await
}

/// Removes app `app`'s run-time schedule `<app>.<name>`; `false` when there was none. Code schedules go
/// away when they are no longer declared.
pub async fn unschedule(conn: &mut PgConnection, app: &str, name: &str) -> Result<bool, Error> {
    let name = format!("{app}.{name}");
    let n = sqlx::query!(
        "DELETE FROM bus.schedules WHERE name = $1 AND source = 'runtime'",
        name
    )
    .execute(conn)
    .await?
    .rows_affected();
    Ok(n > 0)
}
