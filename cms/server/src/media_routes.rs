//! Picture uploads (media/docs/media-pipeline.md, cms/docs/content-templates.md §7): the endpoints the
//! `image_upload` island calls, answered for an app at `/v1/mounts/{app}/media/…` (the gateway's
//! `cms_content` mount of the app's `/v1/media/…`). Each needs `<app>.media.upload`. Processing runs on
//! the bus ([`crate::jobs`]): `complete` publishes `media.image.submitted`.
//!
//! The CMS's own app (`/c/api`) has the same endpoints at `/v1/media/…`, for the pictures editors put in a
//! page's text; they need `cms.admin.media.upload`.
//!
//! | Method | Path | |
//! |---|---|---|
//! | POST | `…/media/uploads` | `{content_type, size_bytes}` → `201 {upload_id, put_url, method, headers, expires_at}`: a presigned `PUT` to the private bucket |
//! | POST | `…/media/uploads/{id}/complete` | `{crop?: {x, y, size}, shape?: "square" \| "original"}` → `202 {image_id, status}`; `original` keeps the picture's own shape (pictures in text), and takes no `crop` |
//! | GET | `…/media/images/{id}` | `{image_id, status, failure_reason?, accent_color?, urls?, crop?, original_*?}`, polled until `ready` or `failed` |
//! | POST | `…/media/images/{id}/recrop` | `{crop}` → `202 {image_id, status}`: a new picture from the same original |

use std::{collections::BTreeMap, time::Duration};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use media::{
    image::{self as rules, Crop, ImageFormat},
    process::sentence,
    storage::ObjectStore,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{MaybeViewer, Viewer},
    content,
    error::ApiError,
    jobs,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/mounts/{app}/media/uploads", post(post_upload))
        .route(
            "/v1/mounts/{app}/media/uploads/{id}/complete",
            post(post_complete),
        )
        .route("/v1/mounts/{app}/media/images/{id}", get(get_image))
        .route(
            "/v1/mounts/{app}/media/images/{id}/recrop",
            post(post_recrop),
        )
        .route("/v1/media/uploads", post(post_upload))
        .route("/v1/media/uploads/{id}/complete", post(post_complete))
        .route("/v1/media/images/{id}", get(get_image))
}

/// Uploading pictures for pages, in the CMS's own app.
pub const UPLOAD: &str = "cms.admin.media.upload";

/// Path parameters of an upload endpoint: `app` when an app mounts it, none in the CMS's own app.
#[derive(Debug, Deserialize)]
pub struct Place {
    #[serde(default)]
    app: Option<String>,
}

/// [`Place`] and the upload or picture.
#[derive(Debug, Deserialize)]
pub struct PlaceAndId {
    #[serde(default)]
    app: Option<String>,
    id: Uuid,
}

/// What a picture is cut to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// A square, for tiles, with a master apps render from.
    #[default]
    Square,
    /// Its own: only scaled, for text.
    Original,
}

impl Shape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Square => "square",
            Self::Original => "original",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s == "original" {
            Self::Original
        } else {
            Self::Square
        }
    }

    /// The nominal sizes (sides, or widths) published for it.
    pub fn sizes(self, limits: &crate::config::ImageLimits) -> &[u32] {
        match self {
            Self::Square => &limits.variant_sizes_px,
            Self::Original => &limits.original_widths_px,
        }
    }
}

/// The original's key in the private bucket (under the CMS's prefix).
pub fn original_key(upload: Uuid) -> String {
    format!("incoming/{upload}")
}

/// The lossless master's key in the private bucket.
pub fn master_key(image: Uuid) -> String {
    format!("masters/{image}.webp")
}

