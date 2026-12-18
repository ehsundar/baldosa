//! Finexito's configuration, the `[finexito]` section of the one configuration tree (kit/docs/app-template.md §4):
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
    /// The bus (ADR-0027, `bus/docs/bus.md`): pub/sub, retries and schedules in this database.
    pub bus: bus::Config,
    /// The link to the CMS (ADR-0029): task descriptions are CMS documents.
    pub cms: CmsConfig,
    /// The loopback listener the CMS calls (`/internal/cms/events`); the gateway never routes it.
    pub internal: InternalConfig,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InternalConfig {
    pub bind: String,
}

/// `[cms]`: the link to the CMS (cms/docs/content-templates.md §9).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmsConfig {
    /// HMAC key shared with the CMS (`finexito.cms.secret`, the CMS's `cms.apps.finexito.secret`):
    /// events from it and calls to it. Empty switches the link off (descriptions are kept here and
    /// sent once it is on); a development value in production does too.
    pub secret: String,
    /// The CMS's internal API.
    pub internal_url: String,
    /// How often descriptions not yet in the CMS, and deleted tasks' documents, are looked for.
    pub sweep_secs: u64,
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
            .field("sweep_secs", &self.sweep_secs)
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
    pub todos: TodoLimits,
    pub text: TextLimits,
    pub api: ApiLimits,
    pub admin: AdminLimits,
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
    /// A signed event further than this from now is refused.
    pub signature_tolerance_secs: u64,
    /// Descriptions (and deleted documents) handled per sweep.
    pub sweep_batch: i64,
    /// A description still waiting this long is queued again by the sweep.
    pub resync_after_secs: i64,
}

/// The admin screens (`src/admin.rs`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminLimits {
    /// People listed on `/admin/people`, newest first.
    pub people_shown: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoLimits {
    pub max_projects: i64,
    pub max_sections_per_project: i64,
    pub max_open_tasks_per_project: i64,
    pub max_labels: i64,
    pub max_project_depth: i32,
    pub max_task_depth: i32,
}

/// Lengths in characters (Unicode code points).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextLimits {
    pub project_name: usize,
    pub section_name: usize,
    pub task_content: usize,
    pub task_description: usize,
    pub label_name: usize,
    pub quick_add: usize,
    pub search: usize,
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

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.check()?;
        Ok(config)
    }

    fn check(&self) -> Result<(), ConfigError> {
        let loopback = self
            .internal
            .bind
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|a| a.ip().is_loopback());
        if !loopback {
            return Err(ConfigError::Invalid(
                "internal.bind must be a loopback address".into(),
            ));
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
        assert_eq!(c.limits.todos.max_task_depth, 4);
        assert_eq!(c.server.bind, "127.0.0.1:8083");
    }
}
