//! Layered configuration: compiled-in `server/config/default.toml`, an optional TOML file, then
//! `BALDOSA_*` environment variables (and `DATABASE_URL`). See the header of `default.toml`.
//!
//! Every cap from `docs/14-limits.md` is a typed field of [`Limits`]; code never hard-codes them.

use std::path::Path;

use axum::http::Uri;
use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

/// The defaults, compiled in so the binary always has a complete configuration.
pub const DEFAULT_TOML: &str = include_str!("../../../config/default.toml");

/// Seconds in a day (unit conversion for `*_days` settings).
pub const SECS_PER_DAY: u64 = 86_400;

/// Prefix of configuration environment variables; levels are separated by `__`.
pub const ENV_PREFIX: &str = "BALDOSA_";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file {0} does not exist")]
    MissingFile(String),
    #[error(transparent)]
    Load(#[from] Box<figment::Error>),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Deployment environment. `production` turns on the production guard in [`Config::validate`].
    pub environment: Environment,
    /// Enables the dev-only sign-in endpoint. Never set in production.
    #[serde(deserialize_with = "lenient_bool")]
    pub dev_auth: bool,
    pub server: ServerConfig,
    pub auth: AuthConfig,
    pub log: LogConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub public: PublicConfig,
    pub grid: GridConfig,
    pub world: WorldConfig,
    pub publisher: PublisherConfig,
    pub sweeper: SweeperConfig,
    /// The bus (ADR-0027, `docs/21-bus.md`): workers, beat, lease, retention, retry defaults.
    pub bus: bus::Config,
    pub media: MediaConfig,
    pub pricing: PricingConfig,
    pub coins: CoinsConfig,
    /// The platform store (`docs/20-store.md`): Baldosa's internal listener and the shared secret.
    pub store: StoreConfig,
    /// The CMS (ADR-0029): ads are CMS documents; Baldosa keeps their projection and renders tile
    /// pictures from the CMS's masters.
    pub cms: CmsConfig,
    /// Messaging (ADR-0030): messages to people through `deliver.messaging`.
    pub messaging: MessagingConfig,
    pub limits: Limits,
}

/// `[messaging]`: the link to messaging (docs/23-messaging.md §7.1).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagingConfig {
    /// HMAC key shared with messaging (`BALDOSA_MESSAGING__SECRET`, messaging's
    /// `MESSAGING_APPS__BALDOSA__SECRET`). Empty switches the link off; a development value in
    /// production does too.
    pub secret: String,
    /// Messaging's internal listener.
    pub internal_url: String,
    pub timeout_secs: u64,
    /// Where links in messages point (`https://ehsandar.dev/baldosa`); `/@x,y` is appended.
    pub links_base_url: String,
}

impl MessagingConfig {
    pub fn enabled(&self, production: bool) -> bool {
        !self.secret.is_empty() && !(production && self.secret.starts_with("dev-"))
    }

    /// The tile at `(x, y)` on the public wall.
    pub fn tile_url(&self, x: i32, y: i32) -> String {
        format!("{}/@{x},{y}", self.links_base_url.trim_end_matches('/'))
    }

    /// The client `deliver.messaging` posts with.
    pub fn client(&self) -> Result<messaging_client::Client, messaging_client::ClientError> {
        messaging_client::Client::new(messaging_client::Settings {
            app: "baldosa".into(),
            secret: self.secret.clone(),
            internal_url: self.internal_url.clone(),
            timeout_secs: self.timeout_secs,
        })
    }
}

impl std::fmt::Debug for MessagingConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagingConfig")
            .field("secret", &"<redacted>")
            .field("internal_url", &self.internal_url)
            .field("timeout_secs", &self.timeout_secs)
            .field("links_base_url", &self.links_base_url)
            .finish()
    }
}

/// `[cms]`: the link to the CMS (docs/22-content-templates.md §9).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmsConfig {
    /// HMAC key shared with the CMS (`BALDOSA_CMS__SECRET`, the CMS's `CMS_APPS__BALDOSA__SECRET`):
    /// events from it (`/internal/cms/events`) and calls to it. Empty switches the link off; a
    /// development value in production does too (and is logged).
    pub secret: String,
    /// The CMS's internal API.
    pub internal_url: String,
    /// How often pictures still waiting for their sizes are (re)queued for rendering.
    pub render_sweep_secs: u64,
}

impl CmsConfig {
    pub fn enabled(&self, production: bool) -> bool {
        !self.secret.is_empty() && !(production && self.secret.starts_with("dev-"))
    }
}

impl std::fmt::Debug for CmsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CmsConfig")
            .field("secret", &"<redacted>")
            .field("internal_url", &self.internal_url)
            .field("render_sweep_secs", &self.render_sweep_secs)
            .finish()
    }
}

/// Rental pricing (`docs/05-coins-and-rentals.md` §5), published in `GET /v1/config`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PricingConfig {
    /// Price of one tile for one day, in coins.
    pub coins_per_day: i64,
    /// Rental durations offered, in days, ascending.
    pub durations_days: Vec<u32>,
    /// Days after a rental ends during which only the previous renter may renew.
    pub grace_days: u32,
}

/// Coin issuance settings.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoinsConfig {
    /// Coins from the mint on a member's first sign-in; 0 disables the welcome bonus.
    pub welcome_bonus: i64,
}

/// The platform store (`docs/20-store.md`, `docs/20-store-contract.md`). Baldosa subscribes to it: the
/// store calls Baldosa's internal listener (grant types, describe, events), signed with `secret`.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreConfig {
    /// Baldosa's internal listener for the store (`/internal/store/...`); loopback, never routed.
    pub internal_listen: String,
    /// The store's internal API (the wallet's holds and grants; used from phase 2).
    pub internal_url: String,
    /// HMAC-SHA256 key shared with the store (`BALDOSA_STORE__SECRET`, the same value as the store's
    /// `STORE_SUBSCRIBERS__BALDOSA__SECRET`). Empty switches the store link off (see
    /// [`StoreConfig::enabled`]): no internal listener, no "Buy passes", and no coins (balances,
    /// grants and coin payments answer that the wallet is unavailable).
    pub secret: String,
    /// The store's web app on the platform origin ("Buy passes" links go to `{public_path}/plans/…`).
    pub public_path: String,
    /// Baldosa's subscriber id in the store; every grant type starts with `{subscriber_id}.`.
    pub subscriber_id: String,
    /// The store plan that sells Baldosa's passes (linked from "Buy passes").
    pub plan_slug: String,
}

impl StoreConfig {
    /// Whether Baldosa is linked to the store: a secret is configured. Off, Baldosa still serves the
    /// wall, listings and earlier passes, but nothing that needs the wallet works.
    pub fn enabled(&self) -> bool {
        !self.secret.is_empty()
    }
}

