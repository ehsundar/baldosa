//! Admin operations shared by the UI actions and the CLI (`tiles/docs/runbooks/admin-operations.md`): suspend
//! and reactivate users, hide and unhide listings, resolve reports, grow the world. Each is audited in
//! the same transaction as the change.

use serde_json::json;
use sqlx::{PgConnection, PgPool};
use tiles_core::{
    grid::{Edge, WorldBounds},
    rentals::DAY_SECS,
};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    coins::Actor,
    config::Config,
    mail,
    outbox::{self, Queued},
    publisher::Queue,
    repo::{
        audit, listings, members, rentals, reports,
        world::{self, WorldError},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("no such user")]
    NoSuchUser,
    #[error("admins cannot suspend themselves")]
    SelfSuspension,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// What a status change did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusChange {
    /// `false` when the user already had that status (nothing was written).
    pub changed: bool,
    /// Bucket updates queued for the user's tiles.
    pub queued: Queued,
}

/// Suspends `user`: status `suspended`, every session deleted, their tiles withdrawn from the wall
/// (`outbox::user_suspended`). The caller evicts the user from the session cache.
pub async fn suspend(
    db: &PgPool,
    limits: &bus::Limits,
    actor: Actor,
    user: Uuid,
) -> Result<StatusChange, AdminError> {
    if actor.user_id() == Some(user) {
        return Err(AdminError::SelfSuspension);
    }
    set_active(db, limits, actor, user, false).await
}

/// Reactivates `user`: sign-in works again and their tiles return (`outbox::user_reinstated`).
pub async fn reactivate(
    db: &PgPool,
    limits: &bus::Limits,
    actor: Actor,
    user: Uuid,
) -> Result<StatusChange, AdminError> {
    set_active(db, limits, actor, user, true).await
}

/// What a moderation change did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moderated {
    /// `false` when the listing already had that visibility (nothing was written).
    pub changed: bool,
    /// Open reports resolved by hiding the listing.
    pub resolved_reports: u64,
    /// The listing's owner.
    pub owner: Option<Uuid>,
    pub queued: Queued,
}

/// Hides a listing (`admin.listing.hide`, `baldosa tiles admin listing hide`): it leaves the wall and its
/// objects are removed (`outbox::listing_hidden`); open reports on it are resolved, its
/// tile's days wait, and its owner reads `reason`. Audited.
pub async fn hide_listing(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    listing: Uuid,
    reason: &str,
) -> Result<Moderated, ModerationError> {
    set_visible(db, config, actor, listing, Some(reason)).await
}

/// Unhides a listing (`admin.listing.unhide`): it returns under a new revision
/// (`outbox::listing_unhidden`). Audited.
pub async fn unhide_listing(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    listing: Uuid,
) -> Result<Moderated, ModerationError> {
    set_visible(db, config, actor, listing, None).await
}

