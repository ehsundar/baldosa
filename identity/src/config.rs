//! Layered configuration: compiled-in `config/default.toml`, an optional TOML file, then `IDENTITY_*`
//! environment variables (and `DATABASE_URL`). See the header of `default.toml`.

use std::{collections::BTreeMap, path::Path};

use figment::{
    Figment,
    providers::{Env, Format, Toml},
};
use serde::{Deserialize, Deserializer};

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");
pub const ENV_PREFIX: &str = "IDENTITY_";
pub const SECS_PER_DAY: i64 = 86_400;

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
    pub dev_auth: bool,
    pub server: ServerConfig,
    pub log: LogConfig,
    pub database: DatabaseConfig,
    pub google: GoogleConfig,
    pub signing: SigningConfig,
    pub limits: Limits,
    pub apps: BTreeMap<String, AppConfig>,
    /// Roles every new user gets (ADR-0023): normally `member`, the customer-facing permissions.
    pub default_roles: Vec<String>,
    /// Roles: named sets of permission patterns (ADR-0023).
    pub roles: BTreeMap<String, RoleConfig>,
    /// People created before they sign in (ADR-0031).
    pub people: PeopleConfig,
    /// The bus (ADR-0027): `user.*` events and their deliveries to subscribers.
    pub bus: bus::Config,
    /// Services told about people (`user.*`), signed and retried on the bus.
    #[serde(default)]
    pub subscribers: BTreeMap<String, SubscriberConfig>,
}

/// People who never signed in (ADR-0031).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeopleConfig {
    /// People who never signed in are erased this many days after they were created; 0 keeps them.
    pub never_signed_in_erase_days: i64,
    /// How often the erasure runs, in seconds.
    pub erase_interval_secs: u64,
}

/// A service that receives identity's events (docs/16-identity.md §14).
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriberConfig {
    /// Where events are POSTed, signed (`Identity-Signature`), e.g. `http://127.0.0.1:8089/internal/identity/events`.
    pub events_url: String,
    /// The shared HMAC key (`IDENTITY_SUBSCRIBERS__<ID>__SECRET`). Empty: not connected.
    #[serde(default)]
    pub secret: String,
    /// Topic patterns it wants (`user.*`).
    #[serde(deserialize_with = "list")]
    pub topics: Vec<String>,
}

impl SubscriberConfig {
    /// Whether events are delivered: a secret is set, and not a development one in production.
    pub fn connected(&self, environment: Environment) -> bool {
        !self.secret.is_empty()
            && !(environment == Environment::Production && self.secret.starts_with("dev-"))
    }
}

impl std::fmt::Debug for SubscriberConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubscriberConfig")
            .field("events_url", &self.events_url)
            .field("topics", &self.topics)
            .finish_non_exhaustive()
    }
}

/// A role: what it is for, and the permission patterns it grants (`baldosa.rental.create`,
/// `cms.admin.*`, `*`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleConfig {
    pub description: String,
    pub permissions: Vec<String>,
}