impl std::fmt::Debug for StoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreConfig")
            .field("internal_listen", &self.internal_listen)
            .field("internal_url", &self.internal_url)
            .field("secret", &"<redacted>")
            .field("public_path", &self.public_path)
            .field("subscriber_id", &self.subscriber_id)
            .field("plan_slug", &self.plan_slug)
            .finish()
    }
}

/// Where the server runs (`BALDOSA_ENVIRONMENT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Development,
    Production,
}

/// Who is signed in comes from the gateway; roles stay here (`docs/07-auth.md`).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// Verified emails that act with `role = admin`.
    #[serde(deserialize_with = "string_list")]
    pub admin_emails: Vec<String>,
    /// The identity service's internal listener (`http://identity:8082` on the platform network).
    pub identity_internal_url: String,
    /// Baldosa's service secret for the identity service's internal API.
    pub service_secret: String,
    /// Timeout of one call to the identity service.
    pub identity_timeout_secs: u64,
    /// Where clients send people to sign in (a path on the platform origin; `?return_to=` is added).
    pub sign_in_url: String,
    /// Where clients `POST` to sign out (a path on the platform origin).
    pub sign_out_url: String,
    /// Users seen in gateway headers are cached in-process this long.
    pub user_cache_secs: u64,
    pub user_cache_max_entries: usize,
}

impl AuthConfig {
    /// `true` when `email` is listed in `admin_emails` (case-insensitive).
    pub fn is_admin_email(&self, email: &str) -> bool {
        self.admin_emails
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(email.trim()))
    }
}

impl std::fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field(
                "admin_emails",
                &format_args!("<{} redacted>", self.admin_emails.len()),
            )
            .field("identity_internal_url", &self.identity_internal_url)
            .field("service_secret", &"<redacted>")
            .field("sign_in_url", &self.sign_in_url)
            .field("sign_out_url", &self.sign_out_url)
            .field("user_cache_secs", &self.user_cache_secs)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub cors_origins: Vec<String>,
    pub cors_max_age_secs: u64,
    pub config_cache_secs: u64,
    /// Take the client address from Cloudflare's `CF-Connecting-IP` header (rate limits). Only safe
    /// when every request arrives through Cloudflare (production: the tunnel, no open port);
    /// otherwise the peer address is used.
    #[serde(deserialize_with = "lenient_bool")]
    pub trust_cf_connecting_ip: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogConfig {
    pub format: LogFormat,
    pub filter: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub acquire_timeout_secs: u64,
    pub migrate_on_start: bool,
    /// How many times a short write transaction (`listing.save`, `rental.renew`) is retried when
    /// Postgres aborts it as a deadlock victim (SQLSTATE 40P01) or its rows changed under it.
    pub deadlock_retries: u32,
}

impl std::fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("url", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .field("acquire_timeout_secs", &self.acquire_timeout_secs)
            .field("migrate_on_start", &self.migrate_on_start)
            .field("deadlock_retries", &self.deadlock_retries)
            .finish()
    }
}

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

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicConfig {
    pub cdn_base_url: String,
    /// The web app's origin; share links (`/@x,y`) are built from it when it is `https`.
    pub web_base_url: String,
    /// App Store page offered by the `update_required` screen on iOS.
    #[serde(default, deserialize_with = "optional_non_empty")]
    pub ios_app_url: Option<String>,
    pub min_client_versions: MinClientVersions,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MinClientVersions {
    pub web: String,
    pub ios: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridConfig {
    pub lod_thresholds_px: Vec<u32>,
    pub lod_hysteresis_percent: u32,
    pub zoom_in_max_viewport_percent: u32,
}

/// The world created on first start-up when the `world` table is empty (`docs/03-grid-and-rendering.md` §2).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    pub initial_width: u32,
    pub initial_height: u32,
}

/// The publisher task that drains `publish_jobs` into the public bucket (`docs/13-published-content.md` §5).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherConfig {
    /// Run the publisher inside `serve`.
    pub enabled: bool,
    /// Safety-net poll interval; `LISTEN publish_jobs` wakes the publisher sooner.
    pub poll_interval_secs: u64,
    /// Minimum sleep after a drain that claimed no job (due jobs may be locked by another publisher).
    pub idle_min_wait_ms: u64,
    /// Jobs claimed per batch (duplicates are coalesced).
    pub batch_size: u32,
    /// Bucket writes in flight at once.
    pub concurrency: u32,
    /// Retry back-off: `retry_base_secs × 2^(attempts − 1)`, capped at `retry_max_secs`.
    pub retry_base_secs: u64,
    pub retry_max_secs: u64,
}

/// The rental sweeper (`docs/05-coins-and-rentals.md` §6): a bus schedule (`rentals-sweep`, topic
/// `rentals.sweep`) whose handler moves ended rentals to their grace window and then to expired,
/// queueing the chunks they leave.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweeperConfig {
    /// Declare the schedule (`baldosa admin sweep` runs one pass by hand either way).
    pub enabled: bool,
    /// Seconds between passes.
    pub interval_secs: u64,
}

/// The image worker and the daily media cleanup (`docs/08-media-pipeline.md` §2.2, §6). Caps
/// (sizes, concurrency, timeout) stay in `[limits.images]`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaConfig {
    /// Run the image worker inside `serve`.
    pub worker_enabled: bool,
    /// Safety-net poll; `LISTEN image_jobs` wakes the worker sooner.
    pub poll_interval_secs: u64,
    /// A claimed image is not claimed again before this (a crashed worker's image is retried after it).
    pub lease_secs: u64,
    /// Transient failures (storage) are retried this many times in total, then the image fails.
    pub max_attempts: u32,
    /// Retry back-off: `retry_base_secs × 2^(attempts − 1)`, capped at `retry_max_secs`.
    pub retry_base_secs: u64,
    pub retry_max_secs: u64,
    /// WebP lossy quality (0–100) of the variants; the smallest variant uses `webp_quality_small`.
    pub webp_quality: u8,
    pub webp_quality_small: u8,
    /// Run the media cleanup inside `serve` this often (daily).
    pub cleanup_enabled: bool,
    pub cleanup_interval_secs: u64,
    /// Failed images (and their objects) are deleted after this many days.
    pub failed_retention_days: u32,
    /// Images no listing has used for this many days are deleted with their variants and originals.
    pub unreferenced_retention_days: u32,
    /// Tile pictures no row accounts for are deleted once they are this many days old.
    pub orphan_grace_days: u32,
    /// Superseded chunk and listing documents stay this long after their successor was written
    /// (`docs/13-published-content.md` §5.2 step 5).
    pub superseded_grace_secs: u64,
}

/// Every cap in `docs/14-limits.md`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub images: ImageLimits,
    pub text: TextLimits,
    pub rentals: RentalLimits,
    pub coins: CoinLimits,
    pub world: WorldLimits,
    pub api: ApiLimits,
    pub rate: RateLimits,
    pub store: StoreLimits,
    /// What may be published on the bus.
    pub bus: bus::Limits,
    pub cms: CmsLimits,
}

