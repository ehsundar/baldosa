//! Stored UI action results keyed by `(user, action, Idempotency-Key)` (migration 0008,
//! `docs/12-server-driven-ui.md` §4.3).

use sqlx::{PgExecutor, types::Json};
use uuid::Uuid;

/// What a request finds when it tries to claim its key.
#[derive(Debug, Clone, PartialEq)]
pub enum Claim {
    /// The key is ours: run the action, then [`store`] its result (or [`release`] on failure).
    Claimed,
    /// The same request already finished: replay this result.
    Done(serde_json::Value),
    /// The same request is still running.
    InProgress,
    /// The key was used for a different request.
    Conflict,
}

/// Claims the key for this request. Expired records (older than `ttl_secs`) and abandoned claims
/// (unfinished after `claim_secs`) are taken over.
pub async fn claim(
    db: impl PgExecutor<'_> + Copy,
    user: Uuid,
    action: &str,
    key: &str,
    hash: &[u8],
    ttl_secs: i64,
    claim_secs: i64,
) -> Result<Claim, sqlx::Error> {
    let claimed = sqlx::query_scalar!(
        r#"INSERT INTO action_idempotency (user_id, action_id, key, request_hash)
           VALUES ($1, $2, $3, $4)
           ON CONFLICT (user_id, action_id, key) DO UPDATE
             SET request_hash = EXCLUDED.request_hash, result = NULL, created_at = now()
             WHERE action_idempotency.created_at < now() - make_interval(secs => $5::bigint)
                OR (action_idempotency.result IS NULL
                    AND action_idempotency.created_at < now() - make_interval(secs => $6::bigint))
           RETURNING true AS "claimed!""#,
        user,
        action,
        key,
        hash,
        ttl_secs,
        claim_secs
    )
    .fetch_optional(db)
    .await?;
    if claimed.is_some() {
        return Ok(Claim::Claimed);
    }
    let Some(row) = sqlx::query!(
        r#"SELECT request_hash, result AS "result: Json<serde_json::Value>"
           FROM action_idempotency WHERE user_id = $1 AND action_id = $2 AND key = $3"#,
        user,
        action,
        key
    )
    .fetch_optional(db)
    .await?
    else {
        // Swept between the two statements: nothing to replay, the caller may simply retry.
        return Ok(Claim::InProgress);
    };
    Ok(if row.request_hash != hash {
        Claim::Conflict
    } else {
        match row.result {
            Some(Json(v)) => Claim::Done(v),
            None => Claim::InProgress,
        }
    })
}

/// Stores the result of a claimed request.
pub async fn store(
    db: impl PgExecutor<'_>,
    user: Uuid,
    action: &str,
    key: &str,
    result: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE action_idempotency SET result = $4
         WHERE user_id = $1 AND action_id = $2 AND key = $3",
        user,
        action,
        key,
        Json(result) as _
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Releases a claim whose request failed (transport error), so a retry runs again.
pub async fn release(
    db: impl PgExecutor<'_>,
    user: Uuid,
    action: &str,
    key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM action_idempotency
         WHERE user_id = $1 AND action_id = $2 AND key = $3 AND result IS NULL",
        user,
        action,
        key
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes records older than `ttl_secs`; returns how many.
pub async fn sweep(db: impl PgExecutor<'_>, ttl_secs: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM action_idempotency WHERE created_at < now() - make_interval(secs => $1::bigint)",
        ttl_secs
    )
    .execute(db)
    .await?
    .rows_affected())
}
