//! Hand-written SQL (sqlx macros, bound parameters only).

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// A platform user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture_url: Option<String>,
    pub status: String,
    pub created_at: OffsetDateTime,
}

impl User {
    pub fn active(&self) -> bool {
        self.status == "active"
    }
}

/// What an external account says about its owner.
pub struct IdentityClaim<'a> {
    pub provider: &'a str,
    pub subject: &'a str,
    pub email: &'a str,
    pub name: Option<&'a str>,
    pub picture: Option<&'a str>,
}

/// The user behind an external account: by provider subject, else the user with that (verified)
/// email, else a new user. Name, picture and email are refreshed from the provider on every sign-in.
/// A new user gets `default_roles`.
pub async fn upsert_user(
    conn: &mut PgConnection,
    claim: &IdentityClaim<'_>,
    default_roles: &[String],
) -> Result<User, sqlx::Error> {
    let linked = sqlx::query_scalar!(
        "SELECT user_id FROM identities WHERE provider = $1 AND subject = $2 FOR UPDATE",
        claim.provider,
        claim.subject,
    )
    .fetch_optional(&mut *conn)
    .await?;
    let user_id = match linked {
        Some(id) => id,
        None => {
            let by_email = sqlx::query_scalar!(
                "SELECT id FROM users WHERE lower(email) = lower($1) FOR UPDATE",
                claim.email,
            )
            .fetch_optional(&mut *conn)
            .await?;
            let id = match by_email {
                Some(id) => id,
                None => {
                    let id = Uuid::now_v7();
                    sqlx::query!(
                        "INSERT INTO users (id, email, email_verified, name, picture_url)
                         VALUES ($1, $2, true, $3, $4)",
                        id,
                        claim.email,
                        claim.name,
                        claim.picture,
                    )
                    .execute(&mut *conn)
                    .await?;
                    sqlx::query!(
                        "INSERT INTO user_roles (user_id, role, granted_by)
                         SELECT $1, role, 'default' FROM unnest($2::text[]) AS role",
                        id,
                        default_roles,
                    )
                    .execute(&mut *conn)
                    .await?;
                    id
                }
            };
            sqlx::query!(
                "INSERT INTO identities (provider, subject, user_id, email) VALUES ($1, $2, $3, $4)",
                claim.provider,
                claim.subject,
                id,
                claim.email,
            )
            .execute(&mut *conn)
            .await?;
            id
        }
    };
    sqlx::query!(
        "UPDATE identities SET email = $3, last_used_at = now() WHERE provider = $1 AND subject = $2",
        claim.provider,
        claim.subject,
        claim.email,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query_as!(
        User,
        r#"UPDATE users
              SET email = $2, email_verified = true,
                  name = COALESCE($3, name), picture_url = COALESCE($4, picture_url),
                  updated_at = now(), last_sign_in_at = now()
            WHERE id = $1
        RETURNING id, email, name, picture_url, status, created_at"#,
        user_id,
        claim.email,
        claim.name,
        claim.picture,
    )
    .fetch_one(&mut *conn)
    .await
}

pub async fn user_by_id(db: &PgPool, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as!(
        User,
        "SELECT id, email, name, picture_url, status, created_at FROM users WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Suspends or restores the user with this email; the user's id when found. Suspending also ends
/// every session.
pub async fn set_status_by_email(
    db: &PgPool,
    email: &str,
    status: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let mut tx = db.begin().await?;
    let id = sqlx::query_scalar!(
        "UPDATE users SET status = $2, updated_at = now() WHERE lower(email) = lower($1) RETURNING id",
        email,
        status,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let (Some(id), "suspended") = (id, status) {
        revoke_all(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// `true` for a well-formed role name: `admin`, or `<app>.<role>` (lower-case words), as the table's
/// check constraint.
pub fn is_role_name(role: &str) -> bool {
    let word = |w: &str| {
        (1..=32).contains(&w.len())
            && w.as_bytes()[0].is_ascii_lowercase()
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let mut parts = role.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), None, _) => word(a),
        (Some(a), Some(b), None) => word(a) && word(b),
        _ => false,
    }
}

/// The user's roles, sorted.
pub async fn roles_of(db: &PgPool, user: Uuid) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT role FROM user_roles WHERE user_id = $1 ORDER BY role",
        user
    )
    .fetch_all(db)
    .await
}

/// Grants `role` to the user with this email (idempotent); the user's id when found.
pub async fn grant_role(
    db: &PgPool,
    email: &str,
    role: &str,
    granted_by: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"INSERT INTO user_roles (user_id, role, granted_by)
           SELECT id, $2, $3 FROM users WHERE lower(email) = lower($1)
           ON CONFLICT (user_id, role) DO UPDATE SET role = EXCLUDED.role
           RETURNING user_id"#,
        email,
        role,
        granted_by,
    )
    .fetch_optional(db)
    .await
}

/// Revokes `role` from the user with this email; whether the user had it.
pub async fn revoke_role(db: &PgPool, email: &str, role: &str) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "DELETE FROM user_roles WHERE role = $2
          AND user_id = (SELECT id FROM users WHERE lower(email) = lower($1))",
        email,
        role,
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// The id and roles of the user with this email.
pub async fn roles_by_email(
    db: &PgPool,
    email: &str,
) -> Result<Option<(Uuid, Vec<String>)>, sqlx::Error> {
    let Some(id) =
        sqlx::query_scalar!("SELECT id FROM users WHERE lower(email) = lower($1)", email)
            .fetch_optional(db)
            .await?
    else {
        return Ok(None);
    };
    Ok(Some((id, roles_of(db, id).await?)))
}

/// A live session and its user, as the gateway sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    pub session_id: Uuid,
    pub kind: String,
    pub app_id: String,
    pub expires_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
    pub user_id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture_url: Option<String>,
    /// Platform roles (ADR-0022, ADR-0023), sorted.
    pub roles: Vec<String>,
}

pub struct NewSession<'a> {
    pub user_id: Uuid,
    pub kind: &'a str,
    pub app_id: &'a str,
    pub token_hash: &'a [u8; 32],
    pub user_agent: Option<&'a str>,
    pub ip: Option<&'a str>,
    pub expires_at: OffsetDateTime,
}

