//! Other people (ADR-0037, `kit::people`): a cache of who people are, for orders, invoices, wallet
//! accounts and the audit log. Filled by identity's events (`store.people`) and by each person's own
//! writes, from the gateway's headers (a checkout writes the buyer's row). A missing row shows the id.

use bui_server::gateway::Caller;
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use kit::people::{Event, Profile};
use sqlx::PgExecutor;
use uuid::Uuid;

/// Stores what identity says about a person.
pub async fn store(db: impl PgExecutor<'_>, id: Uuid, p: &Profile) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO people (id, email, name, picture, status) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (id) DO UPDATE
           SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
               status = EXCLUDED.status, updated_at = now()",
        id,
        p.email,
        p.name,
        p.picture,
        p.status,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The caller as their headers say, written only when something differs (their own writes).
pub async fn remember(db: impl PgExecutor<'_>, c: &Caller) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO people (id, email, name, picture) VALUES ($1, $2, $3, $4)
         ON CONFLICT (id) DO UPDATE
           SET email = EXCLUDED.email, name = EXCLUDED.name, picture = EXCLUDED.picture,
               updated_at = now()
         WHERE (people.email, people.name, people.picture)
               IS DISTINCT FROM (EXCLUDED.email, EXCLUDED.name, EXCLUDED.picture)",
        c.user_id,
        c.email,
        c.name,
        c.picture,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// `identity.user.*` → `todos.people`.
pub async fn on_identity(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    match kit::people::event(&msg.topic, &msg.payload).map_err(HandlerError::Fatal)? {
        Event::Changed { user_id, profile } => {
            store(ctx.tx(), user_id, &profile).await?;
            Ok(Outcome::Done(None))
        }
        Event::Erased { user_id } => {
            crate::wallet::requests::forget(ctx.tx(), user_id).await?;
            sqlx::query!("DELETE FROM people WHERE id = $1", user_id)
                .execute(ctx.tx())
                .await?;
            Ok(Outcome::Done(None))
        }
        Event::Ignored => Ok(Outcome::Skip("no profile in this event".into())),
    }
}
