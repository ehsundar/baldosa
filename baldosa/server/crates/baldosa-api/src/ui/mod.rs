//! The UI API (`docs/06-api.md` §3, `docs/12-server-driven-ui.md`): screens, actions and the theme.
//!
//! - `GET /v1/ui/screens/{route…}` → a [`Screen`] for the route, adapted to the client's capabilities
//!   (`Screen::for_client`), with a strong `ETag` (`If-None-Match` → 304) and `Cache-Control: private,
//!   no-cache`. Clients below `public.min_client_versions` get the `update_required` screen.
//! - `POST /v1/ui/actions/{action_id}` → an [`ActionResult`]. Business failures are results
//!   (`invalid`, `error`); transport failures are HTTP errors (400, 401, 403, 404, 426, 5xx).
//! - `GET /v1/ui/theme` → the [`Theme`].
//!
//! Adding a screen or an action is one function plus one registry line in [`screens::ROUTES`] or
//! [`actions::ROUTES`]; access (`public` · `member` · `admin` · `dev_or_admin`) is checked here before
//! the handler runs, and handlers re-check anything finer (e.g. ownership).

pub mod actions;
pub mod screens;
pub mod theme;

use std::{collections::BTreeMap, net::SocketAddr};

use axum::{
    Extension, Json,
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, HeaderValue, Uri, header},
    response::{IntoResponse, Response},
};
use bui::{ActionResult, Capabilities, Params, Platform, Policy, Screen, build::*};
use bui_server::idempotency::Claim;
use futures::future::BoxFuture;
use serde::Serialize;

use crate::{
    app::AppState,
    auth::{MaybeUser, SessionUser},
    config::Config,
    error::ApiError,
    ratelimit,
    repo::idempotency,
    routes::config::cache_control,
};

/// Everything a screen builder or action handler gets.
pub struct UiCtx {
    pub state: AppState,
    pub caps: Capabilities,
    pub viewer: Option<SessionUser>,
    /// The action request's `Idempotency-Key` (none for screens).
    pub idempotency_key: Option<String>,
    /// The client's address for per-IP rate limits ([`crate::ratelimit::client_ip`]); `None` when
    /// unknown (screens, router tests without connection info).
    pub client_ip: Option<std::net::IpAddr>,
}

impl UiCtx {
    /// The `Idempotency-Key`, required by anything that moves coins (`docs/06-api.md` §1): 400 without.
    pub fn require_idempotency_key(&self) -> Result<&str, ApiError> {
        self.idempotency_key.as_deref().ok_or_else(|| {
            ApiError::InvalidRequest(
                "Actions that move coins need an Idempotency-Key header.".to_owned(),
            )
        })
    }

    pub fn config(&self) -> &Config {
        &self.state.config
    }

    /// The signed-in user (access was checked, so this only fails on public routes).
    pub fn user(&self) -> Result<&SessionUser, ApiError> {
        self.viewer.as_ref().ok_or(ApiError::Unauthenticated)
    }

    pub fn is_admin(&self) -> bool {
        self.viewer.as_ref().is_some_and(SessionUser::is_admin)
    }
}

/// Who may open a screen or run an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    /// Signed in (401 otherwise).
    Member,
    /// Admin (401 when signed out, 403 for members).
    Admin,
    /// Admin, or anyone while `dev_auth` is on (local development tools such as `/dev/gallery`).
    DevOrAdmin,
}

fn check_access(
    access: Access,
    viewer: Option<&SessionUser>,
    config: &Config,
) -> Result<(), ApiError> {
    let admin = || match viewer {
        Some(u) if u.is_admin() => Ok(()),
        Some(_) => Err(ApiError::Forbidden),
        None => Err(ApiError::Unauthenticated),
    };
    match access {
        Access::Public => Ok(()),
        Access::Member => viewer.map(|_| ()).ok_or(ApiError::Unauthenticated),
        Access::Admin => admin(),
        Access::DevOrAdmin if config.dev_auth => Ok(()),
        Access::DevOrAdmin => admin(),
    }
}

