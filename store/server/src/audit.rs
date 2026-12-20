//! The audit log: every admin action and every coin movement an app asked for, in the transaction that
//! made it. `actor` is null for the CLI and apps (who goes in `details`).

use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

pub async fn record(
    conn: &mut PgConnection,
    actor: Option<Uuid>,
    action: &str,
    details: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO audit_log (actor_id, action, details) VALUES ($1, $2, $3)",
        actor,
        action,
        details
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// An entry as the admin overview lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub action: String,
    pub details: Value,
    pub actor_email: Option<String>,
    pub created_at: OffsetDateTime,
}

pub async fn recent(db: &sqlx::PgPool, limit: i64) -> Result<Vec<Entry>, sqlx::Error> {
    sqlx::query_as!(
        Entry,
        r#"SELECT a.action, a.details, u.email AS "actor_email?", a.created_at
             FROM audit_log a LEFT JOIN people u ON u.id = a.actor_id
            ORDER BY a.id DESC LIMIT $1"#,
        limit
    )
    .fetch_all(db)
    .await
}
