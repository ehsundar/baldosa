//! The BUI endpoints (docs/12-server-driven-ui.md): screens, actions and the theme.
//!
//! - `GET /v1/ui/screens{route}` → a screen adapted to the client (`Screen::for_client`), validated,
//!   with a strong `ETag` (`If-None-Match` → 304) and `Cache-Control: private, no-cache`.
//! - `POST /v1/ui/actions/{id}` → an `ActionResult`, run at most once per `(user, action,
//!   Idempotency-Key)`. Input the user can fix is an `invalid` result; transport failures are HTTP errors.
//! - `GET /v1/ui/theme` → the theme.
//!
//! The same plumbing lives in Baldosa's `baldosa-api::ui`; it moves into BUI once both settle.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bui::{
    ActionResult, Capabilities, Colour, Params, Policy, Theme,
    capabilities::{HEADER_CLIENT, HEADER_ISLANDS, HEADER_UI},
    theme::CoinTokens,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{MaybeViewer, Viewer},
    config::Config,
    error::{ActionError, ApiError},
    todos,
};

/// Everything a screen builder or action handler gets.
pub struct Ctx {
    pub state: AppState,
    pub viewer: Viewer,
}

impl Ctx {
    pub fn config(&self) -> &Config {
        &self.state.config
    }

    pub fn db(&self) -> &sqlx::PgPool {
        &self.state.db
    }

    pub fn user(&self) -> Uuid {
        self.viewer.user_id
    }
}

/// Parses the capability headers (400 when malformed, §9).
fn capabilities(headers: &HeaderMap) -> Result<Capabilities, ApiError> {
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

fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// A strong ETag over the serialised body.
fn etag(body: &[u8]) -> String {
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
        .map(str::trim)
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// JSON with an `ETag`; `304 Not Modified` when `If-None-Match` matches.
fn cached_json<T: Serialize>(request: &HeaderMap, doc: &T) -> Result<Response, ApiError> {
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
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    h.insert(
        header::VARY,
        HeaderValue::from_static(
            "Cookie, Authorization, Baldosa-UI, Baldosa-Islands, Baldosa-Client",
        ),
    );
    Ok(resp)
}

/// `GET /v1/ui/screens` (the app's home).
pub async fn get_root_screen(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path(String::new()), query, headers).await
}

/// `GET /v1/ui/screens/{route…}`. Every screen is a member's.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = capabilities(&headers)?;
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    let path = format!("/{}", route.trim_matches('/'));
    let ctx = Ctx { state, viewer };
    let screen = todos::screens::build(&ctx, &path, &query)
        .await?
        .for_client(&caps);
    screen
        .validate(&policy(ctx.config()))
        .map_err(|e| ApiError::Internal(e.into()))?;
    cached_json(&headers, &screen)
}

/// `GET /v1/ui/theme`.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    cached_json(&headers, &theme())
}

/// Finexito's brand: an indigo accent; it has no coins, so their words are generic.
pub fn theme() -> Theme {
    Theme {
        bui: bui::BUI_VERSION.to_owned(),
        version: 1,
        accent: Colour("#4F46E5".into()),
        accent_dark: Colour("#A5B4FC".into()),
        corner_radius_dp: 10,
        coin: CoinTokens {
            symbol: "¢".into(),
            name_singular: "coin".into(),
            name_plural: "coins".into(),
        },
    }
}

/// `POST /v1/ui/actions/{action_id}`. The body is a flat JSON object (empty = `{}`).
pub async fn post_action(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(action_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caps = capabilities(&headers)?;
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !todos::actions::exists(&action_id) {
        return Err(ApiError::NotFound);
    }
    let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
        Params::new()
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
        })?
    };
    let key = idempotency_key(&headers, &state.config)?;
    let ctx = Ctx { state, viewer };
    let mut result = run_idempotent(&ctx, &action_id, key.as_deref(), params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    result
        .validate(&policy(ctx.config()))
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response())
}

