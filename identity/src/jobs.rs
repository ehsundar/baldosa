//! Identity's part of the bus (ADR-0031, ADR-0034, identity/docs/identity.md §14). What runs, retries or
//! died is in the Bus section of the admin site. Its `identity.user.*` events go to whoever subscribes.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `identity.people-erase` | `identity.people.erase` (schedule, every `people.erase_interval_secs`, when `never_signed_in_erase_days` > 0) | [`erase_stale`] |

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;

use crate::{SCHEMA, config::Config, people};

/// The scheduled erasure of people who never signed in.
pub const ERASE: &str = "identity.people.erase";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub publisher: bus::Publisher,
}

fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without identity's services"))
}

/// Declares identity's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(pool: PgPool, config: Arc<Config>) -> Result<Bus, bus::Error> {
    let mut b = Bus::builder(pool, SCHEMA, config.bus.clone(), config.limits.bus.clone())
        .state(Arc::new(Services {
            config: config.clone(),
            publisher: bus::Publisher::new(SCHEMA, config.limits.bus.clone()),
        }))
        .subscribe("people-erase", ERASE, erase_stale);
    if config.people.never_signed_in_erase_days > 0 {
        b = b.schedule(
            "people-erase",
            ERASE,
            Every(Duration::from_secs(config.people.erase_interval_secs)),
        );
    }
    b.build().await
}

/// `people.erase`: people who never signed in, created more than `never_signed_in_erase_days` ago,
/// are erased (at most `bus.batch_size` a run; the next run takes the rest).
pub async fn erase_stale(ctx: &mut Ctx, _msg: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    let days = s.config.people.never_signed_in_erase_days;
    if days <= 0 {
        return Ok(Outcome::Skip("erasure is off".into()));
    }
    let publisher = s.publisher.clone();
    let batch = i64::from(s.config.bus.batch_size);
    let ids = crate::repo::stale_never_signed_in(ctx.pool(), days, batch).await?;
    let mut erased = 0_u32;
    for id in ids {
        if people::erase_in(ctx.tx(), &publisher, id)
            .await
            .map_err(HandlerError::retry)?
        {
            erased += 1;
        }
    }
    Ok(Outcome::done_with(json!({ "erased": erased })))
}
