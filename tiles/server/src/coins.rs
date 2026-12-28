//! Coin operations shared by the UI actions and the admin CLI (`tiles/docs/coins-and-rentals.md`): admin
//! grants and the welcome bonus. Both are app grants in the platform wallet (ADR-0026,
//! `POST /internal/wallet/grants`); admin grants are written to the audit log here.

use std::time::Duration;

use serde_json::json;
use sqlx::{PgConnection, PgPool};
use tiles_core::coins::{AmountError, check_amount};
use uuid::Uuid;

use crate::{
    config::Config,
    repo::{audit, members},
    store::client::{GrantKind, StoreClient, WalletError},
    wallet::{self, GrantPayload},
};

/// Who performs an admin operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    /// A signed-in admin (UI actions).
    Admin(Uuid),
    /// `baldosa tiles admin …` on the server.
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
    #[error("a memo is required, up to {max} characters")]
    Memo { max: u32 },
    #[error(transparent)]
    Amount(#[from] AmountError),
    /// The platform wallet refused the grant, or could not be reached.
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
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

/// Grants `amount` coins to `user` in the platform wallet, with a memo shown in their wallet. `key` is
/// the client's idempotency key (the CLI makes one up per run). Builds a store client from `config`;
/// servers pass theirs to [`grant_in`].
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
        &StoreClient::new(config),
        actor,
        user,
        amount,
        memo,
        key,
    )
    .await
}

/// [`grant`] with the given store client: an app grant (`kind: grant`) under `grant:{actor}:{key}`,
/// audited here once per wallet transfer.
#[allow(clippy::too_many_arguments)]
pub async fn grant_in(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    actor: Actor,
    user: Uuid,
    amount: i64,
    memo: &str,
    key: &str,
) -> Result<Granted, CoinsError> {
    check_amount(amount, config.limits.coins.admin_grant_max)?;
    let memo = check_memo(config, memo, true)?;
    let target = members::summary(db, user)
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
                "via": actor.via(),
            }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Granted {
        transfer_id: g.transfer_id,
        balance: g.balance_after,
        replayed,
    })
}

/// The welcome bonus (`coins.welcome_bonus`, 0 = off) for a member created in this transaction. The
/// wallet is asked at once, before the commit: whoever sees the member sees the coins, also the other
/// requests of the same page load, which wait for this transaction. When the store does not answer
/// within `limits.store.welcome_timeout_secs`, a `wallet.grant` message is queued instead. The key
/// `welcome:{user}` makes it once per person, ever, whichever way (and however often) it is sent.
pub async fn welcome(
    conn: &mut PgConnection,
    config: &Config,
    wallet: &StoreClient,
    user: Uuid,
) -> Result<(), CoinsError> {
    let amount = config.coins.welcome_bonus;
    if amount <= 0 {
        return Ok(());
    }
    let key = format!("welcome:{user}");
    let wait = Duration::from_secs(config.limits.store.welcome_timeout_secs);
    let why = match tokio::time::timeout(
        wait,
        wallet.grant(user, amount, GrantKind::Welcome, &key, None),
    )
    .await
    {
        Ok(Ok(_)) => return Ok(()),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer in time".to_owned(),
    };
    tracing::warn!(%user, error = %why, "welcome coins not granted at once; leaving them to the bus");
    wallet::queue_grant(
        conn,
        config,
        &GrantPayload {
            user_id: user,
            amount,
            kind: GrantKind::Welcome.as_str().to_owned(),
            idempotency_key: key,
            memo: None,
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("queueing the welcome bonus: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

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
