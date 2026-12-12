//! `baldosa admin migrate-ledger [--dry-run]` (ADR-0026 §4, `docs/20-store-contract.md` "Ledger
//! migration", `docs/runbooks/platform.md`): moves Baldosa's coins into the platform wallet.
//!
//! 1. Baldosa's own ledger check must pass ([`crate::repo::ledger::check_snapshot`]).
//! 2. One `REPEATABLE READ` snapshot reads every posting on a member account (oldest first: the
//!    order the wallet applies them in), the vouchers with their redemptions, and the member balances.
//! 3. The postings go to `POST /internal/wallet/import` in batches of `limits.store.import_batch_max`
//!    (each one `credit` or `debit` with its transfer's id, kind, time and memo; the store keys them
//!    `migration:baldosa:{transfer id}`, so a re-run imports nothing twice), then the vouchers to
//!    `POST /internal/wallet/import-vouchers` (code hashed: lowercase hex SHA-256 of the normalised
//!    code; their coins already arrived as `voucher` transfers).
//! 4. Every member's wallet balance (`GET /internal/wallet/users/{id}`) must equal the snapshot's, and
//!    the wallet's own check (`GET /internal/wallet/check`) must be `ok`; otherwise the run fails and
//!    the switch to `store.wallet = "store"` must not be made.
//!
//! `--dry-run` does steps 1–2 and reports what would be sent, without calling the store.

use std::collections::BTreeMap;

use baldosa_core::voucher;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    config::Config,
    repo::{audit, ledger},
    store::client::{
        ImportRedemption, ImportTransfer, ImportVoucher, StoreClient, WalletCheck, WalletError,
    },
};

/// A member whose wallet balance differs from Baldosa's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub user_id: Uuid,
    pub baldosa: i64,
    pub wallet: i64,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "user {}: Baldosa {} coins, wallet {}",
            self.user_id, self.baldosa, self.wallet
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error("Baldosa's ledger check failed: {}", .0.join("; "))]
    LocalLedger(Vec<String>),
    #[error("transfer {0} moves coins of more than one member; it cannot be imported")]
    SharedTransfer(Uuid),
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error("{} member balance(s) differ: {}", .0.len(), .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Mismatch(Vec<Mismatch>),
    #[error("the wallet's ledger check is not ok: {0:?}")]
    WalletCheck(WalletCheck),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// What Baldosa's ledger holds, read in one snapshot.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub transfers: Vec<ImportTransfer>,
    pub vouchers: Vec<ImportVoucher>,
    /// Every member account's balance.
    pub balances: BTreeMap<Uuid, i64>,
    pub issued: i64,
    pub spent: i64,
}

/// What a run did (or, dry, would do).
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub dry_run: bool,
    pub transfers: usize,
    pub vouchers: usize,
    pub members: usize,
    pub issued: i64,
    pub spent: i64,
    pub imported: u64,
    pub already: u64,
    pub vouchers_imported: u64,
    pub vouchers_already: u64,
    pub wallet_check: Option<WalletCheck>,
}

