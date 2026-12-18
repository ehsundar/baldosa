//! A listing's ordered images (`media/docs/media-pipeline.md` §3): position 0 is the tile image, the
//! rest are detail images, at most `limits.images.per_listing` in total.
//!
//! `listing.save` calls [`replace`] with the form's `image_ids` inside its transaction, then
//! `outbox::listing_edited`. Reordering needs no reprocessing.

use std::collections::HashSet;

use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ListingImagesError {
    /// User-facing; shown on the `image_ids` field.
    #[error("Add at least one picture: the first one is the tile.")]
    Empty,
    #[error("Up to {max} pictures per listing.")]
    TooMany { max: u32 },
    #[error("Each picture can only be used once in a listing.")]
    Duplicate,
    /// Unknown, someone else's, or failed.
    #[error("One of the pictures is not available. Remove it and upload it again.")]
    Unavailable { image: Uuid },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Checks `image_ids` for `owner` without writing: 1 to `per_listing` distinct images, each owned by
/// `owner` and not failed (processing ones are fine: they appear once ready).
pub async fn check(
    conn: &mut PgConnection,
    owner: Uuid,
    image_ids: &[Uuid],
    per_listing: u32,
) -> Result<(), ListingImagesError> {
    if image_ids.is_empty() {
        return Err(ListingImagesError::Empty);
    }
    if image_ids.len() > usize::try_from(per_listing).unwrap_or(usize::MAX) {
        return Err(ListingImagesError::TooMany { max: per_listing });
    }
    let mut seen = HashSet::with_capacity(image_ids.len());
    if !image_ids.iter().all(|id| seen.insert(*id)) {
        return Err(ListingImagesError::Duplicate);
    }
    let usable: HashSet<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM images WHERE id = ANY($1) AND owner_id = $2 AND status <> 'failed'",
        image_ids,
        owner
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    if let Some(image) = image_ids.iter().find(|id| !usable.contains(id)) {
        return Err(ListingImagesError::Unavailable { image: *image });
    }
    Ok(())
}

/// Replaces the images of `listing` (which must belong to `owner`) with `image_ids`, in order,
/// after [`check`]. Call inside the listing's transaction, then `outbox::listing_edited`.
pub async fn replace(
    conn: &mut PgConnection,
    owner: Uuid,
    listing: Uuid,
    image_ids: &[Uuid],
    per_listing: u32,
) -> Result<(), ListingImagesError> {
    check(conn, owner, image_ids, per_listing).await?;
    let current = ordered(conn, listing).await?;
    if current == image_ids {
        return Ok(());
    }
    sqlx::query!("DELETE FROM listing_images WHERE listing_id = $1", listing)
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id)
         SELECT $1, (t.ord - 1)::int, t.id FROM UNNEST($2::uuid[]) WITH ORDINALITY AS t (id, ord)",
        listing,
        image_ids
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The images of a listing in position order.
pub async fn ordered(conn: &mut PgConnection, listing: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT image_id FROM listing_images WHERE listing_id = $1 ORDER BY position",
        listing
    )
    .fetch_all(conn)
    .await
}
