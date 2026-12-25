//! The `[cms]` section of the one configuration tree (kit/docs/app-template.md §4): the compiled-in
//! `config/default.toml` under whatever the `baldosa` binary layers over it.

use std::collections::BTreeMap;

use figment::{
    Figment,
    providers::{Format, Toml},
};
use serde::Deserialize;

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(transparent)]
    Load(#[from] Box<figment::Error>),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Development,
    Production,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub environment: Environment,
    pub public_origin: String,
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    /// Object storage for pictures (`media` crate): the CMS's objects live under `key_prefix`.
    pub storage: StorageConfig,
    pub public: PublicConfig,
    pub media: MediaConfig,
    /// The bus (ADR-0027): uploads, processing and events to apps.
    pub bus: bus::Config,
    /// The loopback listener apps call (`/internal/…`, signed with their `apps.<id>.secret`).
    pub internal: InternalConfig,
    /// Apps that mount content: their internal-API secret and which templates are theirs.
    pub apps: BTreeMap<String, AppConfig>,
    /// Identity's internal API: finding people to share restricted pages with.
    pub identity: IdentityConfig,
    pub limits: Limits,
}

/// `[identity]`: the CMS's client of identity's internal API (`POST /internal/users`, ADR-0031).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityConfig {
    /// Identity's internal listener (loopback).
    pub internal_url: String,
    /// Bearer secret: identity's `apps.cms.service_secret`. Empty (or a development value in production):
    /// sharing pages is off; reading them is not affected.
    pub service_secret: String,
}

impl std::fmt::Debug for IdentityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityConfig")
            .field("internal_url", &self.internal_url)
            .field("service_secret", &"<redacted>")
            .finish()
    }
}

/// `[storage]`: the `media` crate's S3 settings plus the key prefix of the CMS's objects (the buckets
/// are shared with Baldosa in production).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    #[serde(flatten)]
    pub s3: media::StorageConfig,
    /// `cms/`: every key the CMS writes starts with this.
    pub key_prefix: String,
}

impl std::fmt::Debug for StorageConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageConfig")
            .field("s3", &self.s3)
            .field("key_prefix", &self.key_prefix)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicConfig {
    /// Base URL of the public bucket; picture URLs are `{cdn_base_url}/{key_prefix}i/{id}/{size}.webp`.
    pub cdn_base_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaConfig {
    /// WebP lossy quality of the variants; the smallest uses `webp_quality_small`.
    pub webp_quality: u8,
    pub webp_quality_small: u8,
    /// Side of the lossless square master kept privately (apps render their own sizes from it).
    pub master_side_px: u32,
    /// How often the cleanup schedule runs.
    pub cleanup_interval_secs: u64,
    pub failed_retention_days: i64,
    pub unreferenced_retention_days: i64,
    pub abandoned_upload_retention_days: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalConfig {
    /// Loopback only; never routed by Caddy. Empty: no internal listener.
    pub bind: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    /// Shared HMAC key: requests from the app to the internal API (`Cms-Signature`). Empty: the app
    /// is not connected; so is a development value in production. Document events need none: they are
    /// on the one bus (`cms.document.*`).
    pub secret: String,
    /// Template ids this app owns (its internal API and `cms resend --app`).
    pub templates: Vec<String>,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("secret", &"<redacted>")
            .field("templates", &self.templates)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub acquire_timeout_secs: u64,
    pub migrate_on_start: bool,
}

impl std::fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("url", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub content: ContentLimits,
    pub api: ApiLimits,
    pub documents: DocumentLimits,
    pub images: ImageLimits,
    pub bus: bus::Limits,
}

/// Templates and documents (cms/docs/content-templates.md §11).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentLimits {
    pub fields_per_template: u32,
    /// Characters of a `text`, `long_text`, `url` or `email` field (a template may set less).
    pub field_text_chars: u32,
    /// Characters of a `markdown` field.
    pub field_markdown_chars: u32,
    /// Images in one `images` field.
    pub field_items: u32,
    /// Documents one person may own per template (a template may set less).
    pub documents_per_owner: u32,
    /// Bytes of a document's JSON.
    pub document_bytes: usize,
    /// Characters of a `plain(...)` projection.
    pub projection_text_chars: usize,
    /// Documents per page in "Your …" and pickers.
    pub list_page_size: i64,
    /// Revisions kept per document (older ones are deleted on save).
    pub revisions_kept: i64,
    /// A signed internal request older or newer than this is refused.
    pub signature_tolerance_secs: u64,
}

/// `[limits.images]` (media/docs/media-pipeline.md, tiles/docs/limits.md).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageLimits {
    pub accepted_content_types: Vec<String>,
    pub max_original_bytes: u64,
    pub max_original_side_px: u32,
    pub max_original_megapixels: u32,
    pub min_crop_px: u32,
    pub variant_sizes_px: Vec<u32>,
    /// Widths of a picture that keeps its own shape (pages, documents' text).
    pub original_widths_px: Vec<u32>,
    pub pending_slots_per_user: i64,
    pub upload_slot_lifetime_secs: i64,
    pub uploads_per_user_day: i64,
    pub processing_per_user: i64,
    pub originals_bytes_per_user: i64,
    pub processing_timeout_secs: u64,
}

