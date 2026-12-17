//! Layered configuration: compiled-in `config/default.toml`, an optional TOML file, then `STORE_*`
//! environment variables (and `DATABASE_URL`). See the header of `default.toml`.

use std::{collections::BTreeMap, path::Path, time::Duration};

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::Deserialize;

use crate::currency;

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");
pub const ENV_PREFIX: &str = "STORE_";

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

/// Which payment provider takes money.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// A local Pay / Fail page (refused in production).
    Dev,
    /// Stripe Checkout (phase 2).
    Stripe,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Stripe => "stripe",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub environment: Environment,
    pub public_url: String,
    pub server: ServerConfig,
    pub log: LogConfig,
    pub database: DatabaseConfig,
    pub payments: PaymentsConfig,
    pub stripe: StripeConfig,
    pub coins: CoinsConfig,
    pub catalogue: CatalogueConfig,
    pub seller: SellerConfig,
    pub invoices: InvoicesConfig,
    #[serde(default)]
    pub subscribers: BTreeMap<String, SubscriberConfig>,
    /// Messaging (ADR-0030): receipts through `deliver.messaging`.
    pub messaging: MessagingConfig,
    pub bus: bus::Config,
    pub limits: Limits,
    /// What is wrong with a part of the configuration ([`Config::problems`]); filled in when loading.
    #[serde(skip)]
    problems: Vec<Problem>,
}

/// A part of the store a configuration problem takes down (or degrades).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Paying with money: checkout answers `payments_unavailable`, product pages offer no money price.
    Payments,
    /// One app: unhealthy, its products off sale, deliveries to it retried, its calls refused.
    Subscriber(String),
    /// Something degraded but working (a value clamped or dropped); the message says what.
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
            Part::Payments => write!(f, "payments: {}", self.message),
            Part::Subscriber(id) => write!(f, "subscriber {id}: {}", self.message),
            Part::Degraded(what) => write!(f, "{what}: {}", self.message),
        }
    }
}

