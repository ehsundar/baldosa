//! Users (`docs/04-data-model.md`, `docs/07-auth.md`): sign-in upserts and profile edits.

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

/// Locks the user signed in with Google subject `sub`, or else the oldest user with this email and no
/// Google subject yet (created by the dev sign-in), for an update in the caller's transaction.
pub async fn lock_for_google(
    conn: &mut PgConnection,
    sub: &str,
    email: &str,
) -> Result<Option<(User, bool)>, sqlx::Error> {
    if let Some(row) = sqlx::query_as!(
        Row,
        "SELECT id, email, display_name, avatar_url, role, status FROM users
         WHERE google_sub = $1 FOR UPDATE",
        sub
    )
    .fetch_optional(&mut *conn)
    .await?
    {
        return Ok(Some((row.into(), true)));
    }
    Ok(sqlx::query_as!(
        Row,
        "SELECT id, email, display_name, avatar_url, role, status FROM users
         WHERE google_sub IS NULL AND lower(email) = lower($1)
         ORDER BY created_at, id LIMIT 1 FOR UPDATE",
        email
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(|r| (r.into(), false)))
}

/// Locks the oldest user with this email (dev sign-in).
pub async fn lock_by_email(
    conn: &mut PgConnection,
    email: &str,
) -> Result<Option<User>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "SELECT id, email, display_name, avatar_url, role, status FROM users
         WHERE lower(email) = lower($1) ORDER BY created_at, id LIMIT 1 FOR UPDATE",
        email
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(User::from))
}

/// Inserts a user. `google_sub` is `None` for dev sign-ins.
pub async fn insert(
    db: impl PgExecutor<'_>,
    google_sub: Option<&str>,
    email: &str,
    display_name: &str,
    avatar_url: Option<&str>,
    role: Role,
) -> Result<User, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "INSERT INTO users (id, google_sub, email, display_name, avatar_url, role)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, email, display_name, avatar_url, role, status",
        Uuid::now_v7(),
        google_sub,
        email,
        display_name,
        avatar_url,
        role.as_str()
    )
    .fetch_one(db)
    .await?
    .into())
}

/// Inserts a user signed in with Google subject `google_sub`, unless another sign-in created one
/// for that subject first (`None`; the caller then locks and updates that user instead).
pub async fn insert_google(
    db: impl PgExecutor<'_>,
    google_sub: &str,
    email: &str,
    display_name: &str,
    avatar_url: Option<&str>,
    role: Role,
) -> Result<Option<User>, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "INSERT INTO users (id, google_sub, email, display_name, avatar_url, role)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (google_sub) DO NOTHING
         RETURNING id, email, display_name, avatar_url, role, status",
        Uuid::now_v7(),
        google_sub,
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
/// listed become members; Google-verified users whose email is listed become admins. With
/// `keep_admins` (dev sign-in on, never in production) nobody is demoted, so the dev `admin` hint
/// survives restarts. Returns `(promoted, demoted)`.
pub async fn sync_admin_roles(
    db: impl PgExecutor<'_>,
    admin_emails: &[String],
    keep_admins: bool,
) -> Result<(u64, u64), sqlx::Error> {
    let emails: Vec<String> = admin_emails
        .iter()
        .map(|e| e.trim().to_lowercase())
        .collect();
    let row = sqlx::query!(
        r#"WITH changed AS (
             UPDATE users
             SET role = CASE WHEN lower(email) = ANY($1) THEN 'admin' ELSE 'member' END
             WHERE (role = 'member' AND google_sub IS NOT NULL AND lower(email) = ANY($1))
                OR (role = 'admin' AND NOT $2 AND NOT (lower(email) = ANY($1)))
             RETURNING role
           )
           SELECT COUNT(*) FILTER (WHERE role = 'admin') AS "promoted!",
                  COUNT(*) FILTER (WHERE role = 'member') AS "demoted!"
           FROM changed"#,
        &emails,
        keep_admins
    )
    .fetch_one(db)
    .await?;
    Ok((
        u64::try_from(row.promoted).unwrap_or(0),
        u64::try_from(row.demoted).unwrap_or(0),
    ))
}

/// Refreshes what sign-in owns: Google subject (linking a dev-created user), email, avatar and role.
/// The display name belongs to the user and is left alone.
pub async fn update_sign_in(
    db: impl PgExecutor<'_>,
    id: Uuid,
    google_sub: Option<&str>,
    email: &str,
    avatar_url: Option<&str>,
    role: Role,
) -> Result<User, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "UPDATE users SET google_sub = COALESCE($2, google_sub), email = $3, avatar_url = $4, role = $5
         WHERE id = $1
         RETURNING id, email, display_name, avatar_url, role, status",
        id,
        google_sub,
        email,
        avatar_url,
        role.as_str()
    )
    .fetch_one(db)
    .await?
    .into())
}

pub async fn set_role(db: impl PgExecutor<'_>, id: Uuid, role: Role) -> Result<User, sqlx::Error> {
    Ok(sqlx::query_as!(
        Row,
        "UPDATE users SET role = $2 WHERE id = $1
         RETURNING id, email, display_name, avatar_url, role, status",
        id,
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
