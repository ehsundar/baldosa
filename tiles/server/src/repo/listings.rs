//! Listing revisions and placement look-ups used by the outbox helpers (`crate::outbox`) and the
//! publisher. Listing content itself is written by the M2+ writers.

use sqlx::PgExecutor;
use time::OffsetDateTime;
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

/// A listing's editable content and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub description: String,
    pub link_url: Option<String>,
    pub contact: Option<String>,
    pub accent_color: Option<String>,
    /// `visible` · `hidden`.
    pub moderation: String,
    /// What the owner was told, while it is hidden.
    pub hidden_reason: Option<String>,
    pub rev: i32,
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Listing>, sqlx::Error> {
    sqlx::query_as!(
        Listing,
        "SELECT id, owner_id, title, description, link_url, contact, accent_color, moderation, hidden_reason, rev
         FROM listings WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// The listing, locked for update.
pub async fn lock(conn: &mut sqlx::PgConnection, id: Uuid) -> Result<Option<Listing>, sqlx::Error> {
    sqlx::query_as!(
        Listing,
        "SELECT id, owner_id, title, description, link_url, contact, accent_color, moderation, hidden_reason, rev
         FROM listings WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(conn)
    .await
}

/// Text content of a listing, as saved by its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Content<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub link_url: Option<&'a str>,
    pub contact: Option<&'a str>,
    /// `#RRGGBB` (upper case) override of the tile colour.
    pub accent_color: Option<&'a str>,
}

/// Inserts a new listing (its images follow in the same transaction: the tile image is checked at
/// commit).
pub async fn insert(
    db: impl PgExecutor<'_>,
    id: Uuid,
    owner: Uuid,
    c: &Content<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title, description, link_url, contact, accent_color)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        id,
        owner,
        c.title,
        c.description,
        c.link_url,
        c.contact,
        c.accent_color
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Replaces a listing's text content.
pub async fn update(db: impl PgExecutor<'_>, id: Uuid, c: &Content<'_>) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE listings SET title = $2, description = $3, link_url = $4, contact = $5,
                             accent_color = $6, updated_at = now()
         WHERE id = $1",
        id,
        c.title,
        c.description,
        c.link_url,
        c.contact,
        c.accent_color
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Sets `moderation`; `false` when it already had that value.
pub async fn set_moderation(
    db: impl PgExecutor<'_>,
    id: Uuid,
    visible: bool,
    reason: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let value = if visible { "visible" } else { "hidden" };
    Ok(sqlx::query!(
        "UPDATE listings SET moderation = $2, hidden_reason = $3, updated_at = now()
          WHERE id = $1 AND moderation <> $2",
        id,
        value,
        reason.filter(|_| !visible)
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// The listing's picture as the tile shows it, once it is processed.
pub async fn picture(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT i.id FROM listing_images li JOIN images i ON i.id = li.image_id AND i.status = 'ready'
          WHERE li.listing_id = $1 AND li.position = 0",
        id
    )
    .fetch_optional(db)
    .await
}

/// How many listings `owner` has (the `listings_per_user` cap counts drafts too).
pub async fn count_of_owner(db: impl PgExecutor<'_>, owner: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM listings WHERE owner_id = $1"#,
        owner
    )
    .fetch_one(db)
    .await
}

/// One image of a listing, in position order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingImage {
    pub image_id: Uuid,
    /// `processing` · `ready` · `failed`.
    pub status: String,
    pub accent_color: Option<String>,
}

pub async fn images_of(
    db: impl PgExecutor<'_>,
    listing: Uuid,
) -> Result<Vec<ListingImage>, sqlx::Error> {
    sqlx::query_as!(
        ListingImage,
        "SELECT li.image_id, i.status, i.accent_color
         FROM listing_images li JOIN images i ON i.id = li.image_id
         WHERE li.listing_id = $1 ORDER BY li.position",
        listing
    )
    .fetch_all(db)
    .await
}

/// A listing of the owner's, for pickers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnListing {
    pub id: Uuid,
    pub title: String,
    pub moderation: String,
    /// The tile picture (position 0) once it is processed.
    pub tile_image_id: Option<Uuid>,
    /// The tile colour: the owner's override, else the tile picture's accent.
    pub accent: Option<String>,
}

/// `owner`'s archived listings: not shown by any live rental (`active` or `grace` with its paid
/// period still running at `now`); most recently edited first, at most `limit`.
pub async fn archived_of(
    db: impl PgExecutor<'_>,
    owner: Uuid,
    now: OffsetDateTime,
    limit: i64,
) -> Result<Vec<OwnListing>, sqlx::Error> {
    sqlx::query_as!(
        OwnListing,
        r#"SELECT l.id, l.title, l.moderation,
                i.id AS "tile_image_id?",
                COALESCE(l.accent_color, i.accent_color) AS "accent?"
         FROM listings l
         LEFT JOIN listing_images li ON li.listing_id = l.id AND li.position = 0
         LEFT JOIN images i ON i.id = li.image_id AND i.status = 'ready'
         WHERE l.owner_id = $1
           AND NOT EXISTS (
               SELECT 1 FROM rentals r
               WHERE r.listing_id = l.id AND r.status IN ('active', 'grace') AND upper(r.period) > $2
           )
         ORDER BY l.updated_at DESC, l.id DESC LIMIT $3"#,
        owner,
        now,
        limit
    )
    .fetch_all(db)
    .await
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

/// Every listing of a person, on the wall or not.
pub async fn ids_of(conn: &mut sqlx::PgConnection, owner: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM listings WHERE owner_id = $1 ORDER BY id",
        owner
    )
    .fetch_all(conn)
    .await
}

/// A picture that is on the wall (as in the view `public_tiles`), for the admin's screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lit {
    pub x: i32,
    pub y: i32,
    pub title: String,
    pub image_id: Uuid,
}

