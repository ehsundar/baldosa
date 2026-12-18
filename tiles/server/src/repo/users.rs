//! Users (`tiles/docs/data-model.md`, `tiles/docs/auth.md`): sign-in upserts and profile edits.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// `users.role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Member,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Admin => "admin",
        }
    }

    /// Unknown values (impossible under the `CHECK`) read as the less privileged role.
    pub fn parse(s: &str) -> Self {
        if s == "admin" {
            Self::Admin
        } else {
            Self::Member
        }
    }
}

/// A user row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub role: Role,
    pub active: bool,
}

struct Row {
    id: Uuid,
    email: String,
    display_name: String,
    avatar_url: Option<String>,
    role: String,
    status: String,
}

impl From<Row> for User {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            email: r.email,
            display_name: r.display_name,
            avatar_url: r.avatar_url,
            role: Role::parse(&r.role),
            active: r.status == "active",
        }
    }
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "SELECT id, email, display_name, avatar_url, role, status FROM users WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await?
    .map(User::from))
}

/// Locks the user with this (platform) id for an update in the caller's transaction.
pub async fn lock(conn: &mut PgConnection, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "SELECT id, email, display_name, avatar_url, role, status FROM users WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(User::from))
}

/// Inserts the user for a platform id, unless a concurrent request created it first (`None`; the
/// caller then locks and updates that row instead).
pub async fn insert(
    db: impl PgExecutor<'_>,
    id: Uuid,
    email: &str,
    display_name: &str,
    avatar_url: Option<&str>,
    role: Role,
) -> Result<Option<User>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "INSERT INTO users (id, email, display_name, avatar_url, role)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (id) DO NOTHING
         RETURNING id, email, display_name, avatar_url, role, status",
        id,
        email,
        display_name,
        avatar_url,
        role.as_str()
    )
    .fetch_optional(db)
    .await?
    .map(User::from))
}

/// Brings stored roles in line with `auth.admin_emails` (start-up): admins whose email is no longer
/// listed become members; users whose email is listed become admins. Returns `(promoted, demoted)`.
pub async fn sync_admin_roles(
    db: impl PgExecutor<'_>,
    admin_emails: &[String],
) -> Result<(u64, u64), sqlx::Error> {
    let emails: Vec<String> = admin_emails
        .iter()
        .map(|e| e.trim().to_lowercase())
        .collect();
    let row = sqlx::query!(
        r#"WITH changed AS (
             UPDATE users
             SET role = CASE WHEN lower(email) = ANY($1) THEN 'admin' ELSE 'member' END
             WHERE (role = 'member' AND lower(email) = ANY($1))
                OR (role = 'admin' AND NOT (lower(email) = ANY($1)))
             RETURNING role
           )
           SELECT COUNT(*) FILTER (WHERE role = 'admin') AS "promoted!",
                  COUNT(*) FILTER (WHERE role = 'member') AS "demoted!"
           FROM changed"#,
        &emails
    )
    .fetch_one(db)
    .await?;
    Ok((
        u64::try_from(row.promoted).unwrap_or(0),
        u64::try_from(row.demoted).unwrap_or(0),
    ))
}

/// Refreshes what the platform identity owns: email, avatar and role. The display name belongs to
/// the user and is left alone.
pub async fn update_from_identity(
    db: impl PgExecutor<'_>,
    id: Uuid,
    email: &str,
    avatar_url: Option<&str>,
    role: Role,
) -> Result<User, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "UPDATE users SET email = $2, avatar_url = $3, role = $4
         WHERE id = $1
         RETURNING id, email, display_name, avatar_url, role, status",
        id,
        email,
        avatar_url,
        role.as_str()
    )
    .fetch_one(db)
    .await?
    .into())
}

/// Sets the display name; `false` if the user does not exist.
pub async fn set_display_name(
    db: impl PgExecutor<'_>,
    id: Uuid,
    display_name: &str,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query!(
        "UPDATE users SET display_name = $2 WHERE id = $1",
        id,
        display_name
    )
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// A user as the admin screens list them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSummary {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub role: Role,
    pub active: bool,
    pub created_at: OffsetDateTime,
}

struct SummaryRow {
    id: Uuid,
    email: String,
    display_name: String,
    role: String,
    status: String,
    created_at: OffsetDateTime,
}

impl From<SummaryRow> for UserSummary {
    fn from(r: SummaryRow) -> Self {
        Self {
            id: r.id,
            email: r.email,
            display_name: r.display_name,
            role: Role::parse(&r.role),
            active: r.status == "active",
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

/// Users whose email or display name contains `query` (case-insensitive; empty = everyone), newest
/// first, older than user `before` if given.
pub async fn search(
    db: impl PgExecutor<'_>,
    query: &str,
    before: Option<Uuid>,
    limit: i64,
) -> Result<Vec<UserSummary>, sqlx::Error> {
    let pattern = format!("%{}%", like_escape(&query.to_lowercase()));
    Ok(sqlx::query_as!(
        SummaryRow,
        r"SELECT id, email, display_name, role, status, created_at FROM users
          WHERE (lower(email) LIKE $1 ESCAPE '\' OR lower(display_name) LIKE $1 ESCAPE '\')
            AND ($2::uuid IS NULL OR id < $2)
          ORDER BY id DESC LIMIT $3",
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
        "SELECT id, email, display_name, role, status, created_at FROM users WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await?
    .map(UserSummary::from))
}

/// The oldest user with this email (case-insensitive), as the admin CLI addresses users.
pub async fn by_email(
    db: impl PgExecutor<'_>,
    email: &str,
) -> Result<Option<UserSummary>, sqlx::Error> {
    Ok(sqlx::query_as!(
        SummaryRow,
        "SELECT id, email, display_name, role, status, created_at FROM users
         WHERE lower(email) = lower($1) ORDER BY created_at, id LIMIT 1",
        email.trim()
    )
    .fetch_optional(db)
    .await?
    .map(UserSummary::from))
}

/// Sets `users.status`; `None` if the user does not exist, else whether it changed.
pub async fn set_active(
    conn: &mut PgConnection,
    id: Uuid,
    active: bool,
) -> Result<Option<bool>, sqlx::Error> {
    let status = if active { "active" } else { "suspended" };
    let Some(current) =
        sqlx::query_scalar!("SELECT status FROM users WHERE id = $1 FOR UPDATE", id)
            .fetch_optional(&mut *conn)
            .await?
    else {
        return Ok(None);
    };
    if current == status {
        return Ok(Some(false));
    }
    sqlx::query!("UPDATE users SET status = $2 WHERE id = $1", id, status)
        .execute(&mut *conn)
        .await?;
    Ok(Some(true))
}