/// Path captures (`{x}` in `/tile/{x}/{y}/actions`) and query parameters of a screen route.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteParams {
    pub path: BTreeMap<String, String>,
    pub query: BTreeMap<String, String>,
}

impl RouteParams {
    pub fn path(&self, name: &str) -> Result<&str, ApiError> {
        self.path
            .get(name)
            .map(String::as_str)
            .ok_or(ApiError::NotFound)
    }

    /// An integer path segment; anything else is "no such screen".
    pub fn int(&self, name: &str) -> Result<i32, ApiError> {
        self.path(name)?.parse().map_err(|_| ApiError::NotFound)
    }

    pub fn query(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }
}

/// Builds a screen.
pub type ScreenBuild =
    for<'a> fn(&'a UiCtx, &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>>;

/// Runs an action with the submitted values (form values merged with `extra`, or `params`).
pub type ActionRun = for<'a> fn(&'a UiCtx, Params) -> BoxFuture<'a, Result<ActionResult, ApiError>>;

/// One registered screen route.
pub struct ScreenRoute {
    /// `/me`, `/tile/{x}/{y}/actions`: literal segments and `{name}` captures.
    pub pattern: &'static str,
    pub access: Access,
    pub build: ScreenBuild,
}

/// One registered action.
pub struct ActionRoute {
    /// Dotted lower-case words, e.g. `profile.update`.
    pub id: &'static str,
    pub access: Access,
    pub run: ActionRun,
}

pub use bui_server::routes::match_route;

/// Parses the capability headers (400 when malformed, `docs/12-server-driven-ui.md` §9).
pub fn capabilities(headers: &HeaderMap) -> Result<Capabilities, ApiError> {
    Ok(bui_server::http::capabilities(headers)?)
}

/// `true` when the client declared a version below its platform's minimum (§9 rule 4).
pub fn needs_update(config: &Config, caps: &Capabilities) -> bool {
    let Some(client) = &caps.client else {
        return false;
    };
    let min = match client.platform {
        Platform::Web => &config.public.min_client_versions.web,
        Platform::Ios => &config.public.min_client_versions.ios,
        _ => return false,
    };
    // Validated at start-up; an unparsable minimum would block nobody.
    min.parse().is_ok_and(|min| client.is_below(min))
}

/// The `update_required` screen for this client's platform.
pub fn update_required_screen(config: &Config, caps: &Capabilities) -> Screen {
    const TITLE: &str = "Update required";
    const MESSAGE: &str = "This version of Baldosa is too old. Update to keep using it.";
    let url = match caps.client.as_ref().map(|c| &c.platform) {
        Some(Platform::Ios) => config.public.ios_app_url.clone(),
        _ => Some(config.public.web_base_url.clone()),
    };
    match url.filter(|u| u.starts_with("https://")) {
        Some(url) => Screen::update_required(TITLE, MESSAGE, "Update", &url),
        None => Screen::root("update_required", "/update-required")
            .title(TITLE)
            .body(ui![empty_state(TITLE).icon(Icon::Refresh).message(MESSAGE)]),
    }
}

/// Document validation policy: the BUI size cap, and plain `http` media only for a local CDN host.
pub fn policy(config: &Config) -> Policy {
    let insecure = config
        .public
        .cdn_base_url
        .strip_prefix("http://")
        .and_then(|rest| rest.split('/').next())
        .map(str::to_owned);
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: insecure.into_iter().collect(),
    }
}

/// Validates a screen: debug builds refuse any issue, release builds only log-and-serve advisory ones
/// (`bui_server::documents`, `docs/12-server-driven-ui.md` §15).
fn check_screen(config: &Config, screen: &Screen) -> Result<(), ApiError> {
    bui_server::documents::check(screen.validate(&policy(config)), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))
}

fn check_result(config: &Config, result: &ActionResult) -> Result<(), ApiError> {
    bui_server::documents::check(result.validate(&policy(config)), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))
}

/// JSON with `ETag`; `304 Not Modified` when `If-None-Match` matches.
fn cached_json<T: Serialize>(
    request: &HeaderMap,
    doc: &T,
    cache: HeaderValue,
    vary: Option<&'static str>,
) -> Result<Response, ApiError> {
    Ok(bui_server::http::cached_json(request, doc, cache, vary)?)
}

