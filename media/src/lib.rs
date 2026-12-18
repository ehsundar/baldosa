//! Pictures for every app (ADR-0029, `media/docs/media-pipeline.md`, `cms/docs/content-templates.md` §7).
//!
//! - [`image`]: the rules (accepted formats and magic bytes, upload checks, square crops, variant
//!   sizes, the accent colour). Pure.
//! - [`process`]: an original → variants, accent and a lossless square master; [`process::render`]:
//!   a master → another app's own sizes. CPU-bound, synchronous.
//! - [`storage`]: S3-compatible buckets (MinIO locally, R2 in production), an in-memory store for
//!   tests, and [`storage::Prefixed`] to keep one app's objects under a key prefix of a shared bucket.
//!
//! There is no SQL here: the app that accepts uploads keeps their tables (the CMS), and runs the
//! processing as bus handlers.

pub mod image;
pub mod process;
pub mod storage;

use serde::Deserialize;

/// `[storage]`: S3-compatible object storage.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    pub endpoint: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub public_bucket: String,
    pub private_bucket: String,
    pub force_path_style: bool,
    /// Upper bound on one storage operation, retries included.
    pub request_timeout_secs: u64,
}

impl StorageConfig {
    /// Local MinIO from `tiles/infra/docker-compose.dev.yml` (tests).
    pub fn local() -> Self {
        Self {
            endpoint: "http://localhost:9000".into(),
            region: "auto".into(),
            access_key_id: "baldosa-dev".into(),
            secret_access_key: "baldosa-dev-secret".into(),
            public_bucket: "baldosa-public".into(),
            private_bucket: "baldosa-private".into(),
            force_path_style: true,
            request_timeout_secs: 30,
        }
    }
}

impl std::fmt::Debug for StorageConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageConfig")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field("public_bucket", &self.public_bucket)
            .field("private_bucket", &self.private_bucket)
            .field("force_path_style", &self.force_path_style)
            .field("request_timeout_secs", &self.request_timeout_secs)
            .finish()
    }
}

/// What processing needs from an app's `[limits.images]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageLimits {
    pub accepted_content_types: Vec<String>,
    pub max_original_side_px: u32,
    pub max_original_megapixels: u32,
    pub min_crop_px: u32,
    pub variant_sizes_px: Vec<u32>,
}

impl ImageLimits {
    /// The platform's defaults (tests).
    pub fn example() -> Self {
        Self {
            accepted_content_types: vec![
                "image/jpeg".into(),
                "image/png".into(),
                "image/webp".into(),
            ],
            max_original_side_px: 12_000,
            max_original_megapixels: 60,
            min_crop_px: 256,
            variant_sizes_px: vec![64, 256, 1024],
        }
    }
}
