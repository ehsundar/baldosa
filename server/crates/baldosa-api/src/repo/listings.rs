//! Listing revisions and placement look-ups used by the outbox helpers (`crate::outbox`) and the
//! publisher. Listing content itself is written by the M2+ writers.

use sqlx::PgExecutor;
use uuid::Uuid;

/// Bumps `rev` of the given listings and returns `(id, new rev)`. A new `rev` gives the tile detail a
/// key that has never been used (`l/{id}/r{rev}.json`).
pub async fn bump_revs(
    db: impl PgExecutor<'_>,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, i32)>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query!(
        "UPDATE listings SET rev = rev + 1 WHERE id = ANY($1) RETURNING id, rev",
        ids
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.rev)).collect())
}

/// Bumps `rev` of every listing to at least `min_rev` (full rebuild). Returns how many were bumped.
pub async fn bump_all_revs(db: impl PgExecutor<'_>, min_rev: i32) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query!("UPDATE listings SET rev = GREATEST(rev + 1, $1)", min_rev)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Every listing of `owner`.
pub async fn of_owner(db: impl PgExecutor<'_>, owner: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM listings WHERE owner_id = $1 ORDER BY id",
        owner
    )
    .fetch_all(db)
    .await
}

/// Every listing that shows `image` (as its tile or as a detail image).
pub async fn using_image(db: impl PgExecutor<'_>, image: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT DISTINCT listing_id FROM listing_images WHERE image_id = $1 ORDER BY listing_id",
        image
    )
    .fetch_all(db)
    .await
}

/// Tiles `(x, y)` the given listings are placed on, whatever their visibility (`listing_tiles`).
pub async fn tiles_of(
    db: impl PgExecutor<'_>,
    ids: &[Uuid],
) -> Result<Vec<(i32, i32)>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query!(
        r#"SELECT x AS "x!", y AS "y!" FROM listing_tiles WHERE listing_id = ANY($1) ORDER BY y, x"#,
        ids
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.x, r.y)).collect())
}

/// Of the given listings, those that are not on the wall but still have a published revision: their
/// objects must be removed (`unpublish_listing`).
pub async fn published_but_off_the_wall(
    db: impl PgExecutor<'_>,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "SELECT l.id FROM listings l
         WHERE l.id = ANY($1) AND l.published_rev IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM public_tiles t WHERE t.listing_id = l.id)
         ORDER BY l.id",
        ids
    )
    .fetch_all(db)
    .await
}

/// What the publisher needs to unpublish a listing safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishState {
    pub rev: i32,
    pub published_rev: Option<i32>,
    /// The listing is currently shown on the wall (`public_tiles`).
    pub on_wall: bool,
}

/// `None` if the listing no longer exists (deleted with its owner).
pub async fn publish_state(
    db: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<PublishState>, sqlx::Error> {
    sqlx::query_as!(
        PublishState,
        r#"SELECT rev, published_rev,
                  EXISTS (SELECT 1 FROM public_tiles t WHERE t.listing_id = l.id) AS "on_wall!"
           FROM listings l WHERE id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// Records that the listing's objects up to revision `upto_rev` were removed. A revision published
/// after the listing came back (`published_rev > upto_rev`) is left alone.
pub async fn unmark_published(
    db: impl PgExecutor<'_>,
    id: Uuid,
    upto_rev: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE listings SET published_rev = NULL WHERE id = $1 AND published_rev <= $2",
        id,
        upto_rev
    )
    .execute(db)
    .await?;
    Ok(())
}

/// `(id, published_rev)` of every listing (cleanup of superseded tile documents).
pub async fn published_revs(
    db: impl PgExecutor<'_>,
) -> Result<Vec<(Uuid, Option<i32>)>, sqlx::Error> {
    let rows = sqlx::query!("SELECT id, published_rev FROM listings")
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(|r| (r.id, r.published_rev)).collect())
}