/// `GET /v1/ui/screens/{route…}`.
/// `GET /v1/admin`: Baldosa's section of the admin site, as this caller may see it (ADR-0024).
pub async fn get_admin_section(MaybeUser(viewer): MaybeUser) -> Response {
    bui_server::admin::respond(
        &screens::admin::admin_section(),
        viewer.as_ref().map(|u| &u.permissions),
    )
}

pub async fn get_screen(
    State(state): State<AppState>,
    MaybeUser(viewer): MaybeUser,
    Path(route): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = capabilities(&headers)?;
    let screen = if needs_update(&state.config, &caps) {
        update_required_screen(&state.config, &caps)
    } else {
        let Query(query) = Query::<BTreeMap<String, String>>::try_from_uri(&uri)
            .map_err(|e| ApiError::InvalidRequest(e.body_text()))?;
        let path = format!("/{}", route.trim_end_matches('/'));
        let (entry, captures) = screens::find(&path).ok_or(ApiError::NotFound)?;
        check_access(entry.access, viewer.as_ref(), &state.config)?;
        let ctx = UiCtx {
            state: state.clone(),
            caps: caps.clone(),
            viewer,
            idempotency_key: None,
            client_ip: None,
        };
        let params = RouteParams {
            path: captures,
            query,
        };
        (entry.build)(&ctx, &params).await?
    };
    let screen = screen.for_client(&caps);
    check_screen(&state.config, &screen)?;
    cached_json(
        &headers,
        &screen,
        HeaderValue::from_static("private, no-cache"),
        Some(bui_server::http::VARY),
    )
}

/// `POST /v1/ui/actions/{action_id}`. The body is a flat JSON object (empty body = `{}`).
pub async fn post_action(
    State(state): State<AppState>,
    MaybeUser(viewer): MaybeUser,
    Path(action_id): Path<String>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caps = capabilities(&headers)?;
    if needs_update(&state.config, &caps) {
        return Err(ApiError::UpdateRequired);
    }
    let entry = actions::find(&action_id).ok_or(ApiError::NotFound)?;
    check_access(entry.access, viewer.as_ref(), &state.config)?;
    // Every action needs `baldosa.<action id>` (ADR-0023); without it the user sees a banner.
    if let Some(u) = &viewer
        && !u.can(&bui_server::permissions::for_action(
            crate::auth::session::APP,
            entry.id,
        ))
    {
        return Ok((
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(ActionResult::error(
                "forbidden",
                "You don't have permission to do this.",
            )),
        )
            .into_response());
    }
    let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
        Params::new()
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
        })?
    };
    let key = idempotency_key(&headers, &state.config)?;
    let client_ip = ratelimit::client_ip(
        &headers,
        peer.map(|Extension(ConnectInfo(addr))| addr),
        state.config.server.trust_cf_connecting_ip,
    );
    let ctx = UiCtx {
        state: state.clone(),
        caps: caps.clone(),
        viewer,
        idempotency_key: key,
        client_ip,
    };
    let mut result = run_idempotent(&ctx, entry, params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    check_result(&state.config, &result)?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response())
}

/// The `Idempotency-Key` header, up to `limits.api.idempotency_key_max_bytes` (400 otherwise).
fn idempotency_key(headers: &HeaderMap, config: &Config) -> Result<Option<String>, ApiError> {
    Ok(bui_server::http::idempotency_key(
        headers,
        config.limits.api.idempotency_key_max_bytes,
    )?)
}

/// Action results in `action_idempotency` (`repo::idempotency`).
struct IdempotencyStore<'a> {
    db: &'a sqlx::PgPool,
    ttl_secs: i64,
    claim_secs: i64,
}

