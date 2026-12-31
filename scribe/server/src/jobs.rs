//! Scribe's part of the bus (bus/docs/bus.md). No sound and no words are ever published.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `scribe.people-forget` | `identity.user.erased` | [`forget_person`]: everything said around their devices is deleted |

use bus::{Bus, Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;

use crate::{SCHEMA, config::Config};

/// Declares scribe's subscriptions on the (migrated) database and returns the bus to run.
pub async fn build(db: PgPool, config: &Config) -> Result<Bus, bus::Error> {
    Bus::builder(db, SCHEMA, config.bus.clone(), config.limits.bus.clone())
        .subscribe("people-forget", kit::people::ERASED, forget_person)
        .build()
        .await
}

pub async fn forget_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let kit::people::Event::Erased { user_id } =
        kit::people::event(&msg.topic, &msg.payload).map_err(HandlerError::Fatal)?
    else {
        return Ok(Outcome::Skip("nobody was erased".into()));
    };
    let gone = sqlx::query!("DELETE FROM conversations WHERE user_id = $1", user_id)
        .execute(ctx.tx())
        .await?
        .rows_affected();
    Ok(Outcome::done_with(json!({ "conversations": gone })))
}
