//! Media endpoints (`docs/06-api.md` §2.3, `docs/08-media-pipeline.md` §2), used by the
//! `image_upload` island. All need a signed-in user; cookie-authenticated requests send
//! `X-Baldosa-Client` (CSRF).
//!
//! | Method | Path | |
//! |---|---|---|
//! | POST | `/v1/media/uploads` | `{content_type, size_bytes}` → `201 UploadSlot`: presigned `PUT` to the private bucket |
//! | POST | `/v1/media/uploads/{id}/complete` | `{crop?: {x, y, size}}` → `202 ImageAccepted` |
//! | GET | `/v1/media/images/{id}` | `ImageView`, polled until `ready` or `failed` |
//! | POST | `/v1/media/images/{id}/recrop` | `{crop}` → `202 ImageAccepted`: a new image from the same original |

use std::{collections::BTreeMap, time::Duration};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use baldosa_core::media::{self, Crop, ImageFormat};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::User,
    error::{ApiError, ApiJson},
    media::process::sentence,
    published,
    repo::{
        images::{self, CropJson},
        uploads,
    },
    storage::ObjectStore,
};

/// `POST /v1/media/uploads` body.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateUpload {
    /// One of `limits.images.accepted_content_types` (`image/jpeg`, `image/png`, `image/webp`).
    pub content_type: String,
    /// Exact size of the file in bytes, at most `limits.images.max_original_bytes`. The `PUT` body
    /// must be exactly this long (the signature covers `Content-Length`).
    pub size_bytes: u64,
}

/// A presigned upload slot.
#[derive(Debug, Serialize, ToSchema)]
pub struct UploadSlot {
    pub upload_id: Uuid,
    /// Send the original's bytes here with `PUT` before `expires_at`.
    pub put_url: String,
    /// Always `PUT`.
    pub method: String,
    /// Headers the `PUT` must carry, exactly (currently `content-type`). `Content-Length` is set by
    /// the HTTP client from the body and must equal `size_bytes`.
    pub headers: BTreeMap<String, String>,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: OffsetDateTime,
}

/// A square crop `{x, y, size}` in the pixel space of the EXIF-oriented original, integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CropBody {
    pub x: u32,
    pub y: u32,
    /// Side of the square, at least `limits.images.min_crop_px`.
    pub size: u32,
}

impl From<CropBody> for Crop {
    fn from(c: CropBody) -> Self {
        Self {
            x: c.x,
            y: c.y,
            size: c.size,
        }
    }
}

impl From<CropJson> for CropBody {
    fn from(c: CropJson) -> Self {
        Self {
            x: c.x,
            y: c.y,
            size: c.size,
        }
    }
}

/// `POST /v1/media/uploads/{id}/complete` body.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CompleteUpload {
    /// The square the user chose; omitted → the centred square.
    #[serde(default)]
    pub crop: Option<CropBody>,
}

/// `POST /v1/media/images/{id}/recrop` body.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Recrop {
    pub crop: CropBody,
}

/// An image queued for processing.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImageAccepted {
    pub image_id: Uuid,
    /// `processing` (or the current status when a completed upload is completed again).
    pub status: String,
}

/// An image as its owner sees it.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImageView {
    pub image_id: Uuid,
    /// `processing` | `ready` | `failed`.
    pub status: String,
    /// Why processing failed, a sentence for the editor (only when `failed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    /// `#RRGGBB` (only when `ready`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    /// Public variant URLs keyed by nominal size (`"64"`, `"256"`, `"1024"`; only when `ready`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urls: Option<BTreeMap<String, String>>,
    /// The crop applied (known once processed, or when the client sent one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<CropBody>,
    /// Oriented size of the original (once processed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_height: Option<i32>,
    /// Short-lived presigned `GET` of the private original, for the re-crop UI (when it exists).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_url: Option<String>,
}

fn slot_lifetime(state: &AppState) -> Duration {
    Duration::from_secs(state.config.limits.images.upload_slot_lifetime_secs)
}

fn time_from(d: Duration) -> time::Duration {
    time::Duration::try_from(d).unwrap_or(time::Duration::MAX)
}

