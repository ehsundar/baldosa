//! The platform's section of the admin site (ADR-0024, identity/docs/identity.md §13), and the app registry
//! the site reads. Served on the public listener under `/auth/admin`, so the gateway's existing
//! `/auth/*` rule reaches it; this service knows the session cookie itself and needs no
//! `forward_auth`.
//!
//! - `GET /auth/admin/apps`: the registered apps (`[apps.*]`) and their APIs, for anyone signed in.
//! - `GET /auth/admin/v1/admin`: this section (`bui_server::admin`), as the caller may see it.
//! - `GET /auth/admin/v1/ui/screens/admin…` and `POST /auth/admin/v1/ui/actions/{id}`: BUI, like
//!   every app. Screens need `platform.admin.view`; each action `platform.<action id>`.
//!
//! Two rules keep the section from handing out more power than its user has: a role can only be
//! granted or revoked by someone whose own permissions cover all of the role's, and a person can only
//! be suspended, restored, signed out or have roles changed by someone whose permissions cover all of
//! that person's. The default roles (`member`) are everyone's, so they count as no power: anyone who
//! may grant roles may grant or revoke them. Nobody changes their own account here (the `identity`
//! command can).

pub mod actions;
pub mod repo;
pub mod screens;

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bui::{ActionResult, Icon, Params, Policy};
use bui_server::{admin::Section, permissions::Permissions};
use uuid::Uuid;

use crate::{
    app::{AppState, same_origin},
    config::Config,
    web::current_session,
};

/// The admin site's id at this service (`[apps.platform]`) and the prefix of this section's
/// permissions.
pub const APP: &str = "platform";

/// The platform's section: what the admin site's navigation offers.
pub fn admin_section() -> Section {
    Section::new(APP, "Platform")
        .icon(Icon::Admin)
        .entry("Overview", "/admin", Icon::Admin)
        .entry("People", "/admin/people", Icon::User)
        .entry("Roles", "/admin/roles", Icon::Lock)
        .entry("Sign-ins", "/admin/sign-ins", Icon::SignIn)
        .entry("Bus", bus::admin::ROUTE, Icon::Refresh)
}

/// The signed-in person asking.
#[derive(Debug, Clone)]
pub struct Admin {
    pub user_id: Uuid,
    pub email: String,
    /// Their permissions in this section (`platform.…`).
    pub permissions: Permissions,
    /// Every pattern their roles grant, in every app: what they may hand on.
    pub patterns: Vec<String>,
}

impl Admin {
    pub fn can(&self, permission: &str) -> bool {
        self.permissions.allows(permission)
    }

    /// Whether this admin's permissions cover every permission `roles` grant.
    pub fn covers_roles(&self, config: &Config, roles: &[String]) -> bool {
        patterns_of(config, roles)
            .iter()
            .all(|want| covers(&self.patterns, want))
    }

    /// Whether this admin may grant or revoke `role`: a default role, or one within their powers.
    pub fn may_assign(&self, config: &Config, role: &str) -> bool {
        config.default_roles.iter().any(|r| r == role)
            || self.covers_roles(config, std::slice::from_ref(&role.to_owned()))
    }

    /// Whether this admin may act on someone with `roles`: never themselves, and only on people
    /// whose roles (besides the default ones) are within their powers.
    pub fn may_manage(&self, config: &Config, person: Uuid, roles: &[String]) -> bool {
        let power: Vec<String> = roles
            .iter()
            .filter(|r| !config.default_roles.contains(r))
            .cloned()
            .collect();
        person != self.user_id && self.covers_roles(config, &power)
    }
}

/// Every pattern `roles` grant, sorted and without duplicates (unknown roles grant nothing).
pub fn patterns_of(config: &Config, roles: &[String]) -> Vec<String> {
    let mut out: Vec<String> = roles
        .iter()
        .filter_map(|r| config.roles.get(r))
        .flat_map(|r| r.permissions.iter().cloned())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether the patterns in `have` grant everything the pattern `want` grants.
pub fn covers(have: &[String], want: &str) -> bool {
    have.iter().any(|g| {
        g == "*"
            || g == want
            || g.strip_suffix(".*").is_some_and(|prefix| {
                want.strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('.'))
            })
    })
}

/// What a screen or action sees.
pub struct Ctx<'a> {
    pub state: &'a AppState,
    pub admin: Admin,
}

impl Ctx<'_> {
    pub fn config(&self) -> &Config {
        &self.state.config
    }

    pub fn db(&self) -> &sqlx::PgPool {
        &self.state.db
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("Sign in first.")]
    Unauthenticated,
    #[error("You don't have permission to see this.")]
    Forbidden,
    #[error("Not found.")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for AdminError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<bui_server::http::BadHeader> for AdminError {
    fn from(e: bui_server::http::BadHeader) -> Self {
        Self::BadRequest(e.0)
    }
}

impl IntoResponse for AdminError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::Unauthenticated => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Internal(e) => {
                tracing::error!(error = ?e, "admin: internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal")
            }
        };
        let message = match &self {
            Self::Internal(_) => "Something went wrong. Please try again.".to_owned(),
            other => other.to_string(),
        };
        (
            status,
            no_store(),
            Json(serde_json::json!({ "error": { "code": code, "message": message } })),
        )
            .into_response()
    }
}

fn no_store() -> [(header::HeaderName, HeaderValue); 1] {
    [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))]
}

