//! Layered configuration: compiled-in `config/default.toml`, an optional TOML file, then `MESSAGING_*`
//! environment variables (and `DATABASE_URL`). See the header of `default.toml`.
//!
//! Like the store's, a broken part is a [`Problem`] that switches that part off (an app that may not
//! send, identity's events refused) and is logged and shown on the admin overview; only what makes the
//! whole service unsafe is refused at start-up.

use std::{collections::BTreeMap, path::Path};

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::Deserialize;

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");
pub const ENV_PREFIX: &str = "MESSAGING_";

/// Shortest secret accepted in production.
pub const MIN_SECRET_CHARS: usize = 16;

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
    pub identity: IdentityConfig,
    pub cms: CmsConfig,
    #[serde(default)]
    pub apps: BTreeMap<String, AppConfig>,
    /// External channels by name (`email`): which connector sends them.
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelConfig>,
    #[serde(default)]
    pub connectors: BTreeMap<String, ConnectorConfig>,
    /// Consent defaults: category (`service`, `invitation`, `marketing`) → channel → on.
    #[serde(default)]
    pub categories: BTreeMap<String, BTreeMap<String, bool>>,
    pub bus: bus::Config,
    pub limits: Limits,
    /// What is wrong with a part of the configuration ([`Config::problems`]); filled in when loading.
    #[serde(skip)]
    problems: Vec<Problem>,
}

/// A part of messaging a configuration problem switches off (or degrades).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Calls to identity (person facts): planning retries until it is fixed.
    Identity,
    /// Identity's `user.*` events: refused (identity retries them).
    IdentityEvents,
    /// The CMS's `document.*` events: refused (the CMS retries them).
    CmsEvents,
    /// One app: its requests are refused.
    App(String),
    /// One external channel: switched off, its dispatches skipped.
    Channel(String),
    /// Something degraded but working; the message says what.
    Degraded(&'static str),
}

/// One configuration problem, logged at start-up and listed on the admin overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub part: Part,
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.part {
            Part::Identity => write!(f, "identity: {}", self.message),
            Part::IdentityEvents => write!(f, "identity events: {}", self.message),
            Part::CmsEvents => write!(f, "CMS events: {}", self.message),
            Part::App(id) => write!(f, "app {id}: {}", self.message),
            Part::Channel(c) => write!(f, "channel {c}: {}", self.message),
            Part::Degraded(what) => write!(f, "{what}: {}", self.message),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub internal_bind: String,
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

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityConfig {
    pub internal_url: String,
    pub service_secret: String,
    pub events_secret: String,
}

impl std::fmt::Debug for IdentityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityConfig")
            .field("internal_url", &self.internal_url)
            .field("service_secret", &"<redacted>")
            .field("events_secret", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmsConfig {
    pub secret: String,
}

impl std::fmt::Debug for CmsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CmsConfig")
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// One external channel.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelConfig {
    /// A `[connectors.*]` name; empty: off.
    pub connector: String,
    /// Email: the From header.
    #[serde(default)]
    pub from: String,
    /// Email: Reply-To; empty: none.
    #[serde(default)]
    pub reply_to: String,
    /// Staging: may a `dev` connector serve this channel in production?
    #[serde(default)]
    pub allow_dev_in_production: bool,
}

/// A connector, by kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConnectorConfig {
    /// Keeps what would be sent (`dev_outbox`).
    Dev,
}

/// An app that may request messages.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    /// Shared HMAC key (`MESSAGING_APPS__<ID>__SECRET`). Empty: not connected.
    pub secret: String,
    /// Patterns of the message templates it may request (`baldosa.*`).
    pub templates: Vec<String>,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("secret", &"<redacted>")
            .field("templates", &self.templates)
            .finish()
    }
}

impl AppConfig {
    /// Whether `template` matches one of the app's patterns (`*` alone, an exact id, or `<prefix>.*`).
    pub fn may_request(&self, template: &str) -> bool {
        self.templates.iter().any(|p| pattern_matches(p, template))
    }
}

