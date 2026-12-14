//! Baldosa's background work on the bus (ADR-0027, `docs/21-bus.md`): which subscriptions and
//! schedules `serve` declares, and their handlers. What runs, retries or died is in the admin screens
//! at `/admin/bus`.
//!
//! | Schedule | Topic | Handler |
//! |---|---|---|
//! | `rentals-sweep` (every `sweeper.interval_secs`, when `sweeper.enabled`) | `rentals.sweep` | [`sweep_rentals`] |
//! | `idempotency-sweep` (every `limits.api.idempotency_sweep_secs`) | `idempotency.sweep` | [`sweep_idempotency`] |
//! | `wallet-reconcile` (every `limits.store.reconcile_secs`) | `wallet.reconcile` | [`wallet::reconcile`] |
//! | `tile-images-sweep` (every `cms.render_sweep_secs`, when the CMS link is on) | `tile-images.sweep` | [`ads::sweep`] |
//!
//! | Subscription | Topic | Handler |
//! |---|---|---|
//! | `wallet-capture` (retries `limits.store.capture_*`) | `wallet.capture` | [`wallet::capture`] |
//! | `wallet-release` | `wallet.release` | [`wallet::release`] |
//! | `wallet-grant` | `wallet.grant` | [`wallet::grant`] |
//! | `ads-project` (CMS link on) | `cms.document.*` | [`ads::project`] |
//! | `tile-images-render` (CMS link on) | `tile-images.render` | [`ads::render`] |
//!
//! With no CMS secret (`[cms]`) the CMS link is off: Baldosa runs, ads simply do not arrive.

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::{
    ads,
    config::{Config, Environment},
    rentals,
    repo::idempotency,
    storage::Storage,
    store::client::StoreClient,
    wallet,
};

/// Moves ended rentals into their grace window and expires those past it.
pub const RENTALS_SWEEP: &str = "rentals.sweep";
/// Deletes action results older than `limits.api.idempotency_ttl_secs`.
pub const IDEMPOTENCY_SWEEP: &str = "idempotency.sweep";

/// Declares Baldosa's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(pool: PgPool, config: &Config) -> anyhow::Result<Bus> {
    let mut b = Bus::builder(pool, config.bus.clone(), config.limits.bus.clone())
        .state(Arc::new(config.clone()))
        .state(StoreClient::new(config))
        .subscribe("rentals-sweep", RENTALS_SWEEP, sweep_rentals)
        .subscribe_with(
            "wallet-capture",
            wallet::CAPTURE,
            wallet::capture_retry(config),
            wallet::capture,
        )
        .subscribe("wallet-release", wallet::RELEASE, wallet::release)
        .subscribe("wallet-grant", wallet::GRANT, wallet::grant)
        .subscribe("wallet-reconcile", wallet::RECONCILE, wallet::reconcile)
        .schedule(
            "wallet-reconcile",
            wallet::RECONCILE,
            Every(Duration::from_secs(config.limits.store.reconcile_secs)),
        )
        .subscribe("idempotency-sweep", IDEMPOTENCY_SWEEP, sweep_idempotency)
        .schedule(
            "idempotency-sweep",
            IDEMPOTENCY_SWEEP,
            Every(Duration::from_secs(
                config.limits.api.idempotency_sweep_secs,
            )),
        );
    if config
        .cms
        .enabled(config.environment == Environment::Production)
    {
        let public = Storage::new(&config.storage).public();
        b = b
            .state(Arc::new(ads::Services::new(
                Arc::new(config.clone()),
                public,
            )?))
            .subscribe("ads-project", "cms.document.*", ads::project)
            .subscribe("tile-images-render", ads::RENDER, ads::render)
            .subscribe("tile-images-sweep", ads::SWEEP, ads::sweep)
            .schedule(
                "tile-images-sweep",
                ads::SWEEP,
                Every(Duration::from_secs(config.cms.render_sweep_secs)),
            );
    } else {
        tracing::warn!("CMS link off ([cms] secret missing): ads from the CMS are not projected");
    }
    if config.sweeper.enabled {
        b = b.schedule(
            "rentals-sweep",
            RENTALS_SWEEP,
            Every(Duration::from_secs(config.sweeper.interval_secs)),
        );
    }
    Ok(b.build().await?)
}

fn config(ctx: &Ctx) -> Result<&Config, HandlerError> {
    ctx.state::<Arc<Config>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the configuration"))
}

/// `rentals.sweep`: one [`rentals::sweep`] pass. It runs its own short transactions (lock order,
/// `docs/05-coins-and-rentals.md` §6) and is idempotent, so it uses the pool, not the delivery's
/// transaction.
pub async fn sweep_rentals(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let limits = config(ctx)?.limits.bus.clone();
    let s = rentals::sweep(ctx.pool(), &limits, OffsetDateTime::now_utc()).await?;
    if s.ended + s.expired > 0 {
        tracing::info!(ended = s.ended, expired = s.expired, "swept rentals");
    }
    Ok(Outcome::done_with(json!({
        "ended": s.ended,
        "expired": s.expired,
        "chunks": s.queued.chunks.len(),
    })))
}

/// `idempotency.sweep`: deletes expired action results, in the delivery's transaction.
pub async fn sweep_idempotency(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let ttl = i64::try_from(config(ctx)?.limits.api.idempotency_ttl_secs).unwrap_or(i64::MAX);
    let deleted = idempotency::sweep(ctx.tx(), ttl).await?;
    Ok(Outcome::done_with(json!({ "deleted": deleted })))
}
