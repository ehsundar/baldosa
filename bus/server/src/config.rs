//! The `bus` app's configuration, the `[bus]` section of the one configuration tree
//! (kit/docs/app-template.md §4): compiled-in `config/default.toml` under whatever the `baldosa` binary
//! layers over it.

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
    /// The bus's upkeep: expired leases and old rows, for every app's part of the bus.
    pub upkeep: bus::UpkeepConfig,
    pub limits: Limits,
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
    pub admin: AdminLimits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    /// Largest request body, in bytes.
    pub body_bytes: usize,
    /// Largest BUI screen document, in bytes.
    pub bui_screen_bytes: usize,
}

/// `[limits.admin]`: the Bus section's lists.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminLimits {
    /// Rows per page of messages, deliveries and the admin log.
    pub page_size: usize,
    /// Topics on the overview, most recently published first.
    pub topics_shown: usize,
    /// Rows of one timeline.
    pub timeline_rows: usize,
}

impl Config {
    /// The compiled-in defaults only (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |m: &str| Err(ConfigError::Invalid(m.to_owned()));
        self.upkeep
            .validate()
            .map_err(|e| ConfigError::Invalid(format!("[upkeep]: {e}")))?;
        let a = &self.limits.admin;
        if a.page_size == 0 || a.topics_shown == 0 || a.timeline_rows == 0 {
            return invalid("every [limits.admin] value must be positive");
        }
        let api = &self.limits.api;
        if api.body_bytes == 0 || api.bui_screen_bytes == 0 {
            return invalid("every [limits.api] value must be positive");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.server.bind, "127.0.0.1:8091");
        assert_eq!(c.environment, Environment::Development);
        assert_eq!(c.upkeep.retention_days, 30);
    }

    #[test]
    fn refuses_an_upkeep_that_cannot_work() {
        let f = Figment::from(Toml::string(DEFAULT_TOML))
            .merge(Toml::string("[upkeep]\nretention_days = 0"));
        assert!(matches!(
            Config::from_figment(f),
            Err(ConfigError::Invalid(_))
        ));
    }
}