#[derive(Debug, thiserror::Error)]
pub enum ModerationError {
    #[error("no such listing")]
    NoSuchListing,
    #[error("no such report")]
    NoSuchReport,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

async fn set_visible(
    db: &PgPool,
    config: &Config,
    actor: Actor,
    listing: Uuid,
    reason: Option<&str>,
) -> Result<Moderated, ModerationError> {
    let limits = &config.limits.bus;
    let visible = reason.is_none();
    let mut tx = db.begin().await?;
    let l = listings::lock(&mut tx, listing)
        .await?
        .ok_or(ModerationError::NoSuchListing)?;
    if !listings::set_moderation(&mut *tx, listing, visible, reason).await? {
        return Ok(Moderated {
            owner: Some(l.owner_id),
            ..Moderated::default()
        });
    }
    tell_owner(&mut tx, config, &l, reason).await?;
    let (queued, resolved_reports) = if visible {
        (
            outbox::listing_unhidden(&Queue::new(limits), &mut tx, listing).await?,
            0,
        )
    } else {
        let q = outbox::listing_hidden(&Queue::new(limits), &mut tx, listing).await?;
        let n = reports::resolve_all_of_listing(&mut *tx, listing, actor.user_id()).await?;
        (q, n)
    };
    crate::events::publish(
        &mut tx,
        limits,
        if visible {
            crate::events::LISTING_UNHIDDEN
        } else {
            crate::events::LISTING_HIDDEN
        },
        listing.to_string(),
        json!({ "listing_id": listing, "owner_id": l.owner_id, "by": actor.user_id() }),
    )
    .await?;
    audit::record(
        &mut *tx,
        actor.user_id(),
        if visible {
            "listing.unhide"
        } else {
            "listing.hide"
        },
        json!({
            "listing_id": listing,
            "title": l.title,
            "owner_id": l.owner_id,
            "resolved_reports": resolved_reports,
            "reason": reason,
            "via": via(actor),
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Moderated {
        changed: true,
        resolved_reports,
        owner: Some(l.owner_id),
        queued,
    })
}

/// A picture on the wall was taken off it (`reason`), or is back: its tile's days wait meanwhile, and its owner
/// is told.
async fn tell_owner(
    conn: &mut PgConnection,
    config: &Config,
    l: &listings::Listing,
    reason: Option<&str>,
) -> Result<(), ModerationError> {
    let now = OffsetDateTime::now_utc();
    let Some(live) = rentals::lock_live_of_listing(&mut *conn, l.id).await? else {
        return Ok(());
    };
    if live.end <= now {
        return Ok(());
    }
    let tile = mail::Tile {
        x: live.x,
        y: live.y,
        name: Some(&l.title),
        picture: listings::picture(&mut *conn, l.id).await?,
    };
    let message = match reason {
        Some(reason) => {
            let most = i64::from(config.limits.rentals.pause_max_days) * DAY_SECS;
            rentals::pause(&mut *conn, l.id, most).await?;
            mail::picture_hidden(config, l.owner_id, l.id, tile, reason)
        }
        None => {
            rentals::resume(&mut *conn, live.id).await?;
            let Some(r) = rentals::get(&mut *conn, live.id).await? else {
                return Ok(());
            };
            mail::picture_back(config, l.owner_id, l.id, tile, r.end, now)
        }
    };
    crate::events::send(conn, &config.limits.bus, message).await?;
    Ok(())
}

/// Resolves a report without hiding anything (`admin.report.resolve`); `false` when it already was.
/// Audited.
pub async fn resolve_report(
    db: &PgPool,
    limits: &bus::Limits,
    actor: Actor,
    report: Uuid,
) -> Result<bool, ModerationError> {
    let mut tx = db.begin().await?;
    let changed = reports::resolve(&mut tx, report, actor.user_id())
        .await?
        .ok_or(ModerationError::NoSuchReport)?;
    if changed {
        let listing: Uuid =
            sqlx::query_scalar!("SELECT listing_id FROM reports WHERE id = $1", report)
                .fetch_one(&mut *tx)
                .await?;
        crate::events::publish(
            &mut tx,
            limits,
            crate::events::REPORT_RESOLVED,
            listing.to_string(),
            json!({ "listing_id": listing, "report_id": report, "by": actor.user_id() }),
        )
        .await?;
        audit::record(
            &mut *tx,
            actor.user_id(),
            "report.resolve",
            json!({ "report_id": report, "via": via(actor) }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(changed)
}

/// Resolves a wallet attention row (`admin.wallet.resolve`); `false` when it was not open. Audited.
pub async fn resolve_wallet_attention(
    db: &PgPool,
    actor: Actor,
    id: i64,
) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let changed = crate::repo::wallet::resolve_attention(&mut *tx, id, actor.user_id()).await?;
    if changed {
        audit::record(
            &mut *tx,
            actor.user_id(),
            "wallet.attention_resolve",
            json!({ "attention_id": id, "via": via(actor) }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(changed)
}

/// Grows the world (`admin.world.grow`, `baldosa tiles admin world grow`): bounds, `world_changes`, a
/// `world` publish job and (for admins in the app) the audit log, in one transaction.
pub async fn grow_world(
    db: &PgPool,
    config: &crate::config::Config,
    actor: Actor,
    growth: &[(Edge, u32)],
) -> Result<(WorldBounds, WorldBounds), WorldError> {
    let mut tx = db.begin().await?;
    let (before, after) = world::grow(
        config,
        &mut tx,
        growth,
        &world::growth_limits(config),
        actor.user_id(),
    )
    .await?;
    let b = |w: WorldBounds| json!([w.min_x(), w.max_x(), w.min_y(), w.max_y()]);
    audit::record(
        &mut *tx,
        actor.user_id(),
        "world.grow",
        json!({ "before": b(before), "after": b(after), "via": via(actor) }),
    )
    .await?;
    tx.commit().await?;
    Ok((before, after))
}

fn via(actor: Actor) -> &'static str {
    match actor {
        Actor::Admin(_) => "ui",
        Actor::Cli => "cli",
    }
}

async fn set_active(
    db: &PgPool,
    limits: &bus::Limits,
    actor: Actor,
    user: Uuid,
    active: bool,
) -> Result<StatusChange, AdminError> {
    let mut tx = db.begin().await?;
    let changed = members::set_active(&mut tx, user, active, actor.user_id())
        .await?
        .ok_or(AdminError::NoSuchUser)?;
    if !changed {
        return Ok(StatusChange::default());
    }
    let queued = if active {
        outbox::user_reinstated(&Queue::new(limits), &mut tx, user).await?
    } else {
        outbox::user_suspended(&Queue::new(limits), &mut tx, user).await?
    };
    let summary = members::summary(&mut *tx, user)
        .await?
        .ok_or(AdminError::NoSuchUser)?;
    audit::record(
        &mut *tx,
        actor.user_id(),
        if active {
            "user.reactivate"
        } else {
            "user.suspend"
        },
        json!({
            "user_id": user,
            "email": summary.email,
            "via": match actor { Actor::Admin(_) => "ui", Actor::Cli => "cli" },
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusChange {
        changed: true,
        queued,
    })
}
