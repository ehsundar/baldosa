//! Users (`docs/04-data-model.md`, `docs/07-auth.md`): sign-in upserts and profile edits.

use sqlx::{PgConnection, PgExecutor};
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
