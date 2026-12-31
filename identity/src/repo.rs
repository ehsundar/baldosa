//! Hand-written SQL (sqlx macros, bound parameters only).

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// A platform user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub email_verified: bool,
    pub name: Option<String>,
    pub picture_url: Option<String>,
    pub status: String,
    pub created_at: OffsetDateTime,
    /// `sign_in`, `invited` or `imported` (ADR-0031).
    pub origin: String,
    /// `None` for a person created before they ever signed in.
    pub first_sign_in_at: Option<OffsetDateTime>,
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

/// The person behind a sign-in, and what the sign-in did to them.
#[derive(Debug)]
pub struct SignedIn {
    pub user: User,
    /// A new row (no one had this account or email): `user.created` with origin `sign_in`.
    pub created: bool,
    /// The first sign-in of a person created before (ADR-0031): `user.first_sign_in`.
    pub first_sign_in: bool,
    /// An existing person whose email, name or picture this sign-in changed: `user.updated` (ADR-0037).
    pub profile_changed: bool,
}

/// The user behind an external account: by provider subject, else the user with that (verified)
/// email, which may be a person created before they ever signed in (ADR-0031), else a new user.
/// Name (unless they chose one), picture and email are refreshed from the provider on every sign-in. A new user gets
/// `default_roles`.
pub async fn upsert_user(
    conn: &mut PgConnection,
    claim: &IdentityClaim<'_>,
    default_roles: &[String],
) -> Result<SignedIn, sqlx::Error> {
    let linked = sqlx::query_scalar!(
        "SELECT user_id FROM identities WHERE provider = $1 AND subject = $2 FOR UPDATE",
        claim.provider,
        claim.subject,
    )
    .fetch_optional(&mut *conn)
    .await?;
    let mut created = false;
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
                    grant_default_roles(&mut *conn, id, default_roles).await?;
                    created = true;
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
    let before = sqlx::query!(
        r#"SELECT first_sign_in_at IS NULL AS "first!", email, name, picture_url
             FROM users WHERE id = $1 FOR UPDATE"#,
        user_id,
    )
    .fetch_one(&mut *conn)
    .await?;
    let first = before.first;
    let user = sqlx::query_as!(
        User,
        r#"UPDATE users
              SET email = $2, email_verified = true,
                  name = CASE WHEN name_chosen THEN name ELSE COALESCE($3, name) END,
                  picture_url = COALESCE($4, picture_url),
                  updated_at = now(), last_sign_in_at = now(),
                  first_sign_in_at = COALESCE(first_sign_in_at, now())
            WHERE id = $1
        RETURNING id, email, email_verified, name, picture_url, status, created_at, origin,
                  first_sign_in_at"#,
        user_id,
        claim.email,
        claim.name,
        claim.picture,
    )
    .fetch_one(&mut *conn)
    .await?;
    let profile_changed = !created
        && (before.email != user.email
            || before.name != user.name
            || before.picture_url != user.picture_url);
    Ok(SignedIn {
        user,
        created,
        first_sign_in: first && !created,
        profile_changed,
    })
}

async fn grant_default_roles(
    conn: &mut PgConnection,
    id: Uuid,
    default_roles: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO user_roles (user_id, role, granted_by)
         SELECT $1, role, 'default' FROM unnest($2::text[]) AS role
         ON CONFLICT (user_id, role) DO NOTHING",
        id,
        default_roles,
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn user_by_id(db: &PgPool, id: Uuid) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as!(
        User,
        "SELECT id, email, email_verified, name, picture_url, status, created_at, origin,
                first_sign_in_at
           FROM users WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

pub async fn user_by_email(
    conn: &mut PgConnection,
    email: &str,
) -> Result<Option<User>, sqlx::Error> {
    sqlx::query_as!(
        User,
        "SELECT id, email, email_verified, name, picture_url, status, created_at, origin,
                first_sign_in_at
           FROM users WHERE lower(email) = lower($1)",
        email
    )
    .fetch_optional(conn)
    .await
}

/// A person to create before they sign in (ADR-0031).
pub struct NewPerson<'a> {
    pub email: &'a str,
    pub name: Option<&'a str>,
    pub origin: &'static str,
    pub created_by_app: &'a str,
    pub created_by_user: Option<Uuid>,
}

/// The person with this email, created (unverified, never signed in, with `default_roles`) when there
/// is none. Whether it was created. Concurrent calls for one email create one row.
pub async fn find_or_create_person(
    conn: &mut PgConnection,
    p: &NewPerson<'_>,
    default_roles: &[String],
) -> Result<(User, bool), sqlx::Error> {
    let id = Uuid::now_v7();
    let inserted = sqlx::query_scalar!(
        "INSERT INTO users (id, email, email_verified, name, origin, created_by_app, created_by_user)
         VALUES ($1, $2, false, $3, $4, $5, $6)
         ON CONFLICT (lower(email)) DO NOTHING
         RETURNING id",
        id,
        p.email,
        p.name,
        p.origin,
        p.created_by_app,
        p.created_by_user,
    )
    .fetch_optional(&mut *conn)
    .await?;
    if inserted.is_some() {
        grant_default_roles(&mut *conn, id, default_roles).await?;
    }
    let user = user_by_email(&mut *conn, p.email)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    Ok((user, inserted.is_some()))
}

/// How many people `app` created in the last day (its cap is `limits.people_created_per_app_per_day`).
pub async fn people_created_today(conn: &mut PgConnection, app: &str) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM users
            WHERE created_by_app = $1 AND created_at > now() - interval '1 day'"#,
        app
    )
    .fetch_one(conn)
    .await
}

