//! Coin operations shared by the UI actions and the admin CLI (`docs/05-coins-and-rentals.md`):
//! grants, voucher creation, disabling and redemption, and the welcome bonus. Every coin movement goes
//! through [`crate::ledger::transfer`]; admin operations are written to the audit log in the same
//! transaction.
//!
//! With `store.wallet = "store"` (ADR-0026) grants and the welcome bonus are app grants in the
//! platform wallet (`POST /internal/wallet/grants`), and vouchers belong to the store: redeeming,
//! creating and disabling them here answers [`CoinsError::VouchersMoved`].

use baldosa_core::{
    ledger::{LedgerError, TransferKind, check_amount},
    voucher::{self, VoucherCaps, VoucherError, VoucherState},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::{Date, OffsetDateTime, Time};
use uuid::Uuid;

use crate::{
    config::{Config, WalletMode},
    ledger::{self, MINT, Outcome, TransferError, TransferRequest},
    repo::{
        audit, ledger as accounts, users,
        vouchers::{self, NewVoucher, Voucher},
    },
    store::client::{GrantKind, WalletError},
    wallet::{self, GrantPayload, Wallet},
};

/// SQLSTATE of a unique violation.
const UNIQUE_VIOLATION: &str = "23505";
/// Fresh codes tried before giving up when generated codes keep colliding.
const GENERATE_ATTEMPTS: u32 = 8;

/// Who performs an admin operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// A signed-in admin (UI actions).
    Admin(Uuid),
    /// `baldosa admin …` on the server.
    Cli,
}

impl Actor {
    pub fn user_id(self) -> Option<Uuid> {
        match self {
            Self::Admin(id) => Some(id),
            Self::Cli => None,
        }
    }

    /// Namespace of the actor's idempotency keys.
    fn namespace(self) -> String {
        match self {
            Self::Admin(id) => id.to_string(),
            Self::Cli => "cli".to_owned(),
        }
    }

