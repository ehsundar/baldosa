//! The fake app `demo` on the one bus (ADR-0034, store/docs/store-contract.md): it owns `demo.*` grant
//! types, takes `store.grant.*` in its own subscription `demo.grants` and answers on `demo.grant.result`
//! as its [`Answer`] says. An error is the handler's: retried, then dead after `max_attempts`.

use std::time::Duration;

use bus::{Bus, Ctx, Delivered, HandlerError, HandlerResult, Message, Outcome, Retry};
use serde_json::Value;
use sqlx::PgPool;
use store::config::Config;

/// The answer to `(topic, payload)`: `{status, summary?, used?, reason?}`, without the grant id.
pub type Answer = fn(&str, &Value) -> Result<Value, HandlerError>;

/// `demo`'s bus, declared on `pool`.
pub async fn build(pool: &PgPool, config: &Config, answer: Answer, max_attempts: u32) -> Bus {
    Bus::builder(
        pool.clone(),
        "demo",
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(answer)
    .subscribe_with(
        "grants",
        "store.grant.*",
        Retry::exponential(Duration::from_millis(10), Duration::from_millis(20))
            .max_attempts(max_attempts),
        handle,
    )
    .build()
    .await
    .unwrap()
}

async fn handle(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let grant_type = msg.payload["grant_type"].as_str().unwrap_or_default();
    if !grant_type.starts_with("demo.") {
        return Ok(Outcome::Skip(format!("{grant_type} is not demo's")));
    }
    let answer = *ctx
        .state::<Answer>()
        .ok_or_else(|| HandlerError::fatal("no answer"))?;
    let mut result = answer(&msg.topic, &msg.payload)?;
    result["grant_id"] = msg.payload["grant_id"].clone();
    ctx.publish(Message::new("demo.grant.result", result))
        .await?;
    Ok(Outcome::done())
}
