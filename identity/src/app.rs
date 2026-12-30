//! Shared state, routers, request metadata, errors and the few HTML pages.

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
    email,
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
        .route("/auth/return", get(web::finish))
        .route("/auth/web.js", get(web::script))
        .route("/auth/google/start", get(web::google_start))
        .route("/auth/google/callback", get(web::google_callback))
        .route("/auth/email", get(email::start).post(email::send))
        .route("/auth/email/code", post(email::code))
        .route("/auth/email/open", get(email::open).post(email::finish))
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
        .route(
            "/internal/users/{id}",
            get(internal::user)
                .patch(internal::rename)
                .delete(internal::delete_account),
        )
        .route("/internal/sessions", post(internal::create_session))
        .route(
            "/internal/sessions/{id}",
            axum::routing::delete(internal::end_session),
        )
        .route(
            "/internal/sessions/{id}/token",
            post(internal::session_token),
        )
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

// --- Request metadata -----------------------------------------------------------------------------

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// A form post from our own origin (`Sec-Fetch-Site`, else `Origin`).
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
    #[error(
        "This link was used already, or it is too old. Go back to the app and ask for another."
    )]
    LinkUsed,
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
            Self::BadRequest(_) | Self::Expired | Self::LinkUsed => StatusCode::BAD_REQUEST,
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

/// Headers of a page without scripts.
pub fn html_headers() -> [(header::HeaderName, HeaderValue); 5] {
    page_headers(HeaderValue::from_static(
        "default-src 'none'; img-src 'self'; font-src 'self'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ))
}

/// Headers of the pages that run `/auth/web.js` (and nothing else).
pub fn script_page_headers() -> [(header::HeaderName, HeaderValue); 5] {
    page_headers(HeaderValue::from_static(
        "default-src 'none'; img-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    ))
}

fn page_headers(csp: HeaderValue) -> [(header::HeaderName, HeaderValue); 5] {
    [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        ),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (header::CONTENT_SECURITY_POLICY, csp),
        (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ),
    ]
}

/// The platform's symbol (docs/baldosa-logo/web/favicon.svg), in the page itself.
const MARK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" class="mark" role="img" aria-label="Baldosa"><rect x="0" y="0" width="32" height="32" rx="7" fill="#0B1310"/><rect x="5" y="5" width="6" height="6" rx="1.2" fill="#D4B26A"/><rect x="5" y="13" width="6" height="6" rx="1.2" fill="#D4B26A"/><rect x="5" y="21" width="6" height="6" rx="1.2" fill="#D4B26A"/><rect x="13" y="13" width="14" height="14" rx="1.98" fill="#E3C47E"/><rect x="18" y="18" width="4" height="4" rx="0.8" fill="#0B1310"/></svg>"##;

/// A minimal page in Baldosa's look (bui/docs/design-system.md): no external assets but the site's icon and
/// fonts, from landing/.
pub fn page(title: &str, body: &str) -> String {
    format!(
        r##"<!doctype html>
<html lang="en-GB">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="#0B1310">
<title>{title}</title>
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/icons/favicon.svg" type="image/svg+xml">
<style>
  @font-face {{ font-family: "Inter"; src: url(/fonts/inter.woff2) format("woff2"); font-weight: 100 900; font-display: swap; }}
  @font-face {{ font-family: "Cormorant Garamond"; src: url(/fonts/cormorant-garamond-600.woff2) format("woff2"); font-weight: 600; font-display: swap; }}
  body {{ font: 16px/1.5 Inter, system-ui, sans-serif; display: grid; place-items: center; min-height: 100vh; margin: 0;
    background: #0B1310; color: #ECE4D0; }}
  main {{ width: min(22rem, 90vw); }}
  .mark {{ display: block; width: 3rem; height: 3rem; margin: 0 0 1.25rem; }}
  h1 {{ font: 600 2rem/1.15 "Cormorant Garamond", Georgia, serif; color: #E3C47E; margin: 0 0 1.25rem; }}
  .methods {{ display: grid; gap: .75rem; }}
  a.button, button {{ display: block; text-align: center; padding: .7rem 1rem; border-radius: .75rem; border: 0;
    background: #D4B26A; color: #0B1310; text-decoration: none; font: inherit; font-weight: 500; cursor: pointer; width: 100%; box-sizing: border-box; }}
  a.button:hover, button:hover {{ background: #E3C47E; }}
  a.button.second {{ background: #1F2A24; color: #ECE4D0; }}
  a.button.second:hover {{ background: #2A3730; }}
  a {{ color: #D4B26A; }}
  :focus-visible {{ outline: 2px solid #E3C47E; outline-offset: 2px; }}
  input {{ font: inherit; color: inherit; background: #1F2A24; padding: .6rem .8rem; border-radius: .6rem; border: 1px solid #8A7A4E; width: 100%; box-sizing: border-box; margin-bottom: .5rem; }}
  ::placeholder {{ color: #A4A193; opacity: 1; }}
  label {{ display: block; margin: 1.25rem 0 .375rem; font-weight: 500; }}
  button.plain {{ background: none; color: #ECE4D0; margin-top: .5rem; }}
  button.plain:hover {{ background: #1F2A24; }}
  button:disabled {{ opacity: .5; cursor: default; }}
  .problem {{ color: #F0A08C; }}
  .muted {{ color: #A4A193; font-size: .875rem; }}
</style>
</head>
<body><main>{MARK}{body}</main></body>
</html>"##,
        title = escape(title),
    )
}