    fn via(self) -> &'static str {
        match self {
            Self::Admin(_) => "ui",
            Self::Cli => "cli",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CoinsError {
    #[error("no such user")]
    NoSuchUser,
    #[error("no such voucher")]
    NoSuchVoucher,
    #[error("a memo is required, up to {max} characters")]
    Memo { max: u32 },
    #[error(transparent)]
    Ledger(#[from] LedgerError),
    #[error(transparent)]
    Voucher(#[from] VoucherError),
    #[error("that code is not valid")]
    UnknownCode,
    #[error("this voucher was already redeemed on this account")]
    AlreadyRedeemed,
    #[error("a voucher with this code already exists")]
    CodeTaken,
    #[error("the idempotency key was already used for a different request")]
    IdempotencyConflict,
    /// `store.wallet = "store"`: vouchers are redeemed and managed in the store.
    #[error("vouchers are managed in the store's wallet")]
    VouchersMoved,
    /// The platform wallet refused the grant, or could not be reached.
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<TransferError> for CoinsError {
    fn from(e: TransferError) -> Self {
        match e {
            TransferError::Rule(r) => Self::Ledger(r),
            TransferError::IdempotencyConflict => Self::IdempotencyConflict,
            TransferError::UnknownAccount(id) => {
                Self::Internal(anyhow::anyhow!("unknown account {id}"))
            }
            TransferError::Database(d) => Self::Database(d),
        }
    }
}

/// The result of a grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    pub transfer_id: Uuid,
    /// The member's balance now.
    pub balance: i64,
    /// `true` when this request was a retry of an applied grant.
    pub replayed: bool,
}

/// Checks a memo (grants: required) against `limits.coins.memo_max`; returns it trimmed.
pub fn check_memo(
    config: &Config,
    memo: &str,
    required: bool,
) -> Result<Option<String>, CoinsError> {
    let max = config.limits.coins.memo_max;
    let memo = memo.trim();
    if memo.chars().count() > max as usize
        || memo.chars().any(char::is_control)
        || (required && memo.is_empty())
    {
        return Err(CoinsError::Memo { max });
    }
    Ok((!memo.is_empty()).then(|| memo.to_owned()))
}

/// Grants `amount` coins from the mint to `user`, with a memo shown in their wallet. `key` is the
/// client's idempotency key (the CLI makes one up per run). Uses the ledger `store.wallet` names.
pub async fn grant(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    user: Uuid,
    amount: i64,
    memo: &str,
    key: &str,
) -> Result<Granted, CoinsError> {
    grant_in(
        db,
        config,
        &Wallet::from_config(config)?,
        actor,
        user,
        amount,
        memo,
        key,
    )
    .await
}

/// [`grant`] with the given wallet: in `store` mode an app grant (`kind: grant`) in the platform
/// wallet under `grant:{actor}:{key}`, audited here once per wallet transfer.
#[allow(clippy::too_many_arguments)]
pub async fn grant_in(
    db: &PgPool,
    config: &Config,
    wallet: &Wallet,
    actor: Actor,
    user: Uuid,
    amount: i64,
    memo: &str,
    key: &str,
) -> Result<Granted, CoinsError> {
    check_amount(amount, config.limits.coins.admin_grant_max)?;
    let memo = check_memo(config, memo, true)?;
    if let Some(client) = wallet.store() {
        let target = users::summary(db, user)
            .await?
            .ok_or(CoinsError::NoSuchUser)?;
        let g = client
            .grant(
                user,
                amount,
                GrantKind::Grant,
                &format!("grant:{}:{key}", actor.namespace()),
                memo.as_deref(),
            )
            .await?;
        let mut tx = db.begin().await?;
        let replayed = audit::exists_for_transfer(&mut *tx, "grant", g.transfer_id).await?;
        if !replayed {
            audit::record(
                &mut *tx,
                actor.user_id(),
                "grant",
                json!({
                    "user_id": user,
                    "email": target.email,
                    "amount": amount,
                    "memo": memo,
                    "transfer_id": g.transfer_id,
                    "wallet": "store",
                    "via": actor.via(),
                }),
            )
            .await?;
        }
        tx.commit().await?;
        return Ok(Granted {
            transfer_id: g.transfer_id,
            balance: g.balance_after,
            replayed,
        });
    }
    let mut tx = db.begin().await?;
    let target = users::summary(&mut *tx, user)
        .await?
        .ok_or(CoinsError::NoSuchUser)?;
    let account = accounts::ensure_member_account(&mut tx, user).await?;
    let outcome = ledger::transfer(
        &mut tx,
        &TransferRequest {
            kind: TransferKind::Grant,
            idempotency_key: format!("grant:{}:{key}", actor.namespace()),
            created_by: actor.user_id(),
            memo: memo.as_deref(),
            from: MINT,
            to: account,
            amount,
        },
        config.limits.coins.member_balance_max,
    )
    .await?;
    let replayed = matches!(outcome, Outcome::Replayed(_));
    if replayed {
        tx.rollback().await?;
    } else {
        audit::record(
            &mut *tx,
            actor.user_id(),
            "grant",
            json!({
                "user_id": user,
                "email": target.email,
                "amount": amount,
                "memo": memo,
                "transfer_id": outcome.transfer().id,
                "via": actor.via(),
            }),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(Granted {
        transfer_id: outcome.transfer().id,
        balance: accounts::balance_of(db, user).await?,
        replayed,
    })
}

/// The result of a redemption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemed {
    pub code: String,
    pub amount: i64,
    pub balance: i64,
    pub replayed: bool,
}

fn unix(t: OffsetDateTime) -> i64 {
    t.unix_timestamp()
}

/// Redeems a voucher code for `user` (`docs/05-coins-and-rentals.md` §4): one transaction that locks
/// the voucher row, checks the member's earlier redemption, expiry and count, then records the
/// redemption and the `mint → member` transfer (the redemption trigger increments the count, the
/// `CHECK` caps it). A retry with the same `request_key` answers like the first request.
pub async fn redeem(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    raw_code: &str,
    request_key: &str,
) -> Result<Redeemed, CoinsError> {
    if config.store.wallet == WalletMode::Store {
        return Err(CoinsError::VouchersMoved);
    }
    let caps = &config.limits.coins;
    let code = voucher::normalise_code(raw_code);
    if voucher::check_code(&code, caps.voucher_code_min, caps.voucher_code_max).is_err() {
        return Err(CoinsError::UnknownCode);
    }
    let mut tx = db.begin().await?;
    let v = vouchers::lock_by_code(&mut tx, &code)
        .await?
        .ok_or(CoinsError::UnknownCode)?;
    if let Some((_, earlier_key)) = vouchers::redemption_of(&mut tx, v.id, user).await? {
        tx.rollback().await?;
        if earlier_key != request_key {
            return Err(CoinsError::AlreadyRedeemed);
        }
        return Ok(Redeemed {
            code: v.code,
            amount: v.amount,
            balance: accounts::balance_of(db, user).await?,
            replayed: true,
        });
    }
    voucher::check_redeemable(
        &VoucherState {
            max_redemptions: v.max_redemptions,
            redeemed_count: v.redeemed_count,
            expires_at: v.expires_at.map(unix),
            disabled: v.disabled_at.is_some(),
        },
        unix(OffsetDateTime::now_utc()),
    )?;
    let account = accounts::ensure_member_account(&mut tx, user).await?;
    let outcome = ledger::transfer(
        &mut tx,
        &TransferRequest {
            kind: TransferKind::Voucher,
            idempotency_key: format!("voucher:{}:{user}", v.id),
            created_by: Some(user),
            memo: None,
            from: MINT,
            to: account,
            amount: v.amount,
        },
        caps.member_balance_max,
    )
    .await?;
    let Outcome::Posted(t) = outcome else {
        // A transfer under the deterministic key without a redemption row cannot happen (both are
        // written in one transaction); refuse rather than credit twice.
        return Err(CoinsError::AlreadyRedeemed);
    };
    vouchers::insert_redemption(&mut tx, v.id, user, t.id, request_key).await?;
    tx.commit().await?;
    Ok(Redeemed {
        code: v.code,
        amount: v.amount,
        balance: accounts::balance_of(db, user).await?,
        replayed: false,
    })
}

/// A voucher to create. `code: None` generates `WORD-WORD-NNNN`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoucherInput {
    pub code: Option<String>,
    pub amount: i64,
    pub max_redemptions: i32,
    /// Last valid day (UTC); the voucher expires at the following midnight.
    pub expires_on: Option<Date>,
    pub note: Option<String>,
}

/// `expires_on` → the instant the voucher stops working (the next midnight, UTC).
pub fn expiry_instant(day: Date) -> Option<OffsetDateTime> {
    day.next_day()
        .map(|d| d.with_time(Time::MIDNIGHT).assume_utc())
}

fn random_u64() -> Result<u64, CoinsError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(u64::from_le_bytes(bytes))
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION)
}

/// SHA-256 of a voucher creation's terms as the admin sent them (code normalised, note trimmed).
fn voucher_request_hash(input: &VoucherInput) -> Result<Vec<u8>, CoinsError> {
    let canonical = json!({
        "code": input
            .code
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(voucher::normalise_code),
        "amount": input.amount,
        "max_redemptions": input.max_redemptions,
        "expires_on": input.expires_on.map(|d| d.to_string()),
        "note": input.note.as_deref().map(str::trim).filter(|n| !n.is_empty()),
    });
    let bytes = serde_json::to_vec(&canonical).map_err(anyhow::Error::from)?;
    Ok(Sha256::digest(&bytes).to_vec())
}

/// What an existing voucher under the same idempotency key means for this request: a replay when the
/// same terms created it (or it predates stored request hashes), a conflict otherwise.
fn replay(
    (v, stored): (Voucher, Option<Vec<u8>>),
    hash: &[u8],
) -> Result<(Voucher, bool), CoinsError> {
    match stored {
        Some(stored) if stored != hash => Err(CoinsError::IdempotencyConflict),
        _ => Ok((v, true)),
    }
}

/// Creates a voucher. With an idempotency `key`, a retry with the same terms returns the voucher the
/// first request made (`true` = replayed); the same key with other terms is
/// [`CoinsError::IdempotencyConflict`].
pub async fn create_voucher(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    input: &VoucherInput,
    key: Option<&str>,
) -> Result<(Voucher, bool), CoinsError> {
    if config.store.wallet == WalletMode::Store {
        return Err(CoinsError::VouchersMoved);
    }
    let caps = &config.limits.coins;
    let key = key.map(|k| format!("{}:{k}", actor.namespace()));
    let hash = voucher_request_hash(input)?;
    if let Some(k) = &key
        && let Some(existing) = vouchers::by_idempotency_key(db, k).await?
    {
        return replay(existing, &hash);
    }
    let given = match &input.code {
        Some(raw) if !raw.trim().is_empty() => {
            let code = voucher::normalise_code(raw);
            voucher::check_code(&code, caps.voucher_code_min, caps.voucher_code_max)?;
            Some(code)
        }
        _ => None,
    };
    let expires_at = input.expires_on.and_then(expiry_instant);
    voucher::check_new(
        input.amount,
        input.max_redemptions,
        expires_at.map(unix),
        unix(OffsetDateTime::now_utc()),
        VoucherCaps {
            amount_max: caps.voucher_amount_max,
            max_redemptions_max: caps.voucher_max_redemptions_max,
        },
    )?;
    let note = check_memo(config, input.note.as_deref().unwrap_or_default(), false)?;
    for _ in 0..GENERATE_ATTEMPTS {
        let code = match &given {
            Some(c) => c.clone(),
            None => {
                let code = voucher::generate_code(random_u64()?);
                // `Config::validate` keeps the caps around the generated lengths; check anyway so a
                // generated code is always one members can type in.
                voucher::check_code(&code, caps.voucher_code_min, caps.voucher_code_max)?;
                code
            }
        };
        let mut tx = db.begin().await?;
        let inserted = vouchers::insert(
            &mut tx,
            &NewVoucher {
                code: &code,
                amount: input.amount,
                max_redemptions: input.max_redemptions,
                expires_at,
                note: note.as_deref(),
                created_by: actor.user_id(),
                idempotency_key: key.as_deref(),
                request_hash: key.is_some().then_some(hash.as_slice()),
            },
        )
        .await;
        let v = match inserted {
            Ok(Some(v)) => v,
            Ok(None) => {
                drop(tx);
                // The code is taken, perhaps by a concurrent request with our key and the same code.
                if let Some(k) = &key
                    && let Some(existing) = vouchers::by_idempotency_key(db, k).await?
                {
                    return replay(existing, &hash);
                }
                if given.is_some() {
                    return Err(CoinsError::CodeTaken);
                }
                continue;
            }
            Err(e) if is_unique_violation(&e) => {
                // A concurrent request with the same idempotency key won.
                drop(tx);
                if let Some(k) = &key
                    && let Some(existing) = vouchers::by_idempotency_key(db, k).await?
                {
                    return replay(existing, &hash);
                }
                return Err(e.into());
            }
            Err(e) => return Err(e.into()),
        };
        audit::record(
            &mut *tx,
            actor.user_id(),
            "voucher.create",
            json!({
                "voucher_id": v.id,
                "code": v.code,
                "amount": v.amount,
                "max_redemptions": v.max_redemptions,
                "expires_at": v.expires_at.map(unix),
                "note": v.note,
                "via": actor.via(),
            }),
        )
        .await?;
        tx.commit().await?;
        return Ok((v, false));
    }
    Err(CoinsError::CodeTaken)
}

/// Disables a voucher; `false` when it already was.
pub async fn disable_voucher(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    id: Uuid,
) -> Result<bool, CoinsError> {
    if config.store.wallet == WalletMode::Store {
        return Err(CoinsError::VouchersMoved);
    }
    let mut tx = db.begin().await?;
    let changed = vouchers::disable(&mut tx, id)
        .await?
        .ok_or(CoinsError::NoSuchVoucher)?;
    if changed {
        let v = vouchers::get(&mut *tx, id)
            .await?
            .ok_or(CoinsError::NoSuchVoucher)?;
        audit::record(
            &mut *tx,
            actor.user_id(),
            "voucher.disable",
            json!({ "voucher_id": id, "code": v.code, "via": actor.via() }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(changed)
}

/// The welcome bonus (`coins.welcome_bonus`, 0 = off) for a user created in this transaction. The key
/// `welcome:{user}` makes it once per user, ever. In `store` mode it is queued on the bus with the
/// user's creation (a `wallet.grant` message, applied in the platform wallet after commit).
pub async fn welcome(
    conn: &mut PgConnection,
    config: &Config,
    user: Uuid,
) -> Result<(), CoinsError> {
    let amount = config.coins.welcome_bonus;
    if amount <= 0 {
        return Ok(());
    }
    if config.store.wallet == WalletMode::Store {
        wallet::queue_grant(
            conn,
            config,
            &GrantPayload {
                user_id: user,
                amount,
                kind: GrantKind::Welcome.as_str().to_owned(),
                idempotency_key: format!("welcome:{user}"),
                memo: None,
            },
        )
        .await
        .map_err(|e| anyhow::anyhow!("queueing the welcome bonus: {e}"))?;
        return Ok(());
    }
    let account = accounts::ensure_member_account(conn, user).await?;
    ledger::transfer(
        conn,
        &TransferRequest {
            kind: TransferKind::Welcome,
            idempotency_key: format!("welcome:{user}"),
            created_by: None,
            memo: None,
            from: MINT,
            to: account,
            amount,
        },
        config.limits.coins.member_balance_max,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use time::macros::{date, datetime};

    #[test]
    fn vouchers_expire_after_their_last_day() {
        assert_eq!(
            expiry_instant(date!(2027 - 01 - 31)),
            Some(datetime!(2027-02-01 00:00 UTC))
        );
    }

    #[test]
    fn memos_are_trimmed_and_capped() {
        let c = Config::defaults().unwrap();
        let max = c.limits.coins.memo_max as usize;
        assert_eq!(
            check_memo(&c, "  Welcome, Ana!  ", true).unwrap(),
            Some("Welcome, Ana!".to_owned())
        );
        assert!(check_memo(&c, "   ", true).is_err());
        assert_eq!(check_memo(&c, "", false).unwrap(), None);
        assert!(check_memo(&c, &"x".repeat(max), true).is_ok());
        assert!(check_memo(&c, &"x".repeat(max + 1), true).is_err());
        assert!(check_memo(&c, "a\u{0}b", true).is_err());
    }

    #[test]
    fn actors_namespace_their_keys() {
        assert_eq!(Actor::Cli.namespace(), "cli");
        assert_eq!(Actor::Cli.user_id(), None);
        let id = Uuid::nil();
        assert_eq!(Actor::Admin(id).namespace(), id.to_string());
    }
}
