//! The admin audit log (`tiles/docs/coins-and-rentals.md` §7): append-only.

use sqlx::{PgExecutor, types::Json};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub actor_id: Option<Uuid>,
    /// The actor's display name; `None` for the CLI.
    pub actor_name: Option<String>,
    pub action: String,
    pub details: serde_json::Value,
    pub created_at: OffsetDateTime,
}

/// Records an admin action. `actor` is `None` for the CLI.
pub async fn record(
    db: impl PgExecutor<'_>,
    actor: Option<Uuid>,
    action: &str,
    details: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO audit_log (actor_id, action, details) VALUES ($1, $2, $3)",
        actor,
        action,
        Json(details) as _
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Whether an entry `action` already records wallet transfer `transfer_id` (a replayed grant).
pub async fn exists_for_transfer(
    db: impl PgExecutor<'_>,
    action: &str,
    transfer_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM audit_log
                           WHERE action = $1 AND details->>'transfer_id' = $2::uuid::text) AS "exists!""#,
        action,
        transfer_id
    )
    .fetch_one(db)
    .await
}

/// Newest first, older than entry `before` if given.
pub async fn list(
    db: impl PgExecutor<'_>,
    before: Option<i64>,
    limit: i64,
) -> Result<Vec<Entry>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"SELECT a.id, a.actor_id, u.display_name AS "actor_name?", a.action,
                  a.details AS "details: Json<serde_json::Value>", a.created_at
           FROM audit_log a LEFT JOIN members u ON u.user_id = a.actor_id
           WHERE ($1::bigint IS NULL OR a.id < $1)
           ORDER BY a.id DESC LIMIT $2"#,
        before,
        limit
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| Entry {
        id: r.id,
        actor_id: r.actor_id,
        actor_name: r.actor_name,
        action: r.action,
        details: r.details.0,
        created_at: r.created_at,
    })
    .collect())
}
