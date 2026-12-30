//! Vouchers (moved from Baldosa, tiles/docs/coins-and-rentals.md §4): an admin creates a code worth some
//! coins, redeemable a number of times until it expires or is disabled; each member redeems a code at most
//! once. Codes are stored normalised: upper case, `A-Z 0-9` in groups joined by `-`.

use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{
    Credited, WalletError, check_memo, credit,
    ledger::{self, TransferKind},
};
use crate::{audit, config::WalletLimits};

/// Letters and digits that cannot be confused (no I, O, 0, 1).
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// A generated code: three groups of four.
const GROUPS: usize = 3;
const GROUP_LEN: usize = 4;
/// Fresh codes tried before giving up when generated codes keep colliding.
const GENERATE_ATTEMPTS: u32 = 8;
/// SQLSTATE of a unique violation.
const UNIQUE_VIOLATION: &str = "23505";

#[derive(Debug, thiserror::Error)]
pub enum VoucherError {
    #[error("that code is not valid")]
    UnknownCode,
    /// Its time was up then, or an admin ended it (`None`).
    #[error("this voucher has ended")]
    Ended(Option<OffsetDateTime>),
    #[error("this voucher was used as often as it can be")]
    UsedUp,
    #[error("you already redeemed this voucher")]
    AlreadyRedeemed,
    #[error("a voucher with this code already exists")]
    CodeTaken,
    #[error("{field}: {message}")]
    Invalid {
        field: &'static str,
        message: String,
    },
    #[error(transparent)]
    Wallet(#[from] WalletError),
}

impl From<sqlx::Error> for VoucherError {
    fn from(e: sqlx::Error) -> Self {
        Self::Wallet(e.into())
    }
}

/// The normalisation Baldosa used for its vouchers (kept so codes moved from Baldosa keep working):
/// surrounding space dropped, upper case, runs of spaces, underscores and hyphens become one hyphen
/// (`" sol teja_4821 "` → `"SOL-TEJA-4821"`).
pub fn normalise_code(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_sep = false;
    for c in raw.trim().chars() {
        if c.is_whitespace() || c == '_' || c == '-' {
            pending_sep = true;
            continue;
        }
        if pending_sep && !out.is_empty() {
            out.push('-');
        }
        pending_sep = false;
        out.extend(c.to_uppercase());
    }
    out
}

/// `code` normalised ([`normalise_code`]), or `None` when it cannot be a code (`A-Z 0-9` in groups
/// joined by `-`, up to `max_chars`).
pub fn normalise(code: &str, max_chars: usize) -> Option<String> {
    let c = normalise_code(code);
    let ok = !c.is_empty()
        && c.chars().count() <= max_chars
        && c.split('-').all(|g| {
            !g.is_empty()
                && g.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        });
    ok.then_some(c)
}

/// What the store keeps to find a voucher: SHA-256 of the normalised code. Apps importing vouchers send
/// it as lowercase hex (`code_hash`, store/docs/store-contract.md).
pub fn code_hash(normalised: &str) -> Vec<u8> {
    Sha256::digest(normalised.as_bytes()).to_vec()
}

/// A random code like `K7QF-2MZX-HT4P`.
pub fn generate() -> String {
    let bytes = Uuid::new_v4().into_bytes();
    let chars: Vec<char> = bytes
        .iter()
        .take(GROUPS * GROUP_LEN)
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
        .collect();
    chars
        .chunks(GROUP_LEN)
        .map(|g| g.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// What an admin asks for.
#[derive(Debug, Clone)]
pub struct NewVoucher {
    /// `None`: generate one.
    pub code: Option<String>,
    pub amount: i64,
    pub max_redemptions: i64,
    /// Days until it expires; `None` = never.
    pub days: Option<i64>,
    pub note: String,
}

/// A voucher as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voucher {
    pub id: Uuid,
    pub code: Option<String>,
    pub amount: i64,
    pub max_redemptions: i32,
    pub redeemed_count: i32,
    pub expires_at: Option<OffsetDateTime>,
    pub disabled_at: Option<OffsetDateTime>,
    pub note: Option<String>,
    pub created_at: OffsetDateTime,
}

fn bad(field: &'static str, message: impl Into<String>) -> VoucherError {
    VoucherError::Invalid {
        field,
        message: message.into(),
    }
}

/// Creates a voucher (audited). `key` is the action's Idempotency-Key: a retry returns the same voucher.
pub async fn create(
    pool: &PgPool,
    actor: Option<Uuid>,
    v: &NewVoucher,
    key: Option<&str>,
    limits: &WalletLimits,
) -> Result<Voucher, VoucherError> {
    ledger::check_amount(v.amount, limits.voucher_amount_max)
        .map_err(|e| bad("amount", e.to_string()))?;
    if v.max_redemptions < 1 || v.max_redemptions > limits.voucher_redemptions_max {
        return Err(bad(
            "max_redemptions",
            format!("From 1 to {}.", limits.voucher_redemptions_max),
        ));
    }
    let max_redemptions =
        i32::try_from(v.max_redemptions).map_err(|_| bad("max_redemptions", "Too many."))?;
    if let Some(d) = v.days
        && (d < 1 || d > limits.voucher_days_max)
    {
        return Err(bad(
            "days",
            format!("From 1 to {} days.", limits.voucher_days_max),
        ));
    }
    let note =
        check_memo(&v.note, limits.memo_chars, false).map_err(|e| bad("note", e.to_string()))?;
    let given = match &v.code {
        Some(c) if !c.trim().is_empty() => {
            Some(normalise(c, limits.voucher_code_chars).ok_or_else(|| {
                bad(
                    "code",
                    format!(
                        "Letters and digits in groups joined by -, up to {} characters.",
                        limits.voucher_code_chars
                    ),
                )
            })?)
        }
        _ => None,
    };
    let actor_ns = actor.map_or_else(|| "cli".to_owned(), |a| a.to_string());
    let idem = key.map(|k| format!("{actor_ns}:{k}"));
    let hash = Sha256::digest(
        format!(
            "{:?}|{}|{}|{:?}|{:?}",
            given, v.amount, v.max_redemptions, v.days, note
        )
        .as_bytes(),
    )
    .to_vec();
    if let Some(idem) = &idem
        && let Some(r) = sqlx::query!(
            "SELECT id, request_hash FROM vouchers WHERE idempotency_key = $1",
            idem
        )
        .fetch_optional(pool)
        .await?
    {
        if r.request_hash.as_deref() != Some(hash.as_slice()) {
            return Err(WalletError::IdempotencyConflict.into());
        }
        return get(pool, r.id).await?.ok_or(VoucherError::UnknownCode);
    }
    let expires_at = v
        .days
        .map(|d| OffsetDateTime::now_utc() + Duration::days(d));
    for _ in 0..GENERATE_ATTEMPTS {
        let code = given.clone().unwrap_or_else(generate);
        let id = Uuid::now_v7();
        let mut tx = pool.begin().await?;
        let inserted = sqlx::query!(
            "INSERT INTO vouchers (id, code, code_hash, amount, max_redemptions, expires_at, note, created_by,
                                   idempotency_key, request_hash)
             VALUES ($1, $2, $10, $3, $4, $5, $6, $7, $8, $9)",
            id,
            code,
            v.amount,
            max_redemptions,
            expires_at,
            note,
            actor,
            idem,
            hash,
            code_hash(&code)
        )
        .execute(&mut *tx)
        .await;
        match inserted {
            Ok(_) => {}
            Err(e)
                if e.as_database_error()
                    .and_then(|d| d.constraint())
                    .is_some_and(|c| c == "vouchers_code_key" || c == "vouchers_code_hash_key") =>
            {
                if given.is_some() {
                    return Err(VoucherError::CodeTaken);
                }
                continue;
            }
            Err(e)
                if e.as_database_error()
                    .and_then(|d| d.code())
                    .is_some_and(|c| c == UNIQUE_VIOLATION) =>
            {
                // The same key, concurrently: answer with that voucher.
                drop(tx);
                return Box::pin(create(pool, actor, v, key, limits)).await;
            }
            Err(e) => return Err(e.into()),
        }
        audit::record(
            &mut tx,
            actor,
            "wallet.voucher.create",
            json!({ "voucher_id": id, "code": code, "amount": v.amount,
                    "max_redemptions": v.max_redemptions, "days": v.days }),
        )
        .await?;
        tx.commit().await?;
        return get(pool, id).await?.ok_or(VoucherError::UnknownCode);
    }
    Err(VoucherError::CodeTaken)
}

pub async fn get(pool: &PgPool, id: Uuid) -> Result<Option<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note, created_at
           FROM vouchers WHERE id = $1",
        id
    )
    .fetch_optional(pool)
    .await
}

