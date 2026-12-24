//! Devices and pairing (mosaic/docs/pairing.md, ADR-0049): registration, the two-way pairing, release.
//!
//! The device's code, typed on the website, shows that the person has the device in front of them; the
//! six digits, entered on the device, show that the device is talking to the person who started. Both are
//! needed, and a device has at most one owner because its row has room for one.

use axum::http::StatusCode;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::DeviceLimits,
    error::{ActionError, ApiError, invalid},
    events,
    identity::AccessToken,
};

/// No 0/O, 1/I/L: codes are read from one screen and typed on another.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 8;

#[derive(Debug, Clone)]
pub struct Device {
    pub id: Uuid,
    pub hardware_id: String,
    pub secret_hash: Vec<u8>,
    pub code: String,
    pub name: String,
    pub firmware: String,
    pub owner_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    pub paired_at: Option<OffsetDateTime>,
    pub last_seen_at: OffsetDateTime,
}

pub struct Pairing {
    pub digits: String,
    pub expires_at: OffsetDateTime,
}

pub fn hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

fn random_bytes<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("random: {e}"))?;
    Ok(bytes)
}

fn new_code() -> anyhow::Result<String> {
    let mut code = String::with_capacity(CODE_LENGTH);
    // Bytes past the last whole multiple would favour some letters
    let usable = 256 - 256 % ALPHABET.len();
    while code.len() < CODE_LENGTH {
        for b in random_bytes::<16>()? {
            if usize::from(b) < usable && code.len() < CODE_LENGTH {
                code.push(char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
            }
        }
    }
    Ok(code)
}

fn new_digits() -> anyhow::Result<String> {
    // The bias of a 64-bit number modulo a million is far too small to matter
    let n = u64::from_le_bytes(random_bytes()?) % 1_000_000;
    Ok(format!("{n:06}"))
}

/// `ABCDEFGH` as people see it: `ABCD-EFGH`.
pub fn show_code(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

/// What someone typed, without its dash and in capitals.
pub fn read_code(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

// ---- From the device ----

pub struct Registration<'a> {
    pub hardware_id: &'a str,
    pub secret: &'a str,
    pub firmware: &'a str,
}

/// Registers a device or recognises it. A device that lost its secret (its memory was erased) starts over
/// with a new code while nobody owns it; one that is paired is refused until its owner removes it.
pub async fn register(state: &AppState, r: &Registration<'_>) -> Result<Device, ApiError> {
    let limits = &state.config.limits.devices;
    let hash = hash(r.secret);
    let mut tx = state.db.begin().await?;
    let known = sqlx::query_as!(
        Device,
        "SELECT id, hardware_id, secret_hash, code, name, firmware, owner_id, session_id, paired_at, last_seen_at
           FROM devices WHERE hardware_id = $1 FOR UPDATE",
        r.hardware_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let same_secret = known.as_ref().is_some_and(|d| d.secret_hash == hash);
    let id = match known {
        Some(d) if same_secret => {
            sqlx::query!(
                "UPDATE devices SET firmware = $2, last_seen_at = now() WHERE id = $1",
                d.id,
                r.firmware
            )
            .execute(&mut *tx)
            .await?;
            d.id
        }
        Some(d) if d.owner_id.is_some() => {
            return Err(ApiError::Refused(
                StatusCode::CONFLICT,
                "device_paired",
                "This device is paired already. Its owner has to remove it first.",
            ));
        }
        Some(d) => {
            sqlx::query!("DELETE FROM pairings WHERE device_id = $1", d.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query!(
                "UPDATE devices SET secret_hash = $2, code = $3, firmware = $4, last_seen_at = now()
                  WHERE id = $1",
                d.id,
                &hash[..],
                new_code()?,
                r.firmware
            )
            .execute(&mut *tx)
            .await?;
            let payload = json!({ "hardware_id": r.hardware_id, "again": true });
            events::device(&state.bus, &mut tx, "registered", d.id, payload).await?;
            d.id
        }
        None => {
            sqlx::query!(
                "DELETE FROM devices
                  WHERE owner_id IS NULL AND last_seen_at < now() - make_interval(days => $1)",
                limits.unpaired_days
            )
            .execute(&mut *tx)
            .await?;
            let unpaired = sqlx::query_scalar!(
                r#"SELECT count(*) AS "n!" FROM devices WHERE owner_id IS NULL"#
            )
            .fetch_one(&mut *tx)
            .await?;
            if unpaired >= limits.unpaired_max {
                tracing::warn!(unpaired, "too many unpaired devices");
                return Err(ApiError::Refused(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too_many_devices",
                    "Try again later.",
                ));
            }
            let id = Uuid::now_v7();
            let name = format!("mosaic {}", &r.hardware_id[8..]);
            // Two first registrations at once: the second one loses here and may simply retry.
            sqlx::query!(
                "INSERT INTO devices (id, hardware_id, secret_hash, code, name, firmware)
                 VALUES ($1, $2, $3, $4, $5, $6)",
                id,
                r.hardware_id,
                &hash[..],
                new_code()?,
                name,
                r.firmware
            )
            .execute(&mut *tx)
            .await?;
            let payload = json!({ "hardware_id": r.hardware_id, "again": false });
            events::device(&state.bus, &mut tx, "registered", id, payload).await?;
            id
        }
    };
    let device = sqlx::query_as!(
        Device,
        "SELECT id, hardware_id, secret_hash, code, name, firmware, owner_id, session_id, paired_at, last_seen_at
           FROM devices WHERE id = $1",
        id
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(device)
}

/// The device with this secret. Hashes are compared, so timing reveals nothing useful.
pub async fn authenticate(
    db: &PgPool,
    hardware_id: &str,
    secret: &str,
) -> Result<Option<Device>, sqlx::Error> {
    sqlx::query_as!(
        Device,
        "UPDATE devices SET last_seen_at = now() WHERE hardware_id = $1 AND secret_hash = $2
         RETURNING id, hardware_id, secret_hash, code, name, firmware, owner_id, session_id, paired_at, last_seen_at",
        hardware_id,
        &hash(secret)[..]
    )
    .fetch_optional(db)
    .await
}

/// The second half of pairing: the digits from the website, entered on the device. Returns the new owner.
pub async fn finish_pairing(
    state: &AppState,
    device: &Device,
    digits: &str,
) -> Result<Uuid, ApiError> {
    let refuse = |code, message| Err(ApiError::Refused(StatusCode::CONFLICT, code, message));
    let mut tx = state.db.begin().await?;
    // The device's row is the lock: pairing, releasing and starting over wait for each other.
    let owner = sqlx::query_scalar!(
        "SELECT owner_id FROM devices WHERE id = $1 FOR UPDATE",
        device.id
    )
    .fetch_one(&mut *tx)
    .await?;
    if owner.is_some() {
        return refuse("device_paired", "This device is paired already.");
    }
    let pairing = sqlx::query!(
        r#"UPDATE pairings SET attempts = attempts + 1 WHERE device_id = $1
           RETURNING user_id, digits, attempts, expires_at > now() AS "live!""#,
        device.id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(p) = pairing else {
        return refuse("no_pairing", "Add the device on the website first.");
    };
    let correct = p.digits == digits;
    if !p.live || (!correct && p.attempts >= state.config.limits.devices.pairing_attempts) {
        sqlx::query!("DELETE FROM pairings WHERE device_id = $1", device.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return refuse(
            "pairing_ended",
            "This code no longer works. Start again on the website.",
        );
    }
    if !correct {
        tx.commit().await?; // keeps the attempt
        return refuse("wrong_digits", "That is not the right code.");
    }
    let Some(session) = state
        .identity
        .create_session(p.user_id, &device.name)
        .await?
    else {
        return refuse("account_unavailable", "This account cannot be used.");
    };
    let saved = async {
        sqlx::query!("DELETE FROM pairings WHERE device_id = $1", device.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query!(
            "UPDATE devices SET owner_id = $2, session_id = $3, paired_at = now() WHERE id = $1",
            device.id,
            p.user_id,
            session
        )
        .execute(&mut *tx)
        .await?;
        // Someone else's apps do not come with the device; one's own are still there
        let others = sqlx::query!(
            "DELETE FROM installs WHERE device_id = $1 AND user_id <> $2 RETURNING app_id, user_id",
            device.id,
            p.user_id
        )
        .fetch_all(&mut *tx)
        .await?;
        for i in others {
            let payload = json!({ "user_id": i.user_id, "reason": "new_owner" });
            events::install(
                &state.bus,
                &mut tx,
                "uninstalled",
                device.id,
                &i.app_id,
                payload,
            )
            .await?;
        }
        let payload = json!({ "user_id": p.user_id });
        events::device(&state.bus, &mut tx, "paired", device.id, payload).await?;
        tx.commit().await?;
        Ok::<_, ApiError>(())
    }
    .await;
    if let Err(e) = saved {
        end_session(state, session).await;
        return Err(e);
    }
    tracing::info!(device = %device.id, user = %p.user_id, "paired");
    Ok(p.user_id)
}

/// An access token for a paired device. When its session has ended ("sign out everywhere", a suspended
/// account), the pairing ends with it.
pub async fn access_token(state: &AppState, device: &Device) -> Result<AccessToken, ApiError> {
    let not_paired =
        ApiError::Refused(StatusCode::CONFLICT, "not_paired", "Pair the device first.");
    let Some(session) = device.session_id else {
        return Err(not_paired);
    };
    match state.identity.token(session).await? {
        Some(token) => Ok(token),
        None => {
            unpair(state, device.id, session, "session_ended").await?;
            tracing::info!(device = %device.id, "its session has ended, so it is no longer paired");
            Err(not_paired)
        }
    }
}

/// Ends the pairing of a device: from the device itself, or by its owner on the website.
pub async fn release(state: &AppState, device: &Device) -> Result<(), ApiError> {
    if let Some(session) = device.session_id
        && unpair(state, device.id, session, "removed").await?
    {
        tracing::info!(device = %device.id, "released");
        end_session(state, session).await;
    }
    Ok(())
}

/// Only while it still has that session, so that a late release never ends a newer pairing.
async fn unpair(
    state: &AppState,
    device: Uuid,
    session: Uuid,
    reason: &str,
) -> Result<bool, ApiError> {
    let mut tx = state.db.begin().await?;
    let owner = sqlx::query_scalar!(
        r#"UPDATE devices d SET owner_id = NULL, session_id = NULL, paired_at = NULL
             FROM (SELECT id, owner_id FROM devices WHERE id = $1 AND session_id = $2 FOR UPDATE) old
            WHERE d.id = old.id RETURNING old.owner_id"#,
        device,
        session
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(owner) = owner else {
        return Ok(false);
    };
    let payload = json!({ "user_id": owner, "reason": reason });
    events::device(&state.bus, &mut tx, "released", device, payload).await?;
    tx.commit().await?;
    Ok(true)
}

/// Nobody holds the session any more, so a failure only leaves it to expire.
async fn end_session(state: &AppState, session: Uuid) {
    if let Err(e) = state.identity.end_session(session).await {
        tracing::warn!(error = %e, %session, "could not end a device's session");
    }
}

// ---- From its owner, on the website ----

pub async fn of_person(db: &PgPool, user: Uuid) -> Result<Vec<Device>, sqlx::Error> {
    sqlx::query_as!(
        Device,
        "SELECT id, hardware_id, secret_hash, code, name, firmware, owner_id, session_id, paired_at, last_seen_at
           FROM devices WHERE owner_id = $1 ORDER BY name, id",
        user
    )
    .fetch_all(db)
    .await
}

/// The person's device, or 404: the same answer for "missing" and "someone else's".
pub async fn owned(db: &PgPool, user: Uuid, id: Uuid) -> Result<Device, ApiError> {
    sqlx::query_as!(
        Device,
        "SELECT id, hardware_id, secret_hash, code, name, firmware, owner_id, session_id, paired_at, last_seen_at
           FROM devices WHERE id = $1 AND owner_id = $2",
        id,
        user
    )
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)
}

/// The first half of pairing: the device's code, typed on the website. Returns the device's id; its digits
/// are then on [`pairing`]. Starting again replaces the digits.
pub async fn start_pairing(
    db: &PgPool,
    user: Uuid,
    typed: &str,
    limits: &DeviceLimits,
) -> Result<Uuid, ActionError> {
    let mut tx = db.begin().await?;
    let device = sqlx::query!(
        "SELECT id, owner_id FROM devices WHERE code = $1 FOR UPDATE",
        read_code(typed)
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(device) = device else {
        return Err(invalid("code", "No device shows this code."));
    };
    match device.owner_id {
        Some(owner) if owner == user => {
            return Err(invalid("code", "This device is yours already."));
        }
        Some(_) => {
            return Err(invalid(
                "code",
                "This device belongs to someone else. They have to remove it first.",
            ));
        }
        None => {}
    }
    let owned = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM devices WHERE owner_id = $1"#,
        user
    )
    .fetch_one(&mut *tx)
    .await?;
    if owned >= limits.per_person {
        return Err(invalid(
            "code",
            "You have too many devices. Remove one first.",
        ));
    }
    sqlx::query!(
        "INSERT INTO pairings (device_id, user_id, digits, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(secs => $4::bigint))
         ON CONFLICT (device_id) DO UPDATE SET user_id = EXCLUDED.user_id, digits = EXCLUDED.digits,
             attempts = 0, expires_at = EXCLUDED.expires_at",
        device.id,
        user,
        new_digits().map_err(ApiError::from)?,
        limits.pairing_ttl_secs
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(device.id)
}

/// The person's unfinished pairing of this device.
pub async fn pairing(
    db: &PgPool,
    user: Uuid,
    device: Uuid,
) -> Result<Option<Pairing>, sqlx::Error> {
    sqlx::query_as!(
        Pairing,
        "SELECT digits, expires_at FROM pairings
          WHERE device_id = $1 AND user_id = $2 AND expires_at > now()",
        device,
        user
    )
    .fetch_optional(db)
    .await
}

pub async fn cancel_pairing(db: &PgPool, user: Uuid, device: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM pairings WHERE device_id = $1 AND user_id = $2",
        device,
        user
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn rename(
    state: &AppState,
    user: Uuid,
    device: Uuid,
    name: &str,
) -> Result<(), ApiError> {
    let mut tx = state.db.begin().await?;
    sqlx::query!("UPDATE devices SET name = $2 WHERE id = $1", device, name)
        .execute(&mut *tx)
        .await?;
    let payload = json!({ "user_id": user, "name": name });
    events::device(&state.bus, &mut tx, "renamed", device, payload).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_easy_to_read_and_forgiving_to_type() {
        for _ in 0..200 {
            let code = new_code().unwrap();
            assert_eq!(code.len(), CODE_LENGTH);
            assert!(code.bytes().all(|b| ALPHABET.contains(&b)), "{code}");
            assert_eq!(read_code(&show_code(&code).to_lowercase()), code);
            assert_eq!(new_digits().unwrap().len(), 6);
        }
        assert_eq!(show_code("ABCDEFGH"), "ABCD-EFGH");
    }
}
