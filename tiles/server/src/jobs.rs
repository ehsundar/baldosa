//! Baldosa's background work on the one bus (ADR-0027, ADR-0034, `bus/docs/bus.md`): which subscriptions
//! and schedules `serve` declares, and their handlers. Names are `tiles.<name>`; what runs, retries or
//! died is in the Bus admin.
//!
//! | Schedule | Topic | Handler |
//! |---|---|---|
//! | `rentals-sweep` (every `sweeper.interval_secs`, when `sweeper.enabled`) | `tiles.rentals.sweep` | [`sweep_rentals`] |
//! | `idempotency-sweep` (every `limits.api.idempotency_sweep_secs`) | `tiles.idempotency.sweep` | [`sweep_idempotency`] |
//! | `wallet-reconcile` (every `limits.store.reconcile_secs`) | `tiles.wallet.reconcile` | [`wallet::reconcile`] |
//! | `media-cleanup` (every `media.cleanup_interval_secs`, when `media.cleanup_enabled`) | `tiles.media.cleanup` | [`cleanup::handle`] |
//! | `rentals-remind` (every `sweeper.interval_secs`, when `sweeper.enabled`) | `tiles.rentals.remind` | [`remind_rentals`] |
//! | `wall-measure` (every `sweeper.measure_secs`) | `tiles.wall.measure` | [`measure_wall`]: `tiles.wall.measured` |
//!
//! | Subscription | Topic | Handler |
//! |---|---|---|
//! | `wallet-capture` (retries `limits.store.capture_*`) | `tiles.wallet.capture` | [`wallet::capture`] |
//! | `wallet-release` | `tiles.wallet.release` | [`wallet::release`] |
//! | `wallet-grant` | `tiles.wallet.grant` | [`wallet::grant`] |
//! | `publisher` (retries `[publisher]`, when `publisher.enabled`) | `tiles.publish.*` | [`publisher::declare`]: the public bucket |
//! | `grants` | `store.grant.*` | [`store::on_grant`]: Baldosa's passes → `tiles.grant.result` |
//! | `ads-project` (CMS link on) | `cms.document.*` | [`ads::project`] |
//! | `tile-images-render` (CMS link on) | `tiles.tile-images.render` | [`ads::render`] |
//! | `rentals-remind` | `tiles.rentals.remind` | [`remind_rentals`]: `tiles.messaging.request` |
//! | `rentals-restate` | `stats.rentals.wanted` | [`restate_rentals`]: `tiles.rental.restated` |
//!
//! With no CMS secret (`[cms]`) the CMS link is off: Baldosa runs, ads simply do not arrive (the CMS
//! link is the CMS's internal API, which rendering needs). Messages need no link: requests wait on the
//! bus until messaging takes them.

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Message, Outcome};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::{
    ads,
    app::AppState,
    config::{Config, Environment},
    events,
    media::cleanup,
    publisher, rentals,
    repo::{idempotency, rentals as repo_rentals, world},
    samples,
    storage::Storage,
    store::{self, client::StoreClient},
    wallet,
};

/// Moves ended rentals into their grace window and expires those past it.
pub const RENTALS_SWEEP: &str = "tiles.rentals.sweep";
/// Asks messaging to remind renters whose paid period ends soon (`tiles.comes-down`).
pub const RENTALS_REMIND: &str = "tiles.rentals.remind";
/// Deletes action results older than `limits.api.idempotency_ttl_secs`.
pub const IDEMPOTENCY_SWEEP: &str = "tiles.idempotency.sweep";

/// Counts the wall's tiles and those that are lit.
pub const WALL_MEASURE: &str = "tiles.wall.measure";
/// Stats is new and asks which tiles are up already (stats/docs/stats.md §3).
pub const RENTALS_WANTED: &str = "stats.rentals.wanted";

