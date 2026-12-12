//! Which ledger pays (`store.wallet`, ADR-0026) and Baldosa's side of the platform wallet
//! (`docs/05-coins-and-rentals.md` §3, `docs/20-store.md` §7).
//!
//! In `local` mode everything stays in Baldosa's own ledger ([`crate::ledger`]). In `store` mode:
//!
//! - **Rentals and renewals** place a hold in the store, then write the rental (or extension), a
//!   `wallet_holds` row and a [`CAPTURE`] bus message in one transaction ([`crate::rentals`]). The
//!   `wallet-capture` subscription captures after commit, retrying on the bus; a crash between the
//!   commit and the capture only delays it. A hold that cannot be captured for good (the store released
//!   it, does not know it, or every attempt failed) is marked `lost`, gets a `wallet_attention` row and
//!   an audit entry, and its delivery goes dead: loud, never a silently free tile. A hold whose rental
//!   transaction failed is released at once, or through a [`RELEASE`] message when the store is
//!   unreachable (the store's hold expiry is the last resort).
//! - **Welcome bonus** ([`WELCOME`] → [`GRANT`] message in the user's creation transaction) and **admin
//!   grants** (synchronous) are app grants in the wallet.
//! - **Balances** come from `GET /internal/wallet/users/{id}`.
//!
//! | Subscription | Topic | Handler |
//! |---|---|---|
//! | `wallet-capture` | `wallet.capture` | [`capture`] |
//! | `wallet-release` | `wallet.release` | [`release`] |
//! | `wallet-grant` | `wallet.grant` | [`grant`] |
//! | `wallet-reconcile` (schedule, every `limits.store.reconcile_secs`) | `wallet.reconcile` | [`reconcile`] |
//!
//! Captures are tried inline right after the commit ([`capture_now`]); the bus message is the
//! fallback. The retries' worst case must fit inside the store's hold TTL
//! (`limits.store.hold_ttl_secs`, which must equal the store's `limits.wallet.hold_ttl_secs`); when it
//! does not, or the wallet is otherwise misconfigured (`Config::wallet_problems`), the store client
//! answers every call with `Unavailable` and only coin payments, balances and grants fail.

use std::{sync::Arc, time::Duration};

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Message, Outcome, Publisher};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    config::{Config, WalletMode},
    repo::{audit, ledger as accounts, wallet as repo},
    store::client::{GrantKind, StoreClient, WalletError},
};

/// Capture a hold recorded with a committed rental or extension.
pub const CAPTURE: &str = "wallet.capture";
/// Release a hold whose rental transaction failed.
pub const RELEASE: &str = "wallet.release";
/// An app grant (welcome bonus) to apply in the wallet.
pub const GRANT: &str = "wallet.grant";
/// Settle holds whose capture died without settling them.
pub const RECONCILE: &str = "wallet.reconcile";

/// The ledger rentals and grants use: Baldosa's own, or the platform wallet through its client.
#[derive(Debug, Clone)]
pub enum Wallet {
    Local,
    Store(StoreClient),
}

impl Wallet {
    /// The wallet `store.wallet` names (its client built now: call once, at start-up).
    pub fn from_config(config: &Config) -> anyhow::Result<Self> {
        Ok(match config.store.wallet {
            WalletMode::Local => Self::Local,
            WalletMode::Store => Self::Store(StoreClient::new(config)),
        })
    }

    /// The store's client in `store` mode.
    pub fn store(&self) -> Option<&StoreClient> {
        match self {
            Self::Local => None,
            Self::Store(c) => Some(c),
        }
    }
}

