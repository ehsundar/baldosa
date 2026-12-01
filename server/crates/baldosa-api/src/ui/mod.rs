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
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use baldosa_ui::{
    ActionResult, Capabilities, Params, Platform, Policy, Screen,
    build::*,
    capabilities::{HEADER_CLIENT, HEADER_ISLANDS, HEADER_UI},
};
use futures::future::BoxFuture;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    app::AppState,
    auth::{MaybeUser, SessionUser},
    config::Config,
    error::ApiError,
    ratelimit,
    repo::idempotency::{self, Claim},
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

/// Matches `path` (no query) against `pattern`, returning the captures.
pub fn match_route(pattern: &str, path: &str) -> Option<BTreeMap<String, String>> {
    let mut p = pattern.split('/');
    let mut s = path.split('/');
    let mut captures = BTreeMap::new();
    loop {
        match (p.next(), s.next()) {
            (None, None) => return Some(captures),
            (Some(pat), Some(seg)) => {
                if let Some(name) = pat.strip_prefix('{').and_then(|n| n.strip_suffix('}')) {
                    if seg.is_empty() {
                        return None;
                    }
                    captures.insert(name.to_owned(), seg.to_owned());
                } else if pat != seg {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

/// Parses the capability headers (400 when malformed, `docs/12-server-driven-ui.md` §9).
pub fn capabilities(headers: &HeaderMap) -> Result<Capabilities, ApiError> {
    let get = |name: &str| -> Result<Option<&str>, ApiError> {
        headers
            .get(name)
            .map(|v| {
                v.to_str()
                    .map_err(|_| ApiError::InvalidRequest(format!("{name} must be ASCII")))
            })
            .transpose()
    };
    Capabilities::from_headers(get(HEADER_UI)?, get(HEADER_ISLANDS)?, get(HEADER_CLIENT)?)
        .map_err(|e| ApiError::InvalidRequest(e.to_string()))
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

/// Validates a screen. Debug builds refuse any issue (bugs surface in development and tests);
/// release builds refuse URL, route and structural errors too and only log-and-serve advisory issues
/// such as the size cap (`docs/12-server-driven-ui.md` §15).
fn check_screen(config: &Config, screen: &Screen) -> Result<(), ApiError> {
    screen
        .validate(&policy(config))
        .or_else(|err| enforce(err, cfg!(debug_assertions), "screen", &screen.id))
}

fn check_result(config: &Config, result: &ActionResult) -> Result<(), ApiError> {
    result
        .validate(&policy(config))
        .or_else(|err| enforce(err, cfg!(debug_assertions), "action result", ""))
}

/// The verdict on an invalid document: a 500 (generic error body), unless this is a release build
/// and every issue is advisory, which is logged and served.
fn enforce(
    err: baldosa_ui::InvalidDocument,
    strict: bool,
    what: &str,
    id: &str,
) -> Result<(), ApiError> {
    if strict || !err.is_advisory_only() {
        return Err(ApiError::Internal(err.into()));
    }
    tracing::error!(what, id, %err, "serving a BUI document with advisory issues");
    Ok(())
}

/// Headers that change a screen: the session and the capability headers.
const VARY: &str = "Cookie, Authorization, Baldosa-UI, Baldosa-Islands, Baldosa-Client";

/// A strong ETag over the serialised body.
pub fn etag(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

fn matches_etag(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|t| t.trim())
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// JSON with `ETag`; `304 Not Modified` when `If-None-Match` matches.
fn cached_json<T: Serialize>(
    request: &HeaderMap,
    doc: &T,
    cache: HeaderValue,
    vary: Option<&'static str>,
) -> Result<Response, ApiError> {
    let body = serde_json::to_vec(doc).map_err(|e| ApiError::Internal(e.into()))?;
    let tag = etag(&body);
    let tag_value =
        HeaderValue::from_str(&tag).map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    let mut resp = if matches_etag(request, &tag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )],
            body,
        )
            .into_response()
    };
    let h = resp.headers_mut();
    h.insert(header::ETAG, tag_value);
    h.insert(header::CACHE_CONTROL, cache);
    if let Some(vary) = vary {
        h.insert(header::VARY, HeaderValue::from_static(vary));
    }
    Ok(resp)
}

/// `GET /v1/ui/screens/{route…}`.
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
        Some(VARY),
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

/// Header carrying the client's per-intent key (`docs/12-server-driven-ui.md` §4.3).
pub const IDEMPOTENCY_KEY: &str = "idempotency-key";

/// The `Idempotency-Key` header: visible ASCII, at most `limits.api.idempotency_key_max_bytes`
/// (400 otherwise); absent or blank is `None`.
fn idempotency_key(headers: &HeaderMap, config: &Config) -> Result<Option<String>, ApiError> {
    let Some(v) = headers.get(IDEMPOTENCY_KEY) else {
        return Ok(None);
    };
    let max = config.limits.api.idempotency_key_max_bytes;
    let v = v
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|k| k.len() <= max && k.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| {
            ApiError::InvalidRequest(format!(
                "Idempotency-Key must be up to {max} visible ASCII characters"
            ))
        })?;
    Ok((!v.is_empty()).then(|| v.to_owned()))
}

/// SHA-256 of the action id and the canonical body (`Params` is ordered, so equal bodies serialise
/// identically).
fn request_hash(action_id: &str, params: &Params) -> Result<Vec<u8>, ApiError> {
    let body = serde_json::to_vec(params).map_err(|e| ApiError::Internal(e.into()))?;
    let mut h = Sha256::new();
    h.update(action_id.as_bytes());
    h.update([0]);
    h.update(&body);
    Ok(h.finalize().to_vec())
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
    let hash = request_hash(entry.id, &params)?;
    let db = &ctx.state.db;
    let claim_id = match idempotency::claim(
        db,
        user.user_id,
        entry.id,
        key,
        &hash,
        secs(api.idempotency_ttl_secs),
        secs(api.idempotency_claim_secs),
    )
    .await?
    {
        Claim::Claimed(id) => id,
        Claim::Done(stored) => {
            return serde_json::from_value(stored).map_err(|e| ApiError::Internal(e.into()));
        }
        Claim::InProgress => {
            return Ok(ActionResult::error(
                "request_in_progress",
                "This is still being processed. Try again in a moment.",
            ));
        }
        Claim::Conflict => {
            return Ok(ActionResult::error(
                "idempotency_key_reused",
                "This request was already sent with different values. Please try again.",
            ));
        }
    };
    match (entry.run)(ctx, params).await {
        Ok(result) => {
            let stored = serde_json::to_value(&result).map_err(|e| ApiError::Internal(e.into()))?;
            if !idempotency::store(db, user.user_id, entry.id, key, claim_id, &stored).await? {
                // Ran past `idempotency_claim_secs` and a retry took the key over: its result wins.
                tracing::warn!(
                    action = entry.id,
                    "idempotency claim was taken over; result not stored"
                );
            }
            Ok(result)
        }
        Err(err) => {
            match idempotency::release(db, user.user_id, entry.id, key, claim_id).await {
                Ok(true) => {}
                Ok(false) => {
                    tracing::debug!(action = entry.id, "idempotency claim already taken over")
                }
                Err(e) => tracing::warn!(error = %e, "cannot release an idempotency key"),
            }
            Err(err)
        }
    }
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
    fn routes_match_literals_and_captures() {
        let m = match_route("/tile/{x}/{y}/actions", "/tile/3/-4/actions").unwrap();
        assert_eq!(m["x"], "3");
        assert_eq!(m["y"], "-4");
        assert!(match_route("/tile/{x}/{y}/actions", "/tile/3/-4").is_none());
        assert!(match_route("/tile/{x}/{y}/actions", "/tile//-4/actions").is_none());
        assert!(match_route("/me", "/me").unwrap().is_empty());
        assert!(match_route("/me", "/me/x").is_none());
    }

    #[test]
    fn etags_are_strong_and_if_none_match_is_lenient() {
        let tag = etag(b"{}");
        assert!(tag.starts_with('"') && tag.ends_with('"') && tag.len() == 34);
        let mut h = HeaderMap::new();
        h.insert(
            header::IF_NONE_MATCH,
            format!("\"x\", W/{tag}").parse().unwrap(),
        );
        assert!(matches_etag(&h, &tag));
        h.insert(header::IF_NONE_MATCH, "\"other\"".parse().unwrap());
        assert!(!matches_etag(&h, &tag));
    }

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
    fn release_builds_refuse_unsafe_documents_and_serve_oversized_ones() {
        let config = Config::defaults().unwrap();
        let tiny = Policy {
            max_document_bytes: 10,
            ..policy(&config)
        };
        let oversized = Screen::root("big", "/big").body(ui![text("a long enough body")]);
        let unsafe_link = Screen::root("bad", "/bad")
            .body(ui![button("Go", Action::open_url("javascript:alert(1)"))]);
        let bad_route =
            Screen::root("bad", "/bad").body(ui![button("Go", Action::navigate("//evil.example"))]);
        // Release (not strict): advisory only → served; URL/route violations → 500.
        assert!(
            enforce(
                oversized.validate(&tiny).unwrap_err(),
                false,
                "screen",
                "big"
            )
            .is_ok()
        );
        for doc in [&unsafe_link, &bad_route] {
            let err = doc.validate(&policy(&config)).unwrap_err();
            let refused = enforce(err, false, "screen", "bad").unwrap_err();
            assert_eq!(
                refused.status(),
                axum::http::StatusCode::INTERNAL_SERVER_ERROR
            );
        }
        // Debug (strict): everything is refused.
        assert!(
            enforce(
                oversized.validate(&tiny).unwrap_err(),
                true,
                "screen",
                "big"
            )
            .is_err()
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
