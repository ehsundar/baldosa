//! The BUI endpoints (bui/docs/server-driven-ui.md) of the admin section: screens and actions.
//!
//! - `GET /v1/ui/screens{route}` → a screen adapted to the client (`Screen::for_client`), validated,
//!   with a strong `ETag` (`If-None-Match` → 304). Only `/admin/…` exists here; the inbox is mounted
//!   in apps ([`crate::inbox`], `/v1/mounts/{app}/…`).
//! - `POST /v1/ui/actions/{id}` → an `ActionResult`, run at most once per `(user, action,
//!   Idempotency-Key)`. Every action needs `messaging.<action id>` (ADR-0023).
//!
//! Messaging has no web app of its own: its screens are drawn by the admin site with its theme.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{ActionResult, Params, Policy};
use bui_server::idempotency::{Claim, Store, run_once};
use uuid::Uuid;

use crate::{
    admin,
    app::AppState,
    auth::{MaybeViewer, Viewer},
    config::Config,
    error::{ActionError, ApiError},
};

/// Everything a screen builder or action handler gets.
pub struct Ctx {
    pub state: AppState,
    pub viewer: Option<Viewer>,
}

impl Ctx {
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

/// Document checks for messaging's screens.
pub fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// `GET /v1/ui/screens`: messaging has no home of its own; the admin's overview.
pub async fn get_root_screen(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path("admin".to_owned()), query, headers).await
}

/// `GET /v1/admin`: messaging's section of the admin site, as this caller may see it (ADR-0024).
pub async fn get_admin_section(MaybeViewer(viewer): MaybeViewer) -> Response {
    bui_server::admin::respond(
        &admin::admin_section(),
        viewer.as_ref().map(|v| &v.permissions),
    )
}

/// `GET /v1/ui/screens/{route…}`: `/admin/…` for people with `messaging.admin.view`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let path = format!("/{}", route.trim_matches('/'));
    let ctx = Ctx { state, viewer };
    if !bui_server::admin::is_admin_route(&path) {
        return Err(ApiError::NotFound);
    }
    let screen = admin::screens::build(&ctx, &path, &query)
        .await?
        .for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(ctx.config())), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(&headers, &screen)?)
}

/// The JSON answer of an action.
pub fn action_json(result: &ActionResult) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response()
}

/// A flat JSON object (empty = `{}`).
pub fn params(body: &Bytes) -> Result<Params, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Params::new());
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}")))
}

/// `POST /v1/ui/actions/{action_id}`.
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
    let ctx = Ctx { state, viewer };
    let viewer = ctx.signed_in()?;
    if !viewer.can(&bui_server::permissions::for_action(
        crate::auth::APP,
        &action_id,
    )) {
        return Ok(action_json(&ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let user = viewer.user_id;
    let params = params(&body)?;
    let key = bui_server::http::idempotency_key(
        &headers,
        ctx.config().limits.api.idempotency_key_max_bytes,
    )?;
    let mut result =
        run_idempotent(&ctx, user, Scope::Admin, &action_id, key.as_deref(), params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(action_json(&result))
}

/// Which actions a request may run.
#[derive(Debug, Clone, Copy)]
pub enum Scope {
    /// `admin.*` on messaging's own API.
    Admin,
    /// `inbox.*` in a host app's mount.
    Inbox,
}

/// Runs an action and turns what the user can fix into an `invalid` result, refusals into `error`.
async fn run(
    ctx: &Ctx,
    scope: Scope,
    action_id: &str,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let ran = match scope {
        Scope::Admin => admin::actions::run(ctx, action_id, params).await,
        Scope::Inbox => crate::inbox::run(ctx, action_id, params).await,
    };
    match ran {
        Ok(r) => Ok(r),
        Err(ActionError::Invalid { field, message }) => Ok(ActionResult::invalid(
            [(field, message)],
            "Please check the highlighted field.",
        )),
        Err(ActionError::Business { code, text }) => Ok(ActionResult::error(code, text)),
        Err(ActionError::Api(e)) => Err(e),
    }
}

/// Action results in `action_idempotency`.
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
            "SELECT request_hash, result FROM action_idempotency
             WHERE user_id = $1 AND action_id = $2 AND key = $3",
            user,
            action,
            key
        )
        .fetch_optional(self.db)
        .await?;
        Ok(match row {
            Some(r) if r.request_hash != hash => Claim::Conflict,
            Some(r) => r.result.map_or(Claim::InProgress, Claim::Done),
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

/// Runs the action at most once per `(user, action, key)` (`bui_server::idempotency`); `recorded` is
/// the name it is kept under (a mounted action is `<app>:<action>`).
pub async fn run_idempotent(
    ctx: &Ctx,
    user: Uuid,
    scope: Scope,
    recorded: &str,
    key: Option<&str>,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let action_id = recorded.rsplit(':').next().unwrap_or(recorded);
    let Some(key) = key else {
        return run(ctx, scope, action_id, params).await;
    };
    let limits = &ctx.config().limits.api;
    let store = IdempotencyStore {
        db: ctx.db(),
        ttl_secs: limits.idempotency_ttl_secs,
        claim_secs: limits.idempotency_claim_secs,
    };
    run_once(&store, user, recorded, key, params, |p| {
        run(ctx, scope, action_id, p)
    })
    .await
}

/// Deletes action results older than `idempotency_ttl_secs` (the `idempotency-sweep` schedule).
pub async fn sweep_idempotency(
    conn: &mut sqlx::PgConnection,
    ttl_secs: i64,
) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM action_idempotency WHERE created_at < now() - make_interval(secs => $1::bigint)",
        ttl_secs
    )
    .execute(conn)
    .await?
    .rows_affected())
}
