//! The writers' side of publishing (`tiles/docs/published-content.md` §5.1): for every kind of change
//! to public content, what to bump and which `tiles.publish.*` messages to queue on the bus
//! ([`Queue`], ADR-0041).
//!
//! Call these **after** writing the change, **in the same transaction**, so the bumps, the messages and
//! the change commit together. Each helper returns the versions it queued, which action handlers hand
//! back for read-your-own-writes (§5.3).
//!
//! Two building blocks cover every rule:
//! - [`republish_listings`]: new `rev` (a never-used key), `listing` messages, and a bump + `chunk` message for
//!   every chunk the listings are placed in (chunk entries carry the `rev`). Listings that end up off
//!   the wall but still have published objects are also unpublished.
//! - [`withdraw_listings`]: `unpublish` messages and a bump + `chunk` message for every chunk the
//!   listings are placed in; pictures no listing on the wall shows any more are withdrawn
//!   (`purge-image`). Use it for moderation and deletion only: a rental that ends republishes.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;
use tiles_core::grid::{ChunkCoord, chunk_of};
use uuid::Uuid;

use crate::{
    ads,
    publisher::Queue,
    repo::{chunks, images, listings},
};

/// Versions queued by a change, keyed like `ActionResult.published` (§5.3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Queued {
    /// New chunk versions.
    pub chunks: BTreeMap<ChunkCoord, i64>,
    /// New listing revisions (only for listings that are republished).
    pub listings: BTreeMap<Uuid, i32>,
    /// Listings queued for `unpublish_listing`.
    pub unpublished: BTreeSet<Uuid>,
}

impl Queued {
    /// `{"chunk:0,-1": 43, "listing:<uuid>": 6}`: the `published` map of an `ActionResult`.
    pub fn published_map(&self) -> BTreeMap<String, i64> {
        let chunks = self
            .chunks
            .iter()
            .map(|(c, v)| (format!("chunk:{}", c.key()), *v));
        let listings = self
            .listings
            .iter()
            .map(|(id, rev)| (format!("listing:{id}"), i64::from(*rev)));
        chunks.chain(listings).collect()
    }

    /// Adds what a later change queued (the newest version of each chunk and listing wins).
    pub fn merge(&mut self, later: Self) {
        for (c, v) in later.chunks {
            let e = self.chunks.entry(c).or_insert(v);
            *e = (*e).max(v);
        }
        for (l, rev) in later.listings {
            let e = self.listings.entry(l).or_insert(rev);
            *e = (*e).max(rev);
        }
        self.unpublished.extend(later.unpublished);
    }
}

/// Listing created or edited (title, description, link, contact, images, accent override).
pub async fn listing_edited(
    q: &Queue,
    conn: &mut PgConnection,
    listing: Uuid,
) -> Result<Queued, sqlx::Error> {
    republish_listings(q, conn, &[listing]).await
}

/// The owner changed the listing's accent colour override. Same as any edit: the colour is in both the
/// chunk entry and the tile detail.
pub async fn accent_changed(
    q: &Queue,
    conn: &mut PgConnection,
    listing: Uuid,
) -> Result<Queued, sqlx::Error> {
    republish_listings(q, conn, &[listing]).await
}

/// Moderation hid the listing: its chunk drops the tile and its objects are removed.
pub async fn listing_hidden(
    q: &Queue,
    conn: &mut PgConnection,
    listing: Uuid,
) -> Result<Queued, sqlx::Error> {
    withdraw_listings(q, conn, &[listing]).await
}

/// Moderation unhid the listing. A new `rev` means the returning listing never reuses a key that a
/// still-pending `unpublish_listing` might delete.
pub async fn listing_unhidden(
    q: &Queue,
    conn: &mut PgConnection,
    listing: Uuid,
) -> Result<Queued, sqlx::Error> {
    republish_listings(q, conn, &[listing]).await
}

/// The owner changed their display name or avatar: both are part of every tile detail they own.
pub async fn owner_profile_changed(
    q: &Queue,
    conn: &mut PgConnection,
    owner: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::of_owner(&mut *conn, owner).await?;
    republish_listings(q, conn, &ids).await
}

/// The user was suspended: all their tiles leave the wall.
pub async fn user_suspended(
    q: &Queue,
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::of_owner(&mut *conn, user).await?;
    withdraw_listings(q, conn, &ids).await
}

/// The user was reinstated: their tiles return with new revisions.
pub async fn user_reinstated(
    q: &Queue,
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::of_owner(&mut *conn, user).await?;
    republish_listings(q, conn, &ids).await
}

/// The user is about to be deleted. Call **before** deleting the row (the cascade removes the listings
/// and placements this needs to find).
pub async fn user_deleting(
    q: &Queue,
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::of_owner(&mut *conn, user).await?;
    let queued = withdraw_listings(q, &mut *conn, &ids).await?;
    // Every picture of the user goes with them (the rows go with the cascade).
    let images = images::of_owner(&mut *conn, user).await?;
    q.purge_images(&mut *conn, &images).await?;
    Ok(queued)
}

