//! Listings: Baldosa's projection of ads, which are CMS documents (ADR-0029,
//! cms/docs/content-templates.md §9). [`attach`] shows one on a rental and [`report`] files a report;
//! the projection itself is written by `crate::ads` from the CMS's events. Every public change is
//! queued through `crate::outbox` in the same transaction.

use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    events,
    outbox::{self, Queued},
    publisher::Queue,
    repo::{listings as repo, rentals, reports},
};

/// SQLSTATE of a unique violation (`rentals_one_live_per_listing`, `reports_one_open_per_reporter`).
const UNIQUE_VIOLATION: &str = "23505";

/// Form field names shared with the editor screen and the `listing.save` action.
pub mod fields {
    pub const TITLE: &str = "title";
    pub const DESCRIPTION: &str = "description";
    pub const LINK_URL: &str = "link_url";
    pub const CONTACT: &str = "contact";
    pub const ACCENT: &str = "accent_color";
    pub const IMAGES: &str = "image_ids";
    pub const LISTING_ID: &str = "listing_id";
    pub const RENTAL_ID: &str = "rental_id";
}

#[derive(Debug, thiserror::Error)]
pub enum ListingError {
    /// A field is wrong; `message` is shown under it.
    #[error("{field}: {message}")]
    Field {
        field: &'static str,
        message: String,
    },
    #[error("no such listing")]
    NoSuchListing,
    #[error("no such rental")]
    NoSuchRental,
    #[error("you have reached the limit of {max} listings")]
    TooManyListings { max: u32 },
    #[error("the listing is already shown on tile {x}, {y}")]
    ListingInUse { x: i32, y: i32 },
    #[error("you cannot report your own listing")]
    OwnListing,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn field(field: &'static str, message: impl Into<String>) -> ListingError {
    ListingError::Field {
        field,
        message: message.into(),
    }
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION)
}

fn count(s: &str) -> usize {
    s.chars().count()
}

/// What [`attach`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub listing: Uuid,
    /// The tile the listing is shown on now.
    pub tile: Option<(i32, i32)>,
    pub queued: Queued,
}

/// Shows `listing` (an ad of `owner`) on `rental`, taking it off an old tile whose paid period is
/// over and replacing the rental's previous listing. One transaction; the bucket updates are queued
/// through the outbox. Locks listings (by id) before rentals, like the sweeper and `rental.renew`; a
/// deadlock victim is retried.
pub async fn attach(
    db: &PgPool,
    config: &Config,
    owner: Uuid,
    rental: Uuid,
    listing: Uuid,
    now: OffsetDateTime,
) -> Result<Saved, ListingError> {
    let mut retries = config.database.deadlock_retries;
    loop {
        match attach_once(db, &config.limits.bus, owner, rental, listing, now).await {
            Err(ListingError::Database(e)) if crate::db::is_deadlock(&e) && retries > 0 => {
                tracing::info!(%listing, "rental.attach_ad was a deadlock victim; retrying");
                retries -= 1;
            }
            other => return other,
        }
    }
}

async fn attach_once(
    db: &PgPool,
    limits: &bus::Limits,
    owner: Uuid,
    rental: Uuid,
    id: Uuid,
    now: OffsetDateTime,
) -> Result<Saved, ListingError> {
    let mut tx = db.begin().await?;
    let shown = rentals::get(&mut *tx, rental)
        .await?
        .and_then(|r| r.listing_id);
    let mut lock_first: Vec<Uuid> = std::iter::once(id).chain(shown).collect();
    lock_first.sort_unstable();
    lock_first.dedup();
    let mut found = false;
    for l in &lock_first {
        if let Some(row) = repo::lock(&mut tx, *l).await?
            && row.id == id
        {
            if row.owner_id != owner {
                return Err(ListingError::NoSuchListing);
            }
            found = true;
        }
    }
    if !found {
        return Err(ListingError::NoSuchListing);
    }
    let r = match rentals::lock(&mut tx, rental).await? {
        Some(r)
            if r.renter_id == owner
                && matches!(r.status.as_str(), "active" | "grace")
                && r.blocked_until > now =>
        {
            r
        }
        _ => return Err(ListingError::NoSuchRental),
    };
    let mut republish = vec![id];
    let mut tiles = Vec::new();
    if r.listing_id != Some(id) {
        if let Some(old) = rentals::lock_live_of_listing(&mut tx, id).await? {
            if old.end > now {
                return Err(ListingError::ListingInUse { x: old.x, y: old.y });
            }
            rentals::set_listing(&mut tx, old.id, None).await?;
            tiles.push((old.x, old.y));
        }
        if let Some(previous) = r.listing_id {
            if r.listing_id != shown {
                repo::lock(&mut tx, previous).await?;
            }
            republish.push(previous);
        }
        match rentals::set_listing(&mut tx, r.id, Some(id)).await {
            Ok(()) => {}
            Err(e) if is_unique_violation(&e) => {
                return Err(ListingError::ListingInUse { x: r.x, y: r.y });
            }
            Err(e) => return Err(e.into()),
        }
        events::publish(
            &mut tx,
            limits,
            events::RENTAL_LISTING_CHANGED,
            owner.to_string(),
            json!({ "rental_id": r.id, "renter_id": owner, "x": r.x, "y": r.y, "listing_id": id }),
        )
        .await?;
    }
    tiles.push((r.x, r.y));
    let queued = outbox::rental_changed(&Queue::new(limits), &mut tx, &republish, &tiles).await?;
    tx.commit().await?;
    Ok(Saved {
        listing: id,
        tile: Some((r.x, r.y)),
        queued,
    })
}

/// Files a report about `listing` (`listing.report`), from a member or from somebody who is not signed in, and
/// tells whoever looks at them. `Ok(false)` when the member already has an open
/// report on it.
pub async fn report(
    db: &PgPool,
    config: &Config,
    reporter: Option<Uuid>,
    listing: Uuid,
    kind: &str,
    reason: &str,
) -> Result<bool, ListingError> {
    let reason = reason.trim();
    let max = config.limits.text.report_reason_max;
    if count(reason) > max as usize {
        return Err(field(
            "reason",
            format!("In up to {max} characters, please."),
        ));
    }
    if reason
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(field("reason", "Reason cannot contain control characters."));
    }
    let l = repo::get(db, listing)
        .await?
        .ok_or(ListingError::NoSuchListing)?;
    if Some(l.owner_id) == reporter {
        return Err(ListingError::OwnListing);
    }
    let report = Uuid::now_v7();
    let mut tx = db.begin().await?;
    match reports::insert(&mut *tx, report, listing, reporter, kind, reason).await {
        Ok(true) => {
            events::publish(
                &mut tx,
                &config.limits.bus,
                events::LISTING_REPORTED,
                listing.to_string(),
                json!({ "listing_id": listing, "report_id": report, "reporter_id": reporter }),
            )
            .await?;
            events::send(
                &mut tx,
                &config.limits.bus,
                crate::mail::reported(config, report),
            )
            .await?;
            tx.commit().await?;
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(e) if is_unique_violation(&e) => Ok(false),
        Err(e) => Err(e.into()),
    }
}