/// Creates a session, then keeps the user within `cap` live sessions (expired and revoked ones go
/// first, then the oldest).
pub async fn create_session(
    conn: &mut PgConnection,
    s: &NewSession<'_>,
    cap: i64,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = $1 AND (expires_at <= now() OR revoked_at IS NOT NULL)",
        s.user_id
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO sessions (id, user_id, kind, app_id, token_hash, user_agent, ip, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        id,
        s.user_id,
        s.kind,
        s.app_id,
        &s.token_hash[..],
        s.user_agent,
        s.ip,
        s.expires_at,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "DELETE FROM sessions WHERE id IN (
             SELECT id FROM sessions WHERE user_id = $1 ORDER BY created_at DESC OFFSET $2)",
        s.user_id,
        cap,
    )
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

/// The live session with this token (browser cookie) and an active user.
pub async fn live_session_by_token(
    db: &PgPool,
    kind: &str,
    token_hash: &[u8; 32],
) -> Result<Option<LiveSession>, sqlx::Error> {
    sqlx::query_as!(
        LiveSession,
        r#"SELECT s.id AS session_id, s.kind, s.app_id, s.expires_at, s.last_seen_at,
                  u.id AS user_id, u.email, u.name, u.picture_url,
                  ARRAY(SELECT r.role FROM user_roles r WHERE r.user_id = u.id ORDER BY r.role) AS "roles!"
             FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.token_hash = $1 AND s.kind = $2 AND s.revoked_at IS NULL
              AND s.expires_at > now() AND u.status = 'active'"#,
        &token_hash[..],
        kind,
    )
    .fetch_optional(db)
    .await
}