/// The image worker finished an image: it may put a tile on the wall (tile image) or add a detail image.
pub async fn image_ready(
    q: &Queue,
    conn: &mut PgConnection,
    image: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::using_image(&mut *conn, image).await?;
    republish_listings(q, conn, &ids).await
}

/// The image worker gave up on an image: a detail image drops out of the tile detail, and a tile image
/// takes the tile off the wall (then its published objects are removed).
pub async fn image_failed(
    q: &Queue,
    conn: &mut PgConnection,
    image: Uuid,
) -> Result<Queued, sqlx::Error> {
    let ids = listings::using_image(&mut *conn, image).await?;
    republish_listings(q, conn, &ids).await
}

/// A rental started, was renewed, changed listing, ended or was cancelled (§5.1, M4): republish the
/// listing it shows (the tile and `rented_until` are part of the tile detail; a listing now off the
/// wall is also unpublished) and bump the chunks of `tiles` (the old and the new tile) whether or not
/// the listing is still placed there. Use this, not a withdraw, when a rental ends: the listing is
/// archived for re-use, not moderated.
pub async fn rental_changed(
    q: &Queue,
    conn: &mut PgConnection,
    listings: &[Uuid],
    tiles: &[(i32, i32)],
) -> Result<Queued, sqlx::Error> {
    let mut queued = republish_listings(q, &mut *conn, listings).await?;
    let extra: Vec<ChunkCoord> = tiles
        .iter()
        .map(|&(x, y)| chunk_of(x, y))
        .filter(|c| !queued.chunks.contains_key(c))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let bumped = chunks::bump(&mut *conn, &extra, 1).await?;
    let coords: Vec<ChunkCoord> = bumped.iter().map(|(c, _)| *c).collect();
    q.chunks(&mut *conn, &coords).await?;
    queued.chunks.extend(bumped);
    Ok(queued)
}

/// New revisions of `ids`, `listing` messages, and bumped chunks with `chunk` messages. Listings that
/// are now off the wall but still published are also unpublished.
pub async fn republish_listings(
    q: &Queue,
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Queued, sqlx::Error> {
    let mut queued = Queued::default();
    if ids.is_empty() {
        return Ok(queued);
    }
    // Pictures withdrawn by moderation come back with the listing (purged ones are rendered again).
    let render = images::restore_for(&mut *conn, ids).await?;
    ads::queue_renders(q, &mut *conn, &render).await?;
    queued.listings = listings::bump_revs(&mut *conn, ids)
        .await?
        .into_iter()
        .collect();
    let republished: Vec<Uuid> = queued.listings.keys().copied().collect();
    q.listings(&mut *conn, &republished).await?;
    let gone = listings::published_but_off_the_wall(&mut *conn, ids).await?;
    q.unpublish(&mut *conn, &gone).await?;
    queued.unpublished = gone.into_iter().collect();
    queued.chunks = bump_chunks_of(q, conn, ids).await?;
    Ok(queued)
}

/// `unpublish` messages for `ids`, and bumped chunks with `chunk` messages.
pub async fn withdraw_listings(
    q: &Queue,
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Queued, sqlx::Error> {
    let mut queued = Queued::default();
    if ids.is_empty() {
        return Ok(queued);
    }
    q.unpublish(&mut *conn, ids).await?;
    queued.unpublished = ids.iter().copied().collect();
    // Hidden content must go at once: pictures no listing on the wall still shows are purged from
    // the bucket (`tiles/docs/published-content.md` §5.4).
    let withdrawn = images::withdraw_unshown(&mut *conn, ids).await?;
    q.purge_images(&mut *conn, &withdrawn).await?;
    queued.chunks = bump_chunks_of(q, conn, ids).await?;
    Ok(queued)
}

/// Bumps the chunks the listings are placed in and queues a `chunk` message for each.
async fn bump_chunks_of(
    q: &Queue,
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<BTreeMap<ChunkCoord, i64>, sqlx::Error> {
    let coords: Vec<ChunkCoord> = listings::tiles_of(&mut *conn, ids)
        .await?
        .into_iter()
        .map(|(x, y)| chunk_of(x, y))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let bumped: BTreeMap<ChunkCoord, i64> = chunks::bump(&mut *conn, &coords, 1)
        .await?
        .into_iter()
        .collect();
    let bumped_coords: Vec<ChunkCoord> = bumped.keys().copied().collect();
    q.chunks(&mut *conn, &bumped_coords).await?;
    Ok(bumped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_map_uses_action_result_keys() {
        let id = Uuid::nil();
        let q = Queued {
            chunks: BTreeMap::from([(ChunkCoord { cx: 0, cy: -1 }, 43)]),
            listings: BTreeMap::from([(id, 6)]),
            unpublished: BTreeSet::new(),
        };
        assert_eq!(
            q.published_map(),
            BTreeMap::from([("chunk:0,-1".to_owned(), 43), (format!("listing:{id}"), 6),])
        );
    }
}