/// A member's spendable balance from the ledger in use.
pub async fn balance(db: &PgPool, wallet: &Wallet, user: Uuid) -> Result<i64, BalanceError> {
    match wallet {
        Wallet::Local => Ok(accounts::balance_of(db, user).await?),
        Wallet::Store(c) => Ok(c.balance(user).await?),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BalanceError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Wallet(#[from] WalletError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HoldPayload {
    hold_id: Uuid,
}

/// The payload of a [`GRANT`] message (the fields of `POST /internal/wallet/grants`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrantPayload {
    pub user_id: Uuid,
    pub amount: i64,
    pub kind: String,
    pub idempotency_key: String,
    #[serde(default)]
    pub memo: Option<String>,
}

fn publisher(config: &Config) -> Publisher {
    Publisher::new(config.limits.bus.clone())
}

/// Queues the capture of `hold` in the caller's transaction (the rental's).
pub async fn queue_capture(
    conn: &mut PgConnection,
    config: &Config,
    hold: Uuid,
) -> Result<(), bus::Error> {
    publisher(config)
        .publish(
            conn,
            Message::new(CAPTURE, json!(HoldPayload { hold_id: hold }))
                .key(hold.to_string())
                .dedup(format!("{CAPTURE}:{hold}")),
        )
        .await?;
    Ok(())
}

/// Releases a hold whose rental transaction failed: at once, else through a [`RELEASE`] message
/// (retried on the bus). Never fails the caller: the store releases unclaimed holds on expiry anyway.
pub async fn release_now_or_later(db: &PgPool, config: &Config, client: &StoreClient, hold: Uuid) {
    match client.release(hold).await {
        Ok(()) | Err(WalletError::NotFound) => return,
        Err(e) if e.is_transient() => {
            tracing::warn!(%hold, error = %e, "store unreachable; releasing the hold on the bus");
        }
        Err(e) => {
            tracing::error!(%hold, error = %e, "the store refused to release an unused hold");
            return;
        }
    }
    let queued = async {
        let mut tx = db.begin().await?;
        publisher(config)
            .publish(
                &mut tx,
                Message::new(RELEASE, json!(HoldPayload { hold_id: hold }))
                    .key(hold.to_string())
                    .dedup(format!("{RELEASE}:{hold}")),
            )
            .await?;
        tx.commit().await?;
        Ok::<_, bus::Error>(())
    }
    .await;
    if let Err(e) = queued {
        tracing::error!(%hold, error = %e, "could not queue a hold release; the store's expiry will release it");
    }
}

/// Queues an app grant in the caller's transaction (applied by the `wallet-grant` subscription; the
/// store dedups by `idempotency_key`).
pub async fn queue_grant(
    conn: &mut PgConnection,
    config: &Config,
    g: &GrantPayload,
) -> Result<(), bus::Error> {
    publisher(config)
        .publish(
            conn,
            Message::new(GRANT, json!(g))
                .key(g.user_id.to_string())
                .dedup(format!("{GRANT}:{}", g.idempotency_key)),
        )
        .await?;
    Ok(())
}

fn state(ctx: &Ctx) -> Result<(&Config, &StoreClient), HandlerError> {
    let config = ctx
        .state::<Arc<Config>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the configuration"))?;
    let client = ctx
        .state::<StoreClient>()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the store client"))?;
    Ok((config, client))
}

/// Marks `hold` lost, records the attention row and an audit entry (in their own transaction, so they
/// survive the dead delivery), and answers the fatal error that sends the delivery to the dead letters.
async fn lost(pool: &PgPool, h: &repo::HoldRow, reason: &str, detail: &str) -> HandlerError {
    let recorded = async {
        let mut tx = pool.begin().await?;
        repo::settle(&mut *tx, h.hold_id, "lost").await?;
        if repo::insert_attention(&mut *tx, h.hold_id, reason, detail).await? {
            audit::record(
                &mut *tx,
                None,
                "wallet.capture_failed",
                json!({
                    "hold_id": h.hold_id,
                    "rental_id": h.rental_id,
                    "user_id": h.user_id,
                    "amount": h.amount,
                    "purpose": h.purpose,
                    "reason": reason,
                    "detail": detail,
                }),
            )
            .await?;
        }
        tx.commit().await
    }
    .await;
    tracing::error!(
        hold = %h.hold_id,
        rental = %h.rental_id,
        user = %h.user_id,
        amount = h.amount,
        reason,
        detail,
        "WALLET ATTENTION: a rental's hold could not be captured"
    );
    match recorded {
        Ok(()) => HandlerError::fatal(format!(
            "hold {} not captured: {reason} ({detail})",
            h.hold_id
        )),
        // Without the attention row the delivery must not die quietly: retry.
        Err(e) => HandlerError::retry(format!("recording attention for {}: {e}", h.hold_id)),
    }
}

/// Captures a hold right after its rental committed (the fast path; the `wallet.capture` message
/// stays as the fallback, and capturing twice is harmless). Never fails the caller.
pub async fn capture_now(db: &PgPool, client: &StoreClient, hold: Uuid) {
    match client.capture(hold).await {
        Ok(()) => {
            if let Err(e) = repo::mark_captured(db, hold).await {
                tracing::warn!(%hold, error = %e, "captured, but not recorded yet; the bus will");
            }
        }
        Err(e) => tracing::info!(%hold, error = %e, "inline capture failed; the bus retries"),
    }
}

/// `wallet.capture`: captures the hold of a committed rental or extension. A hold marked `lost` is
/// tried again (an admin replaying the dead delivery after an outage); a capture that succeeds then
/// settles it `captured`.
pub async fn capture(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    let p: HoldPayload = d.payload_as()?;
    let (config, client) = state(ctx)?;
    let max_attempts = config.limits.store.capture_max_attempts;
    let client = client.clone();
    let Some(h) = repo::hold(ctx.tx(), p.hold_id).await? else {
        return Err(HandlerError::fatal(format!(
            "no recorded hold {}",
            p.hold_id
        )));
    };
    if h.status == "captured" {
        return Ok(Outcome::done_with(
            json!({ "status": "captured", "already": true }),
        ));
    }
    let last = u32::try_from(d.attempt).unwrap_or(u32::MAX) >= max_attempts;
    match try_capture(ctx.pool(), &client, &h, last).await {
        Ok(()) => Ok(Outcome::done_with(
            json!({ "status": "captured", "amount": h.amount }),
        )),
        Err(e) => Err(e),
    }
}

/// One capture of `h`: `captured` on success; on a permanent failure (or a transient one when `last`)
/// the hold is [`lost`]; otherwise a retry.
async fn try_capture(
    pool: &PgPool,
    client: &StoreClient,
    h: &repo::HoldRow,
    last: bool,
) -> Result<(), HandlerError> {
    match client.capture(h.hold_id).await {
        Ok(()) => {
            repo::mark_captured(pool, h.hold_id).await?;
            Ok(())
        }
        Err(WalletError::HoldReleased) => Err(lost(
            pool,
            h,
            "hold_released",
            "the store released the hold before the capture",
        )
        .await),
        Err(WalletError::NotFound) => {
            Err(lost(pool, h, "hold_unknown", "the store does not know the hold").await)
        }
        Err(e) if e.is_transient() && !last => Err(HandlerError::retry(e)),
        Err(e) => Err(lost(pool, h, "capture_failed", &e.to_string()).await),
    }
}

/// `wallet.reconcile` (schedule `wallet-reconcile`, every `limits.store.reconcile_secs`): holds still
/// `held` after `hold_ttl_secs + capture_margin_secs` without an attention row (their capture died
/// without settling them: a handler timeout, a lease lost, the attention write failing) are captured
/// now if the store still can, else flagged like any other lost hold.
pub async fn reconcile(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let (config, client) = state(ctx)?;
    let l = &config.limits.store;
    let older =
        i64::try_from(l.hold_ttl_secs.saturating_add(l.capture_margin_secs)).unwrap_or(i64::MAX);
    let limit = i64::from(config.limits.api.list_page_size);
    let client = client.clone();
    let pool = ctx.pool().clone();
    let (mut captured, mut flagged) = (0u32, 0u32);
    for h in repo::stale_held(&pool, older, limit).await? {
        match try_capture(&pool, &client, &h, true).await {
            Ok(()) => captured += 1,
            Err(HandlerError::Retry(e)) => return Err(HandlerError::Retry(e)),
            Err(HandlerError::Fatal(_)) => flagged += 1,
        }
    }
    Ok(Outcome::done_with(
        json!({ "captured": captured, "flagged": flagged }),
    ))
}

/// `wallet.release`: releases a hold whose rental transaction failed.
pub async fn release(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    let p: HoldPayload = d.payload_as()?;
    let (_, client) = state(ctx)?;
    match client.clone().release(p.hold_id).await {
        Ok(()) | Err(WalletError::NotFound) => {
            Ok(Outcome::done_with(json!({ "status": "released" })))
        }
        Err(e) if e.is_transient() => Err(HandlerError::retry(e)),
        Err(e) => Err(HandlerError::fatal(e)),
    }
}

/// `wallet.grant`: applies an app grant (welcome bonus) in the wallet.
pub async fn grant(ctx: &mut Ctx, d: &Delivered) -> HandlerResult {
    let g: GrantPayload = d.payload_as()?;
    let (_, client) = state(ctx)?;
    let kind = match g.kind.as_str() {
        "welcome" => GrantKind::Welcome,
        "grant" => GrantKind::Grant,
        "voucher" => GrantKind::Voucher,
        k => return Err(HandlerError::fatal(format!("unknown grant kind {k}"))),
    };
    match client
        .clone()
        .grant(
            g.user_id,
            g.amount,
            kind,
            &g.idempotency_key,
            g.memo.as_deref(),
        )
        .await
    {
        Ok(done) => Ok(Outcome::done_with(json!({
            "transfer_id": done.transfer_id,
            "balance_after": done.balance_after,
        }))),
        Err(e) if e.is_transient() => Err(HandlerError::retry(e)),
        Err(e) => Err(HandlerError::fatal(e)),
    }
}

/// The capture subscription's retry policy (`limits.store.capture_*`).
pub fn capture_retry(config: &Config) -> bus::Retry {
    let l = &config.limits.store;
    bus::Retry::exponential(
        Duration::from_secs(l.capture_retry_base_secs),
        Duration::from_secs(l.capture_retry_max_secs),
    )
    .max_attempts(l.capture_max_attempts)
}
