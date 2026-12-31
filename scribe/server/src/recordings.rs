//! The sound of a session, for people who chose to keep it (ADR-0074). It waits in the database as the device sent it
//! until a part of some minutes is finished; then the bus makes a WAV file of it in the private bucket, which only its
//! owner can hear.

use axum::{
    extract::{Path, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use media::storage::ObjectStore;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{APP, MaybeViewer},
    error::ApiError,
    sound,
};

const TYPE: &str = "audio/wav";
const CACHE: &str = "private, no-store";

/// The folder of everything a person recorded, and of one of their sessions.
pub fn folder(user: Uuid, session: Option<i64>) -> String {
    match session {
        Some(id) => format!("recordings/{user}/{id}/"),
        None => format!("recordings/{user}/"),
    }
}

fn key(user: Uuid, session: i64, part: i64) -> String {
    format!("{}{part}.wav", folder(user, Some(session)))
}

/// Moves a finished part to the bucket. False if it was deleted meanwhile, or is there already. The row stays locked
/// until then, so that whoever deletes the session deletes the file after it was written.
pub async fn store(state: &AppState, tx: &mut PgConnection, part: i64) -> anyhow::Result<bool> {
    let Some(r) = sqlx::query!(
        "SELECT session_id, user_id FROM recordings WHERE id = $1 AND finished AND stored_at IS NULL FOR UPDATE",
        part
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    let pieces = sqlx::query_scalar!(
        "SELECT sound FROM recording_pieces WHERE recording_id = $1 ORDER BY seq",
        part
    )
    .fetch_all(&mut *tx)
    .await?;
    let file = sound::wav(&pieces);
    drop(pieces);
    state
        .bucket
        .put(&key(r.user_id, r.session_id, part), file, TYPE, CACHE)
        .await?;
    sqlx::query!(
        "UPDATE recordings SET stored_at = now() WHERE id = $1",
        part
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM recording_pieces WHERE recording_id = $1", part)
        .execute(&mut *tx)
        .await?;
    Ok(true)
}

/// `GET /v1/recordings/{id}`: one part, for the person who recorded it.
pub async fn get(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !viewer.can(&format!("{APP}.view")) {
        return Err(ApiError::Forbidden);
    }
    let session = sqlx::query_scalar!(
        "SELECT session_id FROM recordings WHERE id = $1 AND user_id = $2 AND stored_at IS NOT NULL",
        id,
        viewer.user_id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let file = state
        .bucket
        .get(&key(viewer.user_id, session, id))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .ok_or(ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(TYPE)),
            (header::CACHE_CONTROL, HeaderValue::from_static(CACHE)),
        ],
        file,
    )
        .into_response())
}