/// Declares Baldosa's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(pool: PgPool, config: &Config) -> anyhow::Result<Bus> {
    let mut b = Bus::builder(
        pool.clone(),
        crate::db::SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(Arc::new(config.clone()))
    .state(StoreClient::new(config))
    .state(AppState::new(pool.clone(), config.clone())?)
    .subscribe(
        "people",
        kit::people::TOPICS,
        crate::auth::people::on_identity,
    )
    .subscribe("grants", store::GRANT_EVENTS, store::on_grant)
    .subscribe("rentals-remind", RENTALS_REMIND, remind_rentals)
    .subscribe("rentals-sweep", RENTALS_SWEEP, sweep_rentals)
    .subscribe("rentals-restate", RENTALS_WANTED, restate_rentals)
    .subscribe("wall-measure", WALL_MEASURE, measure_wall)
    .schedule(
        "wall-measure",
        WALL_MEASURE,
        Every(Duration::from_secs(config.sweeper.measure_secs)),
    )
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
    let public = Storage::new(&config.storage).public();
    if config.publisher.enabled {
        b = publisher::declare(b, pool.clone(), public.clone(), config);
    } else {
        tracing::warn!("publisher off: changes wait on the bus until it is on");
    }
    if config.media.cleanup_enabled {
        b = b
            .state(Arc::new(cleanup::Cleanup::new(
                pool.clone(),
                public.clone(),
                config,
            )))
            .subscribe("media-cleanup", cleanup::TOPIC, cleanup::handle)
            .schedule(
                "media-cleanup",
                cleanup::TOPIC,
                Every(Duration::from_secs(config.media.cleanup_interval_secs)),
            );
    }
    if config
        .cms
        .enabled(config.environment == Environment::Production)
    {
        b = b
            .state(Arc::new(ads::Services::new(
                Arc::new(config.clone()),
                public,
            )?))
            .subscribe("ads-project", "cms.document.*", ads::project)
            .subscribe("tile-images-render", ads::RENDER, ads::render);
    } else {
        tracing::warn!("CMS link off ([cms] secret missing): ads from the CMS are not projected");
    }
    if config.sweeper.enabled {
        b = b
            .schedule(
                "rentals-sweep",
                RENTALS_SWEEP,
                Every(Duration::from_secs(config.sweeper.interval_secs)),
            )
            .schedule(
                "rentals-remind",
                RENTALS_REMIND,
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
/// `tiles/docs/coins-and-rentals.md` §6) and is idempotent, so it uses the pool, not the delivery's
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

/// `rentals.remind`: one [`rentals::remind`] pass in the delivery's transaction, which publishes its
/// requests, so a rental is marked reminded if and only if its message is on the bus.
pub async fn remind_rentals(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let config = ctx
        .state::<Arc<Config>>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the configuration"))?;
    let client = StoreClient::new(&config);
    let requests = rentals::remind(ctx.tx(), &config, &client, OffsetDateTime::now_utc())
        .await
        .map_err(HandlerError::retry)?;
    let reminded = requests.len();
    for m in requests {
        ctx.publish(m).await?;
    }
    if reminded > 0 {
        tracing::info!(reminded, "asked messaging to remind renters");
    }
    Ok(Outcome::done_with(json!({ "reminded": reminded })))
}

/// `wall.measure`: says how many tiles the wall has and how many people keep lit (`tiles.wall.measured`).
/// Sample tiles are nobody's.
pub async fn measure_wall(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let Some(world) = world::get(ctx.tx()).await.map_err(HandlerError::retry)? else {
        return Ok(Outcome::done_with("no world yet"));
    };
    let lit = repo_rentals::count_lit(ctx.tx(), samples::OWNER).await?;
    let measured = json!({ "tiles": world.bounds.area(), "lit": lit });
    ctx.publish(Message::new(events::WALL_MEASURED, measured.clone()))
        .await?;
    Ok(Outcome::done_with(measured))
}

/// `stats.rentals.wanted`: says again which tiles are up, each as `tiles.rental.restated`.
pub async fn restate_rentals(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let rentals = repo_rentals::lit(ctx.tx(), samples::OWNER).await?;
    let restated = rentals.len();
    for r in rentals {
        let message = Message::new(
            events::RENTAL_RESTATED,
            json!({
                "rental_id": r.id, "renter_id": r.renter_id, "x": r.x, "y": r.y,
                "listing_id": r.listing_id,
                "started": events::moment(r.start), "until": events::moment(r.end),
            }),
        );
        ctx.publish(message.key(r.renter_id.to_string())).await?;
    }
    Ok(Outcome::done_with(json!({ "restated": restated })))
}

/// `idempotency.sweep`: deletes expired action results, in the delivery's transaction.
pub async fn sweep_idempotency(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let ttl = i64::try_from(config(ctx)?.limits.api.idempotency_ttl_secs).unwrap_or(i64::MAX);
    let deleted = idempotency::sweep(ctx.tx(), ttl).await?;
    Ok(Outcome::done_with(json!({ "deleted": deleted })))
}
