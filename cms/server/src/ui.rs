//! The BUI endpoints (bui/docs/server-driven-ui.md): screens, actions and the theme.
//!
//! - `GET /v1/ui/screens{route}` → a screen adapted to the client (`Screen::for_client`), validated,
//!   with a strong `ETag` (`If-None-Match` → 304) and `Cache-Control: private, no-cache`.
//! - `POST /v1/ui/actions/{id}` → an `ActionResult`, run at most once per `(user, action,
//!   Idempotency-Key)`. Input the user can fix is an `invalid` result; transport failures are HTTP errors.
//! - `GET /v1/ui/theme` → the theme.
//!
//! Content screens are public, except restricted pages (editors and the people they are shared with); `/admin/…` screens need `cms.admin.view` and every action
//! `cms.<action id>` (ADR-0023).
//! The plumbing (headers, ETags, document checks, idempotency) is `bui_server`, shared with Baldosa.

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{ActionResult, Colour, Params, Theme, theme::CoinTokens};
use bui_server::idempotency::{Claim, Store, run_once};
use uuid::Uuid;

use crate::{
    admin,
    app::AppState,
    auth::{MaybeViewer, Viewer},
    config::Config,
    content::{self, policy},
    error::{ActionError, ApiError},
};

/// Everything a screen builder or action handler gets.
pub struct Ctx {
    pub state: AppState,
    pub viewer: Option<Viewer>,
    /// Set by a builder whose screen depends on who is asking (a restricted page): the response is
    /// `Cache-Control: private, no-store`.
    no_store: AtomicBool,
}

impl Ctx {
    pub fn new(state: AppState, viewer: Option<Viewer>) -> Self {
        Self {
            state,
            viewer,
            no_store: AtomicBool::new(false),
        }
    }

    /// Marks the response as never to be stored (restricted content).
    pub fn mark_no_store(&self) {
        self.no_store.store(true, Ordering::Relaxed);
    }

    pub fn is_no_store(&self) -> bool {
        self.no_store.load(Ordering::Relaxed)
    }

    pub fn config(&self) -> &Config {
        &self.state.config
    }

    pub fn db(&self) -> &sqlx::PgPool {
        &self.state.db
    }

    /// The signed-in user (401 otherwise).
    pub fn signed_in(&self) -> Result<&Viewer, ApiError> {
        self.viewer.as_ref().ok_or(ApiError::Unauthenticated)
    }

    /// The signed-in user with `permission`: 401 when signed out, 403 without it.
    pub fn require(&self, permission: &str) -> Result<&Viewer, ApiError> {
        let v = self.signed_in()?;
        if v.can(permission) {
            Ok(v)
        } else {
            Err(ApiError::Forbidden)
        }
    }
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

/// `GET /v1/admin`: the CMS's section of the admin site, as this caller may see it (ADR-0024).
pub async fn get_admin_section(MaybeViewer(viewer): MaybeViewer) -> Response {
    bui_server::admin::respond(
        &admin::admin_section(),
        viewer.as_ref().map(|v| &v.permissions),
    )
}

/// `GET /v1/ui/screens/{route…}`: content for anyone, `/admin/…` for editors.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let path = format!("/{}", route.trim_matches('/'));
    let ctx = Ctx::new(state, viewer);
    let screen = if path == "/admin" || path.starts_with("/admin/") {
        admin::screens::build(&ctx, &path, &query).await?
    } else {
        content::screens::build(&ctx, &path, &query).await?
    }
    .for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(ctx.config())), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    let mut resp = bui_server::http::screen_json(&headers, &screen)?;
    if ctx.is_no_store() {
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    }
    Ok(resp)
}

/// `GET /v1/ui/theme`.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    Ok(bui_server::http::screen_json(&headers, &theme())?)
}

/// The CMS's brand: a deep teal accent; it has no coins, so their words are generic. Embedded and
/// mounted content is drawn with the host app's theme instead.
pub fn theme() -> Theme {
    Theme {
        bui: bui::BUI_VERSION.to_owned(),
        version: 1,
        accent: Colour("#0F766E".into()),
        accent_dark: Colour("#5EEAD4".into()),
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
    let caps = bui_server::http::capabilities(&headers)?;
    if !admin::actions::exists(&action_id) {
        return Err(ApiError::NotFound);
    }
    let ctx = Ctx::new(state, viewer);
    // Every action needs `cms.<action id>` (ADR-0023); without it the user sees a banner.
    let viewer = ctx.signed_in()?;
    if !viewer.can(&bui_server::permissions::for_action(
        crate::auth::APP,
        &action_id,
    )) {
        return Ok((
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(ActionResult::error(
                "forbidden",
                "You don't have permission to do this.",
            )),
        )
            .into_response());
    }
    let user = viewer.user_id;
    let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
        Params::new()
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
        })?
    };
    let key = bui_server::http::idempotency_key(
        &headers,
        ctx.config().limits.api.idempotency_key_max_bytes,
    )?;
    let mut result = run_idempotent(&ctx, user, None, &action_id, key.as_deref(), params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response())
}