/// Runs the action and turns user-fixable failures into an `invalid` result.
async fn run(ctx: &Ctx, action_id: &str, params: Params) -> Result<ActionResult, ApiError> {
    match todos::actions::run(ctx, action_id, params).await {
        Ok(r) => Ok(r),
        Err(ActionError::Invalid { field, message }) => Ok(ActionResult::invalid(
            [(field, message)],
            "Please check the highlighted field.",
        )),
        Err(ActionError::Api(e)) => Err(e),
    }
}

/// The `Idempotency-Key` header: visible ASCII up to `limits.api.idempotency_key_max_bytes`.
fn idempotency_key(headers: &HeaderMap, config: &Config) -> Result<Option<String>, ApiError> {
    let Some(v) = headers.get("idempotency-key") else {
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

fn request_hash(action_id: &str, params: &Params) -> Result<Vec<u8>, ApiError> {
    let body = serde_json::to_vec(params).map_err(|e| ApiError::Internal(e.into()))?;
    let mut h = Sha256::new();
    h.update(action_id.as_bytes());
    h.update([0]);
    h.update(&body);
    Ok(h.finalize().to_vec())
}

/// Runs an action at most once per `(user, action, key)`: a retry with the same key and body replays
/// the stored result, the same key with another body is an `idempotency_key_reused` error, and a retry
/// while the first still runs is `request_in_progress`. Transport failures release the key.
async fn run_idempotent(
    ctx: &Ctx,
    action_id: &str,
    key: Option<&str>,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let Some(key) = key else {
        return run(ctx, action_id, params).await;
    };
    let limits = &ctx.config().limits.api;
    let hash = request_hash(action_id, &params)?;
    let user = ctx.user();
    let claim_id = Uuid::now_v7();
    let claimed = sqlx::query_scalar!(
        r#"INSERT INTO action_idempotency (user_id, action_id, key, request_hash, claim_id)
           VALUES ($1, $2, $3, $4, $7)
           ON CONFLICT (user_id, action_id, key) DO UPDATE
             SET request_hash = EXCLUDED.request_hash, result = NULL, created_at = now(),
                 claim_id = EXCLUDED.claim_id
             WHERE action_idempotency.created_at < now() - make_interval(secs => $5::bigint)
                OR (action_idempotency.result IS NULL
                    AND action_idempotency.created_at < now() - make_interval(secs => $6::bigint))
           RETURNING claim_id"#,
        user,
        action_id,
        key,
        hash,
        limits.idempotency_ttl_secs,
        limits.idempotency_claim_secs,
        claim_id
    )
    .fetch_optional(ctx.db())
    .await?;
    if claimed.is_none() {
        let row = sqlx::query!(
            r#"SELECT request_hash, result FROM action_idempotency
               WHERE user_id = $1 AND action_id = $2 AND key = $3"#,
            user,
            action_id,
            key
        )
        .fetch_optional(ctx.db())
        .await?;
        return Ok(match row {
            Some(r) if r.request_hash != hash => ActionResult::error(
                "idempotency_key_reused",
                "That request was already sent with different details.",
            ),
            Some(r) => match r.result {
                Some(stored) => {
                    serde_json::from_value(stored).map_err(|e| ApiError::Internal(e.into()))?
                }
                None => in_progress(),
            },
            None => in_progress(),
        });
    }
    match run(ctx, action_id, params).await {
        Ok(result) => {
            let stored = serde_json::to_value(&result).map_err(|e| ApiError::Internal(e.into()))?;
            sqlx::query!(
                "UPDATE action_idempotency SET result = $5
                 WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4",
                user,
                action_id,
                key,
                claim_id,
                stored
            )
            .execute(ctx.db())
            .await?;
            Ok(result)
        }
        Err(e) => {
            sqlx::query!(
                "DELETE FROM action_idempotency
                 WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4
                   AND result IS NULL",
                user,
                action_id,
                key,
                claim_id
            )
            .execute(ctx.db())
            .await?;
            Err(e)
        }
    }
}

fn in_progress() -> ActionResult {
    ActionResult::error(
        "request_in_progress",
        "That is still being done. Try again in a moment.",
    )
}