impl ImageLimits {
    pub fn media(&self) -> media::ImageLimits {
        media::ImageLimits {
            accepted_content_types: self.accepted_content_types.clone(),
            max_original_side_px: self.max_original_side_px,
            max_original_megapixels: self.max_original_megapixels,
            min_crop_px: self.min_crop_px,
            variant_sizes_px: self.variant_sizes_px.clone(),
        }
    }
}

/// Lengths in characters (Unicode code points) unless named in bytes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentLimits {
    pub blocks_per_page: usize,
    pub markdown_chars: usize,
    /// Characters of a whole page as the editor writes it.
    pub page_chars: usize,
    /// How long people pause before the page editor saves, in milliseconds.
    pub autosave_delay_ms: u32,
    /// Autosaves of one person within this time are one entry in the recent changes.
    pub edit_session_secs: i64,
    pub bui_block_bytes: usize,
    pub title_chars: usize,
    pub summary_chars: usize,
    pub path_chars: usize,
    pub path_segments: usize,
    pub blog_page_size: i64,
    pub admin_page_size: i64,
    pub audit_entries: i64,
    pub revisions_listed: i64,
    pub excerpt_chars: usize,
    /// People one page may be shared with.
    pub shares_per_page: i64,
    /// Characters of an email typed to share a page.
    pub email_chars: usize,
    /// Characters of a page's print file name (at most BUI's `MAX_FILE_NAME_CHARS`).
    pub file_name_chars: usize,
    /// Items in one `tags` block; characters of one item.
    pub tags_per_block: usize,
    pub tag_chars: usize,
    /// Characters of each short field of an `entry` block (role, organisation, place, dates).
    pub entry_field_chars: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    pub bui_screen_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: i64,
    pub idempotency_claim_secs: i64,
    /// How long a call to identity's internal API may take.
    pub identity_timeout_secs: u64,
}

impl Config {
    /// The compiled-in defaults only (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.check()?;
        Ok(config)
    }

    fn check(&self) -> Result<(), ConfigError> {
        if !self.public_origin.starts_with("https://") || self.public_origin.ends_with('/') {
            return Err(ConfigError::Invalid(
                "public_origin is https://<host> without a trailing / (BUI links are https only)"
                    .into(),
            ));
        }
        self.bus
            .validate()
            .and_then(|()| self.limits.bus.validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        if !self.identity.internal_url.starts_with("http://")
            && !self.identity.internal_url.starts_with("https://")
        {
            return Err(ConfigError::Invalid(
                "identity.internal_url must be http(s)".into(),
            ));
        }
        if !self.storage.key_prefix.ends_with('/') || self.storage.key_prefix.starts_with('/') {
            return Err(ConfigError::Invalid(
                "storage.key_prefix is `name/` (no leading /, a trailing /)".into(),
            ));
        }
        let sizes = &self.limits.images.variant_sizes_px;
        if sizes.is_empty() || sizes.windows(2).any(|w| w[0] >= w[1]) {
            return Err(ConfigError::Invalid(
                "limits.images.variant_sizes_px must be ascending".into(),
            ));
        }
        if self.media.master_side_px < sizes.last().copied().unwrap_or(0) {
            return Err(ConfigError::Invalid(
                "media.master_side_px must be at least the largest variant".into(),
            ));
        }
        Ok(())
    }

    /// Whether `app` is connected: it has a secret, and in production not a development one (the
    /// CMS still runs; the app's events and internal calls are off until it gets one).
    fn connected(&self, app: &AppConfig) -> bool {
        !app.secret.is_empty()
            && !(self.environment == Environment::Production && app.secret.starts_with("dev-"))
    }

    /// Whether the identity client may be used: a secret, and in production not a development one.
    pub fn identity_on(&self) -> bool {
        let secret = &self.identity.service_secret;
        !secret.is_empty()
            && !(self.environment == Environment::Production && secret.starts_with("dev-"))
    }

    /// The app connected for `id` ([`Config::connected`]).
    pub fn app(&self, id: &str) -> Option<&AppConfig> {
        self.apps.get(id).filter(|a| self.connected(a))
    }

    /// Apps in `[apps]` that are not connected (logged at start-up).
    pub fn disconnected_apps(&self) -> Vec<&str> {
        self.apps
            .iter()
            .filter(|(_, a)| !self.connected(a))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// The public URL of a picture variant.
    pub fn variant_url(&self, image: uuid::Uuid, size: u32) -> String {
        format!(
            "{}/{}i/{image}/{size}.webp",
            self.public.cdn_base_url.trim_end_matches('/'),
            self.storage.key_prefix
        )
    }

    /// The public origin's host (`baldosa.app`, `localhost:8000`): `https` links to it are trusted.
    pub fn public_host(&self) -> &str {
        self.public_origin
            .split_once("://")
            .map_or("", |(_, rest)| rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.limits.content.blocks_per_page, 100);
        assert_eq!(c.server.bind, "127.0.0.1:8084");
        assert_eq!(c.public_host(), "baldosa.app");
    }
}
