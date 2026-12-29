//! The publisher: writes the public projection into the public bucket
//! (`tiles/docs/published-content.md` §5, ADR-0011), driven by the bus (ADR-0041).
//!
//! A change queues what to publish **in its own transaction** ([`Queue`], called by `outbox`): one
//! `tiles.publish.*` message per listing, chunk, unpublished listing or withdrawn picture, plus
//! `world.json`. The `tiles.publisher` subscription ([`handle`]) writes each one; the bus retries
//! failures with back-off, dead-letters what keeps failing and shows all of it in the Bus admin section.
//!
//! - **Order.** Messages about one listing share the key `listing:<id>`, about one chunk
//!   `chunk:<cx,cy>`, so each runs in order. A chunk writes the listing documents it references before
//!   itself, and then asks for `world.json`, which is written last and only lists chunk versions recorded
//!   as published.
//! - **Coalescing.** A `world.json` request waits `world_debounce_secs` and supersedes the requests
//!   still waiting (`bus::Message::supersede`), so a burst of chunk writes produces one `world.json`.
//! - **Idempotent.** What is in the bucket is recorded (`chunks.published_version`,
//!   `listings.published_rev`), so a message whose version is already published writes nothing. An
//!   immutable key is never written with different content: every content change bumps the version or
//!   revision first. `world.json` is built and written under a transaction-scoped advisory lock, so a
//!   slower writer can never put back an older manifest.
//!
//! `baldosa tiles admin publish --all` and the seed publish directly ([`Publisher::rebuild_all`]),
//! without the bus.

use std::time::Duration;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Message, Outcome};
use futures::{StreamExt, stream};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use tiles_core::grid::{ChunkCoord, TileRange};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::{Config, PublisherConfig},
    published::{
        self, ChunkDocument, ChunkTile, ListingDocument, Owner, SCHEMA_VERSION, TilePosition,
        WorldDocument,
    },
    repo::{
        chunks::{self, PublicTile},
        images, listings, world,
    },
    storage::{self, ObjectStore, StorageError},
    ui::screens::tile::SheetUrls,
};

/// A listing's documents (`l/{id}/r{rev}…`), when it is on the wall.
pub const LISTING: &str = "tiles.publish.listing";
/// A listing that left the wall: its documents are removed.
pub const UNPUBLISH: &str = "tiles.publish.unpublish";
/// A chunk's current version, after the listing documents it references.
pub const CHUNK: &str = "tiles.publish.chunk";
/// A withdrawn or deleted picture's public variants are removed.
pub const PURGE_IMAGE: &str = "tiles.publish.purge-image";
/// `world.json`, from the chunk versions recorded as published.
pub const WORLD: &str = "tiles.publish.world";
/// Every topic above.
pub const TOPICS: &str = "tiles.publish.*";

/// Advisory lock id serialising `world.json` builds across writers (ASCII "baldwrld").
const WORLD_JSON_LOCK: i64 = 0x6261_6c64_7772_6c64;

/// Whether an object recorded as published is trusted to be in the bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    /// Trust the database record (normal publishing).
    Record,
    /// `HEAD` the key and write it only if it is missing (`admin publish --restore-missing`).
    Bucket,
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    World(#[from] world::WorldError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Bus(#[from] bus::Error),
    #[error("serialising a document: {0}")]
    Json(#[from] serde_json::Error),
    #[error("chunk document {key} is {size} bytes, above limits.api.chunk_document_bytes = {max}")]
    TooLarge {
        key: String,
        size: usize,
        max: usize,
    },
    #[error("tile sheet for listing {listing}: {source}")]
    InvalidSheet {
        listing: Uuid,
        source: bui::InvalidDocument,
    },
    #[error("invalid publish message: {0}")]
    Invalid(String),
}

impl From<PublishError> for HandlerError {
    fn from(e: PublishError) -> Self {
        match e {
            // The same input fails the same way: no point retrying.
            PublishError::TooLarge { .. }
            | PublishError::InvalidSheet { .. }
            | PublishError::Invalid(_)
            | PublishError::Json(_) => Self::fatal(e),
            _ => Self::retry(e),
        }
    }
}

/// One thing to publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    PurgeImage(Uuid),
    Unpublish(Uuid),
    Listing(Uuid),
    Chunk(ChunkCoord),
    World,
}