/// `[limits.cms]`: the link to the CMS.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmsLimits {
    /// One call to the CMS's internal API.
    pub request_timeout_secs: u64,
    /// Largest master picture read from the CMS, in bytes.
    pub master_bytes: usize,
    /// A signed event further than this from now is refused.
    pub signature_tolerance_secs: u64,
    /// Pictures queued for rendering per sweep.
    pub render_batch: i64,
}

/// Limits §2: images and uploads.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageLimits {
    pub accepted_content_types: Vec<String>,
    pub max_original_bytes: u64,
    pub max_original_side_px: u32,
    pub max_original_megapixels: u32,
    pub min_crop_px: u32,
    pub variant_sizes_px: Vec<u32>,
    pub per_listing: u32,
    pub pending_slots_per_user: u32,
    pub upload_slot_lifetime_secs: u64,
    pub uploads_per_user_day: u32,
    pub processing_per_user: u32,
    pub originals_bytes_per_user: u64,
    pub worker_concurrency: u32,
    pub processing_timeout_secs: u64,
}

/// Limits §3: listings and text (lengths in characters).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TextLimits {
    pub title_min: u32,
    pub title_max: u32,
    pub description_max: u32,
    pub link_url_max: u32,
    pub contact_max: u32,
    pub listings_per_user: u32,
    pub display_name_min: u32,
    pub display_name_max: u32,
    pub report_reason_max: u32,
}

/// Limits §4: rentals.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RentalLimits {
    pub active_per_user: u32,
    pub max_days: u32,
    pub max_paid_ahead_days: u32,
    /// How long before a paid period ends its renter is reminded (`rentals-remind`).
    pub expiry_reminder_secs: u64,
    /// Rentals reminded per pass.
    pub reminders_per_pass: u32,
}

/// Limits §4: coins. Amounts are integers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoinLimits {
    /// The largest admin grant (and welcome bonus).
    pub admin_grant_max: i64,
    /// Grant memos, in characters.
    pub memo_max: u32,
}

/// Limits §5: world and grid.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub grow_per_edge_max: u32,
    pub zoom_out_floor_dp: u32,
}

/// Limits §6: API, sessions and server-driven UI.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub json_body_bytes: usize,
    pub bui_screen_bytes: usize,
    pub list_page_size: u32,
    pub chunk_document_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: u64,
    pub idempotency_claim_secs: u64,
    pub idempotency_sweep_secs: u64,
    pub search_query_max: u32,
}

/// Limits §4: the platform store and its passes.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreLimits {
    /// A `Store-Signature` whose `t` is further than this from now is refused.
    pub signature_tolerance_secs: u64,
    /// Longest tile or renewal pass, in days (the grant types' `params_schema` maximum).
    pub pass_days_max: u32,
    /// Most passes in one grant.
    pub pass_quantity_max: u32,
    /// Most grants in one `POST /grants/describe`.
    pub describe_grants_max: u32,
    /// Timeout of one call to the store's internal wallet API.
    pub wallet_timeout_secs: u64,
    /// Largest response body read from the store's internal API.
    pub wallet_response_bytes: usize,
    /// Capture retries (the `wallet-capture` subscription): first back-off, longest back-off and
    /// attempts. They must fit well inside the store's `limits.wallet.hold_ttl_secs` (600 s).
    pub capture_retry_base_secs: u64,
    pub capture_retry_max_secs: u64,
    pub capture_max_attempts: u32,
    /// How long the store keeps an uncaptured hold: **must equal the store's
    /// `limits.wallet.hold_ttl_secs`**. The capture retries' worst case must end well inside it.
    pub hold_ttl_secs: u64,
    /// Slack between the capture retries' worst case and `hold_ttl_secs` (the bus's beat, clocks).
    pub capture_margin_secs: u64,
    /// How often the `wallet-reconcile` schedule looks for holds still `held` after
    /// `hold_ttl_secs + capture_margin_secs`.
    pub reconcile_secs: u64,
}

/// Limits §7: rate limits.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimits {
    pub upload_slots_per_user: RateLimit,
    pub ui_actions_per_user: RateLimit,
    pub screens_per_user: RateLimit,
}

/// At most `requests` per `per_secs` seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimit {
    pub requests: u32,
    pub per_secs: u64,
}

impl Config {
    /// The compiled-in defaults only: no file, no environment. Used by tests and tools.
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Defaults, then the optional file, then the environment.
    pub fn load(file: Option<&Path>) -> Result<Self, ConfigError> {
        Self::from_figment(Self::figment(file)?)
    }

    /// The layered figment, exposed for tests.
    pub fn figment(file: Option<&Path>) -> Result<Figment, ConfigError> {
        let mut figment = Figment::from(Toml::string(DEFAULT_TOML));
        if let Some(path) = file {
            if !path.is_file() {
                return Err(ConfigError::MissingFile(path.display().to_string()));
            }
            figment = figment.merge(Toml::file(path));
        }
        Ok(figment
            .merge(Env::prefixed(ENV_PREFIX).ignore(&["CONFIG"]).split("__"))
            .merge(
                Env::raw()
                    .only(&["DATABASE_URL"])
                    .map(|_| "database.url".into()),
            ))
    }

    fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.validate()?;
        Ok(config)
    }

    /// Cross-field checks that types alone cannot express.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |msg: &str| Err(ConfigError::Invalid(msg.to_owned()));

        let lod = &self.grid.lod_thresholds_px;
        if lod.is_empty() || lod.windows(2).any(|w| w[0] >= w[1]) {
            return invalid("grid.lod_thresholds_px must be non-empty and strictly increasing");
        }
        if self.grid.zoom_in_max_viewport_percent == 0
            || self.grid.zoom_in_max_viewport_percent > 100
        {
            return invalid("grid.zoom_in_max_viewport_percent must be in 1..=100");
        }
        if self.world.initial_width == 0
            || self.world.initial_height == 0
            || self.world.initial_width > self.limits.world.max_width
            || self.world.initial_height > self.limits.world.max_height
        {
            return invalid(
                "world.initial_width/height must be in 1..=limits.world.max_width/height",
            );
        }
        let p = &self.publisher;
        if p.poll_interval_secs == 0
            || p.batch_size == 0
            || p.concurrency == 0
            || p.retry_base_secs == 0
            || p.retry_max_secs < p.retry_base_secs
        {
            return invalid(
                "publisher: poll_interval_secs, batch_size, concurrency and retry_base_secs must be \
                 positive, and retry_max_secs ≥ retry_base_secs",
            );
        }
        if p.idle_min_wait_ms == 0 || p.idle_min_wait_ms > p.poll_interval_secs.saturating_mul(1000)
        {
            return invalid("publisher.idle_min_wait_ms must be in 1..=poll_interval_secs × 1000");
        }
        if self.sweeper.interval_secs == 0 {
            return invalid("sweeper.interval_secs must be positive");
        }
        if let Err(e) = self
            .bus
            .validate()
            .and_then(|()| self.limits.bus.validate())
        {
            return invalid(&e.to_string());
        }
        let m = &self.media;
        if m.poll_interval_secs == 0
            || m.lease_secs <= self.limits.images.processing_timeout_secs
            || m.max_attempts == 0
            || m.retry_base_secs == 0
            || m.retry_max_secs < m.retry_base_secs
            || m.webp_quality > 100
            || m.webp_quality_small > 100
            || m.cleanup_interval_secs == 0
            || self.limits.images.worker_concurrency == 0
            || self.limits.images.processing_timeout_secs == 0
        {
            return invalid(
                "media: poll_interval_secs, max_attempts, retry_base_secs, cleanup_interval_secs, \
                 limits.images.worker_concurrency and processing_timeout_secs must be positive, \
                 retry_max_secs ≥ retry_base_secs, lease_secs > processing_timeout_secs and WebP \
                 qualities in 0..=100",
            );
        }
        let sizes = &self.limits.images.variant_sizes_px;
        if sizes.is_empty() || sizes[0] == 0 || sizes.windows(2).any(|w| w[0] >= w[1]) {
            return invalid(
                "limits.images.variant_sizes_px must be non-empty, positive and strictly increasing",
            );
        }
        if sizes.len() != lod.len() {
            return invalid(
                "limits.images.variant_sizes_px needs one size per image LOD level: as many entries \
                 as grid.lod_thresholds_px",
            );
        }
        let text = &self.limits.text;
        if text.title_min > text.title_max || text.display_name_min > text.display_name_max {
            return invalid("limits.text minimums must not exceed maximums");
        }
        if self.limits.images.per_listing == 0 {
            return invalid("limits.images.per_listing must be at least 1 (the tile image)");
        }
        if self.limits.images.accepted_content_types.is_empty() {
            return invalid("limits.images.accepted_content_types must not be empty");
        }
        let pricing = &self.pricing;
        if pricing.coins_per_day < 1
            || pricing.durations_days.is_empty()
            || pricing.durations_days[0] == 0
            || pricing.durations_days.windows(2).any(|w| w[0] >= w[1])
            || pricing.durations_days.iter().any(|d| {
                *d > self.limits.rentals.max_days || *d > self.limits.rentals.max_paid_ahead_days
            })
        {
            return invalid(
                "pricing: coins_per_day must be positive and durations_days non-empty, strictly \
                 increasing and within 1..=limits.rentals.max_days and \
                 1..=limits.rentals.max_paid_ahead_days",
            );
        }
        let coins = &self.limits.coins;
        if coins.admin_grant_max < 1 || coins.memo_max < 1 {
            return invalid("limits.coins: admin_grant_max and memo_max must be positive");
        }
        if self.coins.welcome_bonus < 0 || self.coins.welcome_bonus > coins.admin_grant_max {
            return invalid("coins.welcome_bonus must be in 0..=limits.coins.admin_grant_max");
        }
        if api_ok(&self.limits.api).is_err() {
            return invalid(
                "limits.api: idempotency_key_max_bytes, idempotency_ttl_secs, idempotency_claim_secs, \
                 idempotency_sweep_secs and search_query_max must be positive",
            );
        }
        let rate = &self.limits.rate;
        for limit in [
            rate.upload_slots_per_user,
            rate.ui_actions_per_user,
            rate.screens_per_user,
        ] {
            if limit.requests == 0 || limit.per_secs == 0 {
                return invalid("limits.rate entries need positive requests and per_secs");
            }
        }
        let auth = &self.auth;
        if auth.user_cache_max_entries == 0 || auth.identity_timeout_secs == 0 {
            return invalid(
                "auth.user_cache_max_entries and identity_timeout_secs must be positive",
            );
        }
        if !auth.sign_in_url.starts_with('/') || !auth.sign_out_url.starts_with('/') {
            return invalid(
                "auth.sign_in_url and sign_out_url must be paths on the platform origin",
            );
        }
        for v in [
            &self.public.min_client_versions.web,
            &self.public.min_client_versions.ios,
        ] {
            if v.parse::<bui::AppVersion>().is_err() {
                return Err(ConfigError::Invalid(format!(
                    "public.min_client_versions entries must be `major.minor.patch`, got {v:?}"
                )));
            }
        }
        if !is_base_url(&self.public.web_base_url) {
            return Err(ConfigError::Invalid(format!(
                "public.web_base_url must be an http(s) origin, optionally with a path such as \
                 /baldosa (no trailing slash, query or fragment), got {:?}",
                self.public.web_base_url
            )));
        }
        if !self.messaging.links_base_url.starts_with("https://")
            || !is_base_url(&self.messaging.links_base_url)
        {
            return Err(ConfigError::Invalid(format!(
                "messaging.links_base_url must be an https origin with an optional path, got {:?}",
                self.messaging.links_base_url
            )));
        }
        if self.messaging.timeout_secs == 0
            || self.limits.rentals.expiry_reminder_secs == 0
            || self.limits.rentals.reminders_per_pass == 0
        {
            return invalid(
                "messaging.timeout_secs, limits.rentals.expiry_reminder_secs and reminders_per_pass \
                 must be positive",
            );
        }
        for origin in &self.server.cors_origins {
            if !is_origin(origin) {
                return Err(ConfigError::Invalid(format!(
                    "server.cors_origins entries must be absolute http(s) origins without a path \
                     (no `*`), got {origin:?}"
                )));
            }
        }
        if self.environment == Environment::Production {
            self.validate_production()?;
        }
        Ok(())
    }

    /// Refuses settings that are only safe on a developer machine (`docs/09-infrastructure.md` §5).
    fn validate_production(&self) -> Result<(), ConfigError> {
        let invalid = |msg: String| Err(ConfigError::Invalid(format!("production: {msg}")));

        if self.dev_auth {
            return invalid("dev_auth must be false".to_owned());
        }
        if self.auth.service_secret.len() < 32 || self.auth.service_secret.starts_with("dev-") {
            return invalid(
                "auth.service_secret must be a random secret of 32+ characters".to_owned(),
            );
        }
        let dev = Self::defaults()?.storage;
        let storage = &self.storage;
        if storage.access_key_id.is_empty()
            || storage.secret_access_key.is_empty()
            || storage.access_key_id == dev.access_key_id
            || storage.secret_access_key == dev.secret_access_key
        {
            return invalid(
                "storage.access_key_id and storage.secret_access_key must be set and must not be \
                 the local development defaults"
                    .to_owned(),
            );
        }
        if !is_public_https(&self.public.cdn_base_url) {
            return invalid(format!(
                "public.cdn_base_url must be an https URL on a public host, got {:?}",
                self.public.cdn_base_url
            ));
        }
        if let Some(origin) = self
            .server
            .cors_origins
            .iter()
            .find(|o| !is_public_https(o))
        {
            return invalid(format!(
                "server.cors_origins entries must be https origins on a public host, got {origin:?}"
            ));
        }
        if !is_public_https(&self.public.web_base_url) {
            return invalid(format!(
                "public.web_base_url must be an https URL on a public host, got {:?}",
                self.public.web_base_url
            ));
        }
        if self.log.format == LogFormat::Pretty {
            return invalid("log.format must be json".to_owned());
        }
        Ok(())
    }
}