/// Pictures on tiles taken since `since`, the newest first, without `samples`' ones.
pub async fn new_since(
    db: impl PgExecutor<'_>,
    since: OffsetDateTime,
    samples: Uuid,
    limit: i64,
) -> Result<Vec<Lit>, sqlx::Error> {
    sqlx::query_as!(
        Lit,
        r#"SELECT r.x, r.y, l.title, i.id AS image_id
             FROM rentals r
             JOIN listings l ON l.id = r.listing_id AND l.moderation = 'visible'
             JOIN members m ON m.user_id = l.owner_id AND m.suspended_at IS NULL
             LEFT JOIN people p ON p.id = l.owner_id
             JOIN listing_images li ON li.listing_id = l.id AND li.position = 0
             JOIN images i ON i.id = li.image_id AND i.status = 'ready'
            WHERE r.status = 'active' AND r.period @> now() AND p.status IS DISTINCT FROM 'suspended'
              AND lower(r.period) >= $1 AND r.renter_id <> $2
            ORDER BY lower(r.period) DESC, r.id LIMIT $3"#,
        since,
        samples,
        limit
    )
    .fetch_all(db)
    .await
}

/// What `owner` has on the wall now, the newest first.
pub async fn on_the_wall_of(
    db: impl PgExecutor<'_>,
    owner: Uuid,
    limit: i64,
) -> Result<Vec<Lit>, sqlx::Error> {
    sqlx::query_as!(
        Lit,
        r#"SELECT r.x, r.y, l.title, i.id AS image_id
             FROM rentals r
             JOIN listings l ON l.id = r.listing_id AND l.moderation = 'visible'
             JOIN members m ON m.user_id = l.owner_id AND m.suspended_at IS NULL
             LEFT JOIN people p ON p.id = l.owner_id
             JOIN listing_images li ON li.listing_id = l.id AND li.position = 0
             JOIN images i ON i.id = li.image_id AND i.status = 'ready'
            WHERE r.status = 'active' AND r.period @> now() AND p.status IS DISTINCT FROM 'suspended'
              AND r.renter_id = $1
            ORDER BY lower(r.period) DESC, r.id LIMIT $2"#,
        owner,
        limit
    )
    .fetch_all(db)
    .await
}
