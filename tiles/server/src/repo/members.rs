//! Members (`tiles/docs/data-model.md`, `tiles/docs/auth.md`, ADR-0037): what only Baldosa knows about
//! a person (Baldosa's own suspension), keyed by the platform user id. Who they are (email, name,
//! picture) is in the people cache ([`super::people`]); Baldosa keeps no users table.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// A member row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub user_id: Uuid,
    /// Not suspended in Baldosa.
    pub active: bool,
}

struct Row {
    user_id: Uuid,
    suspended: bool,
}

impl From<Row> for Member {
    fn from(r: Row) -> Self {
        Self {
            user_id: r.user_id,
            active: !r.suspended,
        }
    }
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Member>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        r#"SELECT user_id, suspended_at IS NOT NULL AS "suspended!"
             FROM members WHERE user_id = $1"#,
        id
    )
    .fetch_optional(db)
    .await?
    .map(Member::from))
}

/// Locks the member for an update in the caller's transaction (also how one member's rentals
/// serialise).
pub async fn lock(conn: &mut PgConnection, id: Uuid) -> Result<Option<Member>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        r#"SELECT user_id, suspended_at IS NOT NULL AS "suspended!"
             FROM members WHERE user_id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(Member::from))
}

/// Inserts the member for a platform id, unless a concurrent request created it first (`None`).
pub async fn insert(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Member>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        r#"INSERT INTO members (user_id) VALUES ($1)
           ON CONFLICT (user_id) DO NOTHING
           RETURNING user_id, suspended_at IS NOT NULL AS "suspended!""#,
        id,
    )
    .fetch_optional(db)
    .await?
    .map(Member::from))
}

/// Forgets an erased person: the member, their pictures at the next clean-up, and that it was they who
/// reported something.
pub async fn forget(conn: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE reports SET reporter_id = NULL WHERE reporter_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "UPDATE images SET unreferenced_since = '2000-01-01T00:00:00Z'
          WHERE owner_id = $1 AND unreferenced_since IS NOT NULL",
        id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!("DELETE FROM action_idempotency WHERE user_id = $1", id)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM members WHERE user_id = $1", id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// A member as the admin screens list them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSummary {
    pub id: Uuid,
    /// From the people cache; the id when the cache does not know them yet.
    pub email: String,
    /// The platform name (ADR-0043).
    pub display_name: String,
    /// Not suspended in Baldosa.
    pub active: bool,
    /// Suspended on the platform (identity), as far as the people cache knows.
    pub platform_suspended: bool,
    pub created_at: OffsetDateTime,
}

struct SummaryRow {
    id: Uuid,
    email: String,
    display_name: String,
    suspended: bool,
    platform_suspended: bool,
    created_at: OffsetDateTime,
}

impl From<SummaryRow> for UserSummary {
    fn from(r: SummaryRow) -> Self {
        Self {
            id: r.id,
            email: r.email,
            display_name: r.display_name,
            active: !r.suspended,
            platform_suspended: r.platform_suspended,
            created_at: r.created_at,
        }
    }
}

/// Escapes `%`, `_` and `\` for a `LIKE … ESCAPE '\'` pattern.
fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Members whose email or name contains `query` (case-insensitive; empty = everyone), newest
/// first, older than member `before` if given.
pub async fn search(
    db: impl PgExecutor<'_>,
    query: &str,
    before: Option<Uuid>,
    limit: i64,
) -> Result<Vec<UserSummary>, sqlx::Error> {
    let pattern = format!("%{}%", like_escape(&query.to_lowercase()));
    Ok(sqlx::query_as!(
        SummaryRow,
        r#"SELECT m.user_id AS id, coalesce(p.email, m.user_id::text) AS "email!",
                  coalesce(p.display_name, 'Member') AS "display_name!",
                  m.suspended_at IS NOT NULL AS "suspended!",
                  coalesce(p.status = 'suspended', false) AS "platform_suspended!", m.created_at
             FROM members m LEFT JOIN people p ON p.id = m.user_id
            WHERE (lower(coalesce(p.email, '')) LIKE $1 ESCAPE '\'
                   OR lower(coalesce(p.display_name, '')) LIKE $1 ESCAPE '\')
              AND ($2::uuid IS NULL OR m.user_id < $2)
            ORDER BY m.user_id DESC LIMIT $3"#,
        pattern,
        before,
        limit
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(UserSummary::from)
    .collect())
}

pub async fn summary(
    db: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<UserSummary>, sqlx::Error> {
    Ok(sqlx::query_as!(
        SummaryRow,
        r#"SELECT m.user_id AS id, coalesce(p.email, m.user_id::text) AS "email!",
                  coalesce(p.display_name, 'Member') AS "display_name!",
                  m.suspended_at IS NOT NULL AS "suspended!",
                  coalesce(p.status = 'suspended', false) AS "platform_suspended!", m.created_at
             FROM members m LEFT JOIN people p ON p.id = m.user_id
            WHERE m.user_id = $1"#,
        id
    )
    .fetch_optional(db)
    .await?
    .map(UserSummary::from))
}

/// The member with this email (case-insensitive, from the people cache), as the admin CLI addresses
/// people.
pub async fn by_email(
    db: impl PgExecutor<'_>,
    email: &str,
) -> Result<Option<UserSummary>, sqlx::Error> {
    Ok(sqlx::query_as!(
        SummaryRow,
        r#"SELECT m.user_id AS id, p.email, p.display_name AS "display_name!",
                  m.suspended_at IS NOT NULL AS "suspended!",
                  p.status = 'suspended' AS "platform_suspended!", m.created_at
             FROM members m JOIN people p ON p.id = m.user_id
            WHERE lower(p.email) = lower($1)
            ORDER BY m.created_at, m.user_id LIMIT 1"#,
        email.trim()
    )
    .fetch_optional(db)
    .await?
    .map(UserSummary::from))
}

/// Suspends or restores the member in Baldosa; `None` if there is no such member, else whether it
/// changed.
pub async fn set_active(
    conn: &mut PgConnection,
    id: Uuid,
    active: bool,
    by: Option<Uuid>,
) -> Result<Option<bool>, sqlx::Error> {
    let Some(suspended) = sqlx::query_scalar!(
        r#"SELECT suspended_at IS NOT NULL AS "s!" FROM members WHERE user_id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    if suspended != active {
        return Ok(Some(false));
    }
    sqlx::query!(
        "UPDATE members
            SET suspended_at = CASE WHEN $2 THEN NULL ELSE now() END,
                suspended_by = CASE WHEN $2 THEN NULL ELSE $3::uuid END
          WHERE user_id = $1",
        id,
        active,
        by
    )
    .execute(&mut *conn)
    .await?;
    Ok(Some(true))
}
