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
    pub media: MediaConfig,
    pub pricing: PricingConfig,
    pub coins: CoinsConfig,
    pub limits: Limits,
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

/// Where the server runs (`BALDOSA_ENVIRONMENT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Development,
    Production,
}

/// Sign-in, sessions and roles (`docs/07-auth.md` §4–6).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthConfig {
    /// Accepted Google ID token audiences (web and iOS client ids).
    #[serde(deserialize_with = "string_list")]
    pub google_client_ids: Vec<String>,
    /// Verified emails that get `role = admin` on sign-in.
    #[serde(deserialize_with = "string_list")]
    pub admin_emails: Vec<String>,
    /// Session cookie `Domain`; unset or empty means a host-only cookie on the API host (compose
    /// passes an empty value when the VM `.env` does not set it).
    #[serde(default, deserialize_with = "optional_non_empty")]
    pub session_cookie_domain: Option<String>,
    /// The web OAuth client id: shown to the web client (`/v1/config`) and accepted as an audience.
    #[serde(default, deserialize_with = "optional_non_empty")]
    pub google_web_client_id: Option<String>,
    /// Google's JWKS endpoint.
    pub google_jwks_url: String,
    /// Accepted `iss` values.
    #[serde(deserialize_with = "string_list")]
    pub google_issuers: Vec<String>,
    /// Allowed clock skew on `exp` and `iat`, in seconds.
    pub token_leeway_secs: u64,
    /// JWKS cache lifetime when the response has no usable `Cache-Control: max-age`.
    pub jwks_fallback_cache_secs: u64,
    /// Minimum interval between JWKS refetches triggered by an unknown `kid`.
    pub jwks_refetch_min_secs: u64,
    /// Timeout of one JWKS request.
    pub jwks_timeout_secs: u64,
    /// Sliding renewal: a session is extended at most this often.
    pub session_renew_after_secs: u64,
    /// In-process session cache lifetime.
    pub session_cache_secs: u64,
    /// In-process session cache size.
    pub session_cache_max_entries: usize,
    /// Lifetime of a sign-in nonce from `POST /v1/auth/nonce` (single use).
    pub sign_in_nonce_ttl_secs: u64,
}

impl AuthConfig {
    /// Every accepted Google ID token audience: `google_client_ids` plus `google_web_client_id`.
    pub fn google_audiences(&self) -> Vec<String> {
        let mut out = self.google_client_ids.clone();
        if let Some(web) = &self.google_web_client_id
            && !out.contains(web)
        {
            out.push(web.clone());
        }
        out
    }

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
            .field("google_client_ids", &self.google_client_ids)
            .field(
                "admin_emails",
                &format_args!("<{} redacted>", self.admin_emails.len()),
            )
            .field("session_cookie_domain", &self.session_cookie_domain)
            .field("google_web_client_id", &self.google_web_client_id)
            .field("google_jwks_url", &self.google_jwks_url)
            .field("google_issuers", &self.google_issuers)
            .field("token_leeway_secs", &self.token_leeway_secs)
            .field("jwks_fallback_cache_secs", &self.jwks_fallback_cache_secs)
            .field("jwks_refetch_min_secs", &self.jwks_refetch_min_secs)
            .field("jwks_timeout_secs", &self.jwks_timeout_secs)
            .field("session_renew_after_secs", &self.session_renew_after_secs)
            .field("session_cache_secs", &self.session_cache_secs)
            .field("session_cache_max_entries", &self.session_cache_max_entries)
            .field("sign_in_nonce_ttl_secs", &self.sign_in_nonce_ttl_secs)
            .finish()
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

/// The rental sweeper inside `serve` (`docs/05-coins-and-rentals.md` §6): moves ended rentals to
/// their grace window and then to expired, queueing the chunks they leave.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweeperConfig {
    /// Run the sweeper inside `serve` (`baldosa admin sweep` runs one pass by hand).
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
    /// Upload slots that never completed are deleted this long after they expired.
    pub abandoned_upload_retention_days: u32,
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
}

/// Limits §4: coins. Amounts are integers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoinLimits {
    pub admin_grant_max: i64,
    pub voucher_amount_max: i64,
    pub voucher_max_redemptions_max: i32,
    pub member_balance_max: i64,
    /// Grant memos and voucher notes, in characters.
    pub memo_max: u32,
    pub voucher_code_min: u32,
    pub voucher_code_max: u32,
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
    pub sessions_per_user: u32,
    pub session_lifetime_days: u32,
    pub bui_screen_bytes: usize,
    pub list_page_size: u32,
    pub chunk_document_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: u64,
    pub idempotency_claim_secs: u64,
    pub idempotency_sweep_secs: u64,
    pub search_query_max: u32,
}