impl Config {
    /// What is wrong with `[store]` and `[limits.store]`. Never fatal: a misconfigured store link or
    /// wallet is logged at start-up (and shown on `/admin/wallet`), and only the parts that need it
    /// fail when called ([`Config::store_listener_enabled`], [`Config::wallet_problems`]).
    pub fn store_problems(&self) -> StoreProblems {
        // `link`: Baldosa's listener for the store and the "Buy passes" / store wallet links.
        // `wallet`: paying, balances and grants through the store wallet.
        let mut link = Vec::new();
        let mut wallet = Vec::new();
        let store = &self.store;
        let limits = &self.limits.store;
        let production = self.environment == Environment::Production;

        // The secret both directions sign with.
        if !store.enabled() {
            let p = "store.secret is empty: the store link is off (BALDOSA_STORE__SECRET)";
            link.push(p.to_owned());
            wallet.push(p.to_owned());
        } else if production && (store.secret.len() < 32 || store.secret.starts_with("dev-")) {
            let p = "store.secret must be a random secret of 32+ characters in production \
                     (BALDOSA_STORE__SECRET)";
            link.push(p.to_owned());
            wallet.push(p.to_owned());
        }
        match store.internal_listen.parse::<std::net::SocketAddr>() {
            Err(_) => link.push(format!(
                "store.internal_listen must be an address and port such as 127.0.0.1:8090, got {:?}",
                store.internal_listen
            )),
            Ok(a) if production && !a.ip().is_loopback() => link.push(format!(
                "store.internal_listen must be a loopback address in production (the store's calls \
                 never pass the gateway), got {:?}",
                store.internal_listen
            )),
            Ok(_) => {}
        }
        if !is_origin(&store.internal_url) {
            wallet.push(format!(
                "store.internal_url must be an http(s) origin without a path, got {:?}",
                store.internal_url
            ));
        }
        let path_ok = store.public_path.starts_with('/')
            && !store.public_path.ends_with('/')
            && store
                .public_path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/-_".contains(&b));
        if !path_ok {
            link.push(format!(
                "store.public_path must be a path such as /store (no trailing slash), got {:?}",
                store.public_path
            ));
        }
        let slug = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
        };
        if !slug(&store.subscriber_id) || !slug(&store.plan_slug) {
            let p = "store.subscriber_id and store.plan_slug must be lower-case letters, digits, - or _";
            link.push(p.to_owned());
            wallet.push(p.to_owned());
        }
        if limits.signature_tolerance_secs == 0
            || limits.pass_quantity_max == 0
            || limits.describe_grants_max == 0
        {
            link.push(
                "limits.store: signature_tolerance_secs, pass_quantity_max and describe_grants_max \
                 must be positive"
                    .to_owned(),
            );
        }
        let rentals = &self.limits.rentals;
        if limits.pass_days_max == 0
            || limits.pass_days_max > rentals.max_days
            || limits.pass_days_max > rentals.max_paid_ahead_days
        {
            link.push(
                "limits.store.pass_days_max must be in 1..=limits.rentals.max_days and \
                 1..=limits.rentals.max_paid_ahead_days (a tile pass buys exactly its days)"
                    .to_owned(),
            );
        }
        if limits.wallet_timeout_secs == 0
            || limits.wallet_response_bytes == 0
            || limits.capture_retry_base_secs == 0
            || limits.capture_retry_max_secs < limits.capture_retry_base_secs
            || limits.capture_max_attempts == 0
            || limits.hold_ttl_secs == 0
            || limits.reconcile_secs == 0
        {
            wallet.push(
                "limits.store: the wallet's caps must be positive (and capture_retry_max_secs at \
                 least capture_retry_base_secs)"
                    .to_owned(),
            );
        } else {
            let budget = capture_budget_secs(limits);
            if budget.saturating_add(limits.capture_margin_secs) >= limits.hold_ttl_secs {
                wallet.push(format!(
                    "limits.store: the capture retries can take up to {budget} s (back-offs with \
                     jitter plus capture_max_attempts × wallet_timeout_secs); with \
                     capture_margin_secs that must stay below hold_ttl_secs ({} s, the store's \
                     limits.wallet.hold_ttl_secs)",
                    limits.hold_ttl_secs
                ));
            }
        }
        StoreProblems { link, wallet }
    }

    /// Whether Baldosa listens for the store: the link is configured and nothing is wrong with it.
    pub fn store_listener_enabled(&self) -> bool {
        self.store_problems().link.is_empty()
    }

    /// Why the wallet cannot be used (empty: it can).
    pub fn wallet_problems(&self) -> Vec<String> {
        self.store_problems().wallet
    }
}

/// [`Config::store_problems`]: what stops the store link (Baldosa's listener, "Buy passes") and what
/// stops the wallet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreProblems {
    pub link: Vec<String>,
    pub wallet: Vec<String>,
}

/// The worst case, in seconds, from a hold's placing to its last capture attempt ending: every
/// back-off between attempts at its upper jitter bound (+20 %, `bus::Retry`), plus every attempt
/// taking the full `wallet_timeout_secs`.
pub fn capture_budget_secs(l: &StoreLimits) -> u64 {
    let mut backoffs: u64 = 0;
    for attempt in 1..l.capture_max_attempts {
        let shift = (attempt - 1).min(62);
        let raw = l
            .capture_retry_base_secs
            .saturating_mul(1u64 << shift)
            .min(l.capture_retry_max_secs);
        backoffs = backoffs.saturating_add(raw.saturating_mul(6).div_ceil(5));
    }
    backoffs.saturating_add(u64::from(l.capture_max_attempts).saturating_mul(l.wallet_timeout_secs))
}

fn api_ok(api: &ApiLimits) -> Result<(), ()> {
    if api.idempotency_key_max_bytes == 0
        || api.idempotency_ttl_secs == 0
        || api.idempotency_claim_secs == 0
        || api.idempotency_sweep_secs == 0
        || api.search_query_max == 0
    {
        Err(())
    } else {
        Ok(())
    }
}

