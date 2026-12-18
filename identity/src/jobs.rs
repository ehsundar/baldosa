//! Identity's bus (ADR-0027, ADR-0031, identity/docs/identity.md §14). What runs, retries or died is on the
//! admin site under Platform → Bus.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `deliver.<id>` (one per connected `[subscribers.<id>]`) | `user.*` | [`deliver`]: `POST` to its `events_url`, signed |
//! | `people-erase` | `people.erase` (schedule, every `people.erase_interval_secs`, when `never_signed_in_erase_days` > 0) | [`erase_stale`] |
//!
//! A subscriber answers `2xx` once it has the event (on its own bus); anything else is retried with
//! back-off until it dies, and an admin replays it.

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::{config::Config, people};

/// Header carrying identity's signature on events (`t=…,v1=…`, `bui_server::signing`).
pub const SIGNATURE_HEADER: &str = "identity-signature";
/// The scheduled erasure of people who never signed in.
pub const ERASE: &str = "people.erase";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub publisher: bus::Publisher,
    pub http: reqwest::Client,
}

fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without identity's services"))
}

/// Declares identity's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(pool: PgPool, config: Arc<Config>) -> Result<Bus, bus::Error> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(config.limits.event_timeout_secs))
        .build()
        .map_err(|e| bus::Error::Config(e.to_string()))?;
    let mut b = Bus::builder(pool, config.bus.clone(), config.limits.bus.clone())
        .state(Arc::new(Services {
            config: config.clone(),
            publisher: bus::Publisher::new(config.limits.bus.clone()),
            http,
        }))
        .subscribe("people-erase", ERASE, erase_stale);
    if config.people.never_signed_in_erase_days > 0 {
        b = b.schedule(
            "people-erase",
            ERASE,
            Every(Duration::from_secs(config.people.erase_interval_secs)),
        );
    }
    for (id, sub) in &config.subscribers {
        if sub.connected(config.environment) {
            b = b.subscribe(&format!("deliver.{id}"), "user.*", deliver);
        } else {
            tracing::warn!(subscriber = %id, "subscriber not connected (no secret, or a development one in production): its events wait");
        }
    }
    b.build().await
}

/// `user.*` → one subscriber: the event, signed, to its `events_url` (`Idempotency-Key` = the message
/// id). Topics it did not ask for are skipped.
pub async fn deliver(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let id = msg
        .subscription
        .strip_prefix("deliver.")
        .ok_or_else(|| HandlerError::fatal("not a deliver.<subscriber> subscription"))?
        .to_owned();
    let s = services(ctx)?;
    let Some(sub) = s
        .config
        .subscribers
        .get(&id)
        .filter(|sub| sub.connected(s.config.environment))
    else {
        return Err(HandlerError::retry(format!("{id} is not connected")));
    };
    if !sub.topics.iter().any(|t| bus::topic_matches(t, &msg.topic)) {
        return Ok(Outcome::Skip(format!("{id} does not want {}", msg.topic)));
    }
    let body = serde_json::to_vec(&json!({
        "id": msg.message_id,
        "topic": msg.topic,
        "payload": msg.payload,
    }))
    .map_err(HandlerError::fatal)?;
    let url = reqwest::Url::parse(&sub.events_url).map_err(HandlerError::fatal)?;
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let sig = bui_server::signing::sign(
        &sub.secret,
        OffsetDateTime::now_utc().unix_timestamp(),
        "POST",
        &target,
        &body,
    )
    .map_err(HandlerError::fatal)?;
    let res = s
        .http
        .post(url)
        .header(SIGNATURE_HEADER, sig)
        .header("idempotency-key", msg.message_id.to_string())
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| HandlerError::retry(format!("{id}: {e}")))?;
    let status = res.status();
    if status.is_success() {
        Ok(Outcome::done_with(json!({ "status": status.as_u16() })))
    } else {
        Err(HandlerError::retry(format!("{id} answered {status}")))
    }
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