fn bytes_to_mb(n: u64) -> u64 {
    n / (1024 * 1024)
}

/// Requests an upload slot: checks the declared type and size and the per-user caps, records the
/// upload and returns a presigned `PUT` for `baldosa-private/incoming/{upload_id}`.
#[utoipa::path(
    post,
    path = "/v1/media/uploads",
    tag = "media",
    request_body = CreateUpload,
    responses(
        (status = 201, description = "Upload slot", body = UploadSlot),
        (status = 401, description = "Not signed in", body = crate::error::ErrorBody),
        (status = 409, description = "`limit_reached`: too many pending slots, uploads today or stored bytes", body = crate::error::ErrorBody),
        (status = 413, description = "`file_too_large`", body = crate::error::ErrorBody),
        (status = 415, description = "`unsupported_media_type`", body = crate::error::ErrorBody),
        (status = 429, description = "`rate_limited` (`limits.rate.upload_slots_per_user`)", body = crate::error::ErrorBody),
    )
)]
pub async fn post_upload(
    State(state): State<AppState>,
    User(user): User,
    ApiJson(body): ApiJson<CreateUpload>,
) -> Result<Response, ApiError> {
    if !user.can(crate::auth::session::MEDIA_UPLOAD) {
        return Err(ApiError::Forbidden);
    }
    let limits = &state.config.limits.images;
    let format = media::check_upload_request(
        &body.content_type,
        body.size_bytes,
        &limits.accepted_content_types,
        limits.max_original_bytes,
    )
    .map_err(|e| match e {
        media::UploadError::UnsupportedType { .. } => {
            ApiError::UnsupportedMediaType(sentence(&e.to_string()))
        }
        media::UploadError::TooLarge { .. } => ApiError::FileTooLarge(sentence(&e.to_string())),
        media::UploadError::Empty => ApiError::InvalidRequest(sentence(&e.to_string())),
    })?;
    if let Err(wait) = state.upload_slot_limit.check(user.user_id) {
        return Err(ApiError::RateLimited {
            retry_after_secs: wait.as_secs().max(1),
        });
    }
    let size = i64::try_from(body.size_bytes)
        .map_err(|_| ApiError::FileTooLarge("The file is too large.".to_owned()))?;

    let mut tx = state.db.begin().await?;
    uploads::lock_owner(&mut tx, user.user_id).await?;
    let usage = uploads::usage(&mut *tx, user.user_id).await?;
    if usage.pending >= i64::from(limits.pending_slots_per_user) {
        return Err(ApiError::LimitReached {
            message: format!(
                "Up to {} uploads can be in progress at once. Finish or wait for the others.",
                limits.pending_slots_per_user
            ),
            limit: "pending_slots_per_user",
            value: u64::from(limits.pending_slots_per_user),
        });
    }
    if usage.last_day >= i64::from(limits.uploads_per_user_day) {
        return Err(ApiError::LimitReached {
            message: format!(
                "Up to {} uploads per day. Try again tomorrow.",
                limits.uploads_per_user_day
            ),
            limit: "uploads_per_user_day",
            value: u64::from(limits.uploads_per_user_day),
        });
    }
    let stored = u64::try_from(usage.stored_bytes).unwrap_or(0);
    if stored.saturating_add(body.size_bytes) > limits.originals_bytes_per_user {
        return Err(ApiError::LimitReached {
            message: format!(
                "Your pictures can take up to {} MB in total. Remove unused pictures first.",
                bytes_to_mb(limits.originals_bytes_per_user)
            ),
            limit: "originals_bytes_per_user",
            value: limits.originals_bytes_per_user,
        });
    }

    let id = Uuid::now_v7();
    let lifetime = slot_lifetime(&state);
    let expires_at = OffsetDateTime::now_utc() + time_from(lifetime);
    uploads::insert(
        &mut *tx,
        id,
        user.user_id,
        format.content_type(),
        size,
        expires_at,
    )
    .await?;
    let presigned = state
        .storage
        .private()
        .presign_put(
            &uploads::incoming_key(id),
            format.content_type(),
            Some(body.size_bytes),
            lifetime,
        )
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    tx.commit().await?;

    // Browsers set Host and Content-Length themselves (and may not set them by hand).
    let headers = presigned
        .headers
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .filter(|(k, _)| k != "host" && k != "content-length")
        .collect();
    Ok((
        StatusCode::CREATED,
        Json(UploadSlot {
            upload_id: id,
            put_url: presigned.url,
            method: "PUT".to_owned(),
            headers,
            expires_at,
        }),
    )
        .into_response())
}

