//! Stored UI action results keyed by `(user, action, Idempotency-Key)` (migrations 0009 and 0012,
//! `docs/12-server-driven-ui.md` §4.3). Every claim carries a fresh `claim_id`; [`store`] and
//! [`release`] only touch the row while it still holds that claim, so a request whose abandoned claim
//! was taken over cannot overwrite or delete the newer one.

use sqlx::{PgExecutor, types::Json};
use uuid::Uuid;

/// What a request finds when it tries to claim its key.
#[derive(Debug, Clone, PartialEq)]
pub enum Claim {
    /// The key is ours under this claim id: run the action, then [`store`] its result (or
    /// [`release`] on failure) with the same id.
    Claimed(Uuid),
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
    let claim_id = Uuid::now_v7();
    let claimed = sqlx::query_scalar!(
        r#"INSERT INTO action_idempotency (user_id, action_id, key, request_hash, claim_id)
           VALUES ($1, $2, $3, $4, $7)
           ON CONFLICT (user_id, action_id, key) DO UPDATE
             SET request_hash = EXCLUDED.request_hash, result = NULL, created_at = now(),
                 claim_id = EXCLUDED.claim_id
             WHERE action_idempotency.created_at < now() - make_interval(secs => $5::bigint)
                OR (action_idempotency.result IS NULL
                    AND action_idempotency.created_at < now() - make_interval(secs => $6::bigint))
           RETURNING claim_id"#,
        user,
        action,
        key,
        hash,
        ttl_secs,
        claim_secs,
        claim_id
    )
    .fetch_optional(db)
    .await?;
    if let Some(id) = claimed {
        return Ok(Claim::Claimed(id));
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

/// Stores the result of a claimed request; `false` (nothing written) when the claim was taken over.
pub async fn store(
    db: impl PgExecutor<'_>,
    user: Uuid,
    action: &str,
    key: &str,
    claim_id: Uuid,
    result: &serde_json::Value,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE action_idempotency SET result = $5
         WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4",
        user,
        action,
        key,
        claim_id,
        Json(result) as _
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// Releases a claim whose request failed (transport error), so a retry runs again; `false` (nothing
/// deleted) when the claim was taken over.
pub async fn release(
    db: impl PgExecutor<'_>,
    user: Uuid,
    action: &str,
    key: &str,
    claim_id: Uuid,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM action_idempotency
         WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4 AND result IS NULL",
        user,
        action,
        key,
        claim_id
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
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