pub async fn list(pool: &PgPool, limit: i64) -> Result<Vec<Voucher>, sqlx::Error> {
    sqlx::query_as!(
        Voucher,
        "SELECT id, code, amount, max_redemptions, redeemed_count, expires_at, disabled_at, note, created_at
           FROM vouchers ORDER BY created_at DESC LIMIT $1",
        limit
    )
    .fetch_all(pool)
    .await
}

/// Disables a voucher (audited); `false` when it was already disabled or does not exist.
pub async fn disable(pool: &PgPool, actor: Option<Uuid>, id: Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let n = sqlx::query!(
        "UPDATE vouchers SET disabled_at = now() WHERE id = $1 AND disabled_at IS NULL",
        id
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n > 0 {
        audit::record(
            &mut tx,
            actor,
            "wallet.voucher.disable",
            json!({ "voucher_id": id }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n > 0)
}

/// Whether `user` has redeemed the voucher with this (normalised) code.
pub async fn redeemed_by(pool: &PgPool, code: &str, user: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM voucher_redemptions r JOIN vouchers v ON v.id = r.voucher_id
                           WHERE v.code_hash = $1 AND r.user_id = $2) AS "yes!""#,
        code_hash(code),
        user
    )
    .fetch_one(pool)
    .await
}

/// What a redemption did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub code: String,
    pub amount: i64,
    pub balance: i64,
}