impl Target {
    /// The topic and payload that ask for it.
    fn wire(self) -> (&'static str, serde_json::Value) {
        match self {
            Self::Listing(id) => (LISTING, json!({ "listing": id })),
            Self::Unpublish(id) => (UNPUBLISH, json!({ "listing": id })),
            Self::Chunk(c) => (CHUNK, json!({ "chunk": c.key() })),
            Self::PurgeImage(id) => (PURGE_IMAGE, json!({ "image": id })),
            Self::World => (WORLD, json!({})),
        }
    }

    /// The ordering key: everything about one listing, chunk or picture runs in order.
    fn key(self) -> String {
        match self {
            Self::Listing(id) | Self::Unpublish(id) => format!("listing:{id}"),
            Self::Chunk(c) => format!("chunk:{}", c.key()),
            Self::PurgeImage(id) => format!("image:{id}"),
            Self::World => "world".to_owned(),
        }
    }

    /// The message that asks for it. A `world.json` request waits `world_debounce` and supersedes
    /// the requests still waiting, so a burst of chunk writes produces one `world.json`, written after
    /// the last of them.
    fn message(self, world_debounce: Duration) -> Message {
        let (topic, payload) = self.wire();
        let m = Message::new(topic, payload).key(self.key());
        if self == Self::World {
            m.supersede().delay(world_debounce)
        } else {
            m
        }
    }

    /// The target a delivered message asks for.
    fn parse(topic: &str, payload: &serde_json::Value) -> Result<Self, PublishError> {
        let invalid = || PublishError::Invalid(format!("{topic} {payload}"));
        let field = |name: &str| {
            payload
                .get(name)
                .and_then(|v| v.as_str())
                .ok_or_else(invalid)
        };
        let id = |name: &str| field(name)?.parse::<Uuid>().map_err(|_| invalid());
        Ok(match topic {
            LISTING => Self::Listing(id("listing")?),
            UNPUBLISH => Self::Unpublish(id("listing")?),
            CHUNK => Self::Chunk(ChunkCoord::parse_key(field("chunk")?).map_err(|_| invalid())?),
            PURGE_IMAGE => Self::PurgeImage(id("image")?),
            WORLD => Self::World,
            _ => return Err(invalid()),
        })
    }
}

/// Queues publishing in the caller's transaction (the `outbox`'s writers).
///
/// Errors are `sqlx::Error`, so every writer's error type takes them as before: a bus error other
/// than the database's (an invalid topic, a payload over `[limits.bus]`) is a bug here, never input,
/// and surfaces as [`sqlx::Error::Protocol`].
#[derive(Debug, Clone)]
pub struct Queue {
    bus: bus::Publisher,
}

impl Queue {
    pub fn new(limits: &bus::Limits) -> Self {
        Self {
            bus: bus::Publisher::new(crate::db::SCHEMA, limits.clone()),
        }
    }

    /// Queues `targets` (not `world.json`: [`Queue::world`]), in `conn`'s transaction.
    async fn targets(
        &self,
        conn: &mut PgConnection,
        targets: impl IntoIterator<Item = Target>,
    ) -> Result<(), sqlx::Error> {
        for t in targets {
            self.bus
                .publish(&mut *conn, t.message(Duration::ZERO))
                .await
                .map_err(db_error)?;
        }
        Ok(())
    }

    pub async fn listings(&self, conn: &mut PgConnection, ids: &[Uuid]) -> Result<(), sqlx::Error> {
        self.targets(conn, ids.iter().copied().map(Target::Listing))
            .await
    }

    pub async fn unpublish(
        &self,
        conn: &mut PgConnection,
        ids: &[Uuid],
    ) -> Result<(), sqlx::Error> {
        self.targets(conn, ids.iter().copied().map(Target::Unpublish))
            .await
    }

    pub async fn chunks(
        &self,
        conn: &mut PgConnection,
        coords: &[ChunkCoord],
    ) -> Result<(), sqlx::Error> {
        self.targets(conn, coords.iter().copied().map(Target::Chunk))
            .await
    }

    pub async fn purge_images(
        &self,
        conn: &mut PgConnection,
        ids: &[Uuid],
    ) -> Result<(), sqlx::Error> {
        self.targets(conn, ids.iter().copied().map(Target::PurgeImage))
            .await
    }

