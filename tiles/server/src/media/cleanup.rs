//! The daily media cleanup (`media/docs/media-pipeline.md` §6, a bus schedule) and the removal of superseded published
//! documents (`tiles/docs/published-content.md` §5.2 step 5).
//!
//! Rows are deleted before objects: an image that a listing attached meanwhile is kept (the delete
//! checks references), and an object whose row is gone is at worst left for the orphan sweep, never
//! the other way round (a row pointing at a deleted object). Uploads and masters are the CMS's
//! (ADR-0029); Baldosa only owns the tile sizes it renders into `i/`.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    config::{Config, MediaConfig},
    published::{self, ChunkDocument, WORLD_KEY, WorldDocument},
    repo::{images, listings},
    storage::{ObjectStore, S3Bucket},
};

/// What one run removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Failed images older than `failed_retention_days`.
    pub failed_images: usize,
    /// Images unused for `unreferenced_retention_days`.
    pub unreferenced_images: usize,
    /// Tile-picture objects without a row (`i/`).
    pub orphan_objects: usize,
    /// Superseded chunk and tile documents.
    pub superseded_documents: usize,
}

pub struct Cleanup<S> {
    pool: PgPool,
    public: S,
    media: MediaConfig,
}

fn days(n: u32) -> Duration {
    Duration::days(i64::from(n))
}

impl<S: ObjectStore> Cleanup<S> {
    pub fn new(pool: PgPool, public: S, config: &Config) -> Self {
        Self {
            pool,
            public,
            media: config.media,
        }
    }

    /// One full run as of `now`.
    pub async fn run_once(&self, now: OffsetDateTime) -> anyhow::Result<Report> {
        let mut report = Report::default();

        let failed_cutoff = now - days(self.media.failed_retention_days);
        let failed = images::failed_before(&self.pool, failed_cutoff).await?;
        let deleted = images::delete_failed(&self.pool, &failed, failed_cutoff).await?;
        report.failed_images = self.delete_variants(&deleted).await?;
        let unused_cutoff = now - days(self.media.unreferenced_retention_days);
        let unused = images::unreferenced_before(&self.pool, unused_cutoff).await?;
        let deleted = images::delete_unreferenced(&self.pool, &unused, unused_cutoff).await?;
        report.unreferenced_images = self.delete_variants(&deleted).await?;

        report.orphan_objects = self.sweep_orphans(now).await?;
        report.superseded_documents = self.delete_superseded(now).await?;
        Ok(report)
    }

    /// Variants of image rows already deleted.
    async fn delete_variants(&self, deleted: &[Uuid]) -> anyhow::Result<usize> {
        for id in deleted {
            self.public
                .delete_prefix(&format!("{}/", published::image_prefix(*id)))
                .await?;
        }
        Ok(deleted.len())
    }

    /// Tile pictures no row accounts for, older than `orphan_grace_days` (a younger one may belong to
    /// a render in flight). Uploads and masters belong to the CMS (ADR-0029).
    async fn sweep_orphans(&self, now: OffsetDateTime) -> anyhow::Result<usize> {
        let settled = now - days(self.media.orphan_grace_days);
        let image_ids: HashSet<Uuid> = images::all_ids(&self.pool).await?.into_iter().collect();
        let public: Vec<String> = self
            .public
            .list_modified("i/")
            .await?
            .into_iter()
            .filter(|(key, at)| {
                *at < settled
                    && published::image_of_key(key).is_none_or(|id| !image_ids.contains(&id))
            })
            .map(|(key, _)| key)
            .collect();
        self.public.delete(&public).await?;
        Ok(public.len())
    }

