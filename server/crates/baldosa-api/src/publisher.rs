//! The publisher: drains the `publish_jobs` outbox into the public bucket
//! (`docs/13-published-content.md` §5, ADR-0011).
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
//! versions recorded as published.

use std::{collections::BTreeMap, time::Duration};

use baldosa_core::grid::{ChunkCoord, TileRange};
use futures::{StreamExt, stream};
use sqlx::{PgPool, postgres::PgListener};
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
        publish_jobs::{self, Job, JobKind},
        world,
    },
    storage::{self, ObjectStore, StorageError},
};

/// Postgres channel notified on every insert into `publish_jobs`.
pub const CHANNEL: &str = "publish_jobs";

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
    #[error("invalid publish job: {0}")]
    InvalidJob(String),
}

/// What a group of coalesced jobs publishes. The derived order is the publish order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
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
}

impl<S: ObjectStore> Publisher<S> {
    pub fn new(pool: PgPool, store: S, config: &Config) -> Self {
        Self {
            pool,
            store,
            config: config.publisher,
            chunk_document_max: config.limits.api.chunk_document_bytes,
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
                Target::Unpublish(_) => stages[0].push(t),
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
            Target::Unpublish(id) => self.unpublish_listing(id).await,
            Target::Listing(id) => self.publish_listing(id).await,
            Target::Chunk(coord) => self.publish_chunk(coord).await,
            Target::World => self.publish_world().await,
        }
    }

    /// Removes every object of a hidden or deleted listing (`docs/13-published-content.md` §5.4).
    /// CDN purge is added with production moderation (M4); locally there is no cache to purge.
    async fn unpublish_listing(&self, id: Uuid) -> Result<usize, PublishError> {
        let deleted = self
            .store
            .delete_prefix(&published::listing_prefix(id))
            .await?;
        chunks::mark_listing_published(&self.pool, id, None).await?;
        Ok(deleted)
    }

    /// Writes `l/{id}/r{rev}.json` if the listing is on the wall and that revision is not published.
    async fn publish_listing(&self, id: Uuid) -> Result<usize, PublishError> {
        match chunks::tile_of_listing(&self.pool, id).await? {
            Some(tile) => self.ensure_listing_document(&tile).await,
            None => Ok(0),
        }
    }

    async fn ensure_listing_document(&self, tile: &PublicTile) -> Result<usize, PublishError> {
        if tile.published_rev == Some(tile.rev) {
            return Ok(0);
        }
        let doc = listing_document(tile);
        self.store
            .put(
                &published::listing_key(tile.listing_id, tile.rev),
                serde_json::to_vec(&doc)?,
                storage::JSON,
                storage::CACHE_IMMUTABLE,
            )
            .await?;
        chunks::mark_listing_published(&self.pool, tile.listing_id, Some(tile.rev)).await?;
        Ok(1)
    }

    /// Writes `c/{cx}_{cy}/v{version}.json` for the chunk's current version, after the listing
    /// documents it references.
    async fn publish_chunk(&self, coord: ChunkCoord) -> Result<usize, PublishError> {
        // Version and tiles from one snapshot, so the document matches the version in its key.
        let mut snapshot = self.pool.begin().await?;
        sqlx::query!("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *snapshot)
            .await?;
        let Some(state) = chunks::state(&mut *snapshot, coord).await? else {
            snapshot.commit().await?;
            return Ok(0);
        };
        if state.published_version == Some(state.version) {
            snapshot.commit().await?;
            return Ok(0);
        }
        let tiles = chunks::tiles_in(&mut *snapshot, range_i32(coord.tiles())).await?;
        snapshot.commit().await?;

        let mut objects = 0;
        for tile in &tiles {
            objects += self.ensure_listing_document(tile).await?;
        }
        let doc = ChunkDocument {
            schema: SCHEMA_VERSION,
            cx: coord.cx,
            cy: coord.cy,
            version: state.version,
            tiles: tiles.iter().map(chunk_tile).collect(),
        };
        let key = published::chunk_key(coord, state.version);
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
    async fn publish_world(&self) -> Result<usize, PublishError> {
        let doc = self.world_document().await?;
        self.store
            .put(
                published::WORLD_KEY,
                serde_json::to_vec(&doc)?,
                storage::JSON,
                storage::CACHE_MUTABLE,
            )
            .await?;
        Ok(1)
    }

    async fn world_document(&self) -> Result<WorldDocument, PublishError> {
        let world = world::get(&self.pool)
            .await?
            .ok_or(world::WorldError::Missing)?;
        let chunks = chunks::published_non_empty(&self.pool).await?;
        let now = OffsetDateTime::now_utc();
        Ok(WorldDocument {
            schema: SCHEMA_VERSION,
            world_version: world.version,
            bounds: world.bounds.into(),
            chunks: chunks.into_iter().map(|(c, v)| (c.key(), v)).collect(),
            bui_baseline: baldosa_ui::BUI_VERSION.to_owned(),
            published_at: now.replace_nanosecond(0).unwrap_or(now),
        })
    }

    /// Runs until `shutdown` turns `true`: drains on every `NOTIFY publish_jobs`, when the next
    /// back-off expires, and at least every `poll_interval_secs`.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let poll = Duration::from_secs(self.config.poll_interval_secs);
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
            match self.drain().await {
                Ok(r) if r.claimed > 0 => tracing::info!(
                    claimed = r.claimed,
                    completed = r.completed,
                    failed = r.failed,
                    objects = r.objects,
                    "published"
                ),
                Ok(_) => {}
                Err(err) => tracing::error!(%err, "publisher batch failed"),
            }
            let wait = self.next_wait(poll).await;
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

    /// Until the next back-off expires, at most `poll`.
    async fn next_wait(&self, poll: Duration) -> Duration {
        match publish_jobs::next_due(&self.pool).await {
            Ok(Some(due)) => {
                let until = due - OffsetDateTime::now_utc();
                Duration::try_from(until)
                    .unwrap_or(Duration::ZERO)
                    .min(poll)
            }
            _ => poll,
        }
    }
}

async fn recv(listener: &mut Option<PgListener>) -> Result<(), sqlx::Error> {
    match listener {
        Some(l) => l.recv().await.map(|_| ()),
        None => std::future::pending().await,
    }
}

/// Queues a rebuild of every bucket object (`baldosa admin publish --all`): forgets what was published,
/// then queues every chunk that ever held content and the world. Chunks write the listing documents
/// they reference.
pub async fn enqueue_full_rebuild(pool: &PgPool) -> Result<usize, sqlx::Error> {
    let mut tx = pool.begin().await?;
    chunks::forget_published(&mut tx).await?;
    let keys: Vec<String> = chunks::all(&mut *tx)
        .await?
        .iter()
        .map(ChunkCoord::key)
        .collect();
    publish_jobs::enqueue_many(&mut *tx, JobKind::Chunk, &keys).await?;
    publish_jobs::enqueue(&mut *tx, JobKind::World, "").await?;
    tx.commit().await?;
    Ok(keys.len() + 1)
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
    fn chunk_range_matches_core() {
        assert_eq!(
            range_i32(ChunkCoord { cx: -1, cy: 0 }.tiles()),
            (-32, 0, -1, 31)
        );
    }
}