fn conflict(code: &'static str, message: &str) -> ApiError {
    ApiError::Conflict {
        code,
        message: message.to_owned(),
    }
}

async fn check_processing_cap(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    owner: Uuid,
) -> Result<(), ApiError> {
    let max = state.config.limits.images.processing_per_user;
    if images::count_processing(&mut *conn, owner).await? >= i64::from(max) {
        return Err(ApiError::LimitReached {
            message: format!(
                "Up to {max} pictures can be processed at once. Wait a moment and try again."
            ),
            limit: "processing_per_user",
            value: u64::from(max),
        });
    }
    Ok(())
}

fn check_crop(state: &AppState, crop: CropBody) -> Result<Crop, ApiError> {
    let limits = &state.config.limits.images;
    media::check_crop_request(crop.into(), limits.min_crop_px, limits.max_original_side_px)
        .map_err(|e| ApiError::InvalidRequest(sentence(&e.to_string())))
}

/// Completes an upload: checks that the original arrived (`HEAD`: size within the cap and exactly the
/// declared `size_bytes`, magic bytes of the declared type) and queues an image with the crop for the
/// worker, which re-checks the size before it reads the original.
#[utoipa::path(
    post,
    path = "/v1/media/uploads/{id}/complete",
    tag = "media",
    params(("id" = Uuid, Path, description = "Upload id")),
    request_body = CompleteUpload,
    responses(
        (status = 202, description = "Image queued (or, for an upload completed before, its first image)", body = ImageAccepted),
        (status = 400, description = "`invalid_request`: bad crop", body = crate::error::ErrorBody),
        (status = 404, description = "No such upload of yours", body = crate::error::ErrorBody),
        (status = 409, description = "`upload_not_received` (PUT first), `upload_expired`, `upload_size_mismatch` (the stored object is not `size_bytes` long; it is deleted) or `limit_reached` (processing_per_user)", body = crate::error::ErrorBody),
        (status = 413, description = "`file_too_large`: the stored object exceeds the cap (it is deleted)", body = crate::error::ErrorBody),
        (status = 415, description = "`unsupported_media_type`: the bytes are not the declared type (deleted)", body = crate::error::ErrorBody),
    )
)]
pub async fn post_complete(
    State(state): State<AppState>,
    User(user): User,
    Path(id): Path<Uuid>,
    ApiJson(body): ApiJson<CompleteUpload>,
) -> Result<Response, ApiError> {
    if !user.can(crate::auth::session::MEDIA_UPLOAD) {
        return Err(ApiError::Forbidden);
    }
    let limits = &state.config.limits.images;
    let crop = body.crop.map(|c| check_crop(&state, c)).transpose()?;
    let private = state.storage.private();

    // Storage calls happen outside any transaction (no row lock is held while the bucket answers);
    // the upload's state is checked again under its lock before anything is written.
    let upload = uploads::get(&state.db, id)
        .await?
        .filter(|u| u.owner_id == user.user_id)
        .ok_or(ApiError::NotFound)?;
    match upload.status.as_str() {
        "completed" => return answer_completed(&state, id).await,
        "expired" => return Err(upload_expired()),
        _ => {}
    }
    // The slot lifetime bounds when the PUT may start; a long upload may finish after it.
    let deadline = upload.expires_at + time_from(slot_lifetime(&state));
    if OffsetDateTime::now_utc() > deadline {
        return reject(&state, &upload, upload_expired()).await;
    }
    {
        let mut conn = state.db.acquire().await?;
        check_processing_cap(&mut conn, &state, user.user_id).await?;
    }

    let meta = private
        .head(&upload.object_key)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .ok_or_else(|| {
            conflict(
                "upload_not_received",
                "The picture has not arrived yet. Upload it, then try again.",
            )
        })?;
    let declared_bytes = u64::try_from(upload.declared_bytes).unwrap_or(0);
    let rejection = if let Err(e) = media::check_size(meta.size, limits.max_original_bytes) {
        Some(ApiError::FileTooLarge(sentence(&e.to_string())))
    } else if meta.size != declared_bytes {
        // The signature covers Content-Length on S3 and MinIO; this holds on any bucket.
        Some(conflict(
            "upload_size_mismatch",
            "The file that arrived is not the size that was announced. Choose the picture again.",
        ))
    } else {
        let head = private
            .get_prefix(&upload.object_key, media::SNIFF_BYTES)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .unwrap_or_default();
        let declared = ImageFormat::from_content_type(&upload.content_type);
        (media::sniff(&head) != declared || declared.is_none()).then(|| {
            ApiError::UnsupportedMediaType(format!(
                "This file isn't a {} picture. Use {}.",
                declared.map_or("supported", |f| match f {
                    ImageFormat::Jpeg => "JPEG",
                    ImageFormat::Png => "PNG",
                    ImageFormat::Webp => "WebP",
                }),
                media::describe_types(&limits.accepted_content_types)
            ))
        })
    };
    if let Some(err) = rejection {
        return reject(&state, &upload, err).await;
    }

    let mut tx = state.db.begin().await?;
    uploads::lock_owner(&mut tx, user.user_id).await?;
    let locked = uploads::lock_owned(&mut tx, id, user.user_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    match locked.status.as_str() {
        // A concurrent complete won: answer with its image.
        "completed" => {
            drop(tx);
            return answer_completed(&state, id).await;
        }
        "expired" => return Err(upload_expired()),
        _ => {}
    }
    check_processing_cap(&mut tx, &state, user.user_id).await?;
    let image = Uuid::now_v7();
    let size = i64::try_from(meta.size).unwrap_or(i64::MAX);
    images::insert_processing(&mut *tx, image, user.user_id, id, crop.map(CropJson::from)).await?;
    uploads::mark_completed(&mut *tx, id, size).await?;
    tx.commit().await?;
    Ok(accepted(image, "processing".to_owned()))
}

/// A retried complete (lost response) or a lost race: answer with the image the upload made.
async fn answer_completed(state: &AppState, upload: Uuid) -> Result<Response, ApiError> {
    let image = uploads::first_image(&state.db, upload)
        .await?
        .ok_or(ApiError::NotFound)?;
    let status = images::get(&state.db, image)
        .await?
        .map_or_else(|| "processing".to_owned(), |i| i.status);
    Ok(accepted(image, status))
}

/// Refuses a pending upload: it expires and its bytes are deleted. If a concurrent complete has
/// completed it meanwhile, that result stands (its object is not touched).
async fn reject(
    state: &AppState,
    upload: &uploads::Upload,
    err: ApiError,
) -> Result<Response, ApiError> {
    let mut tx = state.db.begin().await?;
    let still_pending = uploads::lock_owned(&mut tx, upload.id, upload.owner_id)
        .await?
        .is_some_and(|u| u.status == "pending");
    if !still_pending {
        drop(tx);
        return match uploads::get(&state.db, upload.id).await? {
            Some(u) if u.status == "completed" => answer_completed(state, upload.id).await,
            _ => Err(err),
        };
    }
    uploads::mark_expired(&mut *tx, upload.id).await?;
    tx.commit().await?;
    discard(&state.storage.private(), &upload.object_key).await;
    Err(err)
}

fn upload_expired() -> ApiError {
    conflict(
        "upload_expired",
        "This upload has expired. Choose the picture again.",
    )
}

fn accepted(image_id: Uuid, status: String) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(ImageAccepted { image_id, status }),
    )
        .into_response()
}