/// A variant's key in the public bucket.
pub fn variant_key(image: Uuid, size: u32) -> String {
    format!("i/{image}/{size}.webp")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUpload {
    pub content_type: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CropBody {
    pub x: u32,
    pub y: u32,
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

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteUpload {
    #[serde(default)]
    pub crop: Option<CropBody>,
    #[serde(default)]
    pub shape: Shape,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recrop {
    pub crop: CropBody,
}

fn refused(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::Refused(status, code, message.into())
}

fn limit(message: impl Into<String>) -> ApiError {
    refused(StatusCode::CONFLICT, "limit_reached", message)
}

fn time_from(d: Duration) -> time::Duration {
    time::Duration::try_from(d).unwrap_or(time::Duration::MAX)
}

fn slot_lifetime(state: &AppState) -> Duration {
    Duration::from_secs(
        u64::try_from(state.config.limits.images.upload_slot_lifetime_secs).unwrap_or(0),
    )
}

/// The mounted app exists and the caller may upload there (or in the CMS's own app).
async fn uploader(
    state: &AppState,
    viewer: Option<Viewer>,
    app: Option<&str>,
) -> Result<Viewer, ApiError> {
    let Some(app) = app else {
        let v = viewer.ok_or(ApiError::Unauthenticated)?;
        return if v.can(UPLOAD) {
            Ok(v)
        } else {
            Err(ApiError::Forbidden)
        };
    };
    content::repo::space(&state.db, app)
        .await?
        .filter(|s| s.mounted)
        .ok_or(ApiError::NotFound)?;
    let v = viewer.ok_or(ApiError::Unauthenticated)?;
    if !v.can(&format!("{app}.media.upload")) {
        return Err(ApiError::Forbidden);
    }
    Ok(v)
}

fn json_body<T: for<'de> Deserialize<'de> + Default>(body: &[u8]) -> Result<T, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(body).map_err(|e| ApiError::InvalidRequest(format!("invalid body: {e}")))
}

/// Serialises a person's uploads (caps are counted under this lock).
async fn lock_owner(conn: &mut PgConnection, owner: Uuid) -> Result<(), sqlx::Error> {
    // No users table (ADR-0037): a transaction-level advisory lock on the person, named for this use.
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtextextended('cms.media:' || $1::text, 0))",
        owner.to_string()
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// `POST …/media/uploads`.
pub async fn post_upload(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(Place { app }): Path<Place>,
    Json(body): Json<CreateUpload>,
) -> Result<Response, ApiError> {
    let user = uploader(&state, viewer, app.as_deref()).await?.user_id;
    let limits = &state.config.limits.images;
    let format = rules::check_upload_request(
        &body.content_type,
        body.size_bytes,
        &limits.accepted_content_types,
        limits.max_original_bytes,
    )
    .map_err(|e| match e {
        rules::UploadError::UnsupportedType { .. } => refused(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            sentence(&e.to_string()),
        ),
        rules::UploadError::TooLarge { .. } => refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
            sentence(&e.to_string()),
        ),
        rules::UploadError::Empty => ApiError::InvalidRequest(sentence(&e.to_string())),
    })?;
    let size = i64::try_from(body.size_bytes)
        .map_err(|_| ApiError::InvalidRequest("The file is too large.".into()))?;
    let mut tx = state.db.begin().await?;
    lock_owner(&mut tx, user).await?;
    let usage = sqlx::query!(
        r#"SELECT
             count(*) FILTER (WHERE status = 'pending' AND expires_at > now()) AS "pending!",
             count(*) FILTER (WHERE created_at > now() - interval '1 day') AS "last_day!",
             coalesce(sum(actual_bytes) FILTER (WHERE status = 'completed'), 0)::bigint AS "stored!"
           FROM uploads WHERE owner_id = $1"#,
        user
    )
    .fetch_one(&mut *tx)
    .await?;
    if usage.pending >= limits.pending_slots_per_user {
        return Err(limit(format!(
            "Up to {} uploads can be in progress at once. Finish or wait for the others.",
            limits.pending_slots_per_user
        )));
    }
    if usage.last_day >= limits.uploads_per_user_day {
        return Err(limit(format!(
            "Up to {} uploads per day. Try again tomorrow.",
            limits.uploads_per_user_day
        )));
    }
    if usage.stored.saturating_add(size) > limits.originals_bytes_per_user {
        return Err(limit(format!(
            "Your pictures can take up to {} MB in total. Remove unused pictures first.",
            limits.originals_bytes_per_user / (1024 * 1024)
        )));
    }
    let id = Uuid::now_v7();
    let lifetime = slot_lifetime(&state);
    let expires_at = OffsetDateTime::now_utc() + time_from(lifetime);
    sqlx::query!(
        "INSERT INTO uploads (id, owner_id, content_type, declared_bytes, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
        id,
        user,
        format.content_type(),
        size,
        expires_at
    )
    .execute(&mut *tx)
    .await?;
    let private = &state.buckets.private;
    let presigned = private
        .inner()
        .presign_put(
            &private.key(&original_key(id)),
            format.content_type(),
            Some(body.size_bytes),
            lifetime,
        )
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    tx.commit().await?;
    let headers: BTreeMap<String, String> = presigned
        .headers
        .into_iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .filter(|(k, _)| k != "host" && k != "content-length")
        .collect();
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "upload_id": id,
            "put_url": presigned.url,
            "method": "PUT",
            "headers": headers,
            "expires_at": crate::content::render::rfc3339(expires_at),
        })),
    )
        .into_response())
}