/// `*`, an exact id, or `<prefix>.*` (anything under the prefix).
pub fn pattern_matches(pattern: &str, id: &str) -> bool {
    pattern == "*"
        || pattern == id
        || pattern
            .strip_suffix(".*")
            .is_some_and(|prefix| id.strip_prefix(prefix).is_some_and(|r| r.starts_with('.')))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub messaging: MessagingLimits,
    pub api: ApiLimits,
    pub admin: AdminLimits,
    pub bus: bus::Limits,
}

/// `[limits.messaging]` (docs/14-limits.md).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagingLimits {
    pub recipients_per_request: usize,
    pub params_bytes: usize,
    pub param_text_chars: usize,
    pub params_per_template: usize,
    pub non_transactional_per_person_per_day: i64,
    pub invitations_per_person: i64,
    pub invitation_window_days: i64,
    pub inbox_page_size: i64,
    pub inbox_poll_secs: u64,
    pub max_delay_days: i64,
    pub idempotency_key_chars: usize,
    pub signature_tolerance_secs: u64,
    pub identity_timeout_secs: u64,
    pub connector_timeout_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    pub internal_body_bytes: usize,
    pub bui_screen_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: i64,
    pub idempotency_claim_secs: i64,
    pub idempotency_sweep_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminLimits {
    pub page_size: i64,
    pub search_chars: usize,
}

