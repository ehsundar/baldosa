//! App-to-identity API on the internal listener (docs/16-identity.md §7). Apps authenticate with
//! their `service_secret` as a bearer token.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use uuid::Uuid;

use crate::{
    app::{AppState, bearer, json_error},
    repo, tokens,
};

/// The app whose service secret was presented. Hashes are compared, so timing reveals nothing useful.
fn caller<'a>(state: &'a AppState, headers: &HeaderMap) -> Option<&'a str> {
    let presented = tokens::hash(bearer(headers)?);
    state
        .config
        .apps
        .iter()
        .find(|(_, a)| !a.service_secret.is_empty() && tokens::hash(&a.service_secret) == presented)
        .map(|(id, _)| id.as_str())
}

/// `GET /internal/users/{id}`: a user's identity profile.
pub async fn user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let Some(app) = caller(&state, &headers) else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Unknown service secret.",
        );
    };
    let found = async {
        match repo::user_by_id(&state.db, id).await? {
            Some(u) => Ok(Some((repo::roles_of(&state.db, id).await?, u))),
            None => Ok::<_, sqlx::Error>(None),
        }
    }
    .await;
    match found {
        Ok(Some((roles, u))) => {
            tracing::debug!(%app, user = %id, "profile read");
            Json(serde_json::json!({
                "id": u.id, "email": u.email, "name": u.name, "picture": u.picture_url,
                "status": u.status, "created_at": u.created_at.unix_timestamp(), "roles": roles,
            }))
            .into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, "not_found", "No such user."),
        Err(e) => {
            tracing::warn!(error = %e, "user look-up failed");
            json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Try again shortly.",
            )
        }
    }
}

/// `POST /internal/users/{id}/sign-out`: ends every session of the user (an app's "sign out everywhere").
pub async fn sign_out_everywhere(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let Some(app) = caller(&state, &headers) else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "Unknown service secret.",
        );
    };
    let result = async {
        let mut conn = state.db.acquire().await?;
        repo::revoke_all(&mut conn, id).await
    }
    .await;
    match result {
        Ok(n) => {
            state.cache.evict_user(id);
            tracing::info!(%app, user = %id, sessions = n, "signed out everywhere");
            Json(serde_json::json!({ "revoked": n })).into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, "sign-out everywhere failed");
            json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Try again shortly.",
            )
        }
    }
}