/// A page of active people's ids in id order after `after`: with `role` only those holding it, with
/// `signed_in` only those who did (or did not) sign in.
pub async fn user_ids(
    db: &PgPool,
    role: Option<&str>,
    signed_in: Option<bool>,
    origin: Option<&str>,
    after: Option<Uuid>,
    limit: i64,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT u.id FROM users u
            WHERE u.status = 'active'
              AND ($1::uuid IS NULL OR u.id > $1)
              AND ($2::text IS NULL OR EXISTS (SELECT 1 FROM user_roles r WHERE r.user_id = u.id AND r.role = $2))
              AND ($3::boolean IS NULL OR (u.first_sign_in_at IS NOT NULL) = $3)
              AND ($5::text IS NULL OR u.origin = $5)
            ORDER BY u.id
            LIMIT $4"#,
        after,
        role,
        signed_in,
        limit,
        origin,
    )
    .fetch_all(db)
    .await
}

/// Deletes a person who never signed in (no identities, no first sign-in): their roles and anything
/// else that cascades go with them. Whether a row was deleted; people who signed in are never erased.
pub async fn erase_never_signed_in(conn: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM users u
          WHERE u.id = $1 AND u.first_sign_in_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id)",
        id,
    )
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

/// Gives a person the name they chose; whether it changed (`None`: no such person).
pub async fn rename(
    conn: &mut PgConnection,
    id: Uuid,
    name: &str,
) -> Result<Option<bool>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"UPDATE users u SET name = $2, name_chosen = true, updated_at = now()
             FROM (SELECT id, name FROM users WHERE id = $1 FOR UPDATE) old
            WHERE u.id = old.id RETURNING old.name IS DISTINCT FROM u.name AS "changed!""#,
        id,
        name,
    )
    .fetch_optional(conn)
    .await
}

/// Deletes a person, with their sessions, accounts and roles; whether there was one. The trail of their
/// sign-ins stays as counts: where and with what goes.
pub async fn delete_user(conn: &mut PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query!(
        "UPDATE sign_in_events SET ip = NULL, user_agent = NULL, detail = NULL WHERE user_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    // What was done stays on record; whose address it was does not.
    sqlx::query!(
        "UPDATE admin_audit
            SET subject_email = CASE WHEN subject_id = $1 THEN 'deleted account' ELSE subject_email END,
                actor_email   = CASE WHEN actor_id = $1 THEN 'deleted account' ELSE actor_email END
          WHERE subject_id = $1 OR actor_id = $1",
        id
    )
    .execute(&mut *conn)
    .await?;
    Ok(sqlx::query!("DELETE FROM users WHERE id = $1", id)
        .execute(conn)
        .await?
        .rows_affected()
        == 1)
}

/// People who never signed in and were created more than `days` ago, oldest first.
pub async fn stale_never_signed_in(
    db: &PgPool,
    days: i64,
    limit: i64,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM users
          WHERE first_sign_in_at IS NULL AND created_at < now() - make_interval(days => $1::int)
          ORDER BY created_at
          LIMIT $2",
        i32::try_from(days).unwrap_or(i32::MAX),
        limit,
    )
    .fetch_all(db)
    .await
}