/// Best effort: a rejected original is deleted at once; the cleanup's orphan sweep catches failures.
async fn discard(private: &impl ObjectStore, key: &str) {
    if let Err(err) = private.delete(&[key.to_owned()]).await {
        tracing::warn!(%key, %err, "could not delete a rejected upload");
    }
}

/// An image of the signed-in user: status, accent colour and variant URLs once ready.
#[utoipa::path(
    get,
    path = "/v1/media/images/{id}",
    tag = "media",
    params(("id" = Uuid, Path, description = "Image id")),
    responses(
        (status = 200, description = "The image", body = ImageView),
        (status = 404, description = "No such image of yours", body = crate::error::ErrorBody),
    )
)]
pub async fn get_image(
    State(state): State<AppState>,
    User(user): User,
    Path(id): Path<Uuid>,
) -> Result<Json<ImageView>, ApiError> {
    let image = images::get(&state.db, id)
        .await?
        .filter(|i| i.owner_id == user.user_id)
        .ok_or(ApiError::NotFound)?;
    let ready = image.status == "ready";
    let base = state.config.public.cdn_base_url.trim_end_matches('/');
    let urls = (ready && image.variants == "live").then(|| {
        state
            .config
            .limits
            .images
            .variant_sizes_px
            .iter()
            .map(|s| {
                (
                    s.to_string(),
                    format!("{base}/{}", published::image_key(id, *s)),
                )
            })
            .collect()
    });
    let original_url = match image.upload_id {
        Some(upload) => match uploads::get(&state.db, upload).await? {
            Some(u) if u.status == "completed" => Some(
                state
                    .storage
                    .private()
                    .presign_get(&u.object_key, slot_lifetime(&state))
                    .await
                    .map_err(|e| ApiError::Internal(e.into()))?,
            ),
            _ => None,
        },
        None => None,
    };
    Ok(Json(ImageView {
        image_id: id,
        failure_reason: image.failure_reason.filter(|_| image.status == "failed"),
        accent_color: image.accent_color.filter(|_| ready),
        urls,
        crop: image.crop.map(|c| c.0.into()),
        original_width: image.original_width,
        original_height: image.original_height,
        original_url,
        status: image.status,
    }))
}