fn accepted(image_id: Uuid, status: &str) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({ "image_id": image_id, "status": status })),
    )
        .into_response()
}

fn check_crop(state: &AppState, crop: CropBody) -> Result<Crop, ApiError> {
    let l = &state.config.limits.images;
    rules::check_crop_request(crop.into(), l.min_crop_px, l.max_original_side_px)
        .map_err(|e| ApiError::InvalidRequest(sentence(&e.to_string())))
}

async fn check_processing_cap(
    conn: &mut PgConnection,
    state: &AppState,
    owner: Uuid,
) -> Result<(), ApiError> {
    let max = state.config.limits.images.processing_per_user;
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM images WHERE owner_id = $1 AND status = 'processing'"#,
        owner
    )
    .fetch_one(&mut *conn)
    .await?;
    if n >= max {
        return Err(limit(format!(
            "Up to {max} pictures can be processed at once. Wait a moment and try again."
        )));
    }
    Ok(())
}

/// Inserts a picture to process and publishes `media.image.submitted`, in `conn`'s transaction.
async fn submit(
    conn: &mut PgConnection,
    state: &AppState,
    owner: Uuid,
    upload: Uuid,
    crop: Option<Crop>,
    shape: Shape,
) -> Result<Uuid, ApiError> {
    let id = Uuid::now_v7();
    let crop = crop.map(|c| json!({ "x": c.x, "y": c.y, "size": c.size }));
    sqlx::query!(
        "INSERT INTO images (id, owner_id, upload_id, crop, shape) VALUES ($1, $2, $3, $4, $5)",
        id,
        owner,
        upload,
        crop,
        shape.as_str()
    )
    .execute(&mut *conn)
    .await?;
    state
        .publisher
        .publish(
            conn,
            bus::Message::new(jobs::IMAGE_SUBMITTED, json!({ "image_id": id })).key(id.to_string()),
        )
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(id)
}

struct UploadRow {
    id: Uuid,
    owner_id: Uuid,
    content_type: String,
    declared_bytes: i64,
    status: String,
    expires_at: OffsetDateTime,
}

