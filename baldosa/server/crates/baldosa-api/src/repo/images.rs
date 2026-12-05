//! Images: the worker's queue (`status = 'processing'`, claimed with `SKIP LOCKED`), their derived
//! values, and the lifecycle of their public variants (`docs/08-media-pipeline.md`).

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

impl From<baldosa_core::media::Crop> for CropJson {
    fn from(c: baldosa_core::media::Crop) -> Self {
        Self {
            x: c.x,
            y: c.y,
            size: c.size,
        }
    }
}

impl From<CropJson> for baldosa_core::media::Crop {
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
    pub upload_id: Option<Uuid>,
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
        r#"SELECT id, owner_id, upload_id, crop AS "crop: Json<CropJson>", status, failure_reason,
                  original_width, original_height, accent_color, variants
           FROM images WHERE id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// Queues a new image for the worker.
pub async fn insert_processing(
    db: impl PgExecutor<'_>,
    id: Uuid,
    owner: Uuid,
    upload: Uuid,
    crop: Option<CropJson>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO images (id, owner_id, upload_id, crop, status) VALUES ($1, $2, $3, $4, 'processing')",
        id,
        owner,
        upload,
        crop.map(Json) as Option<Json<CropJson>>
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

/// A claimed image: what the worker needs to process it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    pub id: Uuid,
    pub upload_id: Option<Uuid>,
    pub crop: Option<Json<CropJson>>,
    /// Attempts including this one (the retry budget).
    pub attempts: i32,
    /// Drawn fresh by every claim: the worker's fence when it finishes (migration 0020).
    pub claim_id: Uuid,
}

/// Claims up to `limit` due images (`FOR UPDATE SKIP LOCKED`), leasing them for `lease_secs`. Each
/// claim gets a new `claim_id`, so results of an older claim are recognised and dropped.
pub async fn claim(
    db: impl PgExecutor<'_>,
    limit: i64,
    lease_secs: i64,
) -> Result<Vec<Claimed>, sqlx::Error> {
    sqlx::query_as!(
        Claimed,
        r#"UPDATE images SET attempts = attempts + 1, claim_id = gen_random_uuid(),
                             run_after = now() + make_interval(secs => $2::bigint::double precision)
           WHERE id IN (
               SELECT id FROM images
               WHERE status = 'processing' AND run_after <= now()
               ORDER BY run_after, id
               LIMIT $1
               FOR UPDATE SKIP LOCKED
           )
           RETURNING id, upload_id, crop AS "crop: Json<CropJson>", attempts,
                     claim_id AS "claim_id!""#,
        limit,
        lease_secs
    )
    .fetch_all(db)
    .await
}

/// When the next queued image is due (the worker sleeps until then).
pub async fn next_due(db: impl PgExecutor<'_>) -> Result<Option<OffsetDateTime>, sqlx::Error> {
    sqlx::query_scalar!("SELECT MIN(run_after) FROM images WHERE status = 'processing'")
        .fetch_one(db)
        .await
}

/// Locks a claimed image to finish it. `Some(variants)` only while it is still processing under the
/// same claim (`claim_id` unchanged): otherwise another worker took over (or the image was purged and
/// queued again) and this result is dropped.
pub async fn lock_claim(
    conn: &mut PgConnection,
    id: Uuid,
    claim: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT variants FROM images WHERE id = $1 AND status = 'processing' AND claim_id = $2
         FOR UPDATE",
        id,
        claim
    )
    .fetch_optional(conn)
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

/// A transient failure: retry after `delay_secs` (only if still under the same claim).
pub async fn retry_later(
    db: impl PgExecutor<'_>,
    id: Uuid,
    claim: Uuid,
    error: &str,
    delay_secs: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE images SET last_error = $3,
                run_after = now() + make_interval(secs => $4::bigint::double precision)
         WHERE id = $1 AND status = 'processing' AND claim_id = $2",
        id,
        claim,
        error,
        delay_secs
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Moderation: of the images the given (now withdrawn) listings show, those no listing on the wall
/// shows any more and that can be regenerated from an original are marked `withdrawn`. Returns them;
/// the caller queues `purge_image` jobs. Generated images (no upload, seed data) are left alone:
/// they could never come back.
pub async fn withdraw_unshown(
    db: impl PgExecutor<'_>,
    listings: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    if listings.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "UPDATE images i SET variants = 'withdrawn'
         WHERE i.variants = 'live' AND i.upload_id IS NOT NULL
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
/// (a pending purge then does nothing), and purged ones are queued for the worker to regenerate their
/// variants from the original. Listings still off the wall are ignored, so editing a hidden listing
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
               JOIN users u ON u.id = l.owner_id AND u.status = 'active'
               WHERE li.listing_id = ANY($1)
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
