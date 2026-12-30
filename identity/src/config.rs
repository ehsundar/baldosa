//! The `[identity]` section of the one configuration tree (kit/docs/app-template.md §4): the compiled-in
//! `config/default.toml` under whatever the `baldosa` binary layers over it.

use std::collections::BTreeMap;

use figment::{
    Figment,
    providers::{Format, Toml},
};
use serde::{Deserialize, Deserializer};

pub const DEFAULT_TOML: &str = include_str!("../config/default.toml");
pub const SECS_PER_DAY: i64 = 86_400;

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
    pub dev_auth: bool,
    /// Whether apps may offer a sign-in link by email (ADR-0069); it needs messaging.
    pub email_sign_in: bool,
    pub server: ServerConfig,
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
    /// Identity's part of the bus (ADR-0034): its `identity.user.*` events, the erasure schedule.
    pub bus: bus::Config,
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

/// A role: what it is for, and the permission patterns it grants (`tiles.rental.create`,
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
    /// Stands in for `public_origin` in emails when that is not https (development).
    pub links_origin: String,
    pub client_ip_header: String,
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
    pub sessions_per_user: i64,
    pub login_flow_ttl_secs: i64,
    pub auth_code_ttl_secs: i64,
    pub access_token_ttl_secs: i64,
    pub native_session_lifetime_days: i64,
    pub refresh_reuse_grace_secs: i64,
    pub verify_cache_secs: u64,
    pub verify_cache_max_entries: usize,
    pub email_max: usize,
    pub name_max: usize,
    pub return_to_max: usize,
    pub state_max: usize,
    pub form_body_max_bytes: usize,
    pub user_agent_max: usize,
    pub admin_page_size: i64,
    pub admin_recent: i64,
    pub admin_search_max: usize,
    pub admin_screen_bytes: usize,
    /// How long a sign-in link and its code work (ADR-0069).
    pub email_link_ttl_secs: i64,
    /// Before the same sign-in may ask for another email.
    pub email_resend_secs: i64,
    /// Codes that may be typed in one sign-in.
    pub email_code_tries: i32,
    pub emails_per_address_per_day: i64,
    pub emails_per_place_per_day: i64,
    /// People one app may create before they sign in, per rolling day (ADR-0031).
    pub people_created_per_app_per_day: i64,
    /// Largest page of `GET /internal/users`.
    pub internal_users_page: i64,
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
    /// May change a person's name and delete their account (`PATCH`, `DELETE /internal/users/{id}`, ADR-0070): the
    /// app is trusted to have asked the person.
    #[serde(default)]
    pub manage_people: bool,
    /// May open sessions for people on devices that cannot sign in themselves (`POST /internal/sessions`,
    /// ADR-0049): the app is trusted to have asked the person.
    #[serde(default)]
    pub device_sessions: bool,
    /// What another app's devices may do here, with their own access tokens and only at `<api>/v1/device/…` (ADR-0059):
    /// permission patterns of this app, given only to people who have them themselves. Empty: such tokens are refused.
    #[serde(default, deserialize_with = "list")]
    pub device_permissions: Vec<String>,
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
            .field("manage_people", &self.manage_people)
            .field("device_sessions", &self.device_sessions)
            .field("device_permissions", &self.device_permissions)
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

    /// Extracts and checks the configuration from the layered tree (`kit::App::config`).
    pub fn from_figment(figment: Figment) -> Result<Self, ConfigError> {
        let config: Self = figment.extract().map_err(Box::new)?;
        config.validate()?;
        Ok(config)
    }

    /// Whether the public origin is https.
    pub fn secure_origin(&self) -> bool {
        self.server.public_origin.starts_with("https://")
    }

    /// Where the links in emails start: the issuer, unless development has no https one.
    pub fn links_base(&self) -> String {
        if self.server.public_origin.starts_with("https://") {
            self.issuer()
        } else {
            format!("{}/auth", self.server.links_origin)
        }
    }

    /// The token issuer: `<public_origin>/auth`.
    pub fn issuer(&self) -> String {
        format!("{}/auth", self.server.public_origin)
    }

    /// Where the web's sign-in comes back to: one page for every app (`web.js`).
    pub fn web_redirect_uri(&self) -> String {
        format!("{}/return", self.issuer())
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
                "email" if self.email_sign_in => Some("email"),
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

    /// Of `app`'s `device_permissions`, those that `roles` grant as well.
    pub fn device_permissions_for(&self, roles: &[String], app: &str) -> Vec<String> {
        let own = self.permissions_for(roles, app);
        let covers = |have: &String, wanted: &String| {
            have == "*"
                || have == wanted
                || have
                    .strip_suffix('*')
                    .is_some_and(|prefix| wanted.starts_with(prefix))
        };
        self.app(app)
            .into_iter()
            .flat_map(|a| &a.device_permissions)
            .filter(|wanted| own.iter().any(|have| covers(have, wanted)))
            .cloned()
            .collect()
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        for (id, app) in &self.apps {
            for p in &app.device_permissions {
                if !is_permission_pattern(p) || !p.starts_with(&format!("{id}.")) {
                    return invalid(format!(
                        "apps.{id}.device_permissions: {p:?} must be a pattern starting with `{id}.`"
                    ));
                }
            }
        }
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
            if id == crate::web::WEB_CLIENT {
                return invalid(format!("app id {id:?} is the web client's"));
            }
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
                if !matches!(m.as_str(), "google" | "email" | "dev") {
                    return invalid(format!("apps.{id}: unknown sign-in method {m:?}"));
                }
            }
            for uri in &app.redirect_uris {
                if uri.is_empty() || uri.contains(char::is_whitespace) || !uri.contains(':') {
                    return invalid(format!("apps.{id}: redirect URI {uri:?} is not absolute"));
                }
            }
        }
        if self.people.never_signed_in_erase_days < 0 || self.people.erase_interval_secs == 0 {
            return invalid(
                "people.never_signed_in_erase_days must be ≥ 0 and erase_interval_secs > 0".into(),
            );
        }
        let l = &self.limits;
        if l.email_link_ttl_secs < 60
            || l.email_resend_secs < 0
            || l.email_code_tries < 1
            || l.emails_per_address_per_day < 1
            || l.emails_per_place_per_day < 1
        {
            return invalid(
                "limits.email_*: a link lasts a minute at least, and each cap is at least 1".into(),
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
                    "signing.private_key is required in production (baldosa identity keygen)"
                        .into(),
                );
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
        let member = c.permissions_for(&["member".into()], "tiles");
        assert!(member.contains(&"tiles.rental.create".to_owned()));
        assert!(member.iter().all(|p| p.starts_with("tiles.")));
        assert_eq!(c.permissions_for(&["admin".into()], "cms"), ["*"]);
        assert_eq!(
            c.permissions_for(&["cms.editor".into(), "gone".into()], "cms"),
            ["cms.admin.*"]
        );
        assert!(
            c.permissions_for(&["cms.editor".into()], "tiles")
                .is_empty()
        );
        assert!(is_permission_pattern("tiles.admin.*"));
        assert!(!is_permission_pattern("tiles.*.x"));
    }

    use super::*;

    #[test]
    fn defaults_load_and_offer_no_method_until_configured() {
        let mut c = Config::defaults().unwrap();
        let app = c.app("tiles").unwrap().clone();
        assert_eq!(c.methods_for(&app), vec!["email"]);
        c.email_sign_in = false;
        assert!(c.methods_for(&app).is_empty());
        c.email_sign_in = true;
        c.dev_auth = true;
        c.google.client_id = "id".into();
        c.google.client_secret = "secret".into();
        assert_eq!(c.methods_for(&app), vec!["google", "email", "dev"]);
        assert_eq!(c.issuer(), "http://localhost:8000/auth");
    }

    #[test]
    fn production_refuses_dev_settings() {
        let mut c = Config::defaults().unwrap();
        c.environment = Environment::Production;
        assert!(c.validate().is_err());
        c.server.public_origin = "https://baldosa.app".into();
        c.signing.private_key = "x".into();
        assert!(c.validate().is_err(), "the dev service secret is refused");
        c.apps.get_mut("tiles").unwrap().service_secret = "s".repeat(40);
        c.validate().unwrap();
        // Tasks has no internal API access, so no secret.
        assert!(c.app("todos").unwrap().service_secret.is_empty());
        c.dev_auth = true;
        assert!(c.validate().is_err());
    }

    #[test]
    fn origins_must_be_bare() {
        let mut c = Config::defaults().unwrap();
        c.server.public_origin = "https://baldosa.app/auth".into();
        assert!(c.validate().is_err());
    }
}