/// The person behind the session cookie, if any.
async fn signed_in(state: &AppState, headers: &HeaderMap) -> Result<Option<Admin>, AdminError> {
    let session = current_session(state, headers)
        .await
        .map_err(|e| AdminError::Internal(anyhow::anyhow!("session: {e}")))?;
    Ok(session.map(|s| Admin {
        user_id: s.user_id,
        email: s.email,
        permissions: Permissions::new(state.config.permissions_for(&s.roles, APP)),
        patterns: patterns_of(&state.config, &s.roles),
    }))
}

/// A signed-in person who may open this section's screens.
async fn admin(state: &AppState, headers: &HeaderMap) -> Result<Admin, AdminError> {
    let a = signed_in(state, headers)
        .await?
        .ok_or(AdminError::Unauthenticated)?;
    if !a.can(&admin_section().view_permission()) {
        return Err(AdminError::Forbidden);
    }
    Ok(a)
}

/// `GET /auth/admin/apps`: every registered app, the admin site first, for anyone signed in.
pub async fn apps(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AdminError> {
    signed_in(&state, &headers)
        .await?
        .ok_or(AdminError::Unauthenticated)?;
    let mut apps: Vec<_> = state.config.apps.iter().collect();
    apps.sort_by_key(|(id, a)| (id.as_str() != APP, a.name.to_lowercase()));
    let apps: Vec<_> = apps
        .into_iter()
        .map(|(id, a)| {
            serde_json::json!({ "id": id, "name": a.name, "path": a.path_prefix, "api": a.api_path() })
        })
        .collect();
    Ok((no_store(), Json(serde_json::json!({ "apps": apps }))).into_response())
}

/// `GET /auth/admin/v1/admin`.
pub async fn section(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AdminError> {
    let who = signed_in(&state, &headers).await?;
    Ok(bui_server::admin::respond(
        &admin_section(),
        who.as_ref().map(|a| &a.permissions),
    ))
}

fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.admin_screen_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

/// `GET /auth/admin/v1/ui/screens/{route…}`.
pub async fn screen(
    State(state): State<AppState>,
    Path(route): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, AdminError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let ctx = Ctx {
        admin: admin(&state, &headers).await?,
        state: &state,
    };
    let path = format!("/{}", route.trim_matches('/'));
    let screen = screens::build(&ctx, &path, &query).await?.for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(ctx.config())), "screen", &screen.id)
        .map_err(|e| AdminError::Internal(e.into()))?;
    bui_server::http::screen_json(&headers, &screen).map_err(|e| AdminError::Internal(e.into()))
}

/// `POST /auth/admin/v1/ui/actions/{action_id}`: a flat JSON object. Every action here is idempotent
/// by nature (it sets a state), so `Idempotency-Key` is accepted and not stored.
pub async fn action(
    State(state): State<AppState>,
    Path(action_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, AdminError> {
    let caps = bui_server::http::capabilities(&headers)?;
    // CSRF: only our own pages send this header, and only from our origin.
    let client = headers
        .get("x-baldosa-client")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty());
    if !client || !same_origin(&state.config, &headers) {
        return Err(AdminError::Forbidden);
    }
    let ctx = Ctx {
        admin: admin(&state, &headers).await?,
        state: &state,
    };
    if !actions::exists(&action_id) {
        return Err(AdminError::NotFound);
    }
    let mut result = if ctx
        .admin
        .can(&bui_server::permissions::for_action(APP, &action_id))
    {
        let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
            Params::new()
        } else {
            serde_json::from_slice(&body).map_err(|e| {
                AdminError::BadRequest(format!("the body must be a flat JSON object: {e}"))
            })?
        };
        actions::run(&ctx, &action_id, &params).await?
    } else {
        ActionResult::error("forbidden", "You don't have permission to do this.")
    };
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| AdminError::Internal(e.into()))?;
    Ok((no_store(), Json(result)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_section_is_well_formed() {
        admin_section().check().unwrap();
    }

    #[test]
    fn patterns_cover_what_they_grant() {
        let have = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(covers(&have(&["*"]), "*"));
        assert!(covers(&have(&["*"]), "cms.admin.*"));
        assert!(!covers(&have(&["cms.admin.*"]), "*"));
        assert!(covers(&have(&["cms.admin.*"]), "cms.admin.*"));
        assert!(covers(&have(&["cms.admin.*"]), "cms.admin.page.*"));
        assert!(covers(&have(&["cms.admin.*"]), "cms.admin.page.publish"));
        assert!(!covers(&have(&["cms.admin.*"]), "cms.*"));
        assert!(!covers(&have(&["cms.admin.page.publish"]), "cms.admin.*"));
        assert!(!covers(&have(&["cms.admin.*"]), "cms.administer"));

        let c = Config::defaults().unwrap();
        let platform = Admin {
            user_id: Uuid::nil(),
            email: String::new(),
            permissions: Permissions::default(),
            patterns: patterns_of(&c, &["platform.admin".to_owned()]),
        };
        assert!(platform.covers_roles(&c, &["platform.admin".to_owned()]));
        assert!(
            !platform.covers_roles(&c, &["admin".to_owned()]),
            "no escalation to admin"
        );
        assert!(!platform.covers_roles(&c, &["member".to_owned()]));
        assert!(platform.covers_roles(&c, &["no-longer-defined".to_owned()]));
        assert!(
            platform.may_assign(&c, "member"),
            "default roles are no power"
        );
        assert!(!platform.may_assign(&c, "cms.editor"));
        let someone = Uuid::now_v7();
        assert!(platform.may_manage(&c, someone, &["member".to_owned()]));
        assert!(!platform.may_manage(&c, someone, &["admin".to_owned(), "member".to_owned()]));
        assert!(!platform.may_manage(&c, Uuid::nil(), &[]), "never yourself");
    }
}