/// Suspends or restores the user with this email, publishing `user.suspended` / `user.restored` when
/// the status changed; the user's id when found. Suspending also ends every session.
pub async fn set_status_by_email(
    db: &PgPool,
    publisher: &bus::Publisher,
    email: &str,
    status: &str,
) -> anyhow::Result<Option<Uuid>> {
    let mut tx = db.begin().await?;
    let Some(id) = sqlx::query_scalar!(
        "SELECT id FROM users WHERE lower(email) = lower($1) FOR UPDATE",
        email,
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let changed = sqlx::query!(
        "UPDATE users SET status = $2, updated_at = now() WHERE id = $1 AND status <> $2",
        id,
        status,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    let suspended = status == "suspended";
    if suspended {
        revoke_all(&mut tx, id).await?;
    }
    if changed {
        crate::events::status(publisher, &mut tx, id, suspended).await?;
    }
    tx.commit().await?;
    Ok(Some(id))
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
    /// All of the person's roles, also in an everyday session. Only for what a device may do in another app, which
    /// that app's `device_permissions` limit already (ADR-0059).
    pub person_roles: Vec<String>,
}

pub struct NewSession<'a> {
    pub user_id: Uuid,
    pub kind: &'a str,
    pub app_id: &'a str,
    pub token_hash: &'a [u8; 32],
    pub user_agent: Option<&'a str>,
    pub ip: Option<&'a str>,
    pub expires_at: OffsetDateTime,
    /// It carries only the roles everybody has.
    pub everyday: bool,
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
        "INSERT INTO sessions (id, user_id, kind, app_id, token_hash, user_agent, ip, expires_at,
                               everyday)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        id,
        s.user_id,
        s.kind,
        s.app_id,
        &s.token_hash[..],
        s.user_agent,
        s.ip,
        s.expires_at,
        s.everyday,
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

/// The live session with this id and an active user (bearer tokens name their session). An everyday session has
/// only those of the person's roles that are among `default_roles`.
pub async fn live_session_by_id(
    db: &PgPool,
    id: Uuid,
    default_roles: &[String],
) -> Result<Option<LiveSession>, sqlx::Error> {
    sqlx::query_as!(
        LiveSession,
        r#"SELECT s.id AS session_id, s.kind, s.app_id, s.expires_at, s.last_seen_at,
                  u.id AS user_id, u.email, u.name, u.picture_url,
                  ARRAY(SELECT r.role FROM user_roles r
                         WHERE r.user_id = u.id AND (NOT s.everyday OR r.role = ANY($2))
                         ORDER BY r.role) AS "roles!",
                  ARRAY(SELECT r.role FROM user_roles r WHERE r.user_id = u.id ORDER BY r.role) AS "person_roles!"
             FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.id = $1 AND s.revoked_at IS NULL AND s.expires_at > now() AND u.status = 'active'"#,
        id,
        default_roles,
    )
    .fetch_optional(db)
    .await
}

/// Extends a live native session of this app; `false` when there is none.
pub async fn extend_native_session(
    db: &PgPool,
    id: Uuid,
    app: &str,
    expires_at: OffsetDateTime,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE sessions SET expires_at = $3, last_seen_at = now()
          WHERE id = $1 AND app_id = $2 AND kind = 'native' AND revoked_at IS NULL AND expires_at > now()",
        id,
        app,
        expires_at
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// Ends a native session of this app; `false` when there is none.
pub async fn revoke_native_session(db: &PgPool, id: Uuid, app: &str) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE sessions SET revoked_at = now()
          WHERE id = $1 AND app_id = $2 AND kind = 'native' AND revoked_at IS NULL",
        id,
        app
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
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

/// Rotates a session's refresh token from `old` to `new`: a `browser` session, or a `native` one of
/// `app_id`. The token before the current one still works for `grace_secs` after it was rotated (the
/// answer may never have arrived); after that it revokes the session.
#[allow(clippy::too_many_arguments)]
pub async fn rotate_refresh(
    db: &PgPool,
    kind: &str,
    app_id: Option<&str>,
    old: &[u8; 32],
    new: &[u8; 32],
    expires_at: OffsetDateTime,
    grace_secs: i64,
    default_roles: &[String],
) -> Result<Refresh, sqlx::Error> {
    let mut tx = db.begin().await?;
    // `last_seen_at` is when the token last rotated; a use within the grace period does not extend it.
    let rotated = sqlx::query_scalar!(
        "UPDATE sessions
            SET previous_token_hash = $1, token_hash = $4, expires_at = $5,
                last_seen_at = CASE WHEN token_hash = $1 THEN now() ELSE last_seen_at END
          WHERE (token_hash = $1
                 OR (previous_token_hash = $1
                     AND last_seen_at > now() - make_interval(secs => $6::bigint::double precision)))
            AND kind = $2 AND ($3::text IS NULL OR app_id = $3)
            AND revoked_at IS NULL AND expires_at > now()
        RETURNING id",
        &old[..],
        kind,
        app_id,
        &new[..],
        expires_at,
        grace_secs,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = rotated else {
        let reused = sqlx::query!(
            "UPDATE sessions SET revoked_at = now()
              WHERE previous_token_hash = $1 AND kind = $2 AND ($3::text IS NULL OR app_id = $3)
                AND revoked_at IS NULL",
            &old[..],
            kind,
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
    Ok(match live_session_by_id(db, id, default_roles).await? {
        Some(s) => Refresh::Rotated(Box::new(s)),
        None => Refresh::Invalid,
    })
}

/// A sign-in in progress.
#[derive(Debug, Clone)]
pub struct Flow {
    pub app_id: String,
    pub redirect_uri: String,
    pub client_state: Option<String>,
    pub code_challenge: String,
    pub provider: Option<String>,
    pub provider_nonce: Option<String>,
    pub provider_verifier: Option<String>,
}

pub struct NewFlow<'a> {
    pub app_id: &'a str,
    pub redirect_uri: &'a str,
    pub client_state: Option<&'a str>,
    pub code_challenge: &'a str,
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
        "INSERT INTO login_flows (flow_hash, app_id, redirect_uri, client_state, code_challenge, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
        &hash[..],
        f.app_id,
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
        r#"SELECT app_id, redirect_uri AS "redirect_uri!", client_state, code_challenge AS "code_challenge!",
                  provider, provider_nonce, provider_verifier
             FROM login_flows
            WHERE flow_hash = $1 AND expires_at > now() AND redirect_uri IS NOT NULL"#,
        &hash[..],
    )
    .fetch_optional(db)
    .await
}

/// Consumes a live flow (single use).
pub async fn take_flow(db: &PgPool, hash: &[u8; 32]) -> Result<Option<Flow>, sqlx::Error> {
    sqlx::query_as!(
        Flow,
        r#"DELETE FROM login_flows
            WHERE flow_hash = $1 AND expires_at > now() AND redirect_uri IS NOT NULL
         RETURNING app_id, redirect_uri AS "redirect_uri!", client_state, code_challenge AS "code_challenge!",
                   provider, provider_nonce, provider_verifier"#,
        &hash[..],
    )
    .fetch_optional(db)
    .await
}

/// A sign-in link to send (ADR-0069).
pub struct EmailLink<'a> {
    pub flow: &'a [u8; 32],
    pub email: &'a str,
    pub email_hash: &'a [u8; 32],
    /// Where the request came from.
    pub place: &'a str,
    pub link: &'a [u8; 32],
    pub code: &'a [u8; 32],
    pub expires_at: OffsetDateTime,
}

/// Whether a sign-in link may go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sending {
    Go,
    /// The sign-in is over.
    Gone,
    TooSoon,
    /// A day's cap, of the address or of the place.
    TooMany,
}

/// Gives a sign-in its newest link and code (an older email stops working), within the caps.
pub async fn send_email_link(
    conn: &mut PgConnection,
    l: &EmailLink<'_>,
    limits: &crate::config::Limits,
) -> Result<Sending, sqlx::Error> {
    // Two at once would each count without the other.
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext('identity.email_sends'))")
        .execute(&mut *conn)
        .await?;
    let flow = sqlx::query!(
        r#"SELECT COALESCE(email = $3 AND email_sent_at > now() - make_interval(secs => $2), false) AS "soon!"
             FROM login_flows WHERE flow_hash = $1 AND expires_at > now() FOR UPDATE"#,
        &l.flow[..],
        limits.email_resend_secs as f64,
        l.email,
    )
    .fetch_optional(&mut *conn)
    .await?;
    match flow {
        None => return Ok(Sending::Gone),
        Some(f) if f.soon => return Ok(Sending::TooSoon),
        Some(_) => {}
    }
    sqlx::query!("DELETE FROM email_sends WHERE sent_at < now() - interval '1 day'")
        .execute(&mut *conn)
        .await?;
    let sent = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE email_hash = $1) AS "address!",
                  count(*) FILTER (WHERE place = $2) AS "place!"
             FROM email_sends WHERE email_hash = $1 OR place = $2"#,
        &l.email_hash[..],
        l.place,
    )
    .fetch_one(&mut *conn)
    .await?;
    if sent.address >= limits.emails_per_address_per_day
        || sent.place >= limits.emails_per_place_per_day
    {
        return Ok(Sending::TooMany);
    }
    sqlx::query!(
        "INSERT INTO email_sends (email_hash, place) VALUES ($1, $2)",
        &l.email_hash[..],
        l.place,
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "UPDATE login_flows
            SET email = $2, email_link_hash = $3, email_code_hash = $4, email_sent_at = now(),
                expires_at = greatest(expires_at, $5)
          WHERE flow_hash = $1",
        &l.flow[..],
        l.email,
        &l.link[..],
        &l.code[..],
        l.expires_at,
    )
    .execute(&mut *conn)
    .await?;
    Ok(Sending::Go)
}