/// An absolute `http(s)://host[:port]` origin, exactly as browsers send it (no path, no trailing `/`).
fn is_origin(value: &str) -> bool {
    let Ok(uri) = value.parse::<Uri>() else {
        return false;
    };
    let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
        return false;
    };
    matches!(scheme, "http" | "https")
        && !authority.as_str().contains(['@', '*'])
        && !authority.host().is_empty()
        && value == format!("{scheme}://{authority}")
}

/// An origin optionally followed by a path (`https://ehsandar.dev/baldosa`): no trailing slash, query
/// or fragment, so `{base}/@x,y` links work.
fn is_base_url(value: &str) -> bool {
    let rest = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .unwrap_or_default();
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let origin = &value[..value.len() - path.len() - usize::from(!path.is_empty())];
    is_origin(origin)
        && !authority.is_empty()
        && !value.ends_with('/')
        && !path.contains(['?', '#', ' ', '\\'])
        && path
            .split('/')
            .all(|seg| !seg.is_empty() || path.is_empty())
}

/// An `https` URL whose host is not a loopback name or address.
fn is_public_https(value: &str) -> bool {
    let Ok(uri) = value.parse::<Uri>() else {
        return false;
    };
    let host = uri.host().unwrap_or_default().to_ascii_lowercase();
    uri.scheme_str() == Some("https")
        && !host.is_empty()
        && !matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1")
        && !host.ends_with(".localhost")
}

/// Accepts `true`/`false`, `1`/`0` and their string forms, so `BALDOSA_DEV_AUTH=1` works.
fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flexible {
        Bool(bool),
        Int(i64),
        Str(String),
    }
    match Flexible::deserialize(deserializer)? {
        Flexible::Bool(b) => Ok(b),
        Flexible::Int(0) => Ok(false),
        Flexible::Int(1) => Ok(true),
        Flexible::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" | "" => Ok(false),
            other => Err(serde::de::Error::custom(format!(
                "expected a boolean, got {other:?}"
            ))),
        },
        Flexible::Int(other) => Err(serde::de::Error::custom(format!(
            "expected a boolean, got {other}"
        ))),
    }
}

/// An optional string where blank means unset.
fn optional_non_empty<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty()))
}

/// Accepts a list or a comma-separated string, so `BALDOSA_AUTH__ADMIN_EMAILS=a@x.dev,b@x.dev` works
/// as well as `["a@x.dev", "b@x.dev"]`. Blank entries are dropped.
fn string_list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flexible {
        List(Vec<String>),
        Str(String),
    }
    let items = match Flexible::deserialize(deserializer)? {
        Flexible::List(items) => items,
        Flexible::Str(s) => s.split(',').map(str::to_owned).collect(),
    };
    Ok(items
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect())
}

#[cfg(test)]
// figment's `Jail` closures must return `figment::Error`, which is large; that is fine in tests.
#[allow(clippy::result_large_err)]
mod tests {
    use super::*;
    use figment::Jail;

    fn load_in_jail() -> Result<Config, figment::Error> {
        Config::load(None).map_err(|e| figment::Error::from(e.to_string()))
    }

