//! The publisher: drains the `publish_jobs` outbox into the public bucket
//! (`tiles/docs/published-content.md` §5, ADR-0011).
//!
//! One batch:
//! 1. claim due jobs with `FOR UPDATE SKIP LOCKED` (rows stay locked until the batch commits) and
//!    coalesce duplicates (ten edits in one chunk → one chunk publish);
//! 2. publish in reference order — unpublished listings removed, then listing documents, then chunk
//!    documents (each chunk first writes any listing document it references), then `world.json` last,
//!    whenever anything it lists may have changed;
//! 3. delete the finished jobs; failed ones get `attempts + 1`, `last_error` and an exponential back-off.
//!
//! Idempotent: what is in the bucket is recorded (`chunks.published_version`, `listings.published_rev`),
//! so a job whose version is already published writes nothing, and `world.json` only references
//! versions recorded as published. An immutable key is never written with different content: every
//! content change (including a full rebuild) bumps the version or revision first.
//!
//! Several publishers may run at once: jobs are claimed with `SKIP LOCKED`, and `world.json` is built
//! and written under a transaction-scoped advisory lock, so a slower publisher can never overwrite a
//! newer manifest with an older one.

use std::{collections::BTreeMap, time::Duration};

use futures::{StreamExt, stream};
use sqlx::{PgPool, postgres::PgListener};
use tiles_core::grid::{ChunkCoord, TileRange};
use time::OffsetDateTime;
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    config::{Config, PublisherConfig},
    published::{
        self, ChunkDocument, ChunkTile, ListingDocument, Owner, SCHEMA_VERSION, TilePosition,
        WorldDocument,
    },
    repo::{
        chunks::{self, PublicTile},
        images, listings,
        publish_jobs::{self, Job, JobKind},
        world,
    },
    storage::{self, ObjectStore, StorageError},
    ui::screens::tile::SheetUrls,
};

/// Postgres channel notified on every insert into `publish_jobs`.
pub const CHANNEL: &str = "publish_jobs";

/// Advisory lock id serialising `world.json` builds across publishers (ASCII "baldwrld").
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
    #[error("invalid publish job: {0}")]
    InvalidJob(String),
}

/// What a group of coalesced jobs publishes. The derived order is the publish order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    PurgeImage(Uuid),
    Unpublish(Uuid),
    Listing(Uuid),
    Chunk(ChunkCoord),
    World,
}

impl Target {
    fn parse(job: &Job) -> Result<Self, PublishError> {
        let invalid = || PublishError::InvalidJob(format!("{} {:?}", job.kind, job.key));
        let kind: JobKind = job.kind.parse().map_err(|_| invalid())?;
        Ok(match kind {
            JobKind::World => Self::World,
            JobKind::Chunk => Self::Chunk(ChunkCoord::parse_key(&job.key).map_err(|_| invalid())?),
            JobKind::Listing => Self::Listing(job.key.parse().map_err(|_| invalid())?),
            JobKind::UnpublishListing => Self::Unpublish(job.key.parse().map_err(|_| invalid())?),
            JobKind::PurgeImage => Self::PurgeImage(job.key.parse().map_err(|_| invalid())?),
        })
    }
}

/// Counts from one or more batches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Jobs claimed (before coalescing).
    pub claimed: usize,
    /// Jobs completed and deleted.
    pub completed: usize,
    /// Jobs that failed and will be retried.
    pub failed: usize,
    /// Objects written to (or deleted from) the bucket.
    pub objects: usize,
}

impl std::ops::AddAssign for Report {
    fn add_assign(&mut self, o: Self) {
        self.claimed += o.claimed;
        self.completed += o.completed;
        self.failed += o.failed;
        self.objects += o.objects;
    }
}

