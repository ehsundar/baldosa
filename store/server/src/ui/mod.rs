//! The BUI endpoints (bui/docs/server-driven-ui.md): screens, actions, the theme and the admin section.
//!
//! - Shop screens are public; orders, invoices, the wallet and the dev checkout need sign-in; `/admin/…`
//!   needs `store.admin.view` ([`admin`]).
//! - Every action needs its permission ([`permission_for`]: `store.<action id>` with the few exceptions
//!   listed there, ADR-0023) and runs at most once per `(user, action, Idempotency-Key)`.
//! - Buying is web-only (App Store rules for digital goods): `buy` controls are only built for clients
//!   whose `Baldosa-Client` platform is `web` ([`Ctx::can_buy`]), and the buy actions refuse others.

pub mod actions;
pub mod admin;
pub mod screens;

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{
    ActionResult, Capabilities, Colour, DateStyle, DisplayValue, FormValue, Key, Params, Policy,
    Theme, capabilities::Platform, theme::CoinTokens,
};
use bui_server::idempotency::{Claim, Store, run_once};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{APP, MaybeViewer, Viewer},
    config::Config,
    error::{ActionError, ApiError},
};

/// The country header Cloudflare adds.
pub const COUNTRY_HEADER: &str = "cf-ipcountry";

/// Everything a screen builder or action handler gets.
pub struct Ctx {
    pub state: AppState,
    pub viewer: Option<Viewer>,
    pub caps: Capabilities,
    /// `CF-IPCountry`, upper case.
    pub country: Option<String>,
    /// The action's `Idempotency-Key`.
    pub key: Option<String>,
    /// The client's address for per-address rate limits ([`crate::ratelimit::client_ip`]).
    pub client_ip: Option<std::net::IpAddr>,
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

    /// Whether this client may be offered `buy` (web only).
    pub fn can_buy(&self) -> bool {
        self.caps
            .client
            .as_ref()
            .is_some_and(|c| c.platform == Platform::Web)
    }
}

pub fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// The permission action `id` needs (ADR-0023, store/docs/store.md §9): `store.<id>`, except
///
/// - the dev provider's Pay / Fail (`checkout.dev.*`) need `store.shop.checkout`, like starting it;
/// - replaying an order's grant (`admin.order.replay`) and the bus's `admin.bus.replay[_matching]` need
///   `store.admin.bus.replay`; schedule actions `store.admin.bus.schedule`; subscription pause and
///   resume `store.admin.bus.subscription`;
/// - filters and searches that only navigate need `store.admin.view`.
pub fn permission_for(id: &str) -> String {
    let p = match id {
        "checkout.dev.pay" | "checkout.dev.fail" => "shop.checkout",
        "admin.order.replay" | "admin.bus.replay" | "admin.bus.replay_matching" => {
            "admin.bus.replay"
        }
        "admin.orders.filter"
        | "admin.accounts.find"
        | "admin.bus.messages.filter"
        | "admin.bus.deliveries.filter" => "admin.view",
        s if s.starts_with("admin.bus.schedule.") => "admin.bus.schedule",
        s if s.starts_with("admin.bus.subscription.") => "admin.bus.subscription",
        s => s,
    };
    bui_server::permissions::for_action(APP, p)
}

