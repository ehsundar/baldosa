//! Messaging's subscriptions on the one bus (ADR-0027, ADR-0034, bus/docs/bus.md, messaging/docs/messaging.md §7).
//! Every step of a message is a delivery, with retries, dead letters and a timeline in the Bus admin.
//! Subscription names are `messaging.<name>`.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `requests` | `*.messaging.request` | [`crate::requests::on_request`]: an app's request becomes messages |
//! | `message-plan` | `messaging.message.requested` | [`crate::plan::message_plan`]: inbox item and dispatches |
//! | `dispatch-send.<channel>` | `messaging.dispatch.send.<channel>` | [`crate::plan::dispatch_send`]: the channel's connector |
//! | `dispatch-send.<channel>.bulk` | `messaging.dispatch.send.<channel>.bulk` | the same, for campaign messages |
//! | `campaign-start` · `campaign-page` | `messaging.campaign.started` · `messaging.campaign.page` | [`crate::campaigns`]: the fan-out |
//! | `people-sync` | `identity.user.*` | [`crate::people::people_sync`]: invitations, erasure |
//! | `copy-check` | `cms.document.*` | [`crate::cms::copy_check`]: stores each copy revision, valid or refused |
//! | `dispatch-status` | `messaging.provider.event` | [`crate::hooks::dispatch_status`]: delivered, bounced, complained; suppressions |
//! | `provider-events-prune` | `messaging.provider_events.prune` (schedule, every `limits.messaging.provider_events_prune_secs`) | [`prune_provider_events`] |
//! | `idempotency-sweep` | `messaging.idempotency.sweep` (schedule, every `limits.api.idempotency_sweep_secs`) | [`sweep_idempotency`] |

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;

use crate::{
    cms,
    config::Config,
    connectors::Connectors,
    identity::Identity,
    people, plan,
    templates::{Channel, Templates},
};

pub const IDEMPOTENCY_SWEEP: &str = "messaging.idempotency.sweep";
pub const PROVIDER_EVENTS_PRUNE: &str = "messaging.provider_events.prune";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub templates: Arc<Templates>,
    pub publisher: bus::Publisher,
    pub identity: Identity,
    pub connectors: Connectors,
}

impl Services {
    /// From the configuration: identity's client and the configured connectors.
    pub fn new(config: Arc<Config>, templates: Arc<Templates>) -> Result<Self, reqwest::Error> {
        Ok(Self {
            publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
            identity: Identity::new(&config)?,
            connectors: Connectors::from_config(&config),
            config,
            templates,
        })
    }
}

pub fn services(ctx: &Ctx) -> Result<Arc<Services>, HandlerError> {
    ctx.state::<Arc<Services>>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without messaging's services"))
}

/// Declares messaging's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(pool: PgPool, services: Services) -> Result<Bus, bus::Error> {
    let config = services.config.clone();
    let mut b = Bus::builder(
        pool,
        crate::SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(Arc::new(services))
    .subscribe(
        crate::requests::SUBSCRIPTION,
        messaging_client::PATTERN,
        crate::requests::on_request,
    )
    .subscribe(
        "message-plan",
        crate::requests::MESSAGE_REQUESTED,
        plan::message_plan,
    );
    for channel in Channel::EXTERNAL {
        b = b.subscribe(
            &format!("dispatch-send.{}", channel.as_str()),
            &plan::send_topic(channel),
            plan::dispatch_send,
        );
        b = b.subscribe(
            &format!("dispatch-send.{}.bulk", channel.as_str()),
            &plan::bulk_send_topic(channel),
            plan::dispatch_send,
        );
    }
    b.subscribe(
        "campaign-start",
        crate::campaigns::CAMPAIGN_STARTED,
        crate::campaigns::campaign_start,
    )
    .subscribe(
        "campaign-page",
        crate::campaigns::CAMPAIGN_PAGE,
        crate::campaigns::campaign_page,
    )
    .subscribe("copy-check", "cms.document.*", cms::copy_check)
    .subscribe(
        "dispatch-status",
        crate::hooks::PROVIDER_EVENT,
        crate::hooks::dispatch_status,
    )
    .subscribe(
        "provider-events-prune",
        PROVIDER_EVENTS_PRUNE,
        prune_provider_events,
    )
    .schedule(
        "provider-events-prune",
        PROVIDER_EVENTS_PRUNE,
        Every(Duration::from_secs(
            config.limits.messaging.provider_events_prune_secs,
        )),
    )
    .subscribe("people-sync", "identity.user.*", people::people_sync)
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

/// `messaging.idempotency.sweep`: deletes expired action results.
pub async fn sweep_idempotency(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let ttl = services(ctx)?.config.limits.api.idempotency_ttl_secs;
    let n = crate::ui::sweep_idempotency(ctx.tx(), ttl).await?;
    Ok(Outcome::done_with(json!({ "deleted": n })))
}

/// `messaging.provider_events.prune`: deletes provider events older than `limits.messaging.provider_events_days`.
pub async fn prune_provider_events(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let days = services(ctx)?.config.limits.messaging.provider_events_days;
    let n = sqlx::query!(
        "DELETE FROM provider_events WHERE received_at < now() - make_interval(days => $1)",
        i32::try_from(days).unwrap_or(i32::MAX)
    )
    .execute(ctx.tx())
    .await?
    .rows_affected();
    Ok(Outcome::done_with(json!({ "deleted": n })))
}