pub struct Publisher<S> {
    pool: PgPool,
    store: S,
    config: PublisherConfig,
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
            config: config.publisher,
            chunk_document_max: config.limits.api.chunk_document_bytes,
            sheet_urls: SheetUrls::from(config),
            sheet_policy: crate::ui::policy(config),
        }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Runs batches until no due job is left (or a batch makes no progress). Jobs backing off after a
    /// failure stay queued.
    pub async fn drain(&self) -> Result<Report, PublishError> {
        let mut total = Report::default();
        loop {
            let report = self.run_batch().await?;
            total += report;
            if report.claimed == 0 || report.completed == 0 {
                return Ok(total);
            }
        }
    }

    /// Claims, publishes and settles one batch of jobs.
    pub async fn run_batch(&self) -> Result<Report, PublishError> {
        let mut tx = self.pool.begin().await?;
        let jobs = publish_jobs::claim(&mut tx, i64::from(self.config.batch_size)).await?;
        let mut report = Report {
            claimed: jobs.len(),
            ..Report::default()
        };
        if jobs.is_empty() {
            tx.commit().await?;
            return Ok(report);
        }

        let mut groups: BTreeMap<Target, Vec<i64>> = BTreeMap::new();
        let mut errors: Vec<(Vec<i64>, String)> = Vec::new();
        for job in &jobs {
            match Target::parse(job) {
                Ok(target) => groups.entry(target).or_default().push(job.id),
                Err(err) => errors.push((vec![job.id], err.to_string())),
            }
        }

        let mut results: BTreeMap<Target, Result<usize, String>> = BTreeMap::new();
        let targets: Vec<Target> = groups.keys().copied().collect();
        // Stages in reference order; within a stage, targets run concurrently.
        let mut stages: [Vec<Target>; 3] = Default::default();
        for &t in &targets {
            match t {
                Target::PurgeImage(_) | Target::Unpublish(_) => stages[0].push(t),
                Target::Listing(_) => stages[1].push(t),
                Target::Chunk(_) => stages[2].push(t),
                Target::World => {}
            }
        }
        for picked in stages {
            let done: Vec<(Target, Result<usize, PublishError>)> = stream::iter(picked)
                .map(|t| async move { (t, self.publish(t).await) })
                .buffer_unordered(self.concurrency())
                .collect()
                .await;
            for (t, r) in done {
                results.insert(t, r.map_err(|e| e.to_string()));
            }
        }

        // world.json last, whenever a chunk or the world changed (it lists chunk versions).
        let world_needed = targets
            .iter()
            .any(|t| matches!(t, Target::World | Target::Chunk(_) | Target::Unpublish(_)));
        if world_needed {
            match self.publish_world().await {
                Ok(n) => {
                    results.insert(Target::World, Ok(n));
                }
                Err(err) => {
                    // Keep the chunk jobs too: on retry they are no-ops and world.json is retried.
                    let msg = format!("world.json: {err}");
                    for (t, r) in results.iter_mut() {
                        if matches!(t, Target::Chunk(_) | Target::Unpublish(_)) && r.is_ok() {
                            *r = Err(msg.clone());
                        }
                    }
                    results.insert(Target::World, Err(msg));
                }
            }
        }

        let mut completed = Vec::new();
        for (target, result) in results {
            let ids = groups.remove(&target).unwrap_or_default();
            match result {
                Ok(objects) => {
                    report.objects += objects;
                    completed.extend(ids);
                }
                Err(msg) if !ids.is_empty() => errors.push((ids, msg)),
                // An implicit world publish with no job of its own: nothing to retry by itself.
                Err(msg) => tracing::warn!(error = %msg, "publishing world.json failed"),
            }
        }
        report.completed = completed.len();
        publish_jobs::complete(&mut tx, &completed).await?;
        for (ids, msg) in &errors {
            report.failed += ids.len();
            tracing::warn!(jobs = ?ids, error = %msg, "publish jobs failed; will retry");
            publish_jobs::fail(
                &mut tx,
                ids,
                msg,
                self.config.retry_base_secs,
                self.config.retry_max_secs,
            )
            .await?;
        }
        tx.commit().await?;
        tracing::trace!(?report, "publish batch done");
        Ok(report)
    }

    fn concurrency(&self) -> usize {
        usize::try_from(self.config.concurrency).unwrap_or(1).max(1)
    }

    async fn publish(&self, target: Target) -> Result<usize, PublishError> {
        match target {
            Target::PurgeImage(id) => self.purge_image(id).await,
            Target::Unpublish(id) => self.unpublish_listing(id).await,
            Target::Listing(id) => self.publish_listing(id).await,
            Target::Chunk(coord) => self.publish_chunk(coord, Check::Record).await,
            Target::World => self.publish_world().await,
        }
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
        let tiles = chunks::tiles_in(&mut *snapshot, range_i32(coord.tiles())).await?;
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
        let count = i32::try_from(tiles.len()).unwrap_or(i32::MAX);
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
            .buffer_unordered(self.concurrency())
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_, _>>()?;
        let objects = written.iter().sum::<usize>() + self.publish_world().await?;
        Ok(Report {
            objects,
            ..Report::default()
        })
    }

    /// Runs until `shutdown` turns `true`: drains on every `NOTIFY publish_jobs`, when the next
    /// back-off expires, and at least every `poll_interval_secs`.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let mut listener = match PgListener::connect_with(&self.pool).await {
            Ok(mut l) => match l.listen(CHANNEL).await {
                Ok(()) => Some(l),
                Err(err) => {
                    tracing::warn!(%err, "publisher cannot LISTEN; polling only");
                    None
                }
            },
            Err(err) => {
                tracing::warn!(%err, "publisher cannot LISTEN; polling only");
                None
            }
        };
        tracing::info!("publisher started");
        loop {
            let claimed = match self.drain().await {
                Ok(r) => {
                    if r.claimed > 0 {
                        tracing::info!(
                            claimed = r.claimed,
                            completed = r.completed,
                            failed = r.failed,
                            objects = r.objects,
                            "published"
                        );
                    }
                    r.claimed
                }
                Err(err) => {
                    tracing::error!(%err, "publisher batch failed");
                    0
                }
            };
            let wait = self.next_wait(claimed).await;
            tokio::select! {
                _ = shutdown.changed() => break,
                () = tokio::time::sleep(wait) => {}
                notified = recv(&mut listener) => {
                    if let Err(err) = notified {
                        tracing::warn!(%err, "publisher LISTEN connection lost; polling only");
                        listener = None;
                    }
                }
            }
            if *shutdown.borrow() {
                break;
            }
        }
        tracing::info!("publisher stopped");
    }

    /// How long to sleep after a drain that claimed `claimed` jobs: until the next job is due, at most
    /// `poll_interval_secs`. After a drain that claimed nothing, at least `idle_min_wait_ms`: due jobs
    /// may be held by another publisher (or the database may be failing), and retrying at once would
    /// spin.
    pub async fn next_wait(&self, claimed: usize) -> Duration {
        let poll = Duration::from_secs(self.config.poll_interval_secs);
        let until_due = match publish_jobs::next_due(&self.pool).await {
            Ok(Some(due)) => {
                Duration::try_from(due - OffsetDateTime::now_utc()).unwrap_or(Duration::ZERO)
            }
            Ok(None) => poll,
            Err(err) => {
                tracing::warn!(%err, "cannot read the next publish job; polling");
                poll
            }
        };
        wait_after_drain(
            until_due,
            poll,
            Duration::from_millis(self.config.idle_min_wait_ms),
            claimed,
        )
    }
}