/// The live session with this id and an active user (bearer tokens name their session).
pub async fn live_session_by_id(db: &PgPool, id: Uuid) -> Result<Option<LiveSession>, sqlx::Error> {
    sqlx::query_as!(
        LiveSession,
        r#"SELECT s.id AS session_id, s.kind, s.app_id, s.expires_at, s.last_seen_at,
                  u.id AS user_id, u.email, u.name, u.picture_url,
                  ARRAY(SELECT r.role FROM user_roles r WHERE r.user_id = u.id ORDER BY r.role) AS "roles!"
             FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.id = $1 AND s.revoked_at IS NULL AND s.expires_at > now() AND u.status = 'active'"#,
        id,
    )
    .fetch_optional(db)
    .await
}

/// Slides a session's expiry; false when it is no longer live.
pub async fn renew_session(
    db: &PgPool,
    id: Uuid,
    expires_at: OffsetDateTime,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE sessions SET expires_at = $2, last_seen_at = now()
          WHERE id = $1 AND revoked_at IS NULL AND expires_at > now()",
        id,
        expires_at,
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn revoke_session(db: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Ends every session of the user ("sign out everywhere", suspension); how many were live.
pub async fn revoke_all(conn: &mut PgConnection, user_id: Uuid) -> Result<u64, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
        user_id
    )
    .execute(conn)
    .await?;
    Ok(r.rows_affected())
}

/// Outcome of presenting a refresh token.
#[derive(Debug, PartialEq, Eq)]
pub enum Refresh {
    /// Rotated: the session and its new expiry.
    Rotated(Box<LiveSession>),
    /// An already-rotated token came back: the session is revoked (it may have been stolen).
    Reused,
    Invalid,
}

