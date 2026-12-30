//! The `[messaging]` section of the one configuration tree (kit/docs/app-template.md §4): the compiled-in
//! `config/default.toml` under whatever the `baldosa` binary layers over it.

use std::collections::BTreeMap;

use bui_server::ratelimit::RateLimit;
use figment::{
    Figment,
    providers::{Format, Toml},
};
use serde::Deserialize;

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");

/// Shortest secret accepted in production.
pub const MIN_SECRET_CHARS: usize = 16;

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
    pub public_origin: String,
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub identity: IdentityConfig,
    pub unsubscribe: UnsubscribeConfig,
    pub contact: ContactConfig,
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
    /// One app: its requests are refused (dead deliveries of `messaging.requests`).
    App(String),
    /// One external channel: switched off, its dispatches skipped.
    Channel(String),
    /// Unsubscribe links: without them, non-transactional emails are not sent.
    Unsubscribe,
    /// One connector's webhooks: refused (the provider retries them).
    Webhooks(String),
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
            Part::App(id) => write!(f, "app {id}: {}", self.message),
            Part::Channel(c) => write!(f, "channel {c}: {}", self.message),
            Part::Unsubscribe => write!(f, "unsubscribe links: {}", self.message),
            Part::Webhooks(c) => write!(f, "webhooks of {c}: {}", self.message),
            Part::Degraded(what) => write!(f, "{what}: {}", self.message),
        }
    }
}

/// `[contact]`: "Write to us" ([`crate::contact`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactConfig {
    /// Everyone with this role hears that somebody wrote.
    pub alert_role: String,
    /// The page an email's footer sends people to, under `public_origin`.
    pub help_path: String,
}

/// `[limits.messaging.contact]`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactLimits {
    pub chars: usize,
    pub about_chars: usize,
    pub device_chars: usize,
    /// Messages of one person, and of one address nobody is signed in from.
    pub people: RateLimit,
    pub visitors: RateLimit,
    pub keep_days: i64,
    pub prune_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub internal_bind: String,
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

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityConfig {
    pub internal_url: String,
    pub service_secret: String,
}

impl std::fmt::Debug for IdentityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityConfig")
            .field("internal_url", &self.internal_url)
            .field("service_secret", &"<redacted>")
            .finish()
    }
}

/// Unsubscribe links (messaging/docs/messaging.md §6).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsubscribeConfig {
    /// HMAC key of the tokens (`messaging.unsubscribe.secret`). Empty: no links, so no
    /// non-transactional email.
    pub secret: String,
}

impl std::fmt::Debug for UnsubscribeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsubscribeConfig")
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
    /// Email: the From header, unless `senders` names the message's app.
    #[serde(default)]
    pub from: String,
    /// Email: the From header per app (the template's prefix: `baldosa`, `platform`).
    #[serde(default)]
    pub senders: BTreeMap<String, String>,
    /// Email: Reply-To; empty: none.
    #[serde(default)]
    pub reply_to: String,
    /// Staging: may a `dev` connector serve this channel in production?
    #[serde(default)]
    pub allow_dev_in_production: bool,
    /// Staging: when not empty, only these user ids are sent to; everyone else's dispatch is skipped.
    #[serde(default)]
    pub allow_only: Vec<uuid::Uuid>,
    /// Keep the provider's `opened` and `clicked` events (off: they are answered and dropped).
    #[serde(default)]
    pub track: bool,
    /// Campaigns: messages a second this channel's campaign messages are paced at, below the
    /// provider's rate limit so transactional messages keep room (messaging/docs/messaging.md §9).
    #[serde(default = "one")]
    pub bulk_per_second: u32,
}

fn one() -> u32 {
    1
}

/// A connector, by kind.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConnectorConfig {
    /// Keeps what would be sent (`dev_outbox`).
    Dev,
    /// Resend's HTTPS API (email).
    Resend(ResendConfig),
    /// A bus message for mosaic (device).
    Mosaic,
}

impl ConnectorConfig {
    /// Whether it can serve `channel`.
    fn serves(&self, channel: &str) -> bool {
        match self {
            Self::Dev => true,
            Self::Resend(_) => channel == "email",
            Self::Mosaic => channel == "device",
        }
    }
}

/// `kind = "resend"`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResendConfig {
    /// `messaging.connectors.<NAME>.api_key`. Empty: the channel it serves is off.
    pub api_key: String,
    /// The webhook's signing secret (`whsec_…`, `messaging.connectors.<NAME>.webhook_secret`). Empty:
    /// its webhooks are refused.
    #[serde(default)]
    pub webhook_secret: String,
    pub base_url: String,
}

impl std::fmt::Debug for ResendConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResendConfig")
            .field("api_key", &"<redacted>")
            .field("webhook_secret", &"<redacted>")
            .field("base_url", &self.base_url)
            .finish()
    }
}

/// An app that may request messages.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    /// Patterns of the message templates it may request (`tiles.*`).
    pub templates: Vec<String>,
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

