//! The image worker (`docs/08-media-pipeline.md` §2.2): claims queued images, processes them off the
//! async runtime, writes the variants to the public bucket, keeps the original privately and marks
//! the image ready (or failed) together with the outbox jobs that publish it.
//!
//! Claims are leases: a claim bumps `attempts` (the retry budget), draws a fresh `claim_id` and moves
//! `run_after` `lease_secs` ahead, so an image whose worker vanished is claimed again later. Finishing
//! re-checks the claim (`claim_id` unchanged) under a row lock, so a slow worker whose lease expired
//! (or whose image was purged and queued again meanwhile) cannot overwrite a newer result. Invalid
//! pictures fail at once; storage problems are retried with back-off up to `max_attempts`.
//!
//! The original is never read unbounded: the presigned `PUT` stays usable until the slot expires, so
//! the bytes may have been replaced after `complete`. The worker `HEAD`s the object and reads at most
//! one byte more than the size `complete` recorded (`uploads.actual_bytes`); any other size fails the
//! image ([`CHANGED`]).

use std::{sync::Arc, time::Duration};

use baldosa_core::media::{Crop, ImageFormat};
use futures::future::join_all;
use sqlx::{PgPool, postgres::PgListener};
use time::OffsetDateTime;
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    config::{Config, ImageLimits, MediaConfig},
    media::process::{self, Processed, Settings},
    outbox, published,
    repo::{
        images::{self, Claimed, Ready},
        uploads,
    },
    storage::{CACHE_IMMUTABLE, ObjectStore, WEBP},
};

/// `LISTEN` channel notified when an image is queued (migration 0011).
pub const CHANNEL: &str = "image_jobs";

pub const ORIGINAL_GONE: &str =
    "The original of this picture is no longer available. Upload it again.";
/// The original's size is not the one checked on `complete` (replaced through the still-valid slot).
pub const CHANGED: &str = "The picture changed after it was uploaded. Upload it again.";
pub const TOO_SLOW: &str = "This picture took too long to process. Try a smaller one.";
pub const GAVE_UP: &str = "We couldn't process this picture. Try uploading it again.";

/// How one image ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Ready,
    Failed(String),
    /// Will be retried after a back-off.
    Retry(String),
    /// Another worker took the image over (lease expired); this result was dropped.
    Lost,
}

#[derive(Clone)]
pub struct Worker<P, S> {
    pool: PgPool,
    private: P,
    public: S,
    media: MediaConfig,
    limits: Arc<ImageLimits>,
}

enum Failure {
    Permanent(String),
    Transient(String),
}