/// Rotates a native session's refresh token from `old` to `new`.
pub async fn rotate_refresh(
    db: &PgPool,
    app_id: &str,
    old: &[u8; 32],
    new: &[u8; 32],
    expires_at: OffsetDateTime,
) -> Result<Refresh, sqlx::Error> {
    let mut tx = db.begin().await?;
    let rotated = sqlx::query_scalar!(
        "UPDATE sessions
            SET previous_token_hash = token_hash, token_hash = $3, expires_at = $4, last_seen_at = now()
          WHERE token_hash = $1 AND app_id = $2 AND kind = 'native'
            AND revoked_at IS NULL AND expires_at > now()
        RETURNING id",
        &old[..],
        app_id,
        &new[..],
        expires_at,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = rotated else {
        let reused = sqlx::query!(
            "UPDATE sessions SET revoked_at = now()
              WHERE previous_token_hash = $1 AND app_id = $2 AND revoked_at IS NULL",
            &old[..],
            app_id,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(if reused.rows_affected() > 0 {
            Refresh::Reused
        } else {
            Refresh::Invalid
        });
    };
    tx.commit().await?;
    Ok(match live_session_by_id(db, id).await? {
        Some(s) => Refresh::Rotated(Box::new(s)),
        None => Refresh::Invalid,
    })
}

/// A sign-in in progress.
#[derive(Debug, Clone)]
pub struct Flow {
    pub app_id: String,
    pub return_to: Option<String>,
    pub redirect_uri: Option<String>,
    pub client_state: Option<String>,
    pub code_challenge: Option<String>,
    pub provider: Option<String>,
    pub provider_nonce: Option<String>,
    pub provider_verifier: Option<String>,
}

pub struct NewFlow<'a> {
    pub app_id: &'a str,
    pub return_to: Option<&'a str>,
    pub redirect_uri: Option<&'a str>,
    pub client_state: Option<&'a str>,
    pub code_challenge: Option<&'a str>,
}

pub async fn create_flow(
    db: &PgPool,
    hash: &[u8; 32],
    f: &NewFlow<'_>,
    expires_at: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM login_flows WHERE expires_at <= now()")
        .execute(db)
        .await?;
    sqlx::query!(
        "INSERT INTO login_flows (flow_hash, app_id, return_to, redirect_uri, client_state, code_challenge, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &hash[..],
        f.app_id,
        f.return_to,
        f.redirect_uri,
        f.client_state,
        f.code_challenge,
        expires_at,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Records the provider leg (its nonce and PKCE verifier) on a live flow; false when the flow is gone.
pub async fn start_provider(
    db: &PgPool,
    hash: &[u8; 32],
    provider: &str,
    nonce: &str,
    verifier: &str,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query!(
        "UPDATE login_flows SET provider = $2, provider_nonce = $3, provider_verifier = $4
          WHERE flow_hash = $1 AND expires_at > now()",
        &hash[..],
        provider,
        nonce,
        verifier,
    )
    .execute(db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// A live flow, without consuming it.
pub async fn peek_flow(db: &PgPool, hash: &[u8; 32]) -> Result<Option<Flow>, sqlx::Error> {
    sqlx::query_as!(
        Flow,
        "SELECT app_id, return_to, redirect_uri, client_state, code_challenge, provider, provider_nonce, provider_verifier
           FROM login_flows WHERE flow_hash = $1 AND expires_at > now()",
        &hash[..],
    )
    .fetch_optional(db)
    .await
}

/// Consumes a live flow (single use).
pub async fn take_flow(db: &PgPool, hash: &[u8; 32]) -> Result<Option<Flow>, sqlx::Error> {
    sqlx::query_as!(
        Flow,
        "DELETE FROM login_flows WHERE flow_hash = $1 AND expires_at > now()
         RETURNING app_id, return_to, redirect_uri, client_state, code_challenge, provider, provider_nonce, provider_verifier",
        &hash[..],
    )
    .fetch_optional(db)
    .await
}

pub struct Code {
    pub user_id: Uuid,
    pub app_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
}

pub async fn create_code(
    conn: &mut PgConnection,
    hash: &[u8; 32],
    user_id: Uuid,
    app_id: &str,
    redirect_uri: &str,
    challenge: &str,
    expires_at: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM auth_codes WHERE expires_at <= now()")
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO auth_codes (code_hash, user_id, app_id, redirect_uri, code_challenge, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
        &hash[..],
        user_id,
        app_id,
        redirect_uri,
        challenge,
        expires_at,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Consumes a live code (single use).
pub async fn take_code(db: &PgPool, hash: &[u8; 32]) -> Result<Option<Code>, sqlx::Error> {
    sqlx::query_as!(
        Code,
        "DELETE FROM auth_codes WHERE code_hash = $1 AND expires_at > now()
         RETURNING user_id, app_id, redirect_uri, code_challenge",
        &hash[..],
    )
    .fetch_optional(db)
    .await
}

pub struct Event<'a> {
    pub user_id: Option<Uuid>,
    pub app_id: &'a str,
    pub provider: &'a str,
    pub outcome: &'a str,
    pub ip: Option<&'a str>,
    pub user_agent: Option<&'a str>,
    pub detail: Option<&'a str>,
}

/// Appends to the sign-in trail. Never fails the sign-in: a failure is logged.
pub async fn record_event(db: &PgPool, e: &Event<'_>) {
    let r = sqlx::query!(
        "INSERT INTO sign_in_events (user_id, app_id, provider, outcome, ip, user_agent, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        e.user_id,
        e.app_id,
        e.provider,
        e.outcome,
        e.ip,
        e.user_agent,
        e.detail,
    )
    .execute(db)
    .await;
    if let Err(err) = r {
        tracing::warn!(error = %err, "recording a sign-in event failed");
    }
}

#[cfg(test)]
mod role_tests {
    use super::is_role_name;

    #[test]
    fn role_names() {
        for ok in ["admin", "crm.editor", "baldosa.admin", "a1_b"] {
            assert!(is_role_name(ok), "{ok}");
        }
        for bad in [
            "",
            "Admin",
            "crm.",
            ".x",
            "a.b.c",
            "1x",
            "crm editor",
            "crm-editor",
        ] {
            assert!(!is_role_name(bad), "{bad}");
        }
    }
}
