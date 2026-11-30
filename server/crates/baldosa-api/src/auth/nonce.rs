//! Sign-in nonces (`docs/07-auth.md` §2). `POST /v1/auth/nonce` issues one; the web passes it to
//! Google Identity Services, Google echoes it in the ID token's `nonce` claim, and
//! `POST /v1/auth/google` consumes it. A nonce is 32 random bytes (base64url), lives for
//! `auth.sign_in_nonce_ttl_secs`, works once, and only its SHA-256 is stored — so a captured ID token
//! cannot be replayed, and one minted for another site's nonce is refused.

use sqlx::PgPool;
use time::OffsetDateTime;

use super::session::{hash_token, new_token};
use crate::{config::Config, error::ApiError, repo::nonces};

/// A freshly issued nonce.
#[derive(Debug, Clone)]
pub struct Issued {
    pub nonce: String,
    pub expires_at: OffsetDateTime,
}

/// Issues a nonce (and purges expired ones).
pub async fn issue(db: &PgPool, config: &Config) -> Result<Issued, ApiError> {
    let (nonce, hash) = new_token().map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    let ttl = time::Duration::seconds(
        i64::try_from(config.auth.sign_in_nonce_ttl_secs).unwrap_or(i64::MAX),
    );
    let now = OffsetDateTime::now_utc();
    let expires_at = (now + ttl).replace_nanosecond(0).unwrap_or(now + ttl);
    let mut conn = db.acquire().await?;
    nonces::issue(&mut conn, &hash, expires_at).await?;
    Ok(Issued { nonce, expires_at })
}

/// Consumes `nonce`: `true` iff it was issued here, has not expired and was not used before.
pub async fn consume(db: &PgPool, nonce: &str) -> Result<bool, ApiError> {
    Ok(nonces::consume(db, &hash_token(nonce)).await?)
}
