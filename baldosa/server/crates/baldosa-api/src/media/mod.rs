//! The media pipeline (`docs/08-media-pipeline.md`, ADR-0012): image processing, the image worker and
//! the daily cleanup. The upload endpoints are in `routes::media`.

pub mod cleanup;
pub mod process;
pub mod worker;

use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    config::ImageLimits,
    outbox::{self, Queued},
    repo::listing_images::{self, ListingImagesError},
};

/// Sets a listing's ordered images (`image_ids[0]` is the tile) for `listing.save`, inside the
/// caller's transaction: 1 to `limits.per_listing` distinct images owned by `owner` that have not
/// failed (processing ones may be included: the worker republishes the listing when they are ready),
/// then republishes the listing (`outbox::listing_edited`). The listing must belong to `owner`.
/// Callers that also republish for other edits can call [`listing_images::replace`] and the outbox
/// helper once themselves.
pub async fn set_listing_images(
    conn: &mut PgConnection,
    listing: Uuid,
    owner: Uuid,
    image_ids: &[Uuid],
    limits: &ImageLimits,
) -> Result<Queued, ListingImagesError> {
    listing_images::replace(conn, owner, listing, image_ids, limits.per_listing).await?;
    Ok(outbox::listing_edited(conn, listing).await?)
}
