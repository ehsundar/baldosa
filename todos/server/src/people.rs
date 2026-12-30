//! Other people (ADR-0037, `kit::people`): a cache of who people are, for the admin screens only
//! (Tasks shows nobody else's name to members). Filled by identity's events (`todos.people`) and
//! by each person's own writes, from the gateway's headers. A missing row shows the id's short form.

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

/// Forgets an erased person: their tasks and everything around them go too.
async fn forget(conn: &mut sqlx::PgConnection, user: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM projects WHERE user_id = $1", user)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM tasks WHERE user_id = $1", user)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM labels WHERE user_id = $1", user)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM favourite_filters WHERE user_id = $1", user)
        .execute(&mut *conn)
        .await?;
    sqlx::query!("DELETE FROM people WHERE id = $1", user)
        .execute(&mut *conn)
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
            forget(ctx.tx(), user_id).await?;
            Ok(Outcome::Done(None))
        }
        Event::Ignored => Ok(Outcome::Skip("no profile in this event".into())),
    }
}
