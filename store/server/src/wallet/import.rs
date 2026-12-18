//! The one-off ledger migration from an app (store/docs/store-contract.md "Ledger migration", ADR-0026 §4):
//! the app's transfers become `migration` transfers (mint → member for a credit, member → revenue for a
//! debit) and its vouchers move with their redemptions. Both are idempotent per `(source, source_id)`, so
//! an interrupted migration is simply run again.
//!
//! Imported values are the app's history, so the store's caps on new grants and vouchers do not apply;
//! the ledger's own rules (positive amounts, no negative member balance, the balance ceiling) do.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use super::{
    WalletError, check_memo,
    ledger::{self, LedgerError, MINT, REVENUE, TransferError, TransferKind, TransferRequest},
};
use crate::config::WalletLimits;

/// Why an import was refused; nothing of the batch was written.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{0}")]
    Invalid(String),
    /// A debit would take this item's member below zero.
    #[error("item {source_id} would make a balance negative")]
    NegativeBalance { source_id: String },
    /// `migration:<source>:<source_id>` was already used for a different transfer.
    #[error("item {source_id} was imported before with different values")]
    Conflict { source_id: String },
    /// Another voucher already has this code.
    #[error("voucher {source_id} has the code of another voucher")]
    CodeTaken { source_id: String },
    #[error(transparent)]
    Rule(#[from] LedgerError),
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Credit,
    Debit,
}

/// One of the app's transfers, as one member saw it.
#[derive(Debug, Clone, Deserialize)]
pub struct ImportTransfer {
    pub source_id: String,
    pub kind: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub user_id: Uuid,
    pub amount: i64,
    pub direction: Direction,
    #[serde(default)]
    pub memo: Option<String>,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    pub imported: u64,
    pub already: u64,
    /// The balance of every member named in the batch, after it.
    pub balances: BTreeMap<Uuid, i64>,
}

fn check_batch(source: &str, len: usize, limits: &WalletLimits) -> Result<(), ImportError> {
    if source.is_empty() {
        return Err(ImportError::Invalid("source is required".into()));
    }
    if len > limits.import_batch_max {
        return Err(ImportError::Invalid(format!(
            "at most {} items per call",
            limits.import_batch_max
        )));
    }
    Ok(())
}

fn check_source_id(id: &str, limits: &WalletLimits) -> Result<(), ImportError> {
    if id.is_empty()
        || id.chars().count() > limits.idempotency_key_chars
        || id.chars().any(char::is_control)
    {
        return Err(ImportError::Invalid(format!(
            "source_id must be 1 to {} characters",
            limits.idempotency_key_chars
        )));
    }
    Ok(())
}

/// Imports `items` from `source` in one transaction, in the order given.
pub async fn import(
    pool: &PgPool,
    source: &str,
    items: &[ImportTransfer],
    limits: &WalletLimits,
) -> Result<Imported, ImportError> {
    check_batch(source, items.len(), limits)?;
    for t in items {
        check_source_id(&t.source_id, limits)?;
        if t.kind.is_empty() || t.kind.chars().count() > limits.memo_chars {
            return Err(ImportError::Invalid(format!(
                "item {}: kind is required",
                t.source_id
            )));
        }
        ledger::check_amount(t.amount, limits.balance_max)
            .map_err(|e| ImportError::Invalid(format!("item {}: {e}", t.source_id)))?;
        check_memo(t.memo.as_deref().unwrap_or(""), limits.memo_chars, false)
            .map_err(|e| ImportError::Invalid(format!("item {}: {e}", t.source_id)))?;
    }
    let mut out = Imported::default();
    let mut tx = pool.begin().await?;
    for t in items {
        let account = ledger::ensure_member_account(&mut tx, t.user_id).await?;
        let (from, to) = match t.direction {
            Direction::Credit => (MINT, account),
            Direction::Debit => (account, REVENUE),
        };
        let metadata = json!({
            "source": source,
            "source_id": t.source_id,
            "kind": t.kind,
            "created_at": t.created_at.format(&Rfc3339).unwrap_or_default(),
        });
        let memo = t.memo.as_deref().map(str::trim).filter(|m| !m.is_empty());
        let outcome = ledger::transfer(
            &mut tx,
            &TransferRequest {
                kind: TransferKind::Migration,
                idempotency_key: format!("migration:{source}:{}", t.source_id),
                created_by: None,
                memo,
                from,
                to,
                amount: t.amount,
                metadata: Some(&metadata),
            },
            limits.balance_max,
        )
        .await;
        match outcome {
            Ok(o) if o.replayed() => out.already += 1,
            Ok(_) => out.imported += 1,
            Err(TransferError::Rule(LedgerError::InsufficientFunds { .. })) => {
                return Err(ImportError::NegativeBalance {
                    source_id: t.source_id.clone(),
                });
            }
            Err(TransferError::IdempotencyConflict) => {
                return Err(ImportError::Conflict {
                    source_id: t.source_id.clone(),
                });
            }
            Err(e) => return Err(WalletError::from(e).into()),
        }
    }
    for t in items {
        if let std::collections::btree_map::Entry::Vacant(slot) = out.balances.entry(t.user_id) {
            slot.insert(ledger::balance_of(&mut *tx, t.user_id).await?);
        }
    }
    tx.commit().await?;
    Ok(out)
}