/// Redeems `code` for `user` in the caller's transaction.
pub async fn redeem(
    conn: &mut PgConnection,
    user: Uuid,
    code: &str,
    limits: &WalletLimits,
) -> Result<Redeemed, VoucherError> {
    let code = normalise(code, limits.voucher_code_chars).ok_or(VoucherError::UnknownCode)?;
    let v = sqlx::query!(
        "SELECT id, amount, max_redemptions, redeemed_count, expires_at,
                (disabled_at IS NOT NULL) AS \"disabled!\",
                coalesce(expires_at <= now(), false) AS \"expired!\"
           FROM vouchers WHERE code_hash = $1 FOR UPDATE",
        code_hash(&code)
    )
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(VoucherError::UnknownCode)?;
    let already = sqlx::query_scalar!(
        "SELECT 1 AS \"one!\" FROM voucher_redemptions WHERE voucher_id = $1 AND user_id = $2",
        v.id,
        user
    )
    .fetch_optional(&mut *conn)
    .await?;
    if already.is_some() {
        return Err(VoucherError::AlreadyRedeemed);
    }
    if v.disabled {
        return Err(VoucherError::Ended(None));
    }
    if v.expired {
        return Err(VoucherError::Ended(v.expires_at));
    }
    if v.redeemed_count >= v.max_redemptions {
        return Err(VoucherError::UsedUp);
    }
    let Credited {
        transfer_id,
        balance_after,
        ..
    } = credit(
        conn,
        TransferKind::Voucher,
        user,
        v.amount,
        format!("voucher:{}:{user}", v.id),
        None,
        Some(user),
        limits.balance_max,
    )
    .await?;
    sqlx::query!(
        "INSERT INTO voucher_redemptions (voucher_id, user_id, transfer_id) VALUES ($1, $2, $3)",
        v.id,
        user,
        transfer_id
    )
    .execute(&mut *conn)
    .await?;
    Ok(Redeemed {
        code,
        amount: v.amount,
        balance: balance_after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_normalised() {
        assert_eq!(normalise(" ab12-cd ", 32), Some("AB12-CD".into()));
        assert_eq!(normalise("ab12 cd", 32), Some("AB12-CD".into()));
        assert_eq!(
            normalise(" sol teja_4821 ", 32),
            Some("SOL-TEJA-4821".into())
        );
        assert_eq!(normalise("a--b", 32), Some("A-B".into()));
        assert_eq!(normalise("a.b", 32), None);
        assert_eq!(normalise("", 32), None);
        assert_eq!(normalise("ABCDEF", 5), None);
        let g = generate();
        assert_eq!(g.len(), 14);
        assert_eq!(normalise(&g, 32), Some(g));
    }
}