impl bui_server::idempotency::Store for IdempotencyStore<'_> {
    type Error = ApiError;

    async fn claim(
        &self,
        user: uuid::Uuid,
        action: &str,
        key: &str,
        hash: &[u8],
    ) -> Result<Claim, ApiError> {
        Ok(idempotency::claim(
            self.db,
            user,
            action,
            key,
            hash,
            self.ttl_secs,
            self.claim_secs,
        )
        .await?)
    }

    async fn store(
        &self,
        user: uuid::Uuid,
        action: &str,
        key: &str,
        claim: uuid::Uuid,
        result: &serde_json::Value,
    ) -> Result<bool, ApiError> {
        Ok(idempotency::store(self.db, user, action, key, claim, result).await?)
    }

    async fn release(
        &self,
        user: uuid::Uuid,
        action: &str,
        key: &str,
        claim: uuid::Uuid,
    ) -> Result<bool, ApiError> {
        Ok(idempotency::release(self.db, user, action, key, claim).await?)
    }
}

/// Runs an action at most once per `(user, action, Idempotency-Key)`: a retry with the same key and
/// body gets the stored result, a reuse with another body an `idempotency_key_reused` error, and a
/// retry while the first request still runs a `request_in_progress` error. Transport failures release
/// the key so the client's retry runs again. Anonymous requests and requests without a key run as is.
async fn run_idempotent(
    ctx: &UiCtx,
    entry: &ActionRoute,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let (Some(user), Some(key)) = (ctx.viewer.as_ref(), ctx.idempotency_key.as_deref()) else {
        return (entry.run)(ctx, params).await;
    };
    let api = &ctx.config().limits.api;
    let secs = |s: u64| i64::try_from(s).unwrap_or(i64::MAX);
    let store = IdempotencyStore {
        db: &ctx.state.db,
        ttl_secs: secs(api.idempotency_ttl_secs),
        claim_secs: secs(api.idempotency_claim_secs),
    };
    bui_server::idempotency::run_once(&store, user.user_id, entry.id, key, params, |p| {
        (entry.run)(ctx, p)
    })
    .await
}

/// Deletes expired idempotency records every `limits.api.idempotency_sweep_secs` until `shutdown`.
pub async fn sweep_idempotency(
    db: sqlx::PgPool,
    config: std::sync::Arc<Config>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let api = &config.limits.api;
    let ttl = i64::try_from(api.idempotency_ttl_secs).unwrap_or(i64::MAX);
    let mut tick =
        tokio::time::interval(std::time::Duration::from_secs(api.idempotency_sweep_secs));
    loop {
        tokio::select! {
            _ = tick.tick() => match idempotency::sweep(&db, ttl).await {
                Ok(0) => {}
                Ok(n) => tracing::debug!(deleted = n, "swept idempotency records"),
                Err(e) => tracing::warn!(error = %e, "idempotency sweep failed"),
            },
            _ = shutdown.changed() => return,
        }
    }
}

/// `GET /v1/ui/theme`.
pub async fn get_theme(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    cached_json(
        &headers,
        &theme::theme(),
        cache_control(state.config.server.config_cache_secs),
        None,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn old_clients_need_an_update() {
        let mut config = Config::defaults().unwrap();
        config.public.min_client_versions.web = "1.2.0".into();
        let caps = |client: &str| Capabilities::from_headers(None, None, Some(client)).unwrap();
        assert!(needs_update(&config, &caps("web/1.1.9")));
        assert!(!needs_update(&config, &caps("web/1.2.0")));
        assert!(!needs_update(&config, &caps("ios/0.0.1")));
        assert!(!needs_update(&config, &Capabilities::baseline()));
        // Local web_base_url is http: no button (open_url must be https), still a valid screen.
        let s = update_required_screen(&config, &caps("web/1.1.9"));
        s.validate(&policy(&config)).unwrap();
        config.public.web_base_url = "https://baldosa.ehsandar.dev".into();
        let s = update_required_screen(&config, &caps("web/1.1.9"));
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains("https://baldosa.ehsandar.dev")
        );
    }

    #[test]
    fn local_cdn_host_may_serve_plain_http_media() {
        let config = Config::defaults().unwrap();
        assert_eq!(policy(&config).insecure_media_hosts, vec!["localhost:9000"]);
    }
}

#[cfg(test)]
mod snapshots;