/// What became of a code somebody typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Right,
    Wrong,
    /// This sign-in has had its tries, whatever was typed. Its link still works.
    NoMoreTries,
}

/// Counts one more try of a code: the address it went to, and what became of it. `None` when there is no such
/// sign-in.
pub async fn try_email_code(
    db: &PgPool,
    flow: &[u8; 32],
    code: &[u8; 32],
    most: i32,
) -> Result<Option<(String, Typed)>, sqlx::Error> {
    let tried = sqlx::query!(
        r#"UPDATE login_flows SET email_tries = email_tries + 1
            WHERE flow_hash = $1 AND expires_at > now() AND email IS NOT NULL AND email_tries < $3
        RETURNING email AS "email!", email_code_hash = $2 AS "right!""#,
        &flow[..],
        &code[..],
        most,
    )
    .fetch_optional(db)
    .await?;
    if let Some(r) = tried {
        let typed = if r.right { Typed::Right } else { Typed::Wrong };
        return Ok(Some((r.email, typed)));
    }
    Ok(sqlx::query_scalar!(
        r#"SELECT email AS "email!" FROM login_flows
            WHERE flow_hash = $1 AND expires_at > now() AND email IS NOT NULL"#,
        &flow[..],
    )
    .fetch_optional(db)
    .await?
    .map(|email| (email, Typed::NoMoreTries)))
}

