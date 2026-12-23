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
    pub limits: Limits,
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
        Ok(config)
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
}