    /// Asks for `world.json`, coalesced over `publisher.world_debounce_secs` (`debounce`).
    pub async fn world(
        &self,
        conn: &mut PgConnection,
        debounce: Duration,
    ) -> Result<(), sqlx::Error> {
        self.bus
            .publish(conn, Target::World.message(debounce))
            .await
            .map(drop)
            .map_err(db_error)
    }

    /// Publishes another of Baldosa's messages in `conn`'s transaction.
    pub async fn publish(&self, conn: &mut PgConnection, msg: Message) -> Result<(), sqlx::Error> {
        self.bus
            .publish(conn, msg)
            .await
            .map(drop)
            .map_err(db_error)
    }
}

/// A bus error as the database error the writers already handle (see [`Queue`]).
fn db_error(e: bus::Error) -> sqlx::Error {
    match e {
        bus::Error::Database(e) => e,
        other => sqlx::Error::Protocol(format!("publishing on the bus: {other}")),
    }
}

/// What the `tiles.publisher` subscription needs (registered with the bus's state).
struct Service<S> {
    publisher: Publisher<S>,
    world_debounce: Duration,
}

/// Declares the `tiles.publisher` subscription on `b`, writing into `store` (the public bucket; tests
/// pass a memory store).
pub fn declare<S: ObjectStore + Send + Sync + 'static>(
    b: bus::Builder,
    pool: PgPool,
    store: S,
    config: &Config,
) -> bus::Builder {
    b.state(std::sync::Arc::new(Service {
        publisher: Publisher::new(pool, store, config),
        world_debounce: Duration::from_secs(config.publisher.world_debounce_secs),
    }))
    .subscribe_with("publisher", TOPICS, retry(&config.publisher), handle::<S>)
}

/// `tiles.publish.*` → `tiles.publisher`: writes what the message asks for. A chunk then asks for
/// `world.json` (coalesced).
async fn handle<S: ObjectStore + Send + Sync + 'static>(
    ctx: &mut Ctx,
    d: &Delivered,
) -> HandlerResult {
    let s = ctx
        .state::<std::sync::Arc<Service<S>>>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the publisher"))?;
    let target = Target::parse(&d.topic, &d.payload)?;
    let objects = s.publisher.publish(target).await?;
    if matches!(target, Target::Chunk(_)) {
        ctx.publish(Target::World.message(s.world_debounce)).await?;
    }
    // 0 objects: already written (or nothing left to delete).
    Ok(Outcome::done_with(json!({ "objects": objects })))
}

/// Retries of the `tiles.publisher` subscription (`[publisher]`).
fn retry(config: &PublisherConfig) -> bus::Retry {
    bus::Retry::exponential(
        Duration::from_secs(config.retry_base_secs),
        Duration::from_secs(config.retry_max_secs),
    )
    .max_attempts(config.max_attempts)
}

/// Counts of a direct run (`admin publish`, the seed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Objects written to (or deleted from) the bucket.
    pub objects: usize,
}

pub struct Publisher<S> {
    pool: PgPool,
    store: S,
    concurrency: usize,
    chunk_document_max: usize,
    /// URLs and validation policy of the pre-built tile sheets.
    sheet_urls: SheetUrls,
    sheet_policy: bui::Policy,
}

