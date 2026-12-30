//! Stats' configuration, the `[stats]` section of the one configuration tree (kit/docs/app-template.md §4):
//! compiled-in `config/default.toml` under whatever the `baldosa` binary layers over it.

use bui_server::ratelimit::RateLimit;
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
    pub shown: Shown,
    pub bus: bus::Config,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub trust_cf_connecting_ip: bool,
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

/// `[shown]`: what the screens count.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    /// "Stayed past their first 30 days".
    pub first_days: i32,
    /// Days in the chart of tiles going up.
    pub chart_days: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub events: EventLimits,
    pub api: ApiLimits,
    /// What may be published on the bus.
    pub bus: bus::Limits,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventLimits {
    pub per_request: usize,
    /// Per address.
    pub visitors: RateLimit,
    /// Per person.
    pub members: RateLimit,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    pub bui_screen_bytes: usize,
}

impl Config {
    /// The compiled-in defaults only (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        if config.shown.first_days < 1 || config.shown.chart_days < 1 {
            return Err(ConfigError::Invalid(
                "every [shown] value must be positive".to_owned(),
            ));
        }
        if config.limits.events.per_request == 0 {
            return Err(ConfigError::Invalid(
                "limits.events.per_request must be positive".to_owned(),
            ));
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.server.bind, "127.0.0.1:8093");
        assert_eq!(c.shown.first_days, 30);
    }

    #[test]
    fn refuses_an_empty_chart() {
        let f = Figment::from(Toml::string(DEFAULT_TOML))
            .merge(Toml::string("[shown]\nchart_days = 0"));
        assert!(matches!(
            Config::from_figment(f),
            Err(ConfigError::Invalid(_))
        ));
    }
}