/// Shortest subscriber secret accepted in production.
pub const MIN_SECRET_CHARS: usize = 16;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub internal_bind: String,
    /// Read the client's address from `CF-Connecting-IP` (per-address rate limits). Only where every
    /// request comes through the Cloudflare Tunnel (production), so the header cannot be forged.
    pub trust_cf_connecting_ip: bool,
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
pub struct PaymentsConfig {
    pub provider: ProviderKind,
    pub currencies: Vec<String>,
    pub default_currency: String,
    #[serde(default)]
    pub country_currency: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StripeConfig {
    pub secret_key: String,
    pub webhook_secret: String,
    pub invoice_creation: bool,
    /// Stripe's API (`https://api.stripe.com`; a fake in tests).
    pub api_base: String,
}

impl std::fmt::Debug for StripeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StripeConfig")
            .field("secret_key", &"<redacted>")
            .field("invoice_creation", &self.invoice_creation)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoinsConfig {
    /// Coins per major unit of a currency, as a decimal string.
    pub per_major_unit: BTreeMap<String, String>,
}

/// Where plans and products come from (docs/20-store.md §3.2).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogueConfig {
    /// The repository's `store/catalogue.json` is the source of truth (`store catalogue apply`): the
    /// admin editor shows plans and products but does not change them.
    pub from_repo: bool,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SellerConfig {
    pub name: String,
    pub address: Vec<String>,
    pub email: String,
    pub tax_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvoicesConfig {
    pub prefix: String,
    pub sequence_digits: usize,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriberConfig {
    pub internal_url: String,
    pub secret: String,
}

/// `[messaging]`: the link to messaging (docs/23-messaging.md §7.1), for receipts.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagingConfig {
    /// HMAC key shared with messaging (`STORE_MESSAGING__SECRET`, messaging's
    /// `MESSAGING_APPS__STORE__SECRET`). Empty switches the link off; a development value in
    /// production does too.
    pub secret: String,
    /// Messaging's internal listener.
    pub internal_url: String,
    pub timeout_secs: u64,
}

impl MessagingConfig {
    pub fn enabled(&self, production: bool) -> bool {
        !self.secret.is_empty() && !(production && self.secret.starts_with("dev-"))
    }

    /// The client `deliver.messaging` posts with.
    pub fn client(&self) -> Result<messaging_client::Client, messaging_client::ClientError> {
        messaging_client::Client::new(messaging_client::Settings {
            app: "store".into(),
            secret: self.secret.clone(),
            internal_url: self.internal_url.clone(),
            timeout_secs: self.timeout_secs.max(1),
        })
    }
}

impl std::fmt::Debug for MessagingConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagingConfig")
            .field("secret", &"<redacted>")
            .field("internal_url", &self.internal_url)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

impl std::fmt::Debug for SubscriberConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubscriberConfig")
            .field("internal_url", &self.internal_url)
            .field("secret", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub shop: ShopLimits,
    pub events: EventLimits,
    pub wallet: WalletLimits,
    pub admin: AdminLimits,
    pub api: ApiLimits,
    pub stripe: StripeLimits,
    pub rate: RateLimits,
    pub bus: bus::Limits,
}

/// Rate limits (in-process, [`crate::ratelimit`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimits {
    /// `wallet.voucher.redeem` attempts per member.
    pub voucher_redeem_per_user: crate::ratelimit::RateLimit,
    /// `wallet.voucher.redeem` attempts per client address (IPv6 by `/64`), when it is known.
    pub voucher_redeem_per_ip: crate::ratelimit::RateLimit,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StripeLimits {
    pub webhook_tolerance_secs: i64,
    pub session_expires_secs: i64,
    pub timeout_secs: u64,
    pub reconcile_secs: u64,
    pub reconcile_after_secs: i64,
    pub reconcile_batch: i64,
    pub event_retry_base_ms: u64,
    pub event_retry_max_ms: u64,
    pub event_max_attempts: u32,
}

impl StripeLimits {
    /// The retry policy of the `payments` subscription (Stripe calls that fail are retried).
    pub fn retry(&self) -> bus::Retry {
        bus::Retry::exponential(
            Duration::from_millis(self.event_retry_base_ms),
            Duration::from_millis(self.event_retry_max_ms),
        )
        .max_attempts(self.event_max_attempts)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShopLimits {
    pub product_json_bytes: usize,
    pub grants_per_product: usize,
    pub prices_per_product: usize,
    pub quantity_max: i64,
    pub price_max_minor: i64,
    pub coin_price_max: i64,
    pub sku_chars: usize,
    pub slug_chars: usize,
    pub name_chars: usize,
    pub description_chars: usize,
    pub display_bytes: usize,
    pub display_lines: usize,
    pub pending_orders_per_user: i64,
    pub return_path_chars: usize,
    pub home_products_per_plan: usize,
    pub orders_page_size: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventLimits {
    pub max_attempts: u32,
    pub retry_base_ms: u64,
    pub retry_max_ms: u64,
    pub timeout_secs: u64,
    pub response_bytes: usize,
    pub signature_tolerance_secs: i64,
    pub grant_types_refresh_secs: u64,
    pub dead_scan_secs: u64,
    pub pull_page_size: i64,
    pub pull_lag_secs: i64,
    pub dead_scan_batch: i64,
}

impl EventLimits {
    /// The retry policy of every `deliver.<app>` subscription.
    pub fn retry(&self) -> bus::Retry {
        bus::Retry::exponential(
            Duration::from_millis(self.retry_base_ms),
            Duration::from_millis(self.retry_max_ms),
        )
        .max_attempts(self.max_attempts)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletLimits {
    pub hold_max: i64,
    pub hold_ttl_secs: u64,
    pub balance_max: i64,
    pub admin_grant_max: i64,
    pub app_grant_max: i64,
    pub voucher_amount_max: i64,
    pub voucher_redemptions_max: i64,
    pub voucher_days_max: i64,
    pub voucher_code_chars: usize,
    pub memo_chars: usize,
    pub idempotency_key_chars: usize,
    pub history_shown: i64,
    pub import_batch_max: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminLimits {
    pub page_size: i64,
    pub audit_entries: i64,
    pub sales_days: i64,
    pub search_chars: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiLimits {
    pub body_bytes: usize,
    /// Largest request body on the internal listener (a ledger import batch fits).
    pub internal_body_bytes: usize,
    pub bui_screen_bytes: usize,
    pub idempotency_key_max_bytes: usize,
    pub idempotency_ttl_secs: i64,
    pub idempotency_claim_secs: i64,
    pub idempotency_sweep_secs: u64,
}

/// `[a-z][a-z0-9_]*`: an app id (subscriber) or one segment of a grant type.
pub fn is_word(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Grant types the store owns itself.
pub const STORE_GRANT_PREFIX: &str = "wallet";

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
        let mut config: Self = figment.extract().map_err(Box::new)?;
        config.fatal()?;
        config.assess();
        Ok(config)
    }

    /// The defaults with `toml` layered over them (tests and tools), checked like a real load.
    pub fn with_overrides(toml: &str) -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)).merge(Toml::string(toml)))
    }

    /// Whether this process runs in production.
    pub fn production(&self) -> bool {
        self.environment == Environment::Production
    }

    /// What is wrong with parts of the configuration (each part keeps working or fails on its own).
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

    /// Whether paying with money works (no [`Part::Payments`] problem).
    pub fn payments_available(&self) -> bool {
        !self.problems.iter().any(|p| p.part == Part::Payments)
    }

    /// Why payments are unavailable, for people.
    pub fn payments_problem(&self) -> Option<&str> {
        self.problems
            .iter()
            .find(|p| p.part == Part::Payments)
            .map(|p| p.message.as_str())
    }

    /// Why subscriber `id` is switched off, if it is.
    pub fn subscriber_problem(&self, id: &str) -> Option<&str> {
        self.problems
            .iter()
            .find(|p| p.part == Part::Subscriber(id.to_owned()))
            .map(|p| p.message.as_str())
    }

    /// Logs every problem once (`tracing::error!`); call after logging is set up.
    pub fn log_problems(&self) {
        for p in &self.problems {
            tracing::error!(problem = %p, "configuration problem; this part is unavailable or degraded");
        }
    }

    /// Problems that make the whole service unsafe or impossible to run: refused at start-up.
    fn fatal(&self) -> Result<(), ConfigError> {
        let bad = |m: String| Err(ConfigError::Invalid(m));
        // The internal API trusts signatures from apps on loopback only; never expose it.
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
        for (name, l) in [
            (
                "voucher_redeem_per_user",
                self.limits.rate.voucher_redeem_per_user,
            ),
            (
                "voucher_redeem_per_ip",
                self.limits.rate.voucher_redeem_per_ip,
            ),
        ] {
            if l.requests == 0 || l.per_secs == 0 {
                return bad(format!(
                    "limits.rate.{name} needs positive requests and per_secs"
                ));
            }
        }
        // The bus runs everything; without valid settings nothing works.
        self.bus
            .validate()
            .and_then(|()| self.limits.bus.validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        Ok(())
    }

    /// Problems of one part: recorded (and the part made unavailable, or the value clamped), never fatal.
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
        // Payments.
        if self.production() && self.payments.provider == ProviderKind::Dev {
            add(
                Part::Payments,
                "the dev payment provider is refused in production".into(),
            );
        }
        if self.payments.provider == ProviderKind::Stripe {
            if self.stripe.secret_key.is_empty() || self.stripe.webhook_secret.is_empty() {
                add(
                    Part::Payments,
                    "the stripe provider needs [stripe] secret_key and webhook_secret".into(),
                );
            }
            // Stripe accepts Checkout Session lifetimes from 30 minutes to 24 hours.
            if !(1_800..=86_400).contains(&self.limits.stripe.session_expires_secs) {
                add(
                    Part::Payments,
                    "limits.stripe.session_expires_secs must be 1800 to 86400".into(),
                );
            }
        }
        let unknown: Vec<String> = self
            .payments
            .currencies
            .iter()
            .filter(|c| currency::exponent(c).is_none())
            .cloned()
            .collect();
        if !unknown.is_empty() {
            add(
                Part::Degraded("currencies"),
                format!("unknown currencies {unknown:?} in [payments] currencies are not offered"),
            );
            self.payments
                .currencies
                .retain(|c| currency::exponent(c).is_some());
        }
        let currencies = self.payments.currencies.clone();
        self.payments
            .country_currency
            .retain(|_, c| currencies.contains(c));
        if self.payments.currencies.is_empty() {
            add(
                Part::Payments,
                "[payments] currencies lists no known currency".into(),
            );
        } else if !self
            .payments
            .currencies
            .contains(&self.payments.default_currency)
        {
            let first = self.payments.currencies[0].clone();
            add(
                Part::Degraded("currencies"),
                format!(
                    "[payments] default_currency {:?} is not one of currencies; using {first:?}",
                    self.payments.default_currency
                ),
            );
            self.payments.default_currency = first;
        }
        // Coins: a bad factor only refuses `"coin": "auto:<that currency>"` when a product is saved.
        let bad_factors: Vec<String> = self
            .coins
            .per_major_unit
            .iter()
            .filter(|(c, f)| {
                currency::exponent(c).is_none() || currency::Factor::parse(f).is_none()
            })
            .map(|(c, _)| c.clone())
            .collect();
        for c in bad_factors {
            add(
                Part::Degraded("coins"),
                format!(
                    "[coins] per_major_unit.{c} is not a positive decimal for a known currency; auto coin prices from {c} are refused"
                ),
            );
            self.coins.per_major_unit.remove(&c);
        }
        // Subscribers: each one on its own.
        for (id, s) in &self.subscribers {
            let why = if !is_word(id) || id == STORE_GRANT_PREFIX {
                Some(format!("{id:?} cannot be a subscriber id"))
            } else if !s.internal_url.starts_with("http://")
                && !s.internal_url.starts_with("https://")
            {
                Some("internal_url must be http(s)".to_owned())
            } else if s.secret.is_empty() {
                Some("the secret is empty".to_owned())
            } else if self.production() && s.secret.chars().count() < MIN_SECRET_CHARS {
                Some(format!(
                    "the secret is shorter than {MIN_SECRET_CHARS} characters"
                ))
            } else {
                None
            };
            if let Some(why) = why {
                add(Part::Subscriber(id.clone()), why);
            }
        }
        if self.production() && !self.messaging.enabled(true) {
            add(
                Part::Degraded("receipts"),
                "[messaging] secret is empty or a development one; no receipts are sent".into(),
            );
        }
        // Seller details are printed on invoices; invoices still render without them.
        if self.production() && self.seller.name.trim().is_empty() {
            add(
                Part::Degraded("invoices"),
                "[seller] name is empty; invoices show no seller name".into(),
            );
        }
        let prefix_ok = !self.invoices.prefix.is_empty()
            && self
                .invoices
                .prefix
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !prefix_ok {
            add(
                Part::Degraded("invoices"),
                format!(
                    "[invoices] prefix {:?} must be upper-case letters and digits; using INV",
                    self.invoices.prefix
                ),
            );
            self.invoices.prefix = "INV".into();
        }
        if !(1..=12).contains(&self.invoices.sequence_digits) {
            add(
                Part::Degraded("invoices"),
                "[invoices] sequence_digits must be 1 to 12; using 6".into(),
            );
            self.invoices.sequence_digits = 6;
        }
        // Retry and limit sanity: clamped to a safe value.
        let handler = i64::try_from(self.bus.handler_timeout_secs).unwrap_or(i64::MAX / 2);
        if self.limits.events.pull_lag_secs <= handler {
            let safe = handler + 30;
            add(
                Part::Degraded("event feed"),
                format!(
                    "limits.events.pull_lag_secs ({}) must be longer than bus.handler_timeout_secs ({handler}); using {safe}",
                    self.limits.events.pull_lag_secs
                ),
            );
            self.limits.events.pull_lag_secs = safe;
        }
        if let Err(e) = self.limits.events.retry().validate() {
            add(
                Part::Degraded("deliveries"),
                format!("[limits.events] retries: {e}; using 5 s doubling to 1 h, 50 attempts"),
            );
            self.limits.events.retry_base_ms = 5_000;
            self.limits.events.retry_max_ms = 3_600_000;
            self.limits.events.max_attempts = 50;
        }
        if let Err(e) = self.limits.stripe.retry().validate() {
            add(
                Part::Degraded("stripe events"),
                format!("[limits.stripe] retries: {e}; using 5 s doubling to 10 min, 30 attempts"),
            );
            self.limits.stripe.event_retry_base_ms = 5_000;
            self.limits.stripe.event_retry_max_ms = 600_000;
            self.limits.stripe.event_max_attempts = 30;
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
        assert_eq!(c.server.bind, "127.0.0.1:8085");
        assert_eq!(c.server.internal_bind, "127.0.0.1:8086");
        assert_eq!(c.payments.provider, ProviderKind::Dev);
        assert_eq!(c.subscribers["baldosa"].secret, "dev-baldosa-store-secret");
    }

    #[test]
    fn a_broken_part_is_a_problem_not_a_crash() {
        let c = Config::with_overrides(
            r#"
            environment = "production"
            [payments]
            provider = "dev"
            [subscribers.baldosa]
            secret = "short"
            [coins.per_major_unit]
            usd = "nope"
            [limits.events]
            pull_lag_secs = 1
            "#,
        )
        .unwrap();
        assert!(!c.payments_available());
        assert_eq!(c.log.format, LogFormat::Json);
        assert!(c.subscriber_problem("baldosa").is_some());
        assert!(!c.coins.per_major_unit.contains_key("usd"));
        assert!(c.limits.events.pull_lag_secs > 60);
        assert!(c.problems().len() >= 5, "{:?}", c.problems());
    }

    #[test]
    fn exposing_the_internal_listener_is_fatal() {
        let e = Config::with_overrides("[server]\ninternal_bind = \"0.0.0.0:8086\"")
            .unwrap_err()
            .to_string();
        assert!(e.contains("loopback"), "{e}");
        assert!(Config::defaults().unwrap().problems().is_empty());
    }
}