impl<S: ObjectStore> Publisher<S> {
    pub fn new(pool: PgPool, store: S, config: &Config) -> Self {
        Self {
            pool,
            store,
            concurrency: usize::try_from(config.publisher.concurrency)
                .unwrap_or(1)
                .max(1),
            chunk_document_max: config.limits.api.chunk_document_bytes,
            sheet_urls: SheetUrls::from(config),
            sheet_policy: crate::ui::policy(config),
        }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Writes what `target` asks for; returns the objects written or deleted.
    pub async fn publish(&self, target: Target) -> Result<usize, PublishError> {
        match target {
            Target::PurgeImage(id) => self.purge_image(id).await,
            Target::Unpublish(id) => self.unpublish_listing(id).await,
            Target::Listing(id) => self.publish_listing(id).await,
            Target::Chunk(coord) => self.publish_chunk(coord, Check::Record).await,
            Target::World => self.publish_world().await,
        }
    }

    /// `baldosa tiles admin publish --all` and the seed: rebuilds every bucket object at once, without
    /// the bus. In one transaction it bumps every chunk version and every listing revision, so each
    /// rebuilt document gets a key that has never been used (immutable keys never change content, even
    /// if the code that renders them did); then it writes every chunk that ever held content (with the
    /// listing documents they reference) and `world.json` last.
    ///
    /// New numbers are also above every chunk version and listing revision found in the bucket, so a
    /// database restored from an older dump never reuses a key written after that dump.
    pub async fn rebuild_all(&self) -> Result<Report, PublishError> {
        let chunk_floor = self
            .store
            .list("c/")
            .await?
            .iter()
            .filter_map(|k| published::chunk_version_of_key(k))
            .max()
            .unwrap_or(0);
        let rev_floor = self
            .store
            .list("l/")
            .await?
            .iter()
            .filter_map(|k| published::listing_rev_of_key(k))
            .max()
            .unwrap_or(0);
        let mut tx = self.pool.begin().await?;
        listings::bump_all_revs(&mut *tx, rev_floor.saturating_add(1)).await?;
        chunks::add_missing(&mut tx).await?;
        let coords = chunks::bump_all(&mut *tx, chunk_floor.saturating_add(1)).await?;
        tx.commit().await?;
        let written: Vec<usize> = stream::iter(coords)
            .map(|c| self.publish_chunk(c, Check::Record))
            .buffer_unordered(self.concurrency)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_, _>>()?;
        Ok(Report {
            objects: written.iter().sum::<usize>() + self.publish_world().await?,
        })
    }

    /// Removes the objects of a hidden or deleted listing (`tiles/docs/published-content.md` §5.4).
    /// CDN purge is added with production moderation (M4); locally there is no cache to purge.
    ///
    /// The job may run after the listing came back (hide → failed unpublish → unhide → retry). Then the
    /// listing is on the wall again and only revisions other than the current and the published one are
    /// deleted; `published_rev` is kept. Otherwise every revision up to the current `rev` is deleted
    /// (a revision written after this job read `rev` belongs to a listing that came back).
    async fn unpublish_listing(&self, id: Uuid) -> Result<usize, PublishError> {
        let state = listings::publish_state(&self.pool, id).await?;
        let keys = self.store.list(&published::listing_prefix(id)).await?;
        let doomed: Vec<String> = keys
            .into_iter()
            .filter(|key| {
                let rev = published::listing_rev_of_key(key);
                match state {
                    // Deleted with its owner: everything goes.
                    None => true,
                    Some(s) if s.on_wall => {
                        rev.is_none_or(|r| r != s.rev && Some(r) != s.published_rev)
                    }
                    Some(s) => rev.is_none_or(|r| r <= s.rev),
                }
            })
            .collect();
        self.store.delete(&doomed).await?;
        if let Some(s) = state
            && !s.on_wall
        {
            listings::unmark_published(&self.pool, id, s.rev).await?;
        }
        Ok(doomed.len())
    }

    /// Deletes the public variants `i/{id}/` of a withdrawn or deleted image
    /// (`tiles/docs/published-content.md` §5.4). The image row stays locked while the objects are deleted,
    /// so a listing that comes back meanwhile waits and then queues the image for regeneration; an
    /// image that came back before this job ran (`live` again) is left alone.
    async fn purge_image(&self, id: Uuid) -> Result<usize, PublishError> {
        let mut tx = self.pool.begin().await?;
        let state = images::lock_variants(&mut tx, id).await?;
        if matches!(state.as_deref(), Some("live" | "purged")) {
            tx.commit().await?;
            return Ok(0);
        }
        let deleted = self
            .store
            .delete_prefix(&format!("{}/", published::image_prefix(id)))
            .await?;
        if state.is_some() {
            images::set_variants(&mut *tx, id, "purged").await?;
        }
        tx.commit().await?;
        Ok(deleted)
    }

    /// Writes `l/{id}/r{rev}.json` if the listing is on the wall and that revision is not published.
    async fn publish_listing(&self, id: Uuid) -> Result<usize, PublishError> {
        match chunks::tile_of_listing(&self.pool, id).await? {
            Some(tile) => self.ensure_listing_document(&tile, Check::Record).await,
            None => Ok(0),
        }
    }

    async fn ensure_listing_document(
        &self,
        tile: &PublicTile,
        check: Check,
    ) -> Result<usize, PublishError> {
        let key = published::listing_key(tile.listing_id, tile.rev);
        let sheet_key = published::listing_sheet_key(tile.listing_id, tile.rev);
        let published = tile.published_rev == Some(tile.rev);
        // Each object is written unless recorded (and, when checking, found) in the bucket, so an
        // immutable key is never rewritten.
        let write_doc = !(published && self.present(&key, check).await?);
        let write_sheet = !(published && self.present(&sheet_key, check).await?);
        if !write_doc && !write_sheet {
            return Ok(0);
        }
        let mut objects = 0;
        if write_doc {
            let doc = listing_document(tile);
            self.store
                .put(
                    &key,
                    serde_json::to_vec(&doc)?,
                    storage::JSON,
                    storage::CACHE_IMMUTABLE,
                )
                .await?;
            objects += 1;
        }
        if write_sheet {
            let sheet = self.tile_sheet(tile)?;
            self.store
                .put(&sheet_key, sheet, storage::JSON, storage::CACHE_IMMUTABLE)
                .await?;
            objects += 1;
        }
        chunks::mark_listing_published(&self.pool, tile.listing_id, Some(tile.rev)).await?;
        Ok(objects)
    }

    /// The pre-built public tile sheet (`tiles/docs/published-content.md` §4), validated and serialised.
    fn tile_sheet(&self, tile: &PublicTile) -> Result<Vec<u8>, PublishError> {
        let sheet = crate::ui::screens::tile::public_sheet(tile, &self.sheet_urls);
        sheet
            .validate(&self.sheet_policy)
            .map_err(|source| PublishError::InvalidSheet {
                listing: tile.listing_id,
                source,
            })?;
        Ok(serde_json::to_vec(&sheet)?)
    }

    /// Whether an object recorded as published is in the bucket.
    async fn present(&self, key: &str, check: Check) -> Result<bool, PublishError> {
        Ok(match check {
            Check::Record => true,
            Check::Bucket => self.store.head(key).await?.is_some(),
        })
    }

    /// Writes `c/{cx}_{cy}/v{version}.json` for the chunk's current version, after the listing
    /// documents it references.
    async fn publish_chunk(&self, coord: ChunkCoord, check: Check) -> Result<usize, PublishError> {
        // Version and tiles from one snapshot, so the document matches the version in its key.
        let mut snapshot = self.pool.begin().await?;
        sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *snapshot)
            .await?;
        let Some(state) = chunks::state(&mut *snapshot, coord).await? else {
            snapshot.commit().await?;
            return Ok(0);
        };
        let recorded = state.published_version == Some(state.version);
        if recorded && check == Check::Record {
            snapshot.commit().await?;
            return Ok(0);
        }
        let range = range_i32(coord.tiles());
        let tiles = chunks::tiles_in(&mut *snapshot, range).await?;
        let taken = chunks::taken_in(&mut *snapshot, range).await?;
        snapshot.commit().await?;

        let mut objects = 0;
        for tile in &tiles {
            objects += self.ensure_listing_document(tile, check).await?;
        }
        let doc = ChunkDocument {
            schema: SCHEMA_VERSION,
            cx: coord.cx,
            cy: coord.cy,
            version: state.version,
            tiles: tiles.iter().map(chunk_tile).collect(),
            taken: taken.iter().map(|&(x, y)| TilePosition { x, y }).collect(),
        };
        let key = published::chunk_key(coord, state.version);
        if recorded && self.present(&key, check).await? {
            return Ok(objects);
        }
        let body = serde_json::to_vec(&doc)?;
        if body.len() > self.chunk_document_max {
            return Err(PublishError::TooLarge {
                key,
                size: body.len(),
                max: self.chunk_document_max,
            });
        }
        self.store
            .put(&key, body, storage::JSON, storage::CACHE_IMMUTABLE)
            .await?;
        let count = i32::try_from(tiles.len() + taken.len()).unwrap_or(i32::MAX);
        chunks::mark_published(&self.pool, coord, state.version, count).await?;
        Ok(objects + 1)
    }