    #[test]
    fn pricing_and_coin_settings_are_validated() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.pricing.coins_per_day, 1);
        assert_eq!(c.pricing.durations_days, [7, 30, 60]);
        assert_eq!(c.limits.rentals.max_paid_ahead_days, 60);
        assert_eq!(c.coins.welcome_bonus, 0);
        let broken: [fn(&mut Config); 12] = [
            |c| c.limits.coins.admin_grant_max = 0,
            |c| c.limits.coins.memo_max = 0,
            |c| c.pricing.coins_per_day = 0,
            |c| c.pricing.durations_days.clear(),
            |c| c.pricing.durations_days = vec![30, 7],
            |c| c.pricing.durations_days = vec![0, 7],
            |c| c.pricing.durations_days = vec![c.limits.rentals.max_days + 1],
            |c| c.pricing.durations_days = vec![c.limits.rentals.max_paid_ahead_days + 1],
            |c| c.coins.welcome_bonus = -1,
            |c| c.coins.welcome_bonus = c.limits.coins.admin_grant_max + 1,
            |c| c.pricing.durations_days = vec![7, 7],
            |c| c.limits.api.idempotency_ttl_secs = 0,
        ];
        for (i, f) in broken.iter().enumerate() {
            let mut c = Config::defaults().unwrap();
            f(&mut c);
            assert!(c.validate().is_err(), "case {i}");
        }
    }

    #[test]
    fn world_and_publisher_settings_are_validated() {
        let c = Config::defaults().unwrap();
        assert_eq!((c.world.initial_width, c.world.initial_height), (16, 16));
        assert!(c.publisher.enabled);
        assert_eq!(c.publisher.poll_interval_secs, 30);
        assert_eq!(c.storage.request_timeout_secs, 30);
        assert_eq!(c.publisher.idle_min_wait_ms, 1000);
        assert_eq!(c.sweeper.interval_secs, 60);
        let broken: [fn(&mut Config); 8] = [
            |c| c.sweeper.interval_secs = 0,
            |c| c.world.initial_width = 0,
            |c| c.world.initial_height = c.limits.world.max_height + 1,
            |c| c.publisher.batch_size = 0,
            |c| c.publisher.concurrency = 0,
            |c| c.publisher.retry_max_secs = c.publisher.retry_base_secs - 1,
            |c| c.publisher.idle_min_wait_ms = 0,
            |c| c.publisher.idle_min_wait_ms = c.publisher.poll_interval_secs * 1000 + 1,
        ];
        for (i, f) in broken.iter().enumerate() {
            let mut c = Config::defaults().unwrap();
            f(&mut c);
            assert!(c.validate().is_err(), "case {i}");
        }
    }

    #[test]
    fn defaults_match_the_limits_doc() {
        let c = Config::defaults().unwrap();
        assert!(!c.dev_auth);
        assert_eq!(c.environment, Environment::Development);
        assert!(c.auth.admin_emails.is_empty());
        assert_eq!(c.auth.sign_in_url, "/auth/login?app=baldosa");
        assert_eq!(c.limits.images.max_original_bytes, 25 * 1024 * 1024);
        assert_eq!(c.limits.images.per_listing, 10);
        assert_eq!(c.limits.images.min_crop_px, 256);
        assert_eq!(c.limits.images.variant_sizes_px, vec![64, 256, 1024]);
        assert_eq!(
            c.limits.images.originals_bytes_per_user,
            2 * 1024 * 1024 * 1024
        );
        assert_eq!(c.limits.text.title_max, 80);
        assert_eq!(c.limits.text.description_max, 2_000);
        assert_eq!(c.limits.rentals.max_days, 365);
        assert_eq!(c.limits.world.max_width, 4_096);
        assert_eq!(c.limits.api.json_body_bytes, 256 * 1024);
        assert_eq!(
            c.server.cors_origins,
            vec!["http://localhost:8000", "http://localhost:5173"]
        );
        assert_eq!(c.log.format, LogFormat::Pretty);
    }

    #[test]
    fn environment_overrides_nested_keys() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_LIMITS__IMAGES__PER_LISTING", "12");
            jail.set_env("BALDOSA_LOG__FORMAT", "json");
            jail.set_env("BALDOSA_DEV_AUTH", "1");
            jail.set_env("DATABASE_URL", "postgres://u:p@db:5432/x");
            let c = load_in_jail()?;
            assert_eq!(c.limits.images.per_listing, 12);
            assert_eq!(c.log.format, LogFormat::Json);
            assert!(c.dev_auth);
            assert_eq!(c.database.url, "postgres://u:p@db:5432/x");
            Ok(())
        });
    }

    #[test]
    fn dev_auth_accepts_boolean_words() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_DEV_AUTH", "true");
            assert!(load_in_jail()?.dev_auth);
            jail.set_env("BALDOSA_DEV_AUTH", "0");
            assert!(!load_in_jail()?.dev_auth);
            Ok(())
        });
    }

    #[test]
    fn file_layer_sits_between_defaults_and_environment() {
        Jail::expect_with(|jail| {
            jail.create_file(
                "local.toml",
                "[limits.text]\ntitle_max = 120\n[server]\nbind = \"127.0.0.1:9999\"\n",
            )?;
            jail.set_env("BALDOSA_SERVER__BIND", "127.0.0.1:7777");
            let c = Config::load(Some(Path::new("local.toml")))
                .map_err(|e| figment::Error::from(e.to_string()))?;
            assert_eq!(c.limits.text.title_max, 120);
            assert_eq!(c.limits.text.description_max, 2_000);
            assert_eq!(c.server.bind, "127.0.0.1:7777");
            Ok(())
        });
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(matches!(
            Config::load(Some(Path::new("/definitely/not/here.toml"))),
            Err(ConfigError::MissingFile(_))
        ));
    }

    #[test]
    fn unknown_keys_are_rejected() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_LIMITS__IMAGES__PER_LISTNG", "12");
            assert!(Config::load(None).is_err());
            Ok(())
        });
    }

    #[test]
    fn image_variants_match_the_lod_levels() {
        for bad in [
            vec![],
            vec![0, 256, 1024],
            vec![256, 64, 1024],
            vec![64, 256],
        ] {
            let mut c = Config::defaults().unwrap();
            c.limits.images.variant_sizes_px = bad.clone();
            assert!(
                invalid_message(&c).contains("variant_sizes_px"),
                "{bad:?} should be rejected"
            );
        }
        let mut c = Config::defaults().unwrap();
        c.grid.lod_thresholds_px = vec![24, 96];
        assert!(invalid_message(&c).contains("lod_thresholds_px"));
        c.limits.images.variant_sizes_px = vec![64, 256];
        assert!(c.validate().is_ok());
    }

    #[test]
    fn validation_rejects_unsorted_lod_thresholds() {
        let mut c = Config::defaults().unwrap();
        c.grid.lod_thresholds_px = vec![96, 24, 384];
        assert!(matches!(c.validate(), Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn secrets_are_redacted_in_debug_output() {
        let c = Config::defaults().unwrap();
        let debug = format!("{c:?}");
        assert!(!debug.contains("baldosa-dev-secret"));
        assert!(!debug.contains("postgres://"));
    }

    fn invalid_message(c: &Config) -> String {
        match c.validate() {
            Err(ConfigError::Invalid(msg)) => msg,
            other => panic!("expected an invalid configuration, got {other:?}"),
        }
    }

    #[test]
    fn auth_lists_accept_json_arrays_and_comma_separated_strings() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_AUTH__ADMIN_EMAILS", "a@example.com, b@example.com");
            jail.set_env("BALDOSA_AUTH__SERVICE_SECRET", "s3cret");
            let c = load_in_jail()?;
            assert_eq!(c.auth.admin_emails, vec!["a@example.com", "b@example.com"]);
            let shown = format!("{c:?}");
            assert!(!shown.contains("a@example.com") && !shown.contains("s3cret"));
            jail.set_env("BALDOSA_AUTH__ADMIN_EMAILS", r#"["c@example.com"]"#);
            assert_eq!(load_in_jail()?.auth.admin_emails, vec!["c@example.com"]);
            Ok(())
        });
    }

    #[test]
    fn web_base_urls_may_carry_a_path() {
        let mut c = Config::defaults().unwrap();
        for good in [
            "https://ehsandar.dev/baldosa",
            "http://localhost:8000/baldosa",
            "https://x.example",
        ] {
            c.public.web_base_url = good.into();
            assert!(c.validate().is_ok(), "{good}");
        }
        for bad in [
            "https://ehsandar.dev/baldosa/",
            "https://ehsandar.dev/a?b",
            "ehsandar.dev/baldosa",
            "https://ehsandar.dev//x",
        ] {
            c.public.web_base_url = bad.into();
            assert!(
                invalid_message(&c).contains("web_base_url"),
                "{bad} accepted"
            );
        }
    }

    #[test]
    fn cors_origins_must_be_bare_http_origins() {
        for good in [
            "http://localhost:5173",
            "https://baldosa.example.com",
            "https://baldosa.example.com:8443",
        ] {
            let mut c = Config::defaults().unwrap();
            c.server.cors_origins = vec![good.to_owned()];
            assert!(c.validate().is_ok(), "{good} should be accepted");
        }
        for bad in [
            "*",
            "",
            "baldosa.example.com",
            "ftp://baldosa.example.com",
            "https://baldosa.example.com/",
            "https://baldosa.example.com/app",
            "https://baldosa.example.com?x=1",
            "https://user@baldosa.example.com",
            "https://*.example.com",
        ] {
            let mut c = Config::defaults().unwrap();
            c.server.cors_origins = vec![bad.to_owned()];
            assert!(
                invalid_message(&c).contains("server.cors_origins"),
                "{bad:?} should be rejected"
            );
        }
    }

    /// A production configuration that passes every guard; each test breaks exactly one rule.
    fn production() -> Config {
        let mut c = Config::defaults().unwrap();
        c.environment = Environment::Production;
        c.storage.access_key_id = "prod-key-id".to_owned();
        c.storage.secret_access_key = "prod-secret".to_owned();
        c.public.cdn_base_url = "https://cdn.example.com".to_owned();
        c.public.web_base_url = "https://baldosa.example.com".to_owned();
        c.server.cors_origins = vec!["https://baldosa.example.com".to_owned()];
        c.log.format = LogFormat::Json;
        c.auth.service_secret = "a-long-random-production-service-secret".to_owned();
        c.store.secret = "a-long-random-production-store-secret".to_owned();
        c
    }

    #[test]
    fn the_capture_budget_must_fit_inside_the_hold_ttl() {
        let c = Config::defaults().unwrap();
        let l = &c.limits.store;
        // 2+4+8+16+30×7 s of back-off, each +20 % rounded up (3+5+10+20+36×7 = 290), + 12 × 10 s.
        assert_eq!(capture_budget_secs(l), 290 + 120);
        assert!(capture_budget_secs(l) + l.capture_margin_secs < l.hold_ttl_secs);
        let mut c2 = c.clone();
        c2.limits.store.capture_max_attempts = 30;
        // Not fatal: the server starts, and only the store wallet is unavailable.
        assert!(c2.validate().is_ok());
        assert!(
            c2.wallet_problems()
                .iter()
                .any(|p| p.contains("hold_ttl_secs"))
        );
        assert!(c2.store_listener_enabled());
        let mut c3 = c.clone();
        c3.limits.store.hold_ttl_secs = 300;
        assert!(
            c3.store_problems()
                .wallet
                .iter()
                .any(|p| p.contains("hold_ttl_secs"))
        );
    }

    #[test]
    fn store_settings_are_validated() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.store.internal_listen, "127.0.0.1:8090");
        assert_eq!(c.store.internal_url, "http://127.0.0.1:8086");
        assert_eq!(c.store.secret, "dev-baldosa-store-secret");
        assert_eq!(c.store.public_path, "/store");
        assert_eq!(c.store.subscriber_id, "baldosa");
        assert_eq!(c.store.plan_slug, "baldosa-tiles");
        assert_eq!(c.limits.store.signature_tolerance_secs, 300);
        assert_eq!(c.limits.store.pass_days_max, 60);
        let broken: [fn(&mut Config); 10] = [
            |c| c.store.internal_listen = "localhost".into(),
            |c| c.store.internal_url = "http://127.0.0.1:8086/internal".into(),
            |c| c.store.public_path = "store".into(),
            |c| c.store.public_path = "/store/".into(),
            |c| c.store.subscriber_id = "Baldosa".into(),
            |c| c.store.plan_slug = String::new(),
            |c| c.limits.store.signature_tolerance_secs = 0,
            |c| c.limits.store.pass_days_max = 0,
            |c| c.limits.store.pass_days_max = c.limits.rentals.max_paid_ahead_days + 1,
            |c| c.limits.store.pass_quantity_max = 0,
        ];
        assert_eq!(c.store_problems(), StoreProblems::default());
        for (i, f) in broken.iter().enumerate() {
            let mut c = Config::defaults().unwrap();
            f(&mut c);
            // A misconfigured store link or wallet never stops the server; it is reported.
            assert!(c.validate().is_ok(), "case {i}");
            assert_ne!(c.store_problems(), StoreProblems::default(), "case {i}");
        }
        assert!(!format!("{c:?}").contains("dev-baldosa-store-secret"));
    }

    #[test]
    fn production_switches_off_a_store_link_with_a_weak_secret_or_an_open_listener() {
        for bad in ["dev-baldosa-store-secret", "short"] {
            let mut c = production();
            c.store.secret = bad.into();
            assert!(c.validate().is_ok(), "{bad:?}");
            assert!(!c.store_listener_enabled(), "{bad:?}");
            assert!(
                c.wallet_problems()
                    .iter()
                    .any(|p| p.contains("store.secret"))
            );
        }
        let mut c = production();
        c.store.internal_listen = "0.0.0.0:8090".into();
        assert!(c.validate().is_ok());
        assert!(!c.store_listener_enabled());
        assert!(
            c.store_problems()
                .link
                .iter()
                .any(|p| p.contains("loopback"))
        );
        assert!(production().store_listener_enabled());
    }

    #[test]
    fn production_runs_without_the_store_but_without_a_wallet() {
        let mut c = production();
        c.store.secret = String::new();
        assert!(!c.store.enabled());
        assert!(c.validate().is_ok());
        assert!(!c.store_listener_enabled());
        assert!(
            c.wallet_problems()
                .iter()
                .any(|p| p.contains("store.secret"))
        );
    }

    #[test]
    fn production_environment_comes_from_the_environment_variable() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_ENVIRONMENT", "production");
            let raw: Config = Config::figment(None).unwrap().extract()?;
            assert_eq!(raw.environment, Environment::Production);
            // The development defaults are refused as soon as the environment says production.
            assert!(matches!(Config::load(None), Err(ConfigError::Invalid(_))));
            Ok(())
        });
    }

    #[test]
    fn production_accepts_a_hardened_configuration() {
        assert!(production().validate().is_ok());
    }

    #[test]
    fn production_rejects_dev_auth() {
        let mut c = production();
        c.dev_auth = true;
        assert!(invalid_message(&c).contains("dev_auth"));
        c.environment = Environment::Development;
        assert!(c.validate().is_ok());
    }

    #[test]
    fn production_rejects_the_dev_storage_keys() {
        let dev = Config::defaults().unwrap().storage;
        let mut c = production();
        c.storage.access_key_id = dev.access_key_id;
        assert!(invalid_message(&c).contains("storage"));
        let mut c = production();
        c.storage.secret_access_key = dev.secret_access_key;
        assert!(invalid_message(&c).contains("storage"));
    }

    #[test]
    fn production_rejects_a_plain_http_or_loopback_cdn_base_url() {
        for bad in [
            "http://cdn.example.com",
            "https://localhost:9000/baldosa-public",
            "https://127.0.0.1:9000/baldosa-public",
        ] {
            let mut c = production();
            c.public.cdn_base_url = bad.to_owned();
            assert!(invalid_message(&c).contains("cdn_base_url"), "{bad}");
        }
    }

    #[test]
    fn production_rejects_plain_http_or_loopback_cors_origins() {
        for bad in [
            "http://baldosa.example.com",
            "https://localhost:5173",
            "https://127.0.0.1",
        ] {
            let mut c = production();
            c.server.cors_origins.push(bad.to_owned());
            assert!(invalid_message(&c).contains("cors_origins"), "{bad}");
        }
    }

    #[test]
    fn production_rejects_a_plain_http_web_app() {
        let mut c = production();
        c.public.web_base_url = "http://localhost:5173".to_owned();
        assert!(invalid_message(&c).contains("web_base_url"));
    }

    #[test]
    fn min_client_versions_must_parse() {
        let mut c = Config::defaults().unwrap();
        c.public.min_client_versions.ios = "1.0".to_owned();
        assert!(c.validate().is_err());
    }

    #[test]
    fn production_refuses_the_development_service_secret() {
        let mut c = Config::defaults().unwrap();
        c.environment = Environment::Production;
        assert!(invalid_message(&c).contains("production"));
        c.auth.service_secret = "dev-baldosa-service-secret".into();
        let m = format!("{:?}", c.validate_production());
        assert!(m.contains("service_secret"), "{m}");
    }

    #[test]
    fn production_rejects_pretty_logs() {
        let mut c = production();
        c.log.format = LogFormat::Pretty;
        assert!(invalid_message(&c).contains("log.format"));
    }
}