/// `*`, or dotted lower-case words (`[a-z][a-z0-9_]*`), optionally ending in `.*` (the same grammar
/// as `bui_server::permissions::is_pattern`).
pub fn is_permission_pattern(s: &str) -> bool {
    if s == "*" {
        return true;
    }
    let body = s.strip_suffix(".*").unwrap_or(s);
    !body.is_empty()
        && body.split('.').all(|w| {
            w.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && w.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub bind: String,
    pub internal_bind: String,
    pub public_origin: String,
    pub client_ip_header: String,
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
pub struct GoogleConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_url: String,
    pub token_url: String,
    #[serde(deserialize_with = "list")]
    pub issuers: Vec<String>,
    pub timeout_secs: u64,
    pub token_leeway_secs: u64,
}

impl GoogleConfig {
    pub fn is_configured(&self) -> bool {
        !self.client_id.is_empty() && !self.client_secret.is_empty()
    }
}

impl std::fmt::Debug for GoogleConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigningConfig {
    pub private_key: String,
    #[serde(deserialize_with = "list")]
    pub previous_public_keys: Vec<String>,
}

impl std::fmt::Debug for SigningConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningConfig")
            .field("private_key", &"<redacted>")
            .field("previous_public_keys", &self.previous_public_keys)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub session_lifetime_days: i64,
    pub session_renew_after_secs: i64,
    pub sessions_per_user: i64,
    pub login_flow_ttl_secs: i64,
    pub auth_code_ttl_secs: i64,
    pub access_token_ttl_secs: i64,
    pub native_session_lifetime_days: i64,
    pub verify_cache_secs: u64,
    pub verify_cache_max_entries: usize,
    pub email_max: usize,
    pub name_max: usize,
    pub return_to_max: usize,
    pub state_max: usize,
    pub form_body_max_bytes: usize,
    pub user_agent_max: usize,
    pub cookie_max_age_days: i64,
    pub admin_page_size: i64,
    pub admin_recent: i64,
    pub admin_search_max: usize,
    pub admin_screen_bytes: usize,
    /// People one app may create before they sign in, per rolling day (ADR-0031).
    pub people_created_per_app_per_day: i64,
    /// Largest page of `GET /internal/users`.
    pub internal_users_page: i64,
    /// Signed requests to subscribers: timeout of one delivery.
    pub event_timeout_secs: u64,
    /// The bus's caps (payload, header, name, key and error sizes).
    pub bus: bus::Limits,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub name: String,
    pub path_prefix: String,
    #[serde(deserialize_with = "list")]
    pub sign_in_methods: Vec<String>,
    #[serde(default)]
    pub skip_chooser: bool,
    #[serde(default, deserialize_with = "list")]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub service_secret: String,
    /// The app's API through the gateway, for the admin site; `<path_prefix>/api` when unset.
    #[serde(default)]
    pub api: Option<String>,
    /// May create people before they sign in (`POST /internal/users`, ADR-0031).
    #[serde(default)]
    pub create_people: bool,
    /// May page through people's ids (`GET /internal/users`), for audiences.
    #[serde(default)]
    pub list_people: bool,
}

impl AppConfig {
    /// Where the admin site finds the app's API (and its section at `<api>/v1/admin`).
    pub fn api_path(&self) -> String {
        self.api
            .clone()
            .unwrap_or_else(|| format!("{}/api", self.path_prefix))
    }
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("name", &self.name)
            .field("path_prefix", &self.path_prefix)
            .field("sign_in_methods", &self.sign_in_methods)
            .field("skip_chooser", &self.skip_chooser)
            .field("redirect_uris", &self.redirect_uris)
            .field("api", &self.api)
            .field("create_people", &self.create_people)
            .field("list_people", &self.list_people)
            .finish_non_exhaustive()
    }
}

/// A list from TOML, or from an env var as a JSON array or a comma-separated string.
fn list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flexible {
        List(Vec<String>),
        Str(String),
    }
    Ok(match Flexible::deserialize(d)? {
        Flexible::List(v) => v,
        Flexible::Str(s) if s.trim().starts_with('[') => {
            serde_json::from_str(&s).map_err(serde::de::Error::custom)?
        }
        Flexible::Str(s) => s
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
            .collect(),
    })
}

impl Config {
    /// The compiled-in defaults alone (tests).
    pub fn defaults() -> Result<Self, ConfigError> {
        Self::from_figment(Figment::from(Toml::string(DEFAULT_TOML)))
    }

    pub fn load(file: Option<&Path>) -> Result<Self, ConfigError> {
        let mut figment = Figment::from(Toml::string(DEFAULT_TOML));
        if let Some(path) = file {
            if !path.exists() {
                return Err(ConfigError::MissingFile(path.display().to_string()));
            }
            figment = figment.merge(Toml::file(path));
        }
        figment = figment
            .merge(Env::prefixed(ENV_PREFIX).ignore(&["CONFIG"]).split("__"))
            .merge(
                Env::raw()
                    .only(&["DATABASE_URL"])
                    .map(|_| "database.url".into()),
            );
        Self::from_figment(figment)
    }

    fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.validate()?;
        Ok(config)
    }

    /// Whether cookies get `Secure` and the `__Host-` prefix (an https public origin).
    pub fn secure_origin(&self) -> bool {
        self.server.public_origin.starts_with("https://")
    }

    /// The token issuer: `<public_origin>/auth`.
    pub fn issuer(&self) -> String {
        format!("{}/auth", self.server.public_origin)
    }

    pub fn app(&self, id: &str) -> Option<&AppConfig> {
        self.apps.get(id)
    }

    /// Sign-in methods actually available for `app`, in its order.
    pub fn methods_for(&self, app: &AppConfig) -> Vec<&'static str> {
        app.sign_in_methods
            .iter()
            .filter_map(|m| match m.as_str() {
                "google" if self.google.is_configured() => Some("google"),
                "dev" if self.dev_auth => Some("dev"),
                _ => None,
            })
            .collect()
    }

    /// The permission patterns `roles` grant inside `app` (`*`, or patterns starting with
    /// `<app>.`), sorted and without duplicates: what the gateway sends that app. Unknown roles
    /// (removed from the config since they were granted) grant nothing.
    pub fn permissions_for(&self, roles: &[String], app: &str) -> Vec<String> {
        let prefix = format!("{app}.");
        let mut out: Vec<String> = roles
            .iter()
            .filter_map(|r| self.roles.get(r))
            .flat_map(|r| r.permissions.iter())
            .filter(|p| *p == "*" || p.starts_with(&prefix))
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        for (name, role) in &self.roles {
            if !crate::repo::is_role_name(name) {
                return invalid(format!(
                    "role name {name:?} must be `name` or `app.name` in lower-case words"
                ));
            }
            for p in &role.permissions {
                let app = p.split('.').next().unwrap_or("");
                if !is_permission_pattern(p) || (p != "*" && !self.apps.contains_key(app)) {
                    return invalid(format!(
                        "roles.{name}: {p:?} must be `*` or a pattern starting with a registered app id"
                    ));
                }
            }
        }
        for r in &self.default_roles {
            if !self.roles.contains_key(r) {
                return invalid(format!("default_roles names an undefined role {r:?}"));
            }
        }
        let origin = &self.server.public_origin;
        let rest = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"));
        match rest {
            Some(host) if !host.is_empty() && !host.contains('/') => {}
            _ => {
                return invalid(format!(
                    "server.public_origin must be a bare http(s) origin, not {origin:?}"
                ));
            }
        }
        for (id, app) in &self.apps {
            if id.is_empty()
                || !id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                return invalid(format!(
                    "app id {id:?} must be lower-case letters, digits and '-'"
                ));
            }
            if !app.path_prefix.starts_with('/')
                || app.path_prefix.len() < 2
                || app.path_prefix.ends_with('/')
            {
                return invalid(format!("apps.{id}.path_prefix must look like /name"));
            }
            if let Some(api) = &app.api
                && (!api.starts_with('/') || api.starts_with("//") || api.ends_with('/'))
            {
                return invalid(format!("apps.{id}.api must look like /path"));
            }
            for m in &app.sign_in_methods {
                if m != "google" && m != "dev" {
                    return invalid(format!("apps.{id}: unknown sign-in method {m:?}"));
                }
            }
            for uri in &app.redirect_uris {
                if uri.is_empty() || uri.contains(char::is_whitespace) || !uri.contains(':') {
                    return invalid(format!("apps.{id}: redirect URI {uri:?} is not absolute"));
                }
            }
        }
        for (id, sub) in &self.subscribers {
            if !sub.events_url.starts_with("http://") && !sub.events_url.starts_with("https://") {
                return invalid(format!(
                    "subscribers.{id}.events_url must be an http(s) URL"
                ));
            }
            if sub.topics.is_empty() || !sub.topics.iter().all(|t| bus::is_pattern(t)) {
                return invalid(format!(
                    "subscribers.{id}.topics must be topic patterns like \"user.*\""
                ));
            }
        }
        if self.people.never_signed_in_erase_days < 0 || self.people.erase_interval_secs == 0 {
            return invalid(
                "people.never_signed_in_erase_days must be ≥ 0 and erase_interval_secs > 0".into(),
            );
        }
        if self.limits.people_created_per_app_per_day < 0 || self.limits.internal_users_page < 1 {
            return invalid(
                "limits.people_created_per_app_per_day must be ≥ 0 and internal_users_page ≥ 1"
                    .into(),
            );
        }
        self.limits
            .bus
            .validate()
            .and_then(|()| self.bus.validate())
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        if self.environment == Environment::Production {
            if self.dev_auth {
                return invalid("dev_auth is refused in production".into());
            }
            if !self.secure_origin() {
                return invalid("server.public_origin must be https in production".into());
            }
            if self.signing.private_key.is_empty() {
                return invalid(
                    "signing.private_key is required in production (identity keygen)".into(),
                );
            }
            if self.log.format == LogFormat::Pretty {
                return invalid("log.format must be json in production".into());
            }
            // An empty secret means the app has no internal API access (internal.rs never matches it).
            for (id, app) in &self.apps {
                let secret = &app.service_secret;
                if !secret.is_empty() && (secret.len() < 32 || secret.starts_with("dev-")) {
                    return invalid(format!(
                        "apps.{id}.service_secret must be empty or a random secret of 32+ characters in production"
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roles_grant_permission_patterns_per_app() {
        let c = Config::defaults().unwrap();
        assert_eq!(c.default_roles, ["member"]);
        let member = c.permissions_for(&["member".into()], "baldosa");
        assert!(member.contains(&"baldosa.rental.create".to_owned()));
        assert!(member.iter().all(|p| p.starts_with("baldosa.")));
        assert_eq!(c.permissions_for(&["admin".into()], "cms"), ["*"]);
        assert_eq!(
            c.permissions_for(&["cms.editor".into(), "gone".into()], "cms"),
            ["cms.admin.*"]
        );
        assert!(
            c.permissions_for(&["cms.editor".into()], "baldosa")
                .is_empty()
        );
        assert!(is_permission_pattern("baldosa.admin.*"));
        assert!(!is_permission_pattern("baldosa.*.x"));
    }

    use super::*;

    #[test]
    fn defaults_load_and_offer_no_method_until_configured() {
        let mut c = Config::defaults().unwrap();
        let app = c.app("baldosa").unwrap().clone();
        assert!(c.methods_for(&app).is_empty());
        c.dev_auth = true;
        c.google.client_id = "id".into();
        c.google.client_secret = "secret".into();
        assert_eq!(c.methods_for(&app), vec!["google", "dev"]);
        assert_eq!(c.issuer(), "http://localhost:8000/auth");
    }

    #[test]
    fn production_refuses_dev_settings() {
        let mut c = Config::defaults().unwrap();
        c.environment = Environment::Production;
        assert!(c.validate().is_err());
        c.server.public_origin = "https://ehsandar.dev".into();
        c.signing.private_key = "x".into();
        c.log.format = LogFormat::Json;
        assert!(c.validate().is_err(), "the dev service secret is refused");
        c.apps.get_mut("baldosa").unwrap().service_secret = "s".repeat(40);
        c.validate().unwrap();
        // Finexito has no internal API access, so no secret.
        assert!(c.app("finexito").unwrap().service_secret.is_empty());
        c.dev_auth = true;
        assert!(c.validate().is_err());
    }

    #[test]
    fn origins_must_be_bare() {
        let mut c = Config::defaults().unwrap();
        c.server.public_origin = "https://ehsandar.dev/auth".into();
        assert!(c.validate().is_err());
    }
}
