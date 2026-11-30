//! The daily media cleanup (`docs/08-media-pipeline.md` §6) and the removal of superseded published
//! documents (`docs/13-published-content.md` §5.2 step 5).
//!
//! Rows are deleted before objects: an image that a listing attached meanwhile is kept (the delete
//! checks references), and an object whose row is gone is at worst left for the orphan sweep, never
//! the other way round (a row pointing at a deleted object).

use std::collections::{BTreeMap, HashMap, HashSet};

use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    config::{Config, MediaConfig},
    published::{self, WORLD_KEY, WorldDocument},
    repo::{images, listings, uploads},
    storage::ObjectStore,
};

/// What one run removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Failed images older than `failed_retention_days`.
    pub failed_images: usize,
    /// Images unused for `unreferenced_retention_days`.
    pub unreferenced_images: usize,
    /// Upload rows (and their originals) no image is made from any more.
    pub originals: usize,
    /// Upload slots that never completed.
    pub abandoned_uploads: usize,
    /// Objects without a row (`i/`, `incoming/`, `originals/`).
    pub orphan_objects: usize,
    /// Superseded chunk and tile documents.
    pub superseded_documents: usize,
}

pub struct Cleanup<P, S> {
    pool: PgPool,
    private: P,
    public: S,
    media: MediaConfig,
}

fn days(n: u32) -> Duration {
    Duration::days(i64::from(n))
}

impl<P: ObjectStore, S: ObjectStore> Cleanup<P, S> {
    pub fn new(pool: PgPool, private: P, public: S, config: &Config) -> Self {
        Self {
            pool,
            private,
            public,
            media: config.media,
        }
    }

    /// One full run as of `now`.
    pub async fn run_once(&self, now: OffsetDateTime) -> anyhow::Result<Report> {
        let mut report = Report::default();

        let failed =
            images::failed_before(&self.pool, now - days(self.media.failed_retention_days)).await?;
        report.failed_images = self.delete_images(&failed).await?;
        let unused = images::unreferenced_before(
            &self.pool,
            now - days(self.media.unreferenced_retention_days),
        )
        .await?;
        report.unreferenced_images = self.delete_images(&unused).await?;

        let unused_uploads = uploads::unused_completed(&self.pool).await?;
        report.originals = self.delete_uploads(&unused_uploads).await?;
        let abandoned = uploads::abandoned(
            &self.pool,
            now - days(self.media.abandoned_upload_retention_days),
        )
        .await?;
        report.abandoned_uploads = self.delete_uploads(&abandoned).await?;

        report.orphan_objects = self.sweep_orphans(now).await?;
        report.superseded_documents = self.delete_superseded(now).await?;
        Ok(report)
    }

    async fn delete_images(&self, ids: &[Uuid]) -> anyhow::Result<usize> {
        let deleted = images::delete_unused(&self.pool, ids).await?;
        for id in &deleted {
            self.public
                .delete_prefix(&format!("{}/", published::image_prefix(*id)))
                .await?;
        }
        Ok(deleted.len())
    }

    async fn delete_uploads(&self, rows: &[(Uuid, String)]) -> anyhow::Result<usize> {
        let ids: Vec<Uuid> = rows.iter().map(|(id, _)| *id).collect();
        let deleted = uploads::delete(&self.pool, &ids).await?;
        let keys: Vec<String> = deleted
            .iter()
            .flat_map(|id| [uploads::incoming_key(*id), uploads::original_key(*id)])
            .collect();
        self.private.delete(&keys).await?;
        Ok(deleted.len())
    }

    /// Objects no row accounts for, older than a day (a younger one may belong to a write in flight):
    /// variants of deleted images, and private objects that are not their upload's current key.
    async fn sweep_orphans(&self, now: OffsetDateTime) -> anyhow::Result<usize> {
        let settled = now - days(self.media.abandoned_upload_retention_days);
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

        let current: HashSet<String> = uploads::all_keys(&self.pool).await?.into_iter().collect();
        let mut private = Vec::new();
        for prefix in ["incoming/", "originals/"] {
            private.extend(
                self.private
                    .list_modified(prefix)
                    .await?
                    .into_iter()
                    .filter(|(key, at)| *at < settled && !current.contains(key))
                    .map(|(key, _)| key),
            );
        }
        self.private.delete(&private).await?;
        Ok(public.len() + private.len())
    }

    /// Chunk versions and tile document revisions whose successor was written more than
    /// `superseded_grace_secs` ago, except what the current `world.json` references and each
    /// listing's published revision.
    async fn delete_superseded(&self, now: OffsetDateTime) -> anyhow::Result<usize> {
        let grace = Duration::seconds(i64::try_from(self.media.superseded_grace_secs)?);
        let cutoff = now - grace;
        let mut doomed = Vec::new();

        // Without a readable world.json we cannot tell what is referenced: leave chunks alone.
        if let Some(bytes) = self.public.get(WORLD_KEY).await? {
            let world: WorldDocument = serde_json::from_slice(&bytes)?;
            let mut by_chunk: BTreeMap<String, Vec<(i64, OffsetDateTime, String)>> =
                BTreeMap::new();
            for (key, at) in self.public.list_modified("c/").await? {
                let (Some(version), Some((dir, _))) =
                    (published::chunk_version_of_key(&key), key.rsplit_once('/'))
                else {
                    continue;
                };
                let coord = dir.trim_start_matches("c/").replacen('_', ",", 1);
                by_chunk.entry(coord).or_default().push((version, at, key));
            }
            for (coord, mut versions) in by_chunk {
                versions.sort_by_key(|(v, _, _)| *v);
                let referenced = world.chunks.get(&coord).copied();
                for pair in versions.windows(2) {
                    let ((version, _, key), (_, successor_at, _)) = (&pair[0], &pair[1]);
                    if Some(*version) != referenced && *successor_at < cutoff {
                        doomed.push(key.clone());
                    }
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
                if Some(*rev) != published_rev && *successor_at < cutoff {
                    doomed.extend(keys.iter().cloned());
                }
            }
        }

        self.public.delete(&doomed).await?;
        Ok(doomed.len())
    }

    /// Runs every `cleanup_interval_secs` until `shutdown` turns `true` (first run one interval after
    /// start-up, so restarts do not hammer the buckets).
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let every = std::time::Duration::from_secs(self.media.cleanup_interval_secs);
        loop {
            tokio::select! {
                _ = shutdown.changed() => return,
                () = tokio::time::sleep(every) => {}
            }
            match self.run_once(OffsetDateTime::now_utc()).await {
                Ok(report) => tracing::info!(?report, "media cleanup done"),
                Err(err) => tracing::warn!(error = %err, "media cleanup failed"),
            }
        }
    }
}
