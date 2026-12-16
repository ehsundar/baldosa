//! Messaging's bus (ADR-0027, docs/21-bus.md, docs/23-messaging.md §7). Every step of a message is a
//! delivery here, with retries, dead letters and a timeline; the admin's `/admin/bus` shows them.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `copy-check` | `cms.document.*` | [`crate::cms::copy_check`]: stores each copy revision, valid or refused |
//! | `idempotency-sweep` | `idempotency.sweep` (schedule, every `limits.api.idempotency_sweep_secs`) | [`sweep_idempotency`] |

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;

use crate::{cms, config::Config, templates::Templates};

pub const IDEMPOTENCY_SWEEP: &str = "idempotency.sweep";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub templates: Arc<Templates>,
    pub publisher: bus::Publisher,
}

pub fn services(ctx: &Ctx) -> Result<Arc<Services>, HandlerError> {
    ctx.state::<Arc<Services>>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without messaging's services"))
}

/// Declares messaging's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(
    pool: PgPool,
    config: Arc<Config>,
    templates: Arc<Templates>,
) -> Result<Bus, bus::Error> {
    let services = Arc::new(Services {
        publisher: bus::Publisher::new(config.limits.bus.clone()),
        config: config.clone(),
        templates,
    });
    Bus::builder(pool, config.bus.clone(), config.limits.bus.clone())
        .state(services)
        .subscribe("copy-check", "cms.document.*", cms::copy_check)
        .subscribe("idempotency-sweep", IDEMPOTENCY_SWEEP, sweep_idempotency)
        .schedule(
            "idempotency-sweep",
            IDEMPOTENCY_SWEEP,
            Every(Duration::from_secs(
                config.limits.api.idempotency_sweep_secs,
            )),
        )
        .build()
        .await
}

/// `idempotency.sweep`: deletes expired action results.
pub async fn sweep_idempotency(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let ttl = services(ctx)?.config.limits.api.idempotency_ttl_secs;
    let n = crate::ui::sweep_idempotency(ctx.tx(), ttl).await?;
    Ok(Outcome::done_with(json!({ "deleted": n })))
}