/// The client's state of the live sign-in a link belongs to.
pub async fn state_of_link(
    db: &PgPool,
    link: &[u8; 32],
) -> Result<Option<Option<String>>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT client_state FROM login_flows WHERE email_link_hash = $1 AND expires_at > now()",
        &link[..],
    )
    .fetch_optional(db)
    .await
}

/// Consumes the sign-in a link belongs to, with the address it went to.
pub async fn take_flow_of_link(
    db: &PgPool,
    link: &[u8; 32],
) -> Result<Option<(Flow, String)>, sqlx::Error> {
    Ok(sqlx::query!(
        r#"DELETE FROM login_flows
            WHERE email_link_hash = $1 AND expires_at > now() AND email IS NOT NULL
              AND redirect_uri IS NOT NULL
        RETURNING app_id, redirect_uri AS "redirect_uri!", client_state,
                  code_challenge AS "code_challenge!", email AS "email!""#,
        &link[..],
    )
    .fetch_optional(db)
    .await?
    .map(|r| {
        (
            Flow {
                app_id: r.app_id,
                redirect_uri: r.redirect_uri,
                client_state: r.client_state,
                code_challenge: r.code_challenge,
                provider: None,
                provider_nonce: None,
                provider_verifier: None,
            },
            r.email,
        )
    }))
}

pub struct Code {
    pub user_id: Uuid,
    pub app_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    /// Its session is an everyday one.
    pub everyday: bool,
}

#[allow(clippy::too_many_arguments)]
pub async fn create_code(
    conn: &mut PgConnection,
    hash: &[u8; 32],
    user_id: Uuid,
    app_id: &str,
    redirect_uri: &str,
    challenge: &str,
    expires_at: OffsetDateTime,
    everyday: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM auth_codes WHERE expires_at <= now()")
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO auth_codes (code_hash, user_id, app_id, redirect_uri, code_challenge, expires_at, everyday)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &hash[..],
        user_id,
        app_id,
        redirect_uri,
        challenge,
        expires_at,
        everyday,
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
         RETURNING user_id, app_id, redirect_uri, code_challenge, everyday",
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
        for ok in ["admin", "cms.editor", "tiles.admin", "a1_b"] {
            assert!(is_role_name(ok), "{ok}");
        }
        for bad in [
            "",
            "Admin",
            "cms.",
            ".x",
            "a.b.c",
            "1x",
            "cms editor",
            "cms-editor",
        ] {
            assert!(!is_role_name(bad), "{bad}");
        }
    }
}
