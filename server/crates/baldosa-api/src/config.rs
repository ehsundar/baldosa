//! Layered configuration: compiled-in `server/config/default.toml`, an optional TOML file, then
//! `BALDOSA_*` environment variables (and `DATABASE_URL`). See the header of `default.toml`.
//!
//! Every cap from `docs/14-limits.md` is a typed field of [`Limits`]; code never hard-codes them.

use std::path::Path;

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

/// The defaults, compiled in so the binary always has a complete configuration.
pub const DEFAULT_TOML: &str = include_str!("../../../config/default.toml");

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
    /// Enables the dev-only sign-in endpoint. Never set in production.
    #[serde(deserialize_with = "lenient_bool")]
    pub dev_auth: bool,
    pub server: ServerConfig,
    pub log: LogConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub public: PublicConfig,
    pub grid: GridConfig,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub cors_origins: Vec<String>,
    pub cors_max_age_secs: u64,
    pub config_cache_secs: u64,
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
}

impl std::fmt::Debug for DatabaseConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("url", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .field("acquire_timeout_secs", &self.acquire_timeout_secs)
            .field("migrate_on_start", &self.migrate_on_start)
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
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicConfig {
    pub cdn_base_url: String,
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
}

/// Limits §7: rate limits.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimits {
    pub auth_google_per_ip: RateLimit,
    pub upload_slots_per_user: RateLimit,
    pub voucher_redeem_per_user: RateLimit,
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
        let rate = &self.limits.rate;
        for limit in [
            rate.auth_google_per_ip,
            rate.upload_slots_per_user,
            rate.voucher_redeem_per_user,
            rate.ui_actions_per_user,
            rate.screens_per_user,
        ] {
            if limit.requests == 0 || limit.per_secs == 0 {
                return invalid("limits.rate entries need positive requests and per_secs");
            }
        }
        for origin in &self.server.cors_origins {
            if axum::http::HeaderValue::from_str(origin).is_err() {
                return Err(ConfigError::Invalid(format!(
                    "server.cors_origins contains an invalid origin: {origin}"
                )));
            }
        }
        Ok(())
    }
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
    fn defaults_match_the_limits_doc() {
        let c = Config::defaults().unwrap();
        assert!(!c.dev_auth);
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
}
