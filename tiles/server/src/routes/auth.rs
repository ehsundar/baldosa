//! Auth endpoints (`tiles/docs/api.md` §2.2, `tiles/docs/auth.md`). Signing in and out happens at the
//! platform identity service (`/auth/login`, `/auth/logout`); Baldosa only says who the gateway
//! signed in.
//!
//! | Method | Path | |
//! |---|---|---|
//! | GET | `/v1/auth/session` | The signed-in user, or 401 |

use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

use crate::auth::{User, session::UserView};

/// The current user.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionResponse {
    pub user: UserView,
}

/// Who is signed in (the web shell asks at start-up and after signing in).
#[utoipa::path(
    get,
    path = "/v1/auth/session",
    tag = "auth",
    responses(
        (status = 200, description = "Signed in", body = SessionResponse),
        (status = 401, description = "Not signed in", body = crate::error::ErrorBody),
    )
)]
pub async fn get_session(User(user): User) -> Json<SessionResponse> {
    Json(SessionResponse {
        user: UserView::from(&user),
    })
}