/// Runs the action (an app's mounted `content.*` action when `mount` names the app) and turns
/// user-fixable failures into an `invalid` result.
async fn run(
    ctx: &Ctx,
    mount: Option<&str>,
    action_id: &str,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let ran = match mount {
        Some(app) => crate::documents::actions::run(ctx, app, action_id, params).await,
        None => admin::actions::run(ctx, action_id, params).await,
    };
    match ran {
        Ok(r) => Ok(r),
        Err(ActionError::Invalid { field, message }) => Ok(ActionResult::invalid(
            [(field, message)],
            "Please check the highlighted field.",
        )),
        Err(ActionError::Fields(problems)) => Ok(ActionResult::invalid(
            problems,
            "Please check the highlighted fields.",
        )),
        Err(ActionError::Business { code, text }) => {
            Ok(ActionResult::error(code, text).invalidate([admin::key()]))
        }
        Err(ActionError::Api(e)) => Err(e),
    }
}

/// Action results in `action_idempotency`, with the CMS's SQL.
struct IdempotencyStore<'a> {
    db: &'a sqlx::PgPool,
    ttl_secs: i64,
    claim_secs: i64,
}

impl Store for IdempotencyStore<'_> {
    type Error = ApiError;

    async fn claim(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        hash: &[u8],
    ) -> Result<Claim, ApiError> {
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
            action,
            key,
            hash,
            self.ttl_secs,
            self.claim_secs,
            claim_id
        )
        .fetch_optional(self.db)
        .await?;
        if let Some(id) = claimed {
            return Ok(Claim::Claimed(id));
        }
        let row = sqlx::query!(
            r#"SELECT request_hash, result FROM action_idempotency
               WHERE user_id = $1 AND action_id = $2 AND key = $3"#,
            user,
            action,
            key
        )
        .fetch_optional(self.db)
        .await?;
        Ok(match row {
            Some(r) if r.request_hash != hash => Claim::Conflict,
            Some(r) => r.result.map_or(Claim::InProgress, Claim::Done),
            // Swept between the two statements: the client may simply retry.
            None => Claim::InProgress,
        })
    }

    async fn store(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        claim: Uuid,
        result: &serde_json::Value,
    ) -> Result<bool, ApiError> {
        Ok(sqlx::query!(
            "UPDATE action_idempotency SET result = $5
             WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4",
            user,
            action,
            key,
            claim,
            result
        )
        .execute(self.db)
        .await?
        .rows_affected()
            == 1)
    }

    async fn release(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        claim: Uuid,
    ) -> Result<bool, ApiError> {
        Ok(sqlx::query!(
            "DELETE FROM action_idempotency
             WHERE user_id = $1 AND action_id = $2 AND key = $3 AND claim_id = $4 AND result IS NULL",
            user,
            action,
            key,
            claim
        )
        .execute(self.db)
        .await?
        .rows_affected()
            == 1)
    }
}

/// Runs the action at most once per `(user, action, key)` (`bui_server::idempotency`); a mounted
/// action is recorded as `<app>:<action>`.
pub(crate) async fn run_idempotent(
    ctx: &Ctx,
    user: Uuid,
    mount: Option<&str>,
    action_id: &str,
    key: Option<&str>,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let Some(key) = key else {
        return run(ctx, mount, action_id, params).await;
    };
    let recorded = mount.map_or_else(|| action_id.to_owned(), |app| format!("{app}:{action_id}"));
    let limits = &ctx.config().limits.api;
    let store = IdempotencyStore {
        db: ctx.db(),
        ttl_secs: limits.idempotency_ttl_secs,
        claim_secs: limits.idempotency_claim_secs,
    };
    run_once(&store, user, &recorded, key, params, |p| {
        run(ctx, mount, action_id, p)
    })
    .await
}