async fn upload_of<'e>(
    db: impl sqlx::PgExecutor<'e>,
    id: Uuid,
) -> Result<Option<UploadRow>, sqlx::Error> {
    sqlx::query_as!(
        UploadRow,
        "SELECT id, owner_id, content_type, declared_bytes, status, expires_at
         FROM uploads WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

fn expired() -> ApiError {
    refused(
        StatusCode::CONFLICT,
        "upload_expired",
        "This upload has expired. Choose the picture again.",
    )
}

async fn answer_completed(state: &AppState, upload: Uuid) -> Result<Response, ApiError> {
    let first = sqlx::query!(
        "SELECT id, status FROM images WHERE upload_id = $1 ORDER BY id LIMIT 1",
        upload
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(accepted(first.id, &first.status))
}

/// Marks a refused upload expired and deletes its bytes.
async fn reject(state: &AppState, upload: &UploadRow, err: ApiError) -> Result<Response, ApiError> {
    let n = sqlx::query!(
        "UPDATE uploads SET status = 'expired' WHERE id = $1 AND status = 'pending'",
        upload.id
    )
    .execute(&state.db)
    .await?
    .rows_affected();
    if n == 0 {
        if let Some(u) = upload_of(&state.db, upload.id).await?
            && u.status == "completed"
        {
            return answer_completed(state, upload.id).await;
        }
        return Err(err);
    }
    if let Err(e) = state
        .buckets
        .private
        .delete(&[original_key(upload.id)])
        .await
    {
        tracing::warn!(upload = %upload.id, error = %e, "could not delete a refused upload");
    }
    Err(err)
}

/// `POST …/media/uploads/{id}/complete`.
pub async fn post_complete(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(PlaceAndId { app, id }): Path<PlaceAndId>,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    let user = uploader(&state, viewer, app.as_deref()).await?.user_id;
    let body: CompleteUpload = json_body(&body)?;
    if body.shape == Shape::Original && body.crop.is_some() {
        return Err(ApiError::InvalidRequest(
            "A picture in its own shape is not cropped.".into(),
        ));
    }
    let crop = body.crop.map(|c| check_crop(&state, c)).transpose()?;
    let limits = &state.config.limits.images;
    let upload = upload_of(&state.db, id)
        .await?
        .filter(|u| u.owner_id == user)
        .ok_or(ApiError::NotFound)?;
    match upload.status.as_str() {
        "completed" => return answer_completed(&state, id).await,
        "expired" => return Err(expired()),
        _ => {}
    }
    if OffsetDateTime::now_utc() > upload.expires_at + time_from(slot_lifetime(&state)) {
        return reject(&state, &upload, expired()).await;
    }
    let private = &state.buckets.private;
    let key = original_key(id);
    let meta = private
        .head(&key)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .ok_or_else(|| {
            refused(
                StatusCode::CONFLICT,
                "upload_not_received",
                "The picture has not arrived yet. Upload it, then try again.",
            )
        })?;
    let declared_bytes = u64::try_from(upload.declared_bytes).unwrap_or(0);
    let rejection = if let Err(e) = rules::check_size(meta.size, limits.max_original_bytes) {
        Some(refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
            sentence(&e.to_string()),
        ))
    } else if meta.size != declared_bytes {
        Some(refused(
            StatusCode::CONFLICT,
            "upload_size_mismatch",
            "The file that arrived is not the size that was announced. Choose the picture again.",
        ))
    } else {
        let head = private
            .get_prefix(&key, rules::SNIFF_BYTES)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .unwrap_or_default();
        let declared = ImageFormat::from_content_type(&upload.content_type);
        (declared.is_none() || rules::sniff(&head) != declared).then(|| {
            refused(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                format!(
                    "This file isn't the picture it claims to be. Use {}.",
                    rules::describe_types(&limits.accepted_content_types)
                ),
            )
        })
    };
    if let Some(err) = rejection {
        return reject(&state, &upload, err).await;
    }
    let mut tx = state.db.begin().await?;
    lock_owner(&mut tx, user).await?;
    let locked = upload_of(&mut *tx, id).await?.ok_or(ApiError::NotFound)?;
    match locked.status.as_str() {
        "completed" => {
            drop(tx);
            return answer_completed(&state, id).await;
        }
        "expired" => return Err(expired()),
        _ => {}
    }
    check_processing_cap(&mut tx, &state, user).await?;
    sqlx::query!(
        "UPDATE uploads SET status = 'completed', actual_bytes = $2, completed_at = now()
         WHERE id = $1",
        id,
        i64::try_from(meta.size).unwrap_or(i64::MAX)
    )
    .execute(&mut *tx)
    .await?;
    let image = submit(&mut tx, &state, user, id, crop, body.shape).await?;
    tx.commit().await?;
    Ok(accepted(image, "processing"))
}

/// `GET …/media/images/{id}`.
pub async fn get_image(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(PlaceAndId { app, id }): Path<PlaceAndId>,
) -> Result<Response, ApiError> {
    let user = uploader(&state, viewer, app.as_deref()).await?.user_id;
    let img = sqlx::query!(
        "SELECT i.status, i.failure_reason, i.accent_color, i.crop, i.original_width,
                i.original_height, i.withdrawn_at, i.upload_id, i.shape, u.status AS upload_status
         FROM images i JOIN uploads u ON u.id = i.upload_id
         WHERE i.id = $1 AND i.owner_id = $2",
        id,
        user
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let ready = img.status == "ready" && img.withdrawn_at.is_none();
    let mut out = json!({ "image_id": id, "status": img.status });
    if img.status == "failed" {
        out["failure_reason"] = json!(img.failure_reason);
    }
    if ready {
        out["accent_color"] = json!(img.accent_color);
        let urls: BTreeMap<String, String> = Shape::parse(&img.shape)
            .sizes(&state.config.limits.images)
            .iter()
            .map(|s| (s.to_string(), state.config.variant_url(id, *s)))
            .collect();
        out["urls"] = json!(urls);
    }
    if let Some(c) = img.crop {
        out["crop"] = c;
    }
    if let (Some(w), Some(h)) = (img.original_width, img.original_height) {
        out["original_width"] = json!(w);
        out["original_height"] = json!(h);
    }
    if img.upload_status == "completed" {
        let private = &state.buckets.private;
        let url = private
            .inner()
            .presign_get(
                &private.key(&original_key(img.upload_id)),
                slot_lifetime(&state),
            )
            .await
            .map_err(|e| ApiError::Internal(e.into()))?;
        out["original_url"] = json!(url);
    }
    Ok(Json(out).into_response())
}

/// `POST …/media/images/{id}/recrop`.
pub async fn post_recrop(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(PlaceAndId { app, id }): Path<PlaceAndId>,
    Json(body): Json<Recrop>,
) -> Result<Response, ApiError> {
    let user = uploader(&state, viewer, app.as_deref()).await?.user_id;
    let crop = check_crop(&state, body.crop)?;
    let mut tx = state.db.begin().await?;
    lock_owner(&mut tx, user).await?;
    let img = sqlx::query!(
        "SELECT i.upload_id, i.original_width, i.original_height, u.status AS upload_status
         FROM images i JOIN uploads u ON u.id = i.upload_id
         WHERE i.id = $1 AND i.owner_id = $2",
        id,
        user
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if img.upload_status != "completed" {
        return Err(refused(
            StatusCode::CONFLICT,
            "original_unavailable",
            "The original of this picture is no longer available. Upload it again.",
        ));
    }
    if let (Some(w), Some(h)) = (img.original_width, img.original_height) {
        let (w, h) = (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
        rules::resolve_crop(Some(crop), w, h, state.config.limits.images.min_crop_px)
            .map_err(|e| ApiError::InvalidRequest(sentence(&e.to_string())))?;
    }
    check_processing_cap(&mut tx, &state, user).await?;
    let new_id = submit(
        &mut tx,
        &state,
        user,
        img.upload_id,
        Some(crop),
        Shape::Square,
    )
    .await?;
    tx.commit().await?;
    Ok(accepted(new_id, "processing"))
}