/// Limits §7: rate limits.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimits {
    pub auth_google_per_ip: RateLimit,
    pub upload_slots_per_user: RateLimit,
    pub voucher_redeem_per_user: RateLimit,
    pub voucher_redeem_per_ip: RateLimit,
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
        if coins.admin_grant_max < 1
            || coins.voucher_amount_max < 1
            || coins.voucher_max_redemptions_max < 1
            || coins.member_balance_max < coins.admin_grant_max.max(coins.voucher_amount_max)
            || coins.voucher_code_min < 1
            || coins.voucher_code_min > coins.voucher_code_max
            || coins.memo_max < 1
        {
            return invalid(
                "limits.coins: caps must be positive, voucher_code_min ≤ voucher_code_max, and \
                 member_balance_max at least the largest grant or voucher",
            );
        }
        if coins.voucher_code_min > baldosa_core::voucher::GENERATED_CODE_MIN_LEN
            || coins.voucher_code_max < baldosa_core::voucher::GENERATED_CODE_MAX_LEN
        {
            return invalid(&format!(
                "limits.coins: generated voucher codes are {}–{} characters, so voucher_code_min \
                 must be at most {0} and voucher_code_max at least {1}",
                baldosa_core::voucher::GENERATED_CODE_MIN_LEN,
                baldosa_core::voucher::GENERATED_CODE_MAX_LEN,
            ));
        }
        if self.coins.welcome_bonus < 0 || self.coins.welcome_bonus > coins.member_balance_max {
            return invalid("coins.welcome_bonus must be in 0..=limits.coins.member_balance_max");
        }
        if api_ok(&self.limits.api).is_err() {
            return invalid(
                "limits.api: idempotency_key_max_bytes, idempotency_ttl_secs, idempotency_claim_secs, \
                 idempotency_sweep_secs and search_query_max must be positive",
            );
        }
        let rate = &self.limits.rate;
        for limit in [
            rate.auth_google_per_ip,
            rate.upload_slots_per_user,
            rate.voucher_redeem_per_user,
            rate.voucher_redeem_per_ip,
            rate.ui_actions_per_user,
            rate.screens_per_user,
        ] {
            if limit.requests == 0 || limit.per_secs == 0 {
                return invalid("limits.rate entries need positive requests and per_secs");
            }
        }
        let auth = &self.auth;
        if auth.google_issuers.is_empty()
            || auth.jwks_timeout_secs == 0
            || auth.jwks_fallback_cache_secs == 0
            || auth.session_cache_max_entries == 0
            || auth.sign_in_nonce_ttl_secs == 0
        {
            return invalid(
                "auth: google_issuers must not be empty; jwks_timeout_secs, jwks_fallback_cache_secs, \
                 session_cache_max_entries and sign_in_nonce_ttl_secs must be positive",
            );
        }
        if let Some(domain) = &auth.session_cookie_domain
            && !is_cookie_domain(domain)
        {
            return Err(ConfigError::Invalid(format!(
                "auth.session_cookie_domain must be a bare host name such as `ehsandar.dev` (letters, \
                 digits, `.` and `-`; no leading dot, scheme, port or path), got {domain:?}"
            )));
        }
        let api = &self.limits.api;
        if api.sessions_per_user == 0 || api.session_lifetime_days == 0 {
            return invalid(
                "limits.api.sessions_per_user and session_lifetime_days must be positive",
            );
        }
        if auth.session_renew_after_secs >= u64::from(api.session_lifetime_days) * SECS_PER_DAY {
            return invalid(
                "auth.session_renew_after_secs must be shorter than the session lifetime",
            );
        }
        for v in [
            &self.public.min_client_versions.web,
            &self.public.min_client_versions.ios,
        ] {
            if v.parse::<baldosa_ui::AppVersion>().is_err() {
                return Err(ConfigError::Invalid(format!(
                    "public.min_client_versions entries must be `major.minor.patch`, got {v:?}"
                )));
            }
        }
        if !is_origin(&self.public.web_base_url) {
            return Err(ConfigError::Invalid(format!(
                "public.web_base_url must be an http(s) origin without a path, got {:?}",
                self.public.web_base_url
            )));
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

/// A bare cookie `Domain`: `[A-Za-z0-9.-]+`, no leading or trailing dot, no empty label, and no
/// scheme, port or path (those characters are refused by the character set).
fn is_cookie_domain(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && value.split('.').all(|label| !label.is_empty())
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
            |c| c.limits.coins.voucher_code_min = baldosa_core::voucher::GENERATED_CODE_MIN_LEN + 1,
            |c| c.limits.coins.voucher_code_max = baldosa_core::voucher::GENERATED_CODE_MAX_LEN - 1,
            |c| c.pricing.coins_per_day = 0,
            |c| c.pricing.durations_days.clear(),
            |c| c.pricing.durations_days = vec![30, 7],
            |c| c.pricing.durations_days = vec![0, 7],
            |c| c.pricing.durations_days = vec![c.limits.rentals.max_days + 1],
            |c| c.pricing.durations_days = vec![c.limits.rentals.max_paid_ahead_days + 1],
            |c| c.coins.welcome_bonus = -1,
            |c| c.limits.coins.voucher_code_min = c.limits.coins.voucher_code_max + 1,
            |c| c.limits.coins.member_balance_max = c.limits.coins.admin_grant_max - 1,
            |c| c.limits.api.idempotency_ttl_secs = 0,
        ];
        for (i, f) in broken.iter().enumerate() {
            let mut c = Config::defaults().unwrap();
            f(&mut c);
            assert!(c.validate().is_err(), "case {i}");
        }
        // Exactly the generated range is fine.
        let mut c = Config::defaults().unwrap();
        c.limits.coins.voucher_code_min = baldosa_core::voucher::GENERATED_CODE_MIN_LEN;
        c.limits.coins.voucher_code_max = baldosa_core::voucher::GENERATED_CODE_MAX_LEN;
        assert!(c.validate().is_ok());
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
        assert!(c.auth.google_client_ids.is_empty());
        assert!(c.auth.admin_emails.is_empty());
        assert_eq!(c.auth.session_cookie_domain, None);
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
        assert_eq!(c.limits.coins.member_balance_max, 10_000_000_000);
        assert_eq!(c.limits.world.max_width, 4_096);
        assert_eq!(c.limits.api.json_body_bytes, 256 * 1024);
        assert_eq!(
            c.limits.rate.auth_google_per_ip,
            RateLimit {
                requests: 30,
                per_secs: 60
            }
        );
        assert_eq!(c.server.cors_origins, vec!["http://localhost:5173"]);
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
            jail.set_env(
                "BALDOSA_AUTH__GOOGLE_CLIENT_IDS",
                r#"["web.apps.example", "ios.apps.example"]"#,
            );
            jail.set_env("BALDOSA_AUTH__ADMIN_EMAILS", "a@example.com, b@example.com");
            jail.set_env("BALDOSA_AUTH__SESSION_COOKIE_DOMAIN", "api.example.com");
            let c = load_in_jail()?;
            assert_eq!(
                c.auth.google_client_ids,
                vec!["web.apps.example", "ios.apps.example"]
            );
            assert_eq!(c.auth.admin_emails, vec!["a@example.com", "b@example.com"]);
            assert_eq!(
                c.auth.session_cookie_domain.as_deref(),
                Some("api.example.com")
            );
            assert!(!format!("{c:?}").contains("a@example.com"));
            Ok(())
        });
    }

    #[test]
    fn an_empty_cookie_domain_means_host_only() {
        Jail::expect_with(|jail| {
            jail.set_env("BALDOSA_AUTH__SESSION_COOKIE_DOMAIN", "");
            assert_eq!(load_in_jail()?.auth.session_cookie_domain, None);
            jail.set_env("BALDOSA_AUTH__SESSION_COOKIE_DOMAIN", " ehsandar.dev ");
            assert_eq!(
                load_in_jail()?.auth.session_cookie_domain.as_deref(),
                Some("ehsandar.dev")
            );
            Ok(())
        });
    }

    #[test]
    fn cookie_domains_must_be_bare_host_names() {
        let mut c = Config::defaults().unwrap();
        for good in [
            "ehsandar.dev",
            "api.ehsandar.dev",
            "localhost",
            "a-b.example.com",
        ] {
            c.auth.session_cookie_domain = Some(good.into());
            assert!(c.validate().is_ok(), "{good}");
        }
        for bad in [
            ".ehsandar.dev",
            "ehsandar.dev.",
            "ehsandar..dev",
            "ehsandar.dev:443",
            "https://ehsandar.dev",
            "ehsandar.dev/x",
            "ehsandar.dev; Secure",
            "ehs andar.dev",
            "ehsandär.dev",
        ] {
            c.auth.session_cookie_domain = Some(bad.into());
            assert!(
                invalid_message(&c).contains("session_cookie_domain"),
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
        c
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
    fn web_client_id_is_an_accepted_audience() {
        let mut c = Config::defaults().unwrap();
        c.auth.google_client_ids = vec!["ios-id".into()];
        c.auth.google_web_client_id = Some("web-id".into());
        assert_eq!(c.auth.google_audiences(), vec!["ios-id", "web-id"]);
    }

    #[test]
    fn production_rejects_pretty_logs() {
        let mut c = production();
        c.log.format = LogFormat::Pretty;
        assert!(invalid_message(&c).contains("log.format"));
    }
}