/// `[a-z][a-z0-9_]*`: an app id.
pub fn is_word(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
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

    /// The defaults with `toml` layered over them (tests and tools), checked like a real load.
    pub fn with_overrides(toml: &str) -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)).merge(Toml::string(toml)))
    }

    fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let mut config: Self = figment.extract().map_err(Box::new)?;
        config.fatal()?;
        config.assess();
        Ok(config)
    }

    pub fn production(&self) -> bool {
        self.environment == Environment::Production
    }

    /// The host of `public_origin` (`ehsandar.dev`): links there are our own.
    pub fn public_host(&self) -> &str {
        self.public_origin
            .split_once("://")
            .map_or("", |(_, rest)| rest.split('/').next().unwrap_or(""))
    }

    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Records a problem (also for tests that build a config by hand).
    pub fn add_problem(&mut self, part: Part, message: impl Into<String>) {
        self.problems.push(Problem {
            part,
            message: message.into(),
        });
    }

    fn has_problem(&self, part: &Part) -> bool {
        self.problems.iter().any(|p| &p.part == part)
    }

    /// A connected app (`None`: unknown, or switched off by a problem).
    pub fn app(&self, id: &str) -> Option<&AppConfig> {
        self.apps
            .get(id)
            .filter(|_| !self.has_problem(&Part::App(id.to_owned())))
    }

    /// The secret checking identity's events, when that link is on.
    pub fn identity_events_secret(&self) -> Option<&str> {
        (!self.has_problem(&Part::IdentityEvents)).then_some(self.identity.events_secret.as_str())
    }

    /// The secret checking the CMS's events, when that link is on.
    pub fn cms_secret(&self) -> Option<&str> {
        (!self.has_problem(&Part::CmsEvents)).then_some(self.cms.secret.as_str())
    }

    /// A channel that is on: its configuration and connector's name (`None`: off, unknown or switched
    /// off by a problem).
    pub fn channel(&self, name: &str) -> Option<(&ChannelConfig, &str)> {
        let c = self.channels.get(name)?;
        if c.connector.is_empty() || self.has_problem(&Part::Channel(name.to_owned())) {
            return None;
        }
        Some((c, c.connector.as_str()))
    }

    /// Whether `category` may use `channel` for someone without a `preferences` row. Transactional
    /// messages always may; anything unlisted may not.
    pub fn consent_default(&self, category: &str, channel: &str) -> bool {
        category == "transactional"
            || self
                .categories
                .get(category)
                .and_then(|c| c.get(channel))
                .copied()
                .unwrap_or(false)
    }

    /// Whether calls to identity can be made.
    pub fn identity_available(&self) -> bool {
        !self.has_problem(&Part::Identity)
    }

    /// Logs every problem once (`tracing::error!`); call after logging is set up.
    pub fn log_problems(&self) {
        for p in &self.problems {
            tracing::error!(problem = %p, "configuration problem; this part is unavailable or degraded");
        }
    }

    /// What makes the whole service unsafe: refused at start-up.
    fn fatal(&self) -> Result<(), ConfigError> {
        let bad = |m: String| Err(ConfigError::Invalid(m));
        // The internal API trusts signatures on loopback only; never expose it.
        let loopback = |addr: &str| {
            addr.parse::<std::net::SocketAddr>()
                .is_ok_and(|a| a.ip().is_loopback())
                || addr.starts_with("localhost:")
        };
        if !loopback(&self.server.internal_bind) {
            return bad(format!(
                "server.internal_bind must be a loopback address, not {}",
                self.server.internal_bind
            ));
        }
        if self.production() && !loopback(&self.server.bind) {
            return bad(format!(
                "server.bind must be a loopback address in production (the gateway adds sign-in), not {}",
                self.server.bind
            ));
        }
        if !self.public_origin.starts_with("https://") || self.public_host().is_empty() {
            return bad(format!(
                "public_origin must be an https origin (BUI links are https only), not {:?}",
                self.public_origin
            ));
        }
        for (name, c) in &self.channels {
            if crate::templates::Channel::parse(name)
                .is_none_or(|ch| ch == crate::templates::Channel::Inbox)
            {
                return bad(format!("[channels.{name}]: not an external channel"));
            }
            if !c.connector.is_empty() && !self.connectors.contains_key(&c.connector) {
                return bad(format!(
                    "[channels.{name}] connector {:?} is not in [connectors]",
                    c.connector
                ));
            }
        }
        for (category, channels) in &self.categories {
            let known = matches!(category.as_str(), "service" | "invitation" | "marketing");
            if !known || channels.keys().any(|c| !self.channels.contains_key(c)) {
                return bad(format!(
                    "[categories.{category}]: categories are service, invitation and marketing, each naming configured channels"
                ));
            }
        }
        let m = &self.limits.messaging;
        if m.recipients_per_request == 0
            || m.inbox_page_size <= 0
            || m.inbox_poll_secs == 0
            || m.params_bytes == 0
        {
            return bad("limits.messaging: recipients_per_request, inbox_page_size, inbox_poll_secs and params_bytes must be positive".into());
        }
        self.bus
            .validate()
            .and_then(|()| self.limits.bus.validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        Ok(())
    }

    /// Why `secret` cannot be used, if it cannot: empty, or (in production) a development value or too
    /// short.
    fn secret_problem(&self, secret: &str) -> Option<String> {
        if secret.is_empty() {
            Some("the secret is empty".into())
        } else if self.production() && secret.starts_with("dev-") {
            Some("a development secret is refused in production".into())
        } else if self.production() && secret.chars().count() < MIN_SECRET_CHARS {
            Some(format!(
                "the secret is shorter than {MIN_SECRET_CHARS} characters"
            ))
        } else {
            None
        }
    }

    /// Problems of one part: recorded (and the part switched off), never fatal.
    fn assess(&mut self) {
        let mut problems = Vec::new();
        let mut add = |part: Part, message: String| problems.push(Problem { part, message });
        if self.production() && self.log.format == LogFormat::Pretty {
            add(
                Part::Degraded("logging"),
                "production logs must be json; using json".into(),
            );
            self.log.format = LogFormat::Json;
        }
        if let Some(why) = self.secret_problem(&self.identity.service_secret) {
            add(Part::Identity, format!("[identity] service_secret: {why}"));
        }
        if !self.identity.internal_url.starts_with("http://")
            && !self.identity.internal_url.starts_with("https://")
        {
            add(
                Part::Identity,
                "[identity] internal_url must be http(s)".into(),
            );
        }
        if let Some(why) = self.secret_problem(&self.identity.events_secret) {
            add(
                Part::IdentityEvents,
                format!("[identity] events_secret: {why}"),
            );
        }
        if let Some(why) = self.secret_problem(&self.cms.secret) {
            add(Part::CmsEvents, format!("[cms] secret: {why}"));
        }
        for (name, c) in &self.channels {
            let dev = self.connectors.get(&c.connector) == Some(&ConnectorConfig::Dev);
            if self.production() && dev && !c.allow_dev_in_production {
                add(
                    Part::Channel(name.clone()),
                    "the dev connector is refused in production (allow_dev_in_production for staging)"
                        .into(),
                );
            }
        }
        for (id, a) in &self.apps {
            let why = if !is_word(id) {
                Some(format!("{id:?} cannot be an app id"))
            } else if a.templates.is_empty() {
                Some("templates lists no pattern".to_owned())
            } else {
                self.secret_problem(&a.secret)
            };
            if let Some(why) = why {
                add(Part::App(id.clone()), why);
            }
        }
        self.problems = problems;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.server.bind, "127.0.0.1:8088");
        assert_eq!(c.server.internal_bind, "127.0.0.1:8089");
        assert_eq!(c.public_host(), "ehsandar.dev");
        assert!(c.problems().is_empty(), "{:?}", c.problems());
        assert!(
            c.app("baldosa")
                .unwrap()
                .may_request("baldosa.rental-expiring")
        );
        assert!(!c.app("baldosa").unwrap().may_request("platform.invitation"));
    }

    #[test]
    fn patterns() {
        assert!(pattern_matches("*", "a.b"));
        assert!(pattern_matches("a.*", "a.b"));
        assert!(!pattern_matches("a.*", "ab.c"));
        assert!(!pattern_matches("a.*", "a"));
        assert!(pattern_matches("a.b", "a.b"));
    }

    #[test]
    fn development_secrets_switch_links_off_in_production() {
        let c = Config::with_overrides("environment = \"production\"").unwrap();
        assert!(!c.identity_available());
        assert!(c.identity_events_secret().is_none());
        assert!(c.cms_secret().is_none());
        assert!(c.app("baldosa").is_none());
        assert_eq!(c.log.format, LogFormat::Json);
        let ok = Config::with_overrides(
            r#"
            environment = "production"
            [log]
            format = "json"
            [identity]
            service_secret = "test-identity-service-secret"
            events_secret = "test-identity-events-secret"
            [cms]
            secret = "test-cms-app-secret"
            [apps.baldosa]
            secret = "test-baldosa-app-secret"
            [channels.email]
            connector = "dev"
            allow_dev_in_production = true
            "#,
        )
        .unwrap();
        assert!(ok.problems().is_empty(), "{:?}", ok.problems());
        assert!(c.channel("email").is_none(), "dev is refused in production");
        assert!(ok.channel("email").is_some(), "unless allowed (staging)");
    }

    #[test]
    fn consent_defaults() {
        let c = Config::defaults().unwrap();
        assert!(c.consent_default("transactional", "email"));
        assert!(c.consent_default("service", "email"));
        assert!(c.consent_default("invitation", "email"));
        assert!(!c.consent_default("marketing", "email"));
        assert!(!c.consent_default("service", "sms"));
    }

    #[test]
    fn unsafe_settings_are_refused() {
        for bad in [
            "[channels.email]\nconnector = \"nope\"",
            "[channels.inbox]\nconnector = \"dev\"",
            "[categories.transactional]\nemail = false",
            "[server]\ninternal_bind = \"0.0.0.0:8089\"",
            "public_origin = \"http://localhost:8000\"",
            "environment = \"production\"\n[server]\nbind = \"0.0.0.0:8088\"",
        ] {
            assert!(Config::with_overrides(bad).is_err(), "{bad}");
        }
    }
}
