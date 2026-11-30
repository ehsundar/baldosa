//! Sign-in nonces (`docs/07-auth.md` §2): single use, short-lived, only their SHA-256 stored.

use sqlx::PgExecutor;
use time::OffsetDateTime;

/// Stores a nonce hash valid until `expires_at`, purging expired ones on the way.
pub async fn issue(
    conn: &mut sqlx::PgConnection,
    nonce_hash: &[u8],
    expires_at: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM auth_nonces WHERE expires_at <= now()")
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO auth_nonces (nonce_hash, expires_at) VALUES ($1, $2)",
        nonce_hash,
        expires_at
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Consumes a nonce: deletes it and returns `true` iff it existed and had not expired. A second
/// call with the same hash (a replay) returns `false`.
pub async fn consume(db: impl PgExecutor<'_>, nonce_hash: &[u8]) -> Result<bool, sqlx::Error> {
    let live = sqlx::query_scalar!(
        r#"DELETE FROM auth_nonces WHERE nonce_hash = $1 RETURNING expires_at > now() AS "live!""#,
        nonce_hash
    )
    .fetch_optional(db)
    .await?;
    Ok(live.unwrap_or(false))
}
