//! Shared state, routers, cookies, request metadata, errors and the few HTML pages.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sqlx::PgPool;
use tower_http::{limit::RequestBodyLimitLayer, trace::TraceLayer};

use crate::{
    admin,
    config::Config,
    gateway::{self, VerifyCache},
    google::GoogleExchange,
    internal, oauth,
    signing::Signer,
    web,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: PgPool,
    pub signer: Arc<Signer>,
    pub google: Arc<dyn GoogleExchange>,
    pub cache: Arc<VerifyCache>,
    /// Publishes `user.*` events in the caller's transaction (ADR-0031).
    pub publisher: bus::Publisher,
}

impl AppState {
    pub fn new(
        config: Config,
        db: PgPool,
        signer: Signer,
        google: Arc<dyn GoogleExchange>,
    ) -> Self {
        let cache = VerifyCache::new(
            Duration::from_secs(config.limits.verify_cache_secs),
            config.limits.verify_cache_max_entries,
        );
        let publisher = bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone());
        Self {
            publisher,
            config: Arc::new(config),
            db,
            signer: Arc::new(signer),
            google,
            cache: Arc::new(cache),
        }
    }
}

/// Everything browsers and apps reach through the gateway, under `/auth`.
pub fn public_router(state: AppState) -> Router {
    let limit = state.config.limits.form_body_max_bytes;
    Router::new()
        .route("/auth/login", get(web::login))
        .route("/auth/google/start", get(web::google_start))
        .route("/auth/google/callback", get(web::google_callback))
        .route("/auth/dev", post(web::dev_sign_in))
        .route("/auth/logout", post(web::logout))
        .route("/auth/session", get(web::session))
        .route("/auth/authorize", get(oauth::authorize))
        .route("/auth/token", post(oauth::token))
        .route("/auth/.well-known/jwks.json", get(oauth::jwks))
        .route(
            "/auth/.well-known/oauth-authorization-server",
            get(oauth::metadata),
        )
        // The admin site's registry and the platform's admin section (ADR-0024).
        .route("/auth/admin/apps", get(admin::apps))
        .route("/auth/admin/v1/admin", get(admin::section))
        .route("/auth/admin/v1/ui/screens/{*route}", get(admin::screen))
        .route("/auth/admin/v1/ui/actions/{action_id}", post(admin::action))
        .route("/auth/healthz", get(healthz))
        .route("/auth/readyz", get(readyz))
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .layer(RequestBodyLimitLayer::new(limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// The gateway's `forward_auth` target and the app-to-identity API. Bound to its own port, which the
/// gateway never routes, so nothing here is reachable from the internet.
pub fn internal_router(state: AppState) -> Router {
    let limit = state.config.limits.form_body_max_bytes;
    Router::new()
        .route("/verify", get(gateway::verify))
        .route(
            "/internal/users",
            get(internal::list_people).post(internal::create_person),
        )
        .route("/internal/users/{id}", get(internal::user))
        .route(
            "/internal/users/{id}/sign-out",
            post(internal::sign_out_everywhere),
        )
        .route("/healthz", get(healthz))
        .layer(RequestBodyLimitLayer::new(limit))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn healthz() -> &'static str {
    "ok"
}

async fn readyz(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    match sqlx::query_scalar!("SELECT 1 AS \"one!\"")
        .fetch_one(&state.db)
        .await
    {
        Ok(_) => "ok".into_response(),
        Err(err) => {
            tracing::warn!(error = %err, "readiness: database unavailable");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable").into_response()
        }
    }
}

// --- Cookies ---------------------------------------------------------------------------------------

/// The single sign-on session cookie (on the platform origin, sent to every app through the gateway).
pub const SESSION_COOKIE: &str = "ehsandar_session";
/// The sign-in-in-progress cookie, binding a provider callback to the browser that started it.
pub const FLOW_COOKIE: &str = "ehsandar_flow";

/// A cookie's name on this origin: `__Host-` on https, so no other host can plant it.
pub fn cookie_name(config: &Config, base: &str) -> String {
    if config.secure_origin() {
        format!("__Host-{base}")
    } else {
        base.to_owned()
    }
}

pub fn set_cookie(config: &Config, base: &str, value: &str, max_age_secs: i64) -> HeaderValue {
    let mut c = format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        cookie_name(config, base),
        max_age_secs.max(0)
    );
    if config.secure_origin() {
        c.push_str("; Secure");
    }
    // Names are constants and values base64url, so this cannot fail; stay safe regardless.
    HeaderValue::from_str(&c).unwrap_or_else(|_| HeaderValue::from_static("x=; Max-Age=0"))
}

pub fn clear_cookie(config: &Config, base: &str) -> HeaderValue {
    set_cookie(config, base, "", 0)
}

/// Every non-empty value of cookie `base` (several when one was planted beside ours).
pub fn read_cookies(config: &Config, headers: &HeaderMap, base: &str) -> Vec<String> {
    let name = cookie_name(config, base);
    let mut out: Vec<String> = Vec::new();
    for v in headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(n, v)| *n == name && !v.is_empty())
        .map(|(_, v)| v.to_owned())
    {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// A state-changing browser request from our own origin (`Sec-Fetch-Site`, else `Origin`). Refuses
/// cross-site form posts (login CSRF, forced sign-out).
pub fn same_origin(config: &Config, headers: &HeaderMap) -> bool {
    let get = |h: &str| headers.get(h).and_then(|v| v.to_str().ok());
    match get("sec-fetch-site") {
        Some(site) => site == "same-origin",
        None => get("origin") == Some(config.server.public_origin.as_str()),
    }
}

/// Who is asking, for the sign-in trail.
pub struct Meta {
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl Meta {
    pub fn from_headers(config: &Config, headers: &HeaderMap) -> Self {
        let get = |h: &str| {
            (!h.is_empty())
                .then(|| headers.get(h).and_then(|v| v.to_str().ok()))
                .flatten()
        };
        let ip = get(&config.server.client_ip_header)
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().chars().take(64).collect::<String>())
            .filter(|v| !v.is_empty());
        let user_agent = get("user-agent").map(|v| {
            v.chars()
                .take(config.limits.user_agent_max)
                .collect::<String>()
        });
        Self { ip, user_agent }
    }
}

// --- Errors ----------------------------------------------------------------------------------------

/// An error shown to a person in the browser.
#[derive(Debug, thiserror::Error)]
pub enum PageError {
    #[error("{0}")]
    BadRequest(String),
    #[error("This sign-in has expired. Go back to the app and try again.")]
    Expired,
    #[error("Your account is suspended.")]
    Suspended,
    #[error("{0}")]
    Unavailable(String),
    #[error("Request refused.")]
    Forbidden,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for PageError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<getrandom::Error> for PageError {
    fn from(e: getrandom::Error) -> Self {
        Self::Internal(anyhow::anyhow!("random: {e}"))
    }
}

impl IntoResponse for PageError {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::BadRequest(_) | Self::Expired => StatusCode::BAD_REQUEST,
            Self::Suspended | Self::Forbidden => StatusCode::FORBIDDEN,
            Self::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let message = match &self {
            Self::Internal(_) => "Something went wrong. Please try again.".to_owned(),
            other => other.to_string(),
        };
        let body = page("Sign-in problem", &format!("<p>{}</p>", escape(&message)));
        (status, html_headers(), body).into_response()
    }
}

/// A JSON error (`{error, error_description}`, RFC 6749 §5.2 style).
pub fn json_error(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(serde_json::json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

// --- HTML ------------------------------------------------------------------------------------------

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

pub fn html_headers() -> [(header::HeaderName, HeaderValue); 5] {
    [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        ),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
            ),
        ),
        (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ),
    ]
}

/// A minimal page: no scripts, no external assets.
pub fn page(title: &str, body: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en-GB">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>{title}</title>
<style>
  body {{ font: 16px/1.5 system-ui, sans-serif; display: grid; place-items: center; min-height: 100vh; margin: 0; }}
  main {{ width: min(22rem, 90vw); }}
  h1 {{ font-size: 1.25rem; margin: 0 0 1rem; }}
  .methods {{ display: grid; gap: .75rem; }}
  a.button, button {{ display: block; text-align: center; padding: .7rem 1rem; border-radius: 999px; border: 1px solid #8884;
    background: Canvas; color: CanvasText; text-decoration: none; font: inherit; cursor: pointer; width: 100%; box-sizing: border-box; }}
  input {{ font: inherit; padding: .6rem .8rem; border-radius: .5rem; border: 1px solid #8886; width: 100%; box-sizing: border-box; margin-bottom: .5rem; }}
  .muted {{ opacity: .7; font-size: .875rem; }}
</style>
</head>
<body><main>{body}</main></body>
</html>"#,
        title = escape(title),
    )
}
