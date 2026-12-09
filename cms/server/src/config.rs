//! Layered configuration: compiled-in `config/default.toml`, an optional TOML file, then `CMS_*`
//! environment variables (and `DATABASE_URL`). See the header of `default.toml`.

use std::path::Path;

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::Deserialize;

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");
pub const ENV_PREFIX: &str = "CMS_";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file {0} does not exist")]
    MissingFile(String),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub environment: Environment,
    pub public_origin: String,
    pub server: ServerConfig,
    pub log: LogConfig,
    pub database: DatabaseConfig,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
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
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub content: ContentLimits,
    pub api: ApiLimits,
}

/// Lengths in characters (Unicode code points) unless named in bytes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentLimits {
    pub blocks_per_page: usize,
    pub markdown_chars: usize,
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    pub bui_screen_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: i64,
    pub idempotency_claim_secs: i64,
}

impl Config {
    /// The compiled-in defaults only (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    /// Defaults, then `file`, then the environment.
    pub fn load(file: Option<&Path>) -> Result<Self, ConfigError> {
        let mut figment = Figment::from(Toml::string(DEFAULT_TOML));
        if let Some(path) = file {
            if !path.exists() {
                return Err(ConfigError::MissingFile(path.display().to_string()));
            }
            figment = figment.merge(Toml::file(path));
        }
        figment = figment.merge(Env::prefixed(ENV_PREFIX).split("__"));
        if let Ok(url) = std::env::var("DATABASE_URL") {
            figment = figment.merge(("database.url", url));
        }
        Self::from_figment(figment)
    }

    fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.check()?;
        Ok(config)
    }

    fn check(&self) -> Result<(), ConfigError> {
        if self.environment == Environment::Production && self.log.format == LogFormat::Pretty {
            return Err(ConfigError::Invalid("production logs must be json".into()));
        }
        if !self.public_origin.starts_with("https://") || self.public_origin.ends_with('/') {
            return Err(ConfigError::Invalid(
                "public_origin is https://<host> without a trailing / (BUI links are https only)"
                    .into(),
            ));
        }
        Ok(())
    }

    /// The public origin's host (`ehsandar.dev`, `localhost:8000`): `https` links to it are trusted.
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
        assert_eq!(c.public_host(), "ehsandar.dev");
    }
}