/// Lowercase hex SHA-256 of the normalised voucher code (the store redeems imported codes by it).
pub fn code_hash(code: &str) -> String {
    Sha256::digest(voucher::normalise_code(code).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Reads the snapshot (see the module docs).
pub async fn snapshot(pool: &PgPool) -> Result<Snapshot, MigrationError> {
    let mut tx = pool.begin().await?;
    sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows = sqlx::query!(
        r#"SELECT t.id, t.kind, t.created_at, t.memo, a.user_id AS "user_id!", p.amount,
                  count(*) OVER (PARTITION BY t.id) AS "members!"
             FROM postings p
             JOIN accounts a ON a.id = p.account_id
             JOIN transfers t ON t.id = p.transfer_id
            WHERE a.kind = 'member'
            ORDER BY t.created_at, t.id"#
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut transfers = Vec::with_capacity(rows.len());
    for r in rows {
        if r.members != 1 {
            return Err(MigrationError::SharedTransfer(r.id));
        }
        transfers.push(ImportTransfer {
            source_id: r.id.to_string(),
            kind: r.kind,
            created_at: r.created_at,
            user_id: r.user_id,
            amount: r.amount.saturating_abs(),
            direction: if r.amount > 0 { "credit" } else { "debit" },
            memo: r.memo,
        });
    }
    let vouchers = sqlx::query!(
        "SELECT id, code, amount, max_redemptions, expires_at, disabled_at
           FROM vouchers ORDER BY created_at, id"
    )
    .fetch_all(&mut *tx)
    .await?;
    let redemptions = sqlx::query!(
        "SELECT voucher_id, user_id, created_at FROM voucher_redemptions
          ORDER BY created_at, voucher_id, user_id"
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut by_voucher: BTreeMap<Uuid, Vec<ImportRedemption>> = BTreeMap::new();
    for r in redemptions {
        by_voucher
            .entry(r.voucher_id)
            .or_default()
            .push(ImportRedemption {
                user_id: r.user_id,
                redeemed_at: r.created_at,
            });
    }
    let vouchers = vouchers
        .into_iter()
        .map(|v| ImportVoucher {
            source_id: v.id.to_string(),
            code_hash: code_hash(&v.code),
            amount: v.amount,
            max_redemptions: v.max_redemptions,
            expires_at: v.expires_at,
            disabled: v.disabled_at.is_some(),
            redemptions: by_voucher.remove(&v.id).unwrap_or_default(),
        })
        .collect();
    let balances = sqlx::query!(
        r#"SELECT user_id AS "user_id!", balance FROM accounts WHERE kind = 'member' ORDER BY user_id"#
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| (r.user_id, r.balance))
    .collect();
    let (issued, spent) = ledger::totals(&mut *tx).await?;
    tx.commit().await?;
    Ok(Snapshot {
        transfers,
        vouchers,
        balances,
        issued,
        spent,
    })
}

/// Runs the migration (see the module docs). Safe to re-run: the store dedups every item.
pub async fn run(
    pool: &PgPool,
    config: &Config,
    client: &StoreClient,
    dry_run: bool,
) -> Result<Report, MigrationError> {
    let issues = ledger::check_snapshot(pool).await?;
    if !issues.is_empty() {
        return Err(MigrationError::LocalLedger(issues));
    }
    let snap = snapshot(pool).await?;
    let mut report = Report {
        dry_run,
        transfers: snap.transfers.len(),
        vouchers: snap.vouchers.len(),
        members: snap.balances.len(),
        issued: snap.issued,
        spent: snap.spent,
        ..Report::default()
    };
    if dry_run {
        return Ok(report);
    }
    let batch = usize::try_from(config.limits.store.import_batch_max)
        .unwrap_or(usize::MAX)
        .max(1);
    for chunk in snap.transfers.chunks(batch) {
        let done = client.import(chunk).await?;
        report.imported += done.imported;
        report.already += done.already;
    }
    for chunk in snap.vouchers.chunks(batch) {
        let done = client.import_vouchers(chunk).await?;
        report.vouchers_imported += done.imported;
        report.vouchers_already += done.already;
    }
    let mut mismatches = Vec::new();
    for (&user, &baldosa) in &snap.balances {
        let wallet = client.balance(user).await?;
        if wallet != baldosa {
            mismatches.push(Mismatch {
                user_id: user,
                baldosa,
                wallet,
            });
        }
    }
    let check = client.check().await?;
    if !mismatches.is_empty() {
        return Err(MigrationError::Mismatch(mismatches));
    }
    if !check.ok {
        return Err(MigrationError::WalletCheck(check));
    }
    report.wallet_check = Some(check);
    audit::record(
        pool,
        None,
        "wallet.migrate",
        json!({
            "transfers": report.transfers,
            "imported": report.imported,
            "already": report.already,
            "vouchers": report.vouchers,
            "members": report.members,
            "issued": report.issued,
            "spent": report.spent,
            "via": "cli",
        }),
    )
    .await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_hashes_use_the_normalised_code() {
        assert_eq!(code_hash(" sol-teja-4821 "), code_hash("SOL-TEJA-4821"));
        assert_eq!(code_hash("ABCD").len(), 64);
        // SHA-256("ABCD")
        assert_eq!(
            code_hash("abcd"),
            "e12e115acf4552b2568b55e93cbd39394c4ef81c82447fafc997882a02d23677"
        );
    }
}