    /// Chunk versions and tile document revisions whose successor was written more than
    /// `superseded_grace_secs` ago, except what the current `world.json` references, each listing's
    /// published revision, and every listing revision a retained chunk version still points at (a
    /// client holding that chunk opens it). Without a readable `world.json` nothing is deleted, and
    /// with an unreadable retained chunk no listing revision is.
    async fn delete_superseded(&self, now: OffsetDateTime) -> anyhow::Result<usize> {
        let grace = Duration::seconds(i64::try_from(self.media.superseded_grace_secs)?);
        let cutoff = now - grace;
        let mut doomed = Vec::new();

        // Without a readable world.json we cannot tell what is referenced: leave everything alone.
        let Some(bytes) = self.public.get(WORLD_KEY).await? else {
            return Ok(0);
        };
        let world: WorldDocument = serde_json::from_slice(&bytes)?;
        let mut by_chunk: BTreeMap<String, Vec<(i64, OffsetDateTime, String)>> = BTreeMap::new();
        for (key, at) in self.public.list_modified("c/").await? {
            let (Some(version), Some((dir, _))) =
                (published::chunk_version_of_key(&key), key.rsplit_once('/'))
            else {
                continue;
            };
            let coord = dir.trim_start_matches("c/").replacen('_', ",", 1);
            by_chunk.entry(coord).or_default().push((version, at, key));
        }
        let mut retained_chunks = Vec::new();
        for (coord, mut versions) in by_chunk {
            versions.sort_by_key(|(v, _, _)| *v);
            let referenced = world.chunks.get(&coord).copied();
            for (i, (version, _, key)) in versions.iter().enumerate() {
                let superseded = versions
                    .get(i + 1)
                    .is_some_and(|(_, successor_at, _)| *successor_at < cutoff);
                if superseded && Some(*version) != referenced {
                    doomed.push(key.clone());
                } else {
                    retained_chunks.push(key.clone());
                }
            }
        }
        // Listing revisions that a chunk version clients may still hold points at.
        let mut referenced_revs: HashSet<(Uuid, i32)> = HashSet::new();
        for key in &retained_chunks {
            let Some(bytes) = self.public.get(key).await? else {
                continue;
            };
            match serde_json::from_slice::<ChunkDocument>(&bytes) {
                Ok(doc) => referenced_revs.extend(doc.tiles.iter().map(|t| (t.listing, t.rev))),
                Err(err) => {
                    tracing::warn!(%key, %err, "unreadable chunk: keeping every listing revision");
                    self.public.delete(&doomed).await?;
                    return Ok(doomed.len());
                }
            }
        }

        let published: HashMap<Uuid, Option<i32>> = listings::published_revs(&self.pool)
            .await?
            .into_iter()
            .collect();
        // listing → rev → (earliest write, keys)
        let mut by_listing: BTreeMap<Uuid, BTreeMap<i32, (OffsetDateTime, Vec<String>)>> =
            BTreeMap::new();
        for (key, at) in self.public.list_modified("l/").await? {
            let Some(rev) = published::listing_rev_of_key(&key) else {
                continue;
            };
            let Some(id) = key
                .strip_prefix("l/")
                .and_then(|k| k.split_once('/'))
                .and_then(|(id, _)| id.parse::<Uuid>().ok())
            else {
                continue;
            };
            let entry = by_listing
                .entry(id)
                .or_default()
                .entry(rev)
                .or_insert((at, Vec::new()));
            entry.0 = entry.0.min(at);
            entry.1.push(key);
        }
        for (id, revs) in by_listing {
            // Deleted listings are the unpublisher's business.
            let Some(published_rev) = published.get(&id).copied() else {
                continue;
            };
            let revs: Vec<(i32, (OffsetDateTime, Vec<String>))> = revs.into_iter().collect();
            for pair in revs.windows(2) {
                let ((rev, (_, keys)), (_, (successor_at, _))) = (&pair[0], &pair[1]);
                if Some(*rev) != published_rev
                    && *successor_at < cutoff
                    && !referenced_revs.contains(&(id, *rev))
                {
                    doomed.extend(keys.iter().cloned());
                }
            }
        }

        self.public.delete(&doomed).await?;
        Ok(doomed.len())
    }
}

/// Runs the cleanup every `media.cleanup_interval_secs` (a bus schedule, when `media.cleanup_enabled`).
pub const TOPIC: &str = "tiles.media.cleanup";

/// `tiles.media.cleanup` → `tiles.media-cleanup`: one full run. A failure is retried by the bus.
pub async fn handle(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let cleanup = ctx
        .state::<Arc<Cleanup<S3Bucket>>>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the media cleanup"))?;
    let report = cleanup
        .run_once(OffsetDateTime::now_utc())
        .await
        .map_err(HandlerError::retry)?;
    Ok(Outcome::done_with(json!({
        "failed_images": report.failed_images,
        "unreferenced_images": report.unreferenced_images,
        "orphan_objects": report.orphan_objects,
        "superseded_documents": report.superseded_documents,
    })))
}
