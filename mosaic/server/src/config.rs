//! mosaic's configuration, the `[mosaic]` section of the one configuration tree (kit/docs/app-template.md §4):
//! compiled-in `config/default.toml` under whatever the `baldosa` binary layers over it.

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
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub identity: IdentityConfig,
    pub storage: StorageConfig,
    pub public: PublicConfig,
    pub notifications: NotificationConfig,
    pub activity: ActivityConfig,
    pub bus: bus::Config,
    pub limits: Limits,
}

/// `[storage]`: the `media` crate's S3 settings plus the folder of mosaic's objects (ADR-0039).
#[derive(Debug, Clone, Deserialize)]
pub struct StorageConfig {
    #[serde(flatten)]
    pub s3: media::StorageConfig,
    /// `mosaic/`: every key starts with this.
    pub key_prefix: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicConfig {
    pub cdn_base_url: String,
    /// A URL, or a path on the platform's address as the device knows it.
    pub device_cdn: String,
}

/// `[activity]` (mosaic/docs/boot.md).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityConfig {
    pub touch_secs: i64,
    pub online_secs: i64,
    pub keep_days: i32,
    pub prune_secs: u64,
}

/// `[notifications]` (mosaic/docs/notifications.md).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationConfig {
    pub poll_secs: u32,
    pub battery_poll_secs: u32,
    pub ttl_secs: i64,
    pub keep_days: i32,
    pub prune_secs: u64,
}

/// `[identity]`: identity's internal API, which issues the devices' sessions.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityConfig {
    pub internal_url: String,
    pub service_secret: String,
    pub timeout_secs: u64,
}

impl std::fmt::Debug for IdentityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityConfig")
            .field("internal_url", &self.internal_url)
            .field("service_secret", &"<redacted>")
            .finish_non_exhaustive()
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
    pub api: ApiLimits,
    pub devices: DeviceLimits,
    pub apps: AppLimits,
    pub firmware: FirmwareLimits,
    pub notifications: NotificationLimits,
    pub bus: bus::Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppLimits {
    pub package_bytes: usize,
    /// An app in C, with its icon and signature.
    pub module_bytes: usize,
    pub icon_bytes: usize,
    pub screens: usize,
    /// Named lists of actions, and the steps of one.
    pub actions: usize,
    pub steps: usize,
    /// What an app starts with as saved.
    pub data_bytes: usize,
    pub depth: usize,
    pub name_bytes: usize,
    pub summary_bytes: usize,
    pub per_device: i64,
    /// APIs a package may name as its `server`.
    pub servers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirmwareLimits {
    pub image_bytes: usize,
    pub notes_bytes: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationLimits {
    pub title: usize,
    pub text: usize,
    pub route_bytes: usize,
    pub per_poll: i64,
    pub report_ids: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    pub bui_screen_bytes: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceLimits {
    pub per_person: i64,
    pub name: u32,
    pub firmware: usize,
    pub pairing_ttl_secs: i64,
    pub pairing_attempts: i32,
    pub unpaired_max: i64,
    pub unpaired_days: i32,
}

impl Config {
    /// The compiled-in defaults only (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        let secret = &config.identity.service_secret;
        if config.environment == Environment::Production
            && (secret.len() < 32 || secret.starts_with("dev-"))
        {
            return Err(ConfigError::Invalid(
                "identity.service_secret must be a random secret of 32+ characters in production"
                    .into(),
            ));
        }
        let prefix = &config.storage.key_prefix;
        if !prefix.ends_with('/') || prefix.starts_with('/') {
            return Err(ConfigError::Invalid(
                "storage.key_prefix is `name/` (no leading /, a trailing /)".into(),
            ));
        }
        let a = &config.activity;
        if a.touch_secs < 1 || a.keep_days < 1 || a.prune_secs < 1 {
            return Err(ConfigError::Invalid(
                "activity.touch_secs, .keep_days and .prune_secs are at least 1".into(),
            ));
        }
        // Or devices on battery would look switched off between two polls
        let slowest = config
            .notifications
            .battery_poll_secs
            .max(config.notifications.poll_secs);
        if a.online_secs <= i64::from(slowest) {
            return Err(ConfigError::Invalid(
                "activity.online_secs is more than the slowest notifications poll".into(),
            ));
        }
        let n = &config.notifications;
        if n.poll_secs == 0
            || n.battery_poll_secs == 0
            || n.prune_secs == 0
            || config.limits.notifications.per_poll < 1
        {
            return Err(ConfigError::Invalid(
                "notifications.poll_secs, .battery_poll_secs and .prune_secs, and limits.notifications.per_poll, are at least 1"
                    .into(),
            ));
        }
        // Or one that still waits would be deleted
        if n.ttl_secs < 1 || i64::from(n.keep_days) * 86_400 < n.ttl_secs {
            return Err(ConfigError::Invalid(
                "notifications.ttl_secs is at least 1 and at most notifications.keep_days".into(),
            ));
        }
        config
            .bus
            .validate()
            .and_then(|()| config.limits.bus.validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        Ok(config)
    }

    /// Whether there is a bucket to publish to: in production not before it has real keys.
    pub fn storage_on(&self) -> bool {
        self.environment != Environment::Production
            || self.storage.s3.access_key_id != "baldosa-dev"
    }

    /// Where a package's files are in the bucket: `mosaic/apps/<id>/<file>`.
    pub fn package_key(&self, app: &str, file: &str) -> String {
        format!("{}apps/{app}/{file}", self.storage.key_prefix)
    }

    /// The folder of all packages, for devices.
    pub fn device_packages(&self) -> String {
        self.device_url(&format!("{}apps", self.storage.key_prefix))
    }

    /// Where devices find something in the bucket.
    pub fn device_url(&self, key: &str) -> String {
        format!("{}/{key}", self.public.device_cdn.trim_end_matches('/'))
    }

    /// Where an image of the system is in the bucket.
    pub fn firmware_key(&self, version: i32) -> String {
        format!("{}firmware/{version}/mosaic.bin", self.storage.key_prefix)
    }

    /// Which version of the system devices are offered.
    pub fn latest_firmware_key(&self) -> String {
        format!("{}firmware/latest.json", self.storage.key_prefix)
    }

    /// An app's icon, for browsers and BUI documents.
    pub fn icon_url(&self, app: &str) -> String {
        let cdn = self.public.cdn_base_url.trim_end_matches('/');
        format!("{cdn}/{}", self.package_key(app, "icon.png"))
    }

    /// Hosts whose pictures may use plain http: the local bucket.
    pub fn insecure_media_hosts(&self) -> Vec<String> {
        let host = self.public.cdn_base_url.strip_prefix("http://");
        host.and_then(|rest| rest.split('/').next())
            .map(str::to_owned)
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load_and_production_refuses_the_development_secret() {
        assert_eq!(Config::defaults().unwrap().server.bind, "127.0.0.1:8092");
        let production = Figment::from(Toml::string(DEFAULT_TOML))
            .merge(Toml::string("environment = \"production\""));
        assert!(Config::from_figment(production).is_err());
    }

    #[test]
    fn notifications_are_kept_at_least_as_long_as_they_wait() {
        let with = |toml: &str| {
            let defaults = Figment::from(Toml::string(DEFAULT_TOML));
            Config::from_figment(defaults.merge(Toml::string(toml)))
        };
        assert!(with("notifications.keep_days = 3").is_ok());
        assert!(with("notifications.keep_days = 2").is_err());
        assert!(with("notifications.poll_secs = 0").is_err());
    }
}
