//! Tile pictures: Baldosa's renders of the CMS's pictures (ADR-0029). `status = 'processing'` waits
//! for `tile-images.render` on the bus; the lifecycle of their public variants is
//! `media/docs/media-pipeline.md`'s.

use sqlx::{PgConnection, PgExecutor, types::Json};
use time::OffsetDateTime;
use uuid::Uuid;

/// `images.crop`: `{x, y, size}` in the oriented original's pixel space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CropJson {
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

impl From<tiles_core::media::Crop> for CropJson {
    fn from(c: tiles_core::media::Crop) -> Self {
        Self {
            x: c.x,
            y: c.y,
            size: c.size,
        }
    }
}

impl From<CropJson> for tiles_core::media::Crop {
    fn from(c: CropJson) -> Self {
        Self {
            x: c.x,
            y: c.y,
            size: c.size,
        }
    }
}

/// An image as its owner sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub crop: Option<Json<CropJson>>,
    pub status: String,
    pub failure_reason: Option<String>,
    pub original_width: Option<i32>,
    pub original_height: Option<i32>,
    pub accent_color: Option<String>,
    pub variants: String,
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Image>, sqlx::Error> {
    sqlx::query_as!(
        Image,
        r#"SELECT id, owner_id, crop AS "crop: Json<CropJson>", status, failure_reason,
                  original_width, original_height, accent_color, variants
           FROM images WHERE id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// A new tile picture waiting to be rendered (`tile-images.render`).
pub async fn insert_processing(
    db: impl PgExecutor<'_>,
    id: Uuid,
    owner: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO images (id, owner_id, status) VALUES ($1, $2, 'processing')",
        id,
        owner
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Images of `owner` waiting for the worker (`limits.images.processing_per_user`).
pub async fn count_processing(db: impl PgExecutor<'_>, owner: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM images WHERE owner_id = $1 AND status = 'processing'"#,
        owner
    )
    .fetch_one(db)
    .await
}

/// Derived values of a processed image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub accent_color: String,
    pub width: i32,
    pub height: i32,
    pub sha256: Vec<u8>,
    pub crop: CropJson,
    /// `purged` when the image was withdrawn while it was processed (its variants were removed).
    pub variants: &'static str,
}

pub async fn mark_ready(
    db: impl PgExecutor<'_>,
    id: Uuid,
    ready: &Ready,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE images SET status = 'ready', accent_color = $2, original_width = $3,
                original_height = $4, sha256 = $5, crop = $6, variants = $7, ready_at = now(),
                failure_reason = NULL, last_error = NULL
         WHERE id = $1",
        id,
        ready.accent_color,
        ready.width,
        ready.height,
        ready.sha256,
        Json(ready.crop) as Json<CropJson>,
        ready.variants
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_failed(
    db: impl PgExecutor<'_>,
    id: Uuid,
    reason: &str,
    error: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE images SET status = 'failed', failure_reason = $2, last_error = $3 WHERE id = $1",
        id,
        reason,
        error
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Moderation: of the images the given (now withdrawn) listings show, those no listing on the wall
/// shows any more are marked `withdrawn`. Returns them; the caller queues `purge_image` jobs. A
/// picture that comes back is rendered again from the CMS's master.
pub async fn withdraw_unshown(
    db: impl PgExecutor<'_>,
    listings: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    if listings.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "UPDATE images i SET variants = 'withdrawn'
         WHERE i.variants = 'live'
           AND i.id IN (SELECT image_id FROM listing_images WHERE listing_id = ANY($1))
           AND NOT EXISTS (
               SELECT 1 FROM listing_images li JOIN public_tiles t ON t.listing_id = li.listing_id
               WHERE li.image_id = i.id
           )
         RETURNING i.id",
        listings
    )
    .fetch_all(db)
    .await
}

/// Every image of `owner` (user deletion: their variants are purged).
pub async fn of_owner(db: impl PgExecutor<'_>, owner: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM images WHERE owner_id = $1 ORDER BY id",
        owner
    )
    .fetch_all(db)
    .await
}

/// The given listings are back on the wall (republished): their withdrawn images become live again
/// (a pending purge then does nothing), and purged ones are queued to be rendered again from the CMS's
/// master (`tile-images-sweep`). Listings still off the wall are ignored, so editing a hidden listing
/// never brings its pictures back. A re-queued image gets a fresh retry budget (`attempts = 0`) and
/// no claim: whatever an older claim was still doing is fenced off by `claim_id`.
pub async fn restore_for(db: impl PgExecutor<'_>, listings: &[Uuid]) -> Result<u64, sqlx::Error> {
    if listings.is_empty() {
        return Ok(0);
    }
    Ok(sqlx::query!(
        "UPDATE images i SET
             variants = 'live',
             status = CASE WHEN i.variants = 'purged' THEN 'processing' ELSE i.status END,
             attempts = CASE WHEN i.variants = 'purged' THEN 0 ELSE i.attempts END,
             claim_id = CASE WHEN i.variants = 'purged' THEN NULL ELSE i.claim_id END,
             run_after = CASE WHEN i.variants = 'purged' THEN now() ELSE i.run_after END
         WHERE i.variants <> 'live'
           AND i.id IN (
               SELECT li.image_id FROM listing_images li
               JOIN listings l ON l.id = li.listing_id AND l.moderation = 'visible'
               JOIN members m ON m.user_id = l.owner_id AND m.suspended_at IS NULL
               WHERE li.listing_id = ANY($1)
                 AND NOT EXISTS (SELECT 1 FROM people p WHERE p.id = l.owner_id AND p.status = 'suspended')
                 AND EXISTS (SELECT 1 FROM listing_tiles t WHERE t.listing_id = l.id)
           )",
        listings
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Locks an image's variant state for the `purge_image` job; `None` if the image is gone.
pub async fn lock_variants(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!("SELECT variants FROM images WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(conn)
        .await
}

pub async fn set_variants(
    db: impl PgExecutor<'_>,
    id: Uuid,
    variants: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE images SET variants = $2 WHERE id = $1",
        id,
        variants
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Cleanup: failed images created before `before` that no listing uses.
pub async fn failed_before(
    db: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM images i
         WHERE status = 'failed' AND created_at < $1 AND unreferenced_since IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM listing_images li WHERE li.image_id = i.id)
         ORDER BY id",
        before
    )
    .fetch_all(db)
    .await
}

/// Cleanup: images no listing has used since before `before` (not while being processed).
pub async fn unreferenced_before(
    db: impl PgExecutor<'_>,
    before: OffsetDateTime,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM images
         WHERE unreferenced_since < $1 AND status <> 'processing'
         ORDER BY id",
        before
    )
    .fetch_all(db)
    .await
}

/// Deletes failed image rows (created before `before`) that no listing uses.
///
/// The target-row conditions matter, not only the `NOT EXISTS`: a concurrent attach inserts into
/// `listing_images`, whose trigger clears `unreferenced_since` on this row. The `DELETE` waits for that
/// row lock and then re-checks its conditions against the new row version, but a subquery still sees
/// the statement's snapshot, so `unreferenced_since IS NOT NULL` is what keeps an image that was just
/// attached (the delete would otherwise cascade to the new `listing_images` row).
pub async fn delete_failed(
    db: impl PgExecutor<'_>,
    ids: &[Uuid],
    before: OffsetDateTime,
) -> Result<Vec<Uuid>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "DELETE FROM images i WHERE i.id = ANY($1)
           AND i.status = 'failed' AND i.created_at < $2 AND i.unreferenced_since IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM listing_images li WHERE li.image_id = i.id)
         RETURNING i.id",
        ids,
        before
    )
    .fetch_all(db)
    .await
}

/// Deletes image rows no listing has used since before `before` (see [`delete_failed`] for why the
/// conditions are repeated on the row itself).
pub async fn delete_unreferenced(
    db: impl PgExecutor<'_>,
    ids: &[Uuid],
    before: OffsetDateTime,
) -> Result<Vec<Uuid>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "DELETE FROM images i WHERE i.id = ANY($1)
           AND i.unreferenced_since IS NOT NULL AND i.unreferenced_since < $2
           AND i.status <> 'processing'
           AND NOT EXISTS (SELECT 1 FROM listing_images li WHERE li.image_id = i.id)
         RETURNING i.id",
        ids,
        before
    )
    .fetch_all(db)
    .await
}

/// Every image id (orphan sweep of `i/` in the public bucket).
pub async fn all_ids(db: impl PgExecutor<'_>) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!("SELECT id FROM images")
        .fetch_all(db)
        .await
}
