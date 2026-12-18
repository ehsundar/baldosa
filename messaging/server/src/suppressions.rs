//! Suppressed addresses (messaging/docs/messaging.md §5, §10): a hard bounce, a complaint, the provider's own
//! suppression list or an admin stops every further send to an address on a channel, whatever the
//! category. Addresses are kept as hashes (`Address::hash`), so a suppression outlives the person's
//! erasure without keeping the address. Lifting keeps the row with who lifted it and why.

use sqlx::PgConnection;
use uuid::Uuid;

/// Whether `hash` is suppressed on `channel`.
pub async fn is_suppressed(
    conn: &mut PgConnection,
    channel: &str,
    hash: &[u8],
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM suppressions
                           WHERE channel = $1 AND address_hash = $2 AND lifted_at IS NULL) AS "x!""#,
        channel,
        hash
    )
    .fetch_one(conn)
    .await
}

/// Why an address was suppressed.
pub struct Suppress<'a> {
    pub channel: &'a str,
    pub hash: &'a [u8],
    pub masked: &'a str,
    /// `bounced`, `complained`, `provider`, `rejected`, `admin`.
    pub reason: &'a str,
    pub detail: Option<&'a str>,
    pub provider_event: Option<&'a str>,
}

/// Suppresses an address (nothing changes when it already is). Returns whether a row was added.
pub async fn suppress(conn: &mut PgConnection, s: Suppress<'_>) -> Result<bool, sqlx::Error> {
    let n = sqlx::query!(
        "INSERT INTO suppressions (channel, address_hash, address_masked, reason, detail, provider_event)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (channel, address_hash) WHERE lifted_at IS NULL DO NOTHING",
        s.channel,
        s.hash,
        s.masked,
        s.reason,
        s.detail,
        s.provider_event
    )
    .execute(conn)
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Lifts a suppression in force (`false`: none was).
pub async fn lift(
    conn: &mut PgConnection,
    id: i64,
    by: Uuid,
    note: &str,
) -> Result<bool, sqlx::Error> {
    let n = sqlx::query!(
        "UPDATE suppressions SET lifted_at = now(), lifted_by = $2, lifted_note = $3
          WHERE id = $1 AND lifted_at IS NULL",
        id,
        by,
        note
    )
    .execute(conn)
    .await?
    .rows_affected();
    Ok(n > 0)
}
