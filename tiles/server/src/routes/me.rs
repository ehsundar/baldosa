//! `GET /v1/me`: what stands over the wall for a member (`tiles/docs/api.md` §2.3): the number on the
//! coins button and the dot on "My tiles". Everything else about them is a screen.

use axum::{Json, extract::State};
use serde::Serialize;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;

use crate::{
    app::AppState,
    auth::User,
    error::ApiError,
    repo::{listings, rentals},
};

/// The numbers over the wall.
#[derive(Debug, Serialize, ToSchema)]
pub struct MeResponse {
    /// The member's coins; `null` while the wallet cannot be read.
    pub coins: Option<i64>,
    /// One of their tiles comes down within `limits.rentals.warn_days`, or is being held for them.
    pub tiles_need_you: bool,
    /// They have pictures that are not on the wall: a free tile leads to those instead of the picker.
    pub saved_pictures: bool,
}

/// The signed-in member's coins, and whether a tile needs them.
#[utoipa::path(
    get,
    path = "/v1/me",
    tag = "me",
    responses(
        (status = 200, description = "The numbers", body = MeResponse),
        (status = 401, description = "Not signed in", body = crate::error::ErrorBody),
    )
)]
pub async fn get_me(
    State(state): State<AppState>,
    User(user): User,
) -> Result<Json<MeResponse>, ApiError> {
    let now = OffsetDateTime::now_utc();
    let soon = now + Duration::days(i64::from(state.config.limits.rentals.warn_days));
    let tiles_need_you = rentals::any_ending(&state.db, user.user_id, now, soon).await?;
    let saved_pictures = !listings::archived_of(&state.db, user.user_id, now, 1)
        .await?
        .is_empty();
    let coins = match state.wallet.balance(user.user_id).await {
        Ok(coins) => Some(coins),
        Err(e) => {
            tracing::warn!(error = %e, "wallet balance unavailable");
            None
        }
    };
    Ok(Json(MeResponse {
        coins,
        tiles_need_you,
        saved_pictures,
    }))
}