    /// Writes `world.json` from the world row and the chunk versions recorded as published.
    ///
    /// Built and written while holding a transaction-scoped advisory lock, and built only after the
    /// lock is taken: with several publishers, the last writer always saw every version recorded
    /// before it, so `world.json` never goes back to older chunk versions.
    async fn publish_world(&self) -> Result<usize, PublishError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query!(
            "SELECT 1 AS locked FROM pg_advisory_xact_lock($1)",
            WORLD_JSON_LOCK
        )
        .fetch_one(&mut *tx)
        .await?;
        let doc = world_document(&mut tx).await?;
        self.store
            .put(
                published::WORLD_KEY,
                serde_json::to_vec(&doc)?,
                storage::JSON,
                storage::CACHE_MUTABLE,
            )
            .await?;
        tx.commit().await?;
        Ok(1)
    }

    /// `baldosa tiles admin publish --restore-missing`: after a bucket accident, writes the current chunk and
    /// tile-detail documents whose keys are missing (`HEAD` before `PUT`), then `world.json`. Keys that
    /// exist are never rewritten, and no version is bumped. Image variants are not restored (M4).
    pub async fn restore_missing(&self) -> Result<Report, PublishError> {
        let coords = chunks::all(&self.pool).await?;
        let written: Vec<usize> = stream::iter(coords)
            .map(|c| self.publish_chunk(c, Check::Bucket))
            .buffer_unordered(self.concurrency)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_, _>>()?;
        let objects = written.iter().sum::<usize>() + self.publish_world().await?;
        Ok(Report { objects })
    }
}

