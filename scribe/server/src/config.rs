//! Scribe's configuration, the `[scribe]` section of the one configuration tree (kit/docs/app-template.md §4):
//! compiled-in `config/default.toml` under whatever the `baldosa` binary layers over it.

use std::path::PathBuf;

use figment::{
    Figment,
    providers::{Format, Toml},
};
use serde::Deserialize;

use crate::sound;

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
    pub models: ModelsConfig,
    pub listening: Listening,
    pub sessions: Sessions,
    pub storage: StorageConfig,
    pub bus: bus::Config,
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

/// `[models]`: the files the recognition needs (`src/models.rs`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelsConfig {
    pub dir: PathBuf,
    pub source: String,
}

/// `[listening]`: how speech becomes text (`src/recogniser.rs`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listening {
    pub language: String,
    pub switch_ratio: f32,
    pub switch_after_secs: Vec<u32>,
    pub beam: usize,
    pub idle_secs: u64,
}

/// `[sessions]`: when a session is over that nobody stopped.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sessions {
    pub quiet_secs: i64,
    pub look_secs: u64,
}

/// `[storage]`: the `media` crate's S3 settings plus the folder of scribe's objects (ADR-0039).
#[derive(Debug, Clone, Deserialize)]
pub struct StorageConfig {
    #[serde(flatten)]
    pub s3: media::StorageConfig,
    /// `scribe/`: every key starts with this.
    pub key_prefix: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub listening: ListeningLimits,
    pub recordings: RecordingLimits,
    pub screens: ScreenLimits,
    pub models: ModelLimits,
    pub api: ApiLimits,
    /// What may be published on the bus.
    pub bus: bus::Limits,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListeningLimits {
    pub at_once: usize,
    pub piece_bytes: usize,
    pub answer_secs: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingLimits {
    pub part_bytes: i64,
    pub person_bytes: i64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenLimits {
    pub days: i64,
    pub sessions: i64,
    pub lines: i64,
    pub results: i64,
    pub search_chars: usize,
    pub preview_chars: usize,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelLimits {
    pub file_bytes: u64,
    pub download_secs: u64,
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
        let invalid = |m: &str| Err(ConfigError::Invalid(m.to_owned()));
        if !crate::recogniser::LANGUAGES.contains(&config.listening.language.as_str()) {
            return invalid("listening.language must be one of the model's languages");
        }
        if config.listening.beam == 0
            || config.listening.switch_ratio.is_nan()
            || config.listening.switch_ratio < 1.0
        {
            return invalid("listening.beam and listening.switch_ratio must be at least 1");
        }
        if config.limits.listening.piece_bytes < sound::RATE {
            return invalid("limits.listening.piece_bytes must have room for a second of sound");
        }
        let piece = i64::try_from(config.limits.listening.piece_bytes).unwrap_or(i64::MAX);
        let r = config.limits.recordings;
        if r.part_bytes < piece || r.person_bytes < 0 {
            return invalid("limits.recordings.part_bytes must have room for one piece of sound");
        }
        if config.sessions.quiet_secs < 1 || config.sessions.look_secs < 1 {
            return invalid("every number in [sessions] must be positive");
        }
        let prefix = &config.storage.key_prefix;
        if !prefix.ends_with('/') || prefix.starts_with('/') {
            return invalid("storage.key_prefix is `name/` (no leading /, a trailing /)");
        }
        let s = config.limits.screens;
        if s.days < 1 || s.sessions < 1 || s.lines < 1 || s.results < 1 {
            return invalid("every number in [limits.screens] must be positive");
        }
        Ok(config)
    }

    /// Whether there is a bucket to keep sound in: in production not before it has real keys.
    pub fn storage_on(&self) -> bool {
        self.environment != Environment::Production
            || self.storage.s3.access_key_id != "baldosa-dev"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.server.bind, "127.0.0.1:8094");
        assert_eq!(c.limits.listening.at_once, 1);
    }

    #[test]
    fn refuses_a_language_the_model_has_not() {
        let f = Figment::from(Toml::string(DEFAULT_TOML))
            .merge(Toml::string("[listening]\nlanguage = \"nl\""));
        assert!(matches!(
            Config::from_figment(f),
            Err(ConfigError::Invalid(_))
        ));
    }
}