/// A new image from the same original with another crop. The old image and its variants are left
/// alone (published URLs are immutable); unused images are cleaned up later.
#[utoipa::path(
    post,
    path = "/v1/media/images/{id}/recrop",
    tag = "media",
    params(("id" = Uuid, Path, description = "Image to re-crop")),
    request_body = Recrop,
    responses(
        (status = 202, description = "New image queued", body = ImageAccepted),
        (status = 400, description = "`invalid_request`: bad crop", body = crate::error::ErrorBody),
        (status = 404, description = "No such image of yours", body = crate::error::ErrorBody),
        (status = 409, description = "`original_unavailable` or `limit_reached` (processing_per_user)", body = crate::error::ErrorBody),
    )
)]
pub async fn post_recrop(
    State(state): State<AppState>,
    User(user): User,
    Path(id): Path<Uuid>,
    ApiJson(body): ApiJson<Recrop>,
) -> Result<Response, ApiError> {
    if !user.can(crate::auth::session::MEDIA_UPLOAD) {
        return Err(ApiError::Forbidden);
    }
    let crop = check_crop(&state, body.crop)?;
    let mut tx = state.db.begin().await?;
    uploads::lock_owner(&mut tx, user.user_id).await?;
    let image = images::get(&mut *tx, id)
        .await?
        .filter(|i| i.owner_id == user.user_id)
        .ok_or(ApiError::NotFound)?;
    let unavailable = || {
        conflict(
            "original_unavailable",
            "The original of this picture is no longer available. Upload it again.",
        )
    };
    let upload = image.upload_id.ok_or_else(unavailable)?;
    let original = uploads::get(&mut *tx, upload)
        .await?
        .filter(|u| u.status == "completed")
        .ok_or_else(unavailable)?;
    if let (Some(w), Some(h)) = (image.original_width, image.original_height) {
        let (w, h) = (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
        media::resolve_crop(Some(crop), w, h, state.config.limits.images.min_crop_px)
            .map_err(|e| ApiError::InvalidRequest(sentence(&e.to_string())))?;
    }
    check_processing_cap(&mut tx, &state, user.user_id).await?;
    let new_id = Uuid::now_v7();
    images::insert_processing(
        &mut *tx,
        new_id,
        user.user_id,
        original.id,
        Some(crop.into()),
    )
    .await?;
    tx.commit().await?;
    Ok(accepted(new_id, "processing".to_owned()))
}
