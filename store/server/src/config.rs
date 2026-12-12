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
    pub seller: SellerConfig,
    pub invoices: InvoicesConfig,
    #[serde(default)]
    pub subscribers: BTreeMap<String, SubscriberConfig>,
    pub bus: bus::Config,
    pub limits: Limits,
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
    pub bus: bus::Limits,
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
        let config: Self = figment.extract().map_err(Box::new)?;
        config.check()?;
        Ok(config)
    }

    /// Whether this process runs in production.
    pub fn production(&self) -> bool {
        self.environment == Environment::Production
    }

    fn check(&self) -> Result<(), ConfigError> {
        let bad = |m: String| Err(ConfigError::Invalid(m));
        if self.production() {
            if self.log.format == LogFormat::Pretty {
                return bad("production logs must be json".into());
            }
            if self.payments.provider == ProviderKind::Dev {
                return bad("the dev payment provider is refused in production".into());
            }
            if let Some((id, _)) = self.subscribers.iter().find(|(_, s)| s.secret.is_empty()) {
                return bad(format!("subscriber {id} has no secret"));
            }
        }
        if self.payments.provider == ProviderKind::Stripe
            && (self.stripe.secret_key.is_empty() || self.stripe.webhook_secret.is_empty())
        {
            return bad("the stripe provider needs [stripe] secret_key and webhook_secret".into());
        }
        if self.limits.events.pull_lag_secs
            <= i64::try_from(self.bus.handler_timeout_secs).unwrap_or(i64::MAX)
        {
            return bad(
                "limits.events.pull_lag_secs must be longer than bus.handler_timeout_secs".into(),
            );
        }
        let s = &self.limits.stripe;
        // Stripe accepts Checkout Session lifetimes from 30 minutes to 24 hours.
        if !(1_800..=86_400).contains(&s.session_expires_secs) {
            return bad("limits.stripe.session_expires_secs must be 1800 to 86400".into());
        }
        for c in self
            .payments
            .currencies
            .iter()
            .chain([&self.payments.default_currency])
            .chain(self.payments.country_currency.values())
        {
            if currency::exponent(c).is_none() {
                return bad(format!("unknown currency {c:?} in [payments]"));
            }
        }
        if !self
            .payments
            .currencies
            .contains(&self.payments.default_currency)
        {
            return bad("[payments] default_currency must be one of currencies".into());
        }
        for (c, factor) in &self.coins.per_major_unit {
            if currency::exponent(c).is_none() {
                return bad(format!("unknown currency {c:?} in [coins] per_major_unit"));
            }
            if currency::Factor::parse(factor).is_none() {
                return bad(format!(
                    "[coins] per_major_unit.{c} must be a positive decimal string"
                ));
            }
        }
        for (id, s) in &self.subscribers {
            if !is_word(id) || id == STORE_GRANT_PREFIX {
                return bad(format!("{id:?} cannot be a subscriber id"));
            }
            if !s.internal_url.starts_with("http://") && !s.internal_url.starts_with("https://") {
                return bad(format!("subscriber {id}: internal_url must be http(s)"));
            }
        }
        if self.invoices.prefix.is_empty()
            || !self
                .invoices
                .prefix
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return bad("[invoices] prefix must be upper-case letters and digits".into());
        }
        self.bus
            .validate()
            .and_then(|()| self.limits.bus.validate())
            .and_then(|()| self.limits.events.retry().validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        Ok(())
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
    fn production_refuses_the_dev_provider() {
        let f = Figment::from(Toml::string(DEFAULT_TOML))
            .merge(("environment", "production"))
            .merge(("log.format", "json"));
        let e = Config::from_figment(f).unwrap_err().to_string();
        assert!(e.contains("dev payment provider"), "{e}");
    }
}