/// One redemption of an imported voucher.
#[derive(Debug, Clone, Deserialize)]
pub struct ImportRedemption {
    pub user_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub redeemed_at: OffsetDateTime,
}

/// One of the app's vouchers. `code_hash` is the lowercase hex SHA-256 of the normalised code
/// ([`super::vouchers::code_hash`]).
#[derive(Debug, Clone, Deserialize)]
pub struct ImportVoucher {
    pub source_id: String,
    pub code_hash: String,
    pub amount: i64,
    pub max_redemptions: i64,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub redemptions: Vec<ImportRedemption>,
}

/// Decodes 64 lowercase hex digits.
pub fn parse_hash(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    (0..32)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// Imports `vouchers` from `source` with their redemptions, in one transaction. Returns
/// `(imported, already)`.
pub async fn import_vouchers(
    pool: &PgPool,
    source: &str,
    vouchers: &[ImportVoucher],
    limits: &WalletLimits,
) -> Result<(u64, u64), ImportError> {
    check_batch(source, vouchers.len(), limits)?;
    let mut parsed = Vec::with_capacity(vouchers.len());
    for v in vouchers {
        check_source_id(&v.source_id, limits)?;
        let bad = |m: &str| ImportError::Invalid(format!("voucher {}: {m}", v.source_id));
        let hash = parse_hash(&v.code_hash)
            .ok_or_else(|| bad("code_hash must be 64 lowercase hex digits"))?;
        if v.amount < 1 {
            return Err(bad("amount must be positive"));
        }
        let max = i32::try_from(v.max_redemptions)
            .ok()
            .filter(|m| *m >= 1)
            .ok_or_else(|| bad("max_redemptions must be a positive 32-bit integer"))?;
        if v.redemptions.len() > usize::try_from(max).unwrap_or(0) {
            return Err(bad("more redemptions than max_redemptions"));
        }
        parsed.push((v, hash, max));
    }
    let (mut imported, mut already) = (0, 0);
    let mut tx = pool.begin().await?;
    for (v, hash, max) in parsed {
        let note = format!("Imported from {source}");
        let inserted = sqlx::query_scalar!(
            "INSERT INTO vouchers (id, code, code_hash, amount, max_redemptions, expires_at, disabled_at, note,
                                   source, source_id)
             VALUES ($1, NULL, $2, $3, $4, $5, CASE WHEN $6 THEN now() END, $7, $8, $9)
             ON CONFLICT (source, source_id) DO NOTHING
             RETURNING id",
            Uuid::now_v7(),
            hash,
            v.amount,
            max,
            v.expires_at,
            v.disabled,
            note,
            source,
            v.source_id
        )
        .fetch_optional(&mut *tx)
        .await;
        let id = match inserted {
            Ok(Some(id)) => id,
            Ok(None) => {
                already += 1;
                continue;
            }
            Err(e)
                if e.as_database_error()
                    .and_then(|d| d.constraint())
                    .is_some_and(|c| c == "vouchers_code_hash_key") =>
            {
                return Err(ImportError::CodeTaken {
                    source_id: v.source_id.clone(),
                });
            }
            Err(e) => return Err(e.into()),
        };
        for r in &v.redemptions {
            sqlx::query!(
                "INSERT INTO voucher_redemptions (voucher_id, user_id, transfer_id, imported, created_at)
                 VALUES ($1, $2, NULL, true, $3)
                 ON CONFLICT (voucher_id, user_id) DO NOTHING",
                id,
                r.user_id,
                r.redeemed_at
            )
            .execute(&mut *tx)
            .await?;
        }
        imported += 1;
    }
    tx.commit().await?;
    Ok((imported, already))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_lowercase_hex() {
        let h = super::super::vouchers::code_hash("SOL-TEJA-4821");
        let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(parse_hash(&hex), Some(h));
        assert_eq!(parse_hash(&hex.to_uppercase()), None);
        assert_eq!(parse_hash("abc"), None);
    }
}