/// `[limits.messaging]` (tiles/docs/limits.md).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagingLimits {
    pub contact: ContactLimits,
    pub recipients_per_request: usize,
    pub params_bytes: usize,
    pub address_chars: usize,
    pub param_text_chars: usize,
    pub params_per_template: usize,
    pub non_transactional_per_person_per_day: i64,
    pub invitations_per_person: i64,
    pub invitation_window_days: i64,
    pub inbox_page_size: i64,
    pub inbox_poll_secs: u64,
    pub max_delay_days: i64,
    pub identity_timeout_secs: u64,
    pub connector_timeout_secs: u64,
    pub unsubscribe_token_days: i64,
    pub outbox_link_secs: i64,
    pub webhook_body_bytes: usize,
    pub webhook_tolerance_secs: u64,
    pub provider_events_days: i64,
    pub provider_events_prune_secs: u64,
    /// Messages that went to an address instead of a person are deleted after this many days.
    pub address_messages_days: i64,
    /// Campaigns: people requested per bus delivery (one page of the audience).
    pub campaign_batch_size: i64,
    /// Campaigns: most user ids pasted as an audience.
    pub campaign_ids_max: usize,
    pub device: DeviceLimits,
}

/// `[limits.messaging.device]`: what a notification may hold, agreed with mosaic's firmware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceLimits {
    pub app_chars: usize,
    pub route_bytes: usize,
    pub title_chars: usize,
    pub text_chars: usize,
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
    pub note_chars: usize,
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

    /// The defaults with `toml` layered over them (tests and tools), checked like a real load.
    pub fn with_overrides(toml: &str) -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)).merge(Toml::string(toml)))
    }

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let mut config: Self = figment.extract().map_err(Box::new)?;
        config.fatal()?;
        config.assess();
        Ok(config)
    }

    pub fn production(&self) -> bool {
        self.environment == Environment::Production
    }

    /// Where an email's footer sends people who need something.
    pub fn help_url(&self) -> String {
        format!(
            "{}{}",
            self.public_origin.trim_end_matches('/'),
            self.contact.help_path
        )
    }

    /// The host of `public_origin` (`baldosa.app`): links there are our own.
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

    /// A channel that is on: its configuration and connector's name (`None`: off, unknown or switched
    /// off by a problem).
    pub fn channel(&self, name: &str) -> Option<(&ChannelConfig, &str)> {
        let c = self.channels.get(name)?;
        if c.connector.is_empty() || self.has_problem(&Part::Channel(name.to_owned())) {
            return None;
        }
        Some((c, c.connector.as_str()))
    }

    /// The secret signing unsubscribe links, when they are on.
    pub fn unsubscribe_secret(&self) -> Option<&str> {
        (!self.has_problem(&Part::Unsubscribe)).then_some(self.unsubscribe.secret.as_str())
    }

    /// The connector `name`'s webhook secret, when its webhooks are on.
    pub fn webhook_secret(&self, name: &str) -> Option<&str> {
        match self.connectors.get(name)? {
            ConnectorConfig::Resend(r) if !self.has_problem(&Part::Webhooks(name.to_owned())) => {
                Some(r.webhook_secret.as_str())
            }
            _ => None,
        }
    }

    /// The From header of `channel` for a message of `app`.
    pub fn sender_for(&self, channel: &str, app: &str) -> Option<&str> {
        let c = self.channels.get(channel)?;
        Some(c.senders.get(app).unwrap_or(&c.from).as_str()).filter(|f| !f.is_empty())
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
            if let Some((app, _)) = c
                .senders
                .iter()
                .find(|(app, from)| !is_word(app) || from.trim().is_empty())
            {
                return bad(format!(
                    "[channels.{name}.senders] {app:?}: an app id and a From address"
                ));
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
            || m.unsubscribe_token_days <= 0
            || m.outbox_link_secs <= 0
            || m.webhook_body_bytes == 0
            || m.provider_events_days <= 0
            || m.provider_events_prune_secs == 0
            || m.address_messages_days <= 0
            || m.campaign_batch_size <= 0
            || m.campaign_ids_max == 0
            || m.device.app_chars == 0
            || m.device.route_bytes == 0
            || m.device.title_chars == 0
            || m.device.text_chars == 0
        {
            return bad("limits.messaging: recipients_per_request, inbox_page_size, inbox_poll_secs, params_bytes, unsubscribe_token_days, outbox_link_secs, webhook_body_bytes, provider_events_days, provider_events_prune_secs, address_messages_days, campaign_batch_size, campaign_ids_max and every device cap must be positive".into());
        }
        if let Some((name, _)) = self.channels.iter().find(|(_, c)| c.bulk_per_second == 0) {
            return bad(format!(
                "[channels.{name}] bulk_per_second must be positive"
            ));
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
        if let Some(why) = self.secret_problem(&self.unsubscribe.secret) {
            add(Part::Unsubscribe, format!("[unsubscribe] secret: {why}"));
        }
        for (name, c) in &self.channels {
            let connector = self.connectors.get(&c.connector);
            let dev = connector == Some(&ConnectorConfig::Dev);
            if self.production() && dev && !c.allow_dev_in_production {
                add(
                    Part::Channel(name.clone()),
                    "the dev connector is refused in production (allow_dev_in_production for staging)"
                        .into(),
                );
            }
            if let Some(ConnectorConfig::Resend(r)) = connector {
                let https = r.base_url.starts_with("https://");
                if r.api_key.is_empty() {
                    add(
                        Part::Channel(name.clone()),
                        format!("[connectors.{}] api_key is empty", c.connector),
                    );
                } else if !https && (self.production() || !r.base_url.starts_with("http://")) {
                    add(
                        Part::Channel(name.clone()),
                        format!("[connectors.{}] base_url must be https", c.connector),
                    );
                }
            }
            if connector.is_some_and(|k| !k.serves(name)) {
                add(
                    Part::Channel(name.clone()),
                    format!("the connector {} does not serve this channel", c.connector),
                );
            }
            let email = name == crate::templates::Channel::Email.as_str();
            if self.production() && email && c.from.trim().is_empty() && !c.connector.is_empty() {
                add(Part::Channel(name.clone()), "from is empty".into());
            }
        }
        for (name, k) in &self.connectors {
            let used = self.channels.values().any(|c| &c.connector == name);
            if let ConnectorConfig::Resend(r) = k
                && used
            {
                let why = if r.webhook_secret.is_empty() {
                    Some("the webhook secret is empty".to_owned())
                } else if !r.webhook_secret.starts_with("whsec_") {
                    Some("the webhook secret must be the provider's whsec_… value".to_owned())
                } else {
                    None
                };
                if let Some(why) = why {
                    add(Part::Webhooks(name.clone()), why);
                }
            }
        }
        for (id, a) in &self.apps {
            let why = if !is_word(id) {
                Some(format!("{id:?} cannot be an app id"))
            } else if a.templates.is_empty() {
                Some("templates lists no pattern".to_owned())
            } else {
                None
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
        assert_eq!(c.public_host(), "baldosa.app");
        assert!(c.problems().is_empty(), "{:?}", c.problems());
        assert!(c.app("tiles").unwrap().may_request("tiles.rental-expiring"));
        assert!(!c.app("tiles").unwrap().may_request("platform.invitation"));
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
        assert!(
            c.app("tiles").is_some(),
            "apps need no secret: the bus is the link"
        );
        assert!(c.unsubscribe_secret().is_none());
        let ok = Config::with_overrides(
            r#"
            environment = "production"
            [identity]
            service_secret = "test-identity-service-secret"
            [unsubscribe]
            secret = "test-unsubscribe-secret"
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
    fn resend_needs_its_key_and_webhook_secret() {
        let on = "[channels.email]\nconnector = \"resend\"\n";
        let c = Config::with_overrides(on).unwrap();
        assert!(c.channel("email").is_none(), "no api key: off");
        assert!(
            c.webhook_secret("resend").is_none(),
            "no webhook secret: refused"
        );
        let c = Config::with_overrides(&format!(
            "{on}[connectors.resend]\napi_key = \"re_x\"\nwebhook_secret = \"whsec_dGVzdA==\"\n"
        ))
        .unwrap();
        assert!(c.problems().is_empty(), "{:?}", c.problems());
        assert_eq!(c.webhook_secret("resend"), Some("whsec_dGVzdA=="));
        assert!(c.webhook_secret("dev").is_none());
        let bad = Config::with_overrides(&format!(
            "{on}[connectors.resend]\napi_key = \"re_x\"\nwebhook_secret = \"plain\"\nbase_url = \"ftp://x\"\n"
        ))
        .unwrap();
        assert!(bad.channel("email").is_none());
        assert!(bad.webhook_secret("resend").is_none());
    }

    #[test]
    fn consent_defaults() {
        let c = Config::defaults().unwrap();
        assert!(c.consent_default("transactional", "email"));
        assert!(c.consent_default("service", "email"));
        assert!(c.consent_default("invitation", "email"));
        assert!(!c.consent_default("marketing", "email"));
        assert!(!c.consent_default("service", "sms"));
        assert!(c.consent_default("transactional", "device"));
        assert!(c.consent_default("service", "device"));
        assert!(!c.consent_default("invitation", "device"));
        assert!(!c.consent_default("marketing", "device"));
    }

    #[test]
    fn a_connector_serves_its_own_channel() {
        let c = Config::with_overrides("environment = \"production\"").unwrap();
        assert!(c.channel("device").is_some(), "on in production too");
        let c = Config::with_overrides("[channels.device]\nconnector = \"resend\"").unwrap();
        assert!(c.channel("device").is_none());
        let c = Config::with_overrides("[channels.email]\nconnector = \"mosaic\"").unwrap();
        assert!(c.channel("email").is_none());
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
            "[channels.email.senders]\nBaldosa = \"x <x@y.z>\"",
            "[channels.email.senders]\ntiles = \"\"",
        ] {
            assert!(Config::with_overrides(bad).is_err(), "{bad}");
        }
    }
}
