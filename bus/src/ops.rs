//! Repairs by hand: replay or skip deliveries (one, or every one matching a filter), pause and resume
//! subscriptions and schedules, run a schedule now. Each is recorded in `bus.admin_log` in the same
//! transaction, with the actor the app names (a user id, `cli`, …).

use sqlx::{PgConnection, PgPool};

use crate::{Error, inspect::DeliveryFilter, names};

async fn log(
    conn: &mut PgConnection,
    actor: &str,
    action: &str,
    target: &str,
    note: Option<&str>,
) -> Result<(), Error> {
    sqlx::query!(
        "INSERT INTO bus.admin_log (actor, action, target, note) VALUES ($1, $2, $3, $4)",
        actor,
        action,
        target,
        note,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Runs a `dead` or `failed` delivery again now (one more attempt, same delivery id); `false` when it
/// is in another state or gone.
pub async fn replay(
    pool: &PgPool,
    actor: &str,
    delivery: i64,
    note: Option<&str>,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        r#"
        UPDATE bus.deliveries SET status = 'pending', next_attempt_at = now(), finished_at = NULL
        WHERE id = $1 AND status IN ('dead', 'failed')
        "#,
        delivery
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        log(
            &mut tx,
            actor,
            "replay",
            &format!("delivery:{delivery}"),
            note,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}

/// Replays every `dead` (or, with `status = failed`, every failed) delivery matching `filter`; returns
/// how many. The filter's status must be `dead` or `failed`.
pub async fn replay_matching(
    pool: &PgPool,
    actor: &str,
    filter: &DeliveryFilter,
) -> Result<u64, Error> {
    let status = filter.status.clone().unwrap_or_else(|| "dead".to_owned());
    if status != "dead" && status != "failed" {
        return Err(Error::InvalidName(status));
    }
    if let Some(p) = &filter.topic
        && !names::is_pattern(p)
    {
        return Err(Error::InvalidName(p.clone()));
    }
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        r#"
        UPDATE bus.deliveries d SET status = 'pending', next_attempt_at = now(), finished_at = NULL
        FROM bus.messages m
        WHERE m.id = d.message_id
          AND d.status = $1
          AND ($2::text IS NULL OR d.subscription = $2)
          AND ($3::text IS NULL OR bus.topic_matches($3, m.topic))
          AND ($4::text IS NULL OR split_part(d.subscription, '.', 1) = $4)
        "#,
        status,
        filter.subscription,
        filter.topic,
        filter.app,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        let target = format!(
            "deliveries:{status}:{}:{}:{}",
            filter.app.as_deref().unwrap_or("*"),
            filter.subscription.as_deref().unwrap_or("*"),
            filter.topic.as_deref().unwrap_or("#")
        );
        log(
            &mut tx,
            actor,
            "replay_matching",
            &target,
            Some(&format!("{n} deliveries")),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n)
}

/// Gives up on a `pending`, `failed` or `dead` delivery (it becomes `skipped`, unblocking its key);
/// `false` when it is in another state or gone.
pub async fn skip(
    pool: &PgPool,
    actor: &str,
    delivery: i64,
    note: Option<&str>,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        r#"
        UPDATE bus.deliveries
        SET status = 'skipped', finished_at = now(),
            result = jsonb_build_object('skipped_by', $2::text, 'note', $3::text)
        WHERE id = $1 AND status IN ('pending', 'failed', 'dead')
        "#,
        delivery,
        actor,
        note,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        log(
            &mut tx,
            actor,
            "skip",
            &format!("delivery:{delivery}"),
            note,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}

/// Stops (`paused = true`) or restarts a subscription's deliveries; they still queue while paused.
/// `false` when it was already so, retired or unknown.
pub async fn set_subscription_paused(
    pool: &PgPool,
    actor: &str,
    name: &str,
    paused: bool,
) -> Result<bool, Error> {
    let (from, to) = if paused {
        ("active", "paused")
    } else {
        ("paused", "active")
    };
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        "UPDATE bus.subscriptions SET status = $3, updated_at = now() WHERE name = $1 AND status = $2",
        name,
        from,
        to,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        let action = if paused {
            "subscription.pause"
        } else {
            "subscription.resume"
        };
        log(
            &mut tx,
            actor,
            action,
            &format!("subscription:{name}"),
            None,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}

/// Pauses or resumes a schedule; `false` when it was already so or unknown. A resumed periodic
/// schedule runs at its next period, without catching up.
pub async fn set_schedule_paused(
    pool: &PgPool,
    actor: &str,
    name: &str,
    paused: bool,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        r#"
        UPDATE bus.schedules SET paused = $2, updated_at = now(),
            next_run_at = CASE
                WHEN NOT $2 AND every_secs IS NOT NULL AND next_run_at < now()
                THEN now() + make_interval(secs => every_secs::float8)
                ELSE next_run_at END
        WHERE name = $1 AND paused <> $2
        "#,
        name,
        paused,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        let action = if paused {
            "schedule.pause"
        } else {
            "schedule.resume"
        };
        log(&mut tx, actor, action, &format!("schedule:{name}"), None).await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}

/// Fires a schedule at the next beat (a finished `Once` one too). A paused schedule stays paused:
/// resume it first. `false` when unknown or paused.
pub async fn run_schedule_now(pool: &PgPool, actor: &str, name: &str) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        "UPDATE bus.schedules SET next_run_at = now(), updated_at = now() WHERE name = $1 AND NOT paused",
        name
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        log(
            &mut tx,
            actor,
            "schedule.run",
            &format!("schedule:{name}"),
            None,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}
