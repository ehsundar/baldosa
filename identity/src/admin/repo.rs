//! The admin section's SQL (hand-written, bound parameters only).

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

pub struct Counts {
    pub people: i64,
    pub active_week: i64,
    pub suspended: i64,
    pub live_sessions: i64,
    /// Created before they sign in and not signed in yet (ADR-0031).
    pub never_signed_in: i64,
}

pub async fn counts(db: &PgPool) -> Result<Counts, sqlx::Error> {
    sqlx::query_as!(
        Counts,
        r#"SELECT
             (SELECT count(*) FROM users) AS "people!",
             (SELECT count(*) FROM users WHERE last_sign_in_at > now() - interval '7 days') AS "active_week!",
             (SELECT count(*) FROM users WHERE status = 'suspended') AS "suspended!",
             (SELECT count(*) FROM sessions WHERE revoked_at IS NULL AND expires_at > now()) AS "live_sessions!",
             (SELECT count(*) FROM users WHERE first_sign_in_at IS NULL) AS "never_signed_in!""#
    )
    .fetch_one(db)
    .await
}

pub struct Person {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture_url: Option<String>,
    pub status: String,
    pub created_at: OffsetDateTime,
    pub last_sign_in_at: Option<OffsetDateTime>,
    pub live_sessions: i64,
    pub roles: Vec<String>,
    /// `sign_in`, `invited` or `imported` (ADR-0031).
    pub origin: String,
    pub first_sign_in_at: Option<OffsetDateTime>,
}

/// People whose email or name contains `q` (any when empty), newest first.
pub async fn people(db: &PgPool, q: &str, limit: i64) -> Result<Vec<Person>, sqlx::Error> {
    let pattern = format!("%{}%", like_escape(q));
    sqlx::query_as!(
        Person,
        r#"SELECT u.id, u.email, u.name, u.picture_url, u.status, u.created_at, u.last_sign_in_at,
                  (SELECT count(*) FROM sessions s
                    WHERE s.user_id = u.id AND s.revoked_at IS NULL AND s.expires_at > now()) AS "live_sessions!",
                  ARRAY(SELECT r.role FROM user_roles r WHERE r.user_id = u.id ORDER BY r.role) AS "roles!",
                  u.origin, u.first_sign_in_at
             FROM users u
            WHERE $1 = '' OR u.email ILIKE $2 OR u.name ILIKE $2
            ORDER BY u.created_at DESC, u.id DESC
            LIMIT $3"#,
        q,
        pattern,
        limit,
    )
    .fetch_all(db)
    .await
}

pub async fn person(db: &PgPool, id: Uuid) -> Result<Option<Person>, sqlx::Error> {
    sqlx::query_as!(
        Person,
        r#"SELECT u.id, u.email, u.name, u.picture_url, u.status, u.created_at, u.last_sign_in_at,
                  (SELECT count(*) FROM sessions s
                    WHERE s.user_id = u.id AND s.revoked_at IS NULL AND s.expires_at > now()) AS "live_sessions!",
                  ARRAY(SELECT r.role FROM user_roles r WHERE r.user_id = u.id ORDER BY r.role) AS "roles!",
                  u.origin, u.first_sign_in_at
             FROM users u WHERE u.id = $1"#,
        id,
    )
    .fetch_optional(db)
    .await
}

/// `%`, `_` and `\` match themselves in `ILIKE`.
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

pub struct RoleCount {
    pub role: String,
    pub holders: i64,
}

pub async fn role_counts(db: &PgPool) -> Result<Vec<RoleCount>, sqlx::Error> {
    sqlx::query_as!(
        RoleCount,
        r#"SELECT role, count(*) AS "holders!" FROM user_roles GROUP BY role ORDER BY role"#
    )
    .fetch_all(db)
    .await
}

pub struct SignIn {
    pub at: OffsetDateTime,
    pub app_id: String,
    pub provider: String,
    pub outcome: String,
    pub ip: Option<String>,
    pub email: Option<String>,
}

/// The latest sign-in events, everyone's or one person's.
pub async fn sign_ins(
    db: &PgPool,
    user: Option<Uuid>,
    limit: i64,
) -> Result<Vec<SignIn>, sqlx::Error> {
    sqlx::query_as!(
        SignIn,
        r#"SELECT e.at, e.app_id, e.provider, e.outcome, e.ip, u.email AS "email?"
             FROM sign_in_events e LEFT JOIN users u ON u.id = e.user_id
            WHERE $1::uuid IS NULL OR e.user_id = $1
            ORDER BY e.at DESC, e.id DESC
            LIMIT $2"#,
        user,
        limit,
    )
    .fetch_all(db)
    .await
}

pub struct AuditEntry {
    pub at: OffsetDateTime,
    pub actor_email: String,
    pub action: String,
    pub subject_email: String,
    pub detail: String,
}

/// The latest admin actions, everyone's or those about one person.
pub async fn audit(
    db: &PgPool,
    subject: Option<Uuid>,
    limit: i64,
) -> Result<Vec<AuditEntry>, sqlx::Error> {
    sqlx::query_as!(
        AuditEntry,
        r#"SELECT at, actor_email, action, subject_email, detail FROM admin_audit
            WHERE $1::uuid IS NULL OR subject_id = $1
            ORDER BY at DESC, id DESC
            LIMIT $2"#,
        subject,
        limit,
    )
    .fetch_all(db)
    .await
}

pub struct NewAudit<'a> {
    pub actor_id: Uuid,
    pub actor_email: &'a str,
    pub action: &'a str,
    pub subject_id: Uuid,
    pub subject_email: &'a str,
    pub detail: &'a str,
}

pub async fn record(conn: &mut PgConnection, a: &NewAudit<'_>) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO admin_audit (actor_id, actor_email, action, subject_id, subject_email, detail)
         VALUES ($1, $2, $3, $4, $5, $6)",
        a.actor_id,
        a.actor_email,
        a.action,
        a.subject_id,
        a.subject_email,
        a.detail,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Sets the person's status; whether it changed.
pub async fn set_status(
    conn: &mut PgConnection,
    id: Uuid,
    status: &str,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE users SET status = $2, updated_at = now() WHERE id = $1 AND status <> $2",
        id,
        status,
    )
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

/// Grants a role; whether the person did not have it yet.
pub async fn grant(
    conn: &mut PgConnection,
    id: Uuid,
    role: &str,
    granted_by: &str,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "INSERT INTO user_roles (user_id, role, granted_by) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, role) DO NOTHING",
        id,
        role,
        granted_by,
    )
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

/// Revokes a role; whether the person had it.
pub async fn revoke(conn: &mut PgConnection, id: Uuid, role: &str) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM user_roles WHERE user_id = $1 AND role = $2",
        id,
        role
    )
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn like_patterns_match_themselves() {
        assert_eq!(super::like_escape(r"a_b%c\d"), r"a\_b\%c\\d");
    }
}