impl<P, S> Worker<P, S>
where
    P: ObjectStore + Clone + 'static,
    S: ObjectStore + Clone + 'static,
{
    pub fn new(pool: PgPool, private: P, public: S, config: &Config) -> Self {
        Self {
            pool,
            private,
            public,
            media: config.media,
            limits: Arc::new(config.limits.images.clone()),
        }
    }

    /// Claims up to `worker_concurrency` due images and processes them concurrently.
    pub async fn run_once(&self) -> Result<Vec<(Uuid, Outcome)>, sqlx::Error> {
        let lease = i64::try_from(self.media.lease_secs).unwrap_or(i64::MAX);
        let claimed =
            images::claim(&self.pool, i64::from(self.limits.worker_concurrency), lease).await?;
        let results = join_all(claimed.into_iter().map(|c| async move {
            let id = c.id;
            let outcome = self.handle(c).await;
            (id, outcome)
        }))
        .await;
        results
            .into_iter()
            .map(|(id, r)| r.map(|o| (id, o)))
            .collect()
    }

    /// Runs until nothing is due (tests, tooling).
    pub async fn drain(&self) -> Result<Vec<(Uuid, Outcome)>, sqlx::Error> {
        let mut all = Vec::new();
        loop {
            let batch = self.run_once().await?;
            if batch.is_empty() {
                return Ok(all);
            }
            all.extend(batch);
        }
    }

    async fn handle(&self, c: Claimed) -> Result<Outcome, sqlx::Error> {
        match self.produce(&c).await {
            Ok((processed, moved)) => self.finish(&c, &processed, moved).await,
            Err(Failure::Permanent(reason)) => self.fail(&c, &reason, None).await,
            Err(Failure::Transient(err)) => {
                let attempts = u32::try_from(c.attempts).unwrap_or(u32::MAX);
                if attempts >= self.media.max_attempts {
                    tracing::warn!(image = %c.id, error = %err, "image failed after retries");
                    self.fail(&c, GAVE_UP, Some(&err)).await
                } else {
                    let delay = backoff(&self.media, attempts);
                    tracing::info!(image = %c.id, error = %err, delay, "image will be retried");
                    images::retry_later(&self.pool, c.id, c.claim_id, &err, delay).await?;
                    Ok(Outcome::Retry(err))
                }
            }
        }
    }

    /// Everything outside the database: read, process, write variants, copy the original.
    /// Returns the processed picture and whether the original was copied to `originals/`.
    async fn produce(&self, c: &Claimed) -> Result<(Processed, bool), Failure> {
        let db = |e: sqlx::Error| Failure::Transient(e.to_string());
        let upload_id = c
            .upload_id
            .ok_or_else(|| Failure::Permanent(ORIGINAL_GONE.to_owned()))?;
        let upload = uploads::get(&self.pool, upload_id)
            .await
            .map_err(db)?
            .ok_or_else(|| Failure::Permanent(ORIGINAL_GONE.to_owned()))?;
        let declared = ImageFormat::from_content_type(&upload.content_type)
            .ok_or_else(|| Failure::Permanent(process::NOT_AN_IMAGE.to_owned()))?;
        let bytes = self.read_original(&upload).await?;

        let limits = Arc::clone(&self.limits);
        let crop: Option<Crop> = c.crop.as_ref().map(|j| j.0.into());
        let (quality, quality_small) = (self.media.webp_quality, self.media.webp_quality_small);
        let job = tokio::task::spawn_blocking(move || {
            let settings = Settings {
                limits: &limits,
                declared,
                quality,
                quality_small,
            };
            process::process(&bytes, crop, &settings)
        });
        let timeout = Duration::from_secs(self.limits.processing_timeout_secs);
        let processed = match tokio::time::timeout(timeout, job).await {
            Err(_) => return Err(Failure::Permanent(TOO_SLOW.to_owned())),
            Ok(Err(join)) => return Err(Failure::Transient(format!("worker task: {join}"))),
            Ok(Ok(Err(rejected))) => return Err(Failure::Permanent(rejected.0)),
            Ok(Ok(Ok(p))) => p,
        };

        for (nominal, body) in &processed.variants {
            self.public
                .put(
                    &published::image_key(c.id, *nominal),
                    body.clone(),
                    WEBP,
                    CACHE_IMMUTABLE,
                )
                .await
                .map_err(|e| Failure::Transient(e.to_string()))?;
        }
        let incoming = uploads::incoming_key(upload_id);
        let moved = upload.object_key == incoming;
        if moved {
            self.private
                .copy(&incoming, &uploads::original_key(upload_id))
                .await
                .map_err(|e| Failure::Transient(e.to_string()))?;
        }
        Ok((processed, moved))
    }

    /// The original's bytes, exactly `actual_bytes` of them and never more than
    /// `limits.images.max_original_bytes`: `HEAD` first, then a ranged `GET` of one byte more than
    /// expected (the object may change between the two).
    async fn read_original(&self, upload: &uploads::Upload) -> Result<Vec<u8>, Failure> {
        let storage = |e: crate::storage::StorageError| Failure::Transient(e.to_string());
        // Possibly moved by another worker meanwhile; the retry reads the new key.
        let missing = || Failure::Transient(format!("original {} not found", upload.object_key));
        let expected = upload
            .actual_bytes
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n <= self.limits.max_original_bytes)
            .ok_or_else(|| Failure::Permanent(ORIGINAL_GONE.to_owned()))?;
        let meta = self
            .private
            .head(&upload.object_key)
            .await
            .map_err(storage)?
            .ok_or_else(missing)?;
        if meta.size != expected {
            tracing::warn!(upload = %upload.id, expected, found = meta.size, "original changed");
            return Err(Failure::Permanent(CHANGED.to_owned()));
        }
        let len = usize::try_from(expected.saturating_add(1))
            .map_err(|_| Failure::Permanent(CHANGED.to_owned()))?;
        let bytes = self
            .private
            .get_prefix(&upload.object_key, len)
            .await
            .map_err(storage)?
            .ok_or_else(missing)?;
        if bytes.len() as u64 != expected {
            tracing::warn!(upload = %upload.id, expected, "original changed while read");
            return Err(Failure::Permanent(CHANGED.to_owned()));
        }
        Ok(bytes)
    }

    async fn finish(
        &self,
        c: &Claimed,
        p: &Processed,
        moved: bool,
    ) -> Result<Outcome, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let Some(variants) = images::lock_claim(&mut tx, c.id, c.claim_id).await? else {
            tx.rollback().await?;
            return Ok(Outcome::Lost);
        };
        let live = variants == "live";
        if !live {
            // Withdrawn by moderation while it was processed: the variants must not stay public.
            let keys: Vec<String> = p
                .variants
                .iter()
                .map(|(n, _)| published::image_key(c.id, *n))
                .collect();
            if let Err(err) = self.public.delete(&keys).await {
                tx.rollback().await?;
                let err = err.to_string();
                images::retry_later(&self.pool, c.id, c.claim_id, &err, 0).await?;
                return Ok(Outcome::Retry(err));
            }
        }
        let ready = Ready {
            accent_color: p.accent_color.clone(),
            width: i32::try_from(p.width).unwrap_or(i32::MAX),
            height: i32::try_from(p.height).unwrap_or(i32::MAX),
            sha256: p.sha256.to_vec(),
            crop: p.crop.into(),
            variants: if live { "live" } else { "purged" },
        };
        images::mark_ready(&mut *tx, c.id, &ready).await?;
        if let (true, Some(upload)) = (moved, c.upload_id) {
            uploads::set_original_key(&mut *tx, upload).await?;
        }
        if live {
            outbox::image_ready(&mut tx, c.id).await?;
        }
        tx.commit().await?;
        if let (true, Some(upload)) = (moved, c.upload_id)
            && let Err(err) = self.private.delete(&[uploads::incoming_key(upload)]).await
        {
            // The cleanup's orphan sweep removes it later.
            tracing::warn!(%upload, %err, "could not delete the incoming original");
        }
        tracing::info!(image = %c.id, accent = %p.accent_color, "image ready");
        Ok(Outcome::Ready)
    }

    async fn fail(
        &self,
        c: &Claimed,
        reason: &str,
        error: Option<&str>,
    ) -> Result<Outcome, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        if images::lock_claim(&mut tx, c.id, c.claim_id)
            .await?
            .is_none()
        {
            tx.rollback().await?;
            return Ok(Outcome::Lost);
        }
        images::mark_failed(&mut *tx, c.id, reason, error).await?;
        outbox::image_failed(&mut tx, c.id).await?;
        tx.commit().await?;
        tracing::info!(image = %c.id, %reason, "image failed");
        Ok(Outcome::Failed(reason.to_owned()))
    }

    /// Runs until `shutdown` turns `true`: on every `NOTIFY image_jobs`, when the next retry is due,
    /// and at least every `poll_interval_secs`.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let mut listener = match PgListener::connect_with(&self.pool).await {
            Ok(mut l) => match l.listen(CHANNEL).await {
                Ok(()) => Some(l),
                Err(err) => {
                    tracing::warn!(%err, "image worker cannot LISTEN; polling only");
                    None
                }
            },
            Err(err) => {
                tracing::warn!(%err, "image worker cannot LISTEN; polling only");
                None
            }
        };
        tracing::info!("image worker started");
        let poll = Duration::from_secs(self.media.poll_interval_secs);
        loop {
            let claimed = match self.run_once().await {
                Ok(done) => done.len(),
                Err(err) => {
                    tracing::error!(%err, "image worker batch failed");
                    0
                }
            };
            let wait = if claimed > 0 {
                Duration::ZERO
            } else {
                match images::next_due(&self.pool).await {
                    Ok(Some(due)) => Duration::try_from(due - OffsetDateTime::now_utc())
                        .unwrap_or(Duration::ZERO)
                        .clamp(Duration::from_millis(100), poll),
                    Ok(None) => poll,
                    Err(err) => {
                        tracing::warn!(%err, "cannot read the image queue; polling");
                        poll
                    }
                }
            };
            if wait.is_zero() {
                if *shutdown.borrow() {
                    break;
                }
                continue;
            }
            tokio::select! {
                _ = shutdown.changed() => break,
                () = tokio::time::sleep(wait) => {}
                notified = recv(&mut listener) => {
                    if let Err(err) = notified {
                        tracing::warn!(%err, "image worker LISTEN connection lost; polling only");
                        listener = None;
                    }
                }
            }
            if *shutdown.borrow() {
                break;
            }
        }
        tracing::info!("image worker stopped");
    }
}

/// `retry_base_secs × 2^(attempts − 1)`, at most `retry_max_secs`.
pub fn backoff(media: &MediaConfig, attempts: u32) -> i64 {
    let exp = attempts.saturating_sub(1).min(32);
    let secs = media
        .retry_base_secs
        .saturating_mul(1u64 << exp)
        .min(media.retry_max_secs);
    i64::try_from(secs).unwrap_or(i64::MAX)
}

async fn recv(listener: &mut Option<PgListener>) -> Result<(), sqlx::Error> {
    match listener {
        Some(l) => l.recv().await.map(|_| ()),
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let media = Config::defaults().unwrap().media;
        assert_eq!(backoff(&media, 1), 2);
        assert_eq!(backoff(&media, 2), 4);
        assert_eq!(backoff(&media, 5), 32);
        assert_eq!(backoff(&media, 40), 300);
    }
}