/// See [`Publisher::next_wait`].
fn wait_after_drain(
    until_due: Duration,
    poll: Duration,
    idle_min: Duration,
    claimed: usize,
) -> Duration {
    let wait = until_due.min(poll);
    if claimed == 0 {
        wait.max(idle_min)
    } else {
        wait
    }
}

async fn recv(listener: &mut Option<PgListener>) -> Result<(), sqlx::Error> {
    match listener {
        Some(l) => l.recv().await.map(|_| ()),
        None => std::future::pending().await,
    }
}

/// Queues a rebuild of every bucket object (`baldosa tiles admin publish --all`). In one transaction it bumps
/// every chunk version and every listing revision, so each rebuilt document gets a key that has never
/// been used (immutable keys never change content, even if the code that renders them did), then
/// queues every chunk that ever held content and the world. Chunks write the listing documents they
/// reference; `world.json` keeps referencing the previous versions until the new ones are written.
///
/// New numbers are also above every chunk version and listing revision found in `store`, so a
/// database restored from an older dump never reuses a key written after that dump.
pub async fn enqueue_full_rebuild<S: ObjectStore>(
    pool: &PgPool,
    store: &S,
) -> Result<usize, PublishError> {
    let chunk_floor = store
        .list("c/")
        .await?
        .iter()
        .filter_map(|k| published::chunk_version_of_key(k))
        .max()
        .unwrap_or(0);
    let rev_floor = store
        .list("l/")
        .await?
        .iter()
        .filter_map(|k| published::listing_rev_of_key(k))
        .max()
        .unwrap_or(0);
    let mut tx = pool.begin().await?;
    listings::bump_all_revs(&mut *tx, rev_floor.saturating_add(1)).await?;
    let keys: Vec<String> = chunks::bump_all(&mut *tx, chunk_floor.saturating_add(1))
        .await?
        .iter()
        .map(ChunkCoord::key)
        .collect();
    publish_jobs::enqueue_many(&mut *tx, JobKind::Chunk, &keys).await?;
    publish_jobs::enqueue(&mut *tx, JobKind::World, "").await?;
    tx.commit().await?;
    Ok(keys.len() + 1)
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
    fn targets_sort_in_publish_order() {
        let id = Uuid::nil();
        let mut t = vec![
            Target::World,
            Target::Chunk(ChunkCoord { cx: 0, cy: 0 }),
            Target::Listing(id),
            Target::Unpublish(id),
        ];
        t.sort();
        assert!(matches!(
            t.as_slice(),
            [
                Target::Unpublish(_),
                Target::Listing(_),
                Target::Chunk(_),
                Target::World
            ]
        ));
    }

    #[test]
    fn idle_drains_wait_at_least_the_floor() {
        let ms = Duration::from_millis;
        let (poll, floor) = (Duration::from_secs(30), ms(1000));
        // Due jobs held by another publisher: next_due is in the past.
        assert_eq!(wait_after_drain(Duration::ZERO, poll, floor, 0), floor);
        // Progress was made: drain again at once.
        assert_eq!(
            wait_after_drain(Duration::ZERO, poll, floor, 5),
            Duration::ZERO
        );
        // A back-off expiring soon, but after the floor.
        assert_eq!(wait_after_drain(ms(2500), poll, floor, 0), ms(2500));
        // Never longer than the poll interval.
        assert_eq!(
            wait_after_drain(Duration::from_secs(600), poll, floor, 0),
            poll
        );
    }

    #[test]
    fn chunk_range_matches_core() {
        assert_eq!(
            range_i32(ChunkCoord { cx: -1, cy: 0 }.tiles()),
            (-32, 0, -1, 31)
        );
    }
}