/// `world.json` from the world row and the chunk versions recorded as published.
async fn world_document(conn: &mut sqlx::PgConnection) -> Result<WorldDocument, PublishError> {
    let world = world::get(&mut *conn)
        .await?
        .ok_or(world::WorldError::Missing)?;
    let chunks = chunks::published_non_empty(&mut *conn).await?;
    let now = OffsetDateTime::now_utc();
    Ok(WorldDocument {
        schema: SCHEMA_VERSION,
        world_version: world.version,
        bounds: world.bounds.into(),
        chunks: chunks.into_iter().map(|(c, v)| (c.key(), v)).collect(),
        bui_baseline: bui::BUI_BASELINE.to_owned(),
        published_at: now.replace_nanosecond(0).unwrap_or(now),
    })
}

fn range_i32(r: TileRange) -> (i32, i32, i32, i32) {
    let c = |v: i64| i32::try_from(v.clamp(i32::MIN.into(), i32::MAX.into())).unwrap_or_default();
    (c(r.x0), c(r.y0), c(r.x1), c(r.y1))
}

fn chunk_tile(t: &PublicTile) -> ChunkTile {
    ChunkTile {
        x: t.x,
        y: t.y,
        accent: t.accent.clone(),
        image: t.tile_image_id,
        title: t.title.clone(),
        listing: t.listing_id,
        rev: t.rev,
    }
}

fn listing_document(t: &PublicTile) -> ListingDocument {
    ListingDocument {
        schema: SCHEMA_VERSION,
        listing: t.listing_id,
        rev: t.rev,
        tile: TilePosition { x: t.x, y: t.y },
        title: t.title.clone(),
        description: t.description.clone(),
        link_url: t.link_url.clone(),
        contact: t.contact.clone(),
        accent: t.accent.clone(),
        images: t.image_ids.clone(),
        owner: Owner {
            display_name: t.owner_display_name.clone(),
            avatar: t.owner_avatar_url.clone(),
        },
        rented_until: t.rented_until,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_round_trips() {
        let id = Uuid::now_v7();
        for t in [
            Target::Listing(id),
            Target::Unpublish(id),
            Target::Chunk(ChunkCoord { cx: -1, cy: 2 }),
            Target::PurgeImage(id),
            Target::World,
        ] {
            let (topic, payload) = t.wire();
            assert_eq!(Target::parse(topic, &payload).unwrap(), t);
        }
        assert!(Target::parse(CHUNK, &json!({ "chunk": "x" })).is_err());
    }

    #[test]
    fn one_listing_shares_a_key() {
        let id = Uuid::now_v7();
        assert_eq!(Target::Listing(id).key(), Target::Unpublish(id).key());
    }

    #[test]
    fn chunk_range_matches_core() {
        assert_eq!(
            range_i32(ChunkCoord { cx: -1, cy: 0 }.tiles()),
            (-32, 0, -1, 31)
        );
    }
}