/// Reads a text value; missing is empty.
pub fn text(p: &Params, name: &str) -> String {
    match p.get(name) {
        Some(FormValue::Text(s)) => s.clone(),
        Some(FormValue::Integer(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// An integer sent as a number or text.
pub fn int(p: &Params, name: &str) -> Option<i64> {
    match p.get(name) {
        Some(FormValue::Integer(n)) => Some(*n),
        Some(FormValue::Text(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A boolean (toggles).
pub fn boolean(p: &Params, name: &str) -> bool {
    match p.get(name) {
        Some(FormValue::Bool(b)) => *b,
        Some(FormValue::Text(s)) => s == "true",
        _ => false,
    }
}

/// An id the client was given; anything else is a 404.
pub fn id(p: &Params, name: &str) -> Result<Uuid, ActionError> {
    text(p, name).parse().map_err(|_| ApiError::NotFound.into())
}

/// An instant as RFC 3339, for `DisplayValue::datetime`.
pub fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// An instant shown as a date and time.
pub fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(rfc3339(t), DateStyle::DateTime)
}

/// Screens showing a member's orders refresh on this.
pub fn orders_key() -> Key {
    Key("orders".to_owned())
}

/// Screens showing a balance refresh on this.
pub fn wallet_key() -> Key {
    Key("wallet".to_owned())
}

/// The site's origin (`https://ehsandar.dev`), from `public_url`; `return` paths are relative to it.
pub fn origin(config: &Config) -> &str {
    let url = config.public_url.as_str();
    let start = url.find("://").map_or(0, |i| i + 3);
    url[start..].find('/').map_or(url, |i| &url[..start + i])
}

fn country(headers: &HeaderMap) -> Option<String> {
    headers
        .get(COUNTRY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_uppercase())
        .filter(|s| s.len() == 2)
}

/// `GET /v1/ui/screens` (the store's home).
pub async fn get_root_screen(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path(String::new()), query, headers).await
}

/// `GET /v1/admin`: the store's section of the admin site (ADR-0024).
pub async fn get_admin_section(MaybeViewer(viewer): MaybeViewer) -> Response {
    bui_server::admin::respond(
        &admin::admin_section(),
        viewer.as_ref().map(|v| &v.permissions),
    )
}

/// `GET /v1/ui/screens/{route…}`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let path = format!("/{}", route.trim_matches('/'));
    let ctx = Ctx {
        state,
        viewer,
        caps: caps.clone(),
        country: country(&headers),
        key: None,
        client_ip: None,
    };
    let screen = if bui_server::admin::is_admin_route(&path) {
        admin::build(&ctx, &path, &query).await?
    } else {
        screens::build(&ctx, &path, &query).await?
    }
    .for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(ctx.config())), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(&headers, &screen)?)
}

/// `GET /v1/ui/theme`.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    Ok(bui_server::http::screen_json(&headers, &theme())?)
}

/// The store's brand: a deep green accent, and the platform's coins.
pub fn theme() -> Theme {
    Theme {
        bui: bui::BUI_VERSION.to_owned(),
        version: 1,
        accent: Colour("#15803D".into()),
        accent_dark: Colour("#86EFAC".into()),
        corner_radius_dp: 10,
        coin: CoinTokens {
            symbol: "¢".into(),
            name_singular: "coin".into(),
            name_plural: "coins".into(),
        },
    }
}

fn no_store(result: ActionResult) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response()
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
    if !actions::exists(&action_id) && !admin::actions::exists(&action_id) {
        return Err(ApiError::NotFound);
    }
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !viewer.can(&permission_for(&action_id)) {
        return Ok(no_store(ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
        Params::new()
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
        })?
    };
    let key = bui_server::http::idempotency_key(
        &headers,
        state.config.limits.api.idempotency_key_max_bytes,
    )?;
    let user = viewer.user_id;
    let state_trusts_cf = state.config.server.trust_cf_connecting_ip;
    let ctx = Ctx {
        state,
        viewer: Some(viewer),
        caps: caps.clone(),
        country: country(&headers),
        key: key.clone(),
        client_ip: crate::ratelimit::client_ip(&headers, state_trusts_cf),
    };
    let mut result = run_idempotent(&ctx, user, &action_id, key.as_deref(), params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(no_store(result))
}

/// Runs the action and turns user-fixable failures into `invalid` / `error` results.
async fn run(ctx: &Ctx, action_id: &str, params: Params) -> Result<ActionResult, ApiError> {
    let r = if admin::actions::exists(action_id) {
        admin::actions::run(ctx, action_id, params).await
    } else {
        actions::run(ctx, action_id, params).await
    };
    match r {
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

async fn run_idempotent(
    ctx: &Ctx,
    user: Uuid,
    action_id: &str,
    key: Option<&str>,
    params: Params,
) -> Result<ActionResult, ApiError> {
    let Some(key) = key else {
        return run(ctx, action_id, params).await;
    };
    let limits = &ctx.config().limits.api;
    let store = IdempotencyStore {
        db: ctx.db(),
        ttl_secs: limits.idempotency_ttl_secs,
        claim_secs: limits.idempotency_claim_secs,
    };
    run_once(&store, user, action_id, key, params, |p| {
        run(ctx, action_id, p)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_comes_from_the_public_url() {
        let mut c = Config::defaults().unwrap();
        assert_eq!(origin(&c), "https://ehsandar.dev");
        c.public_url = "http://localhost:8080".into();
        assert_eq!(origin(&c), "http://localhost:8080");
    }

    #[test]
    fn permissions_follow_the_plan() {
        assert_eq!(permission_for("shop.checkout"), "store.shop.checkout");
        assert_eq!(permission_for("checkout.dev.pay"), "store.shop.checkout");
        assert_eq!(
            permission_for("wallet.voucher.redeem"),
            "store.wallet.voucher.redeem"
        );
        assert_eq!(
            permission_for("admin.product.save"),
            "store.admin.product.save"
        );
        assert_eq!(
            permission_for("admin.order.replay"),
            "store.admin.bus.replay"
        );
        assert_eq!(permission_for("admin.bus.skip"), "store.admin.bus.skip");
        assert_eq!(
            permission_for("admin.bus.schedule.run"),
            "store.admin.bus.schedule"
        );
        assert_eq!(permission_for("admin.orders.filter"), "store.admin.view");
    }
}
