//! Reports about listings (migrations 0010 and 0032) and the admin queue.

use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

/// Files a report; `false` when the member already has an open report on the listing. Without a member
/// (`None`) every report is a new one.
pub async fn insert(
    db: impl PgExecutor<'_>,
    id: Uuid,
    listing: Uuid,
    reporter: Option<Uuid>,
    kind: &str,
    reason: &str,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "INSERT INTO reports (id, listing_id, reporter_id, kind, reason) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (listing_id, reporter_id) WHERE status = 'open' DO NOTHING",
        id,
        listing,
        reporter,
        kind,
        reason
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// A report with what the admin screens show about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub id: Uuid,
    pub listing_id: Uuid,
    pub listing_title: String,
    /// `visible` · `hidden`.
    pub listing_moderation: String,
    pub owner_id: Uuid,
    pub owner_name: String,
    /// `None`: somebody who was not signed in.
    pub reporter_id: Option<Uuid>,
    pub reporter_name: String,
    /// What is wrong with it ([`crate::ui::screens::report::KINDS`]), and what they added.
    pub kind: String,
    pub reason: String,
    /// `open` · `resolved`.
    pub status: String,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
}

/// Open reports, oldest first, after report `after` if given.
pub async fn open(
    db: impl PgExecutor<'_>,
    after: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Report>, sqlx::Error> {
    sqlx::query_as!(
        Report,
        r#"SELECT r.id, r.listing_id, l.title AS listing_title, l.moderation AS listing_moderation,
                  l.owner_id, coalesce(o.display_name, 'Member') AS "owner_name!", r.reporter_id,
                  CASE WHEN r.reporter_id IS NULL THEN 'Somebody who was not signed in'
                       ELSE coalesce(u.display_name, 'Member') END AS "reporter_name!",
                  r.kind, r.reason, r.status, r.created_at, r.resolved_at
           FROM reports r
           JOIN listings l ON l.id = r.listing_id
           LEFT JOIN people o ON o.id = l.owner_id
           LEFT JOIN people u ON u.id = r.reporter_id
           WHERE r.status = 'open' AND ($1::uuid IS NULL OR r.id > $1)
           ORDER BY r.id LIMIT $2"#,
        after,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Report>, sqlx::Error> {
    sqlx::query_as!(
        Report,
        r#"SELECT r.id, r.listing_id, l.title AS listing_title, l.moderation AS listing_moderation,
                  l.owner_id, coalesce(o.display_name, 'Member') AS "owner_name!", r.reporter_id,
                  CASE WHEN r.reporter_id IS NULL THEN 'Somebody who was not signed in'
                       ELSE coalesce(u.display_name, 'Member') END AS "reporter_name!",
                  r.kind, r.reason, r.status, r.created_at, r.resolved_at
           FROM reports r
           JOIN listings l ON l.id = r.listing_id
           LEFT JOIN people o ON o.id = l.owner_id
           LEFT JOIN people u ON u.id = r.reporter_id
           WHERE r.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// Resolves one open report; `None` if it does not exist, `Some(false)` if it was already resolved.
pub async fn resolve(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    by: Option<Uuid>,
) -> Result<Option<bool>, sqlx::Error> {
    let db = &mut *conn;
    let changed = sqlx::query!(
        "UPDATE reports SET status = 'resolved', resolved_at = now(), resolved_by = $2
         WHERE id = $1 AND status = 'open'",
        id,
        by
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1;
    if changed {
        return Ok(Some(true));
    }
    let exists = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM reports WHERE id = $1) AS "e!""#,
        id
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(exists.then_some(false))
}

/// Resolves every open report on `listing` (it was hidden); returns how many.
pub async fn resolve_all_of_listing(
    db: impl PgExecutor<'_>,
    listing: Uuid,
    by: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE reports SET status = 'resolved', resolved_at = now(), resolved_by = $2
         WHERE listing_id = $1 AND status = 'open'",
        listing,
        by
    )
    .execute(db)
    .await?
    .rows_affected())
}
