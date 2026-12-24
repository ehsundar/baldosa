//! Voice memos (todos/docs/todos.md §8): a device sends them, the website plays them.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::MaybeViewer,
    device::allowed,
    error::ApiError,
    todos::{day, repo},
};

const TYPE: &str = "audio/wav";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    task: i64,
    /// Seconds since 1970.
    recorded_at: i64,
    seconds: i32,
    day: String,
}

/// Is this a WAV file as devices make them: one channel, 8-bit µ-law, and as long as it says? Browsers get it as it is.
fn is_memo(audio: &[u8]) -> bool {
    let word = |at: usize| {
        audio
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    audio.starts_with(b"RIFF")
        && audio.get(8..16) == Some(b"WAVEfmt ")
        && word(20) == Some(7)
        && word(22) == Some(1)
        && word(34) == Some(8)
}

/// `POST /v1/device/memos/{id}?task=…`: the file as the body. The same id again changes nothing, and a memo about a task
/// that is gone is dropped: the device could not do anything else with it.
pub async fn post(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(id): Path<Uuid>,
    Query(about): Query<About>,
    audio: Bytes,
) -> Result<StatusCode, ApiError> {
    let viewer = allowed(viewer, "write")?;
    let (Ok(recorded_at), Some(day), 1..=600, true) = (
        OffsetDateTime::from_unix_timestamp(about.recorded_at),
        day::iso(&about.day),
        about.seconds,
        is_memo(&audio),
    ) else {
        return Err(ApiError::InvalidRequest("not a voice memo".into()));
    };
    let mut c = state.db.acquire().await?;
    let limits = &state.config.limits.device;
    if repo::memo_bytes(&mut c, viewer.user_id).await? >= limits.memos_bytes {
        return Err(ApiError::InvalidRequest(
            "there is no room for more memos".into(),
        ));
    }
    if let Some(task) = repo::task_ref(&mut c, viewer.user_id, about.task).await? {
        let memo = repo::NewMemo {
            id,
            task: task.id,
            day,
            recorded_at,
            seconds: about.seconds,
            audio: &audio,
        };
        repo::add_memo(&mut c, viewer.user_id, &memo).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/memos/{id}`: on the website, by the one who recorded it.
pub async fn get(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    let mut c = state.db.acquire().await?;
    let audio = repo::memo_audio(&mut c, viewer.user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(TYPE)),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=86400"),
            ),
        ],
        audio,
    )
        .into_response())
}
