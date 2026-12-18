//! Ads come from the CMS (ADR-0029, cms/docs/content-templates.md §9). People write ads in the CMS
//! (inside Baldosa, through the gateway's `cms_content` mount); Baldosa keeps what the wall needs as a
//! listing (same id) and renders its own tile sizes from the CMS's master pictures. Everything runs on
//! Baldosa's bus, so either side can be down and catch up:
//!
//! ```text
//! CMS ── POST /internal/cms/events (signed) ──▶ [`events`] ── publish cms.document.* (dedup cms:<id>)
//!   cms.document.saved   ──▶ `ads-project`        ([`project`]): upsert the listing, queue its picture
//!   cms.document.deleted ──▶ `ads-project`        ([`project`]): withdraw and delete the listing
//!   tile-images.render   ──▶ `tile-images-render` ([`render`]): master → i/{id}/{size}.webp, ready
//!   tile-images.sweep    ──▶ `tile-images-sweep`  ([`sweep`], every cms.render_sweep_secs): pictures
//!                            still waiting (or back on the wall after moderation) are queued again
//! ```
//!
//! The CMS retries an event until Baldosa answers `2xx`; `cms resend` there publishes them again.

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::post,
};
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::Config,
    outbox, published,
    repo::images::{self, CropJson, Ready},
    storage::{CACHE_IMMUTABLE, ObjectStore, S3Bucket, WEBP},
};

pub const DOCUMENT_SAVED: &str = "cms.document.saved";
pub const DOCUMENT_DELETED: &str = "cms.document.deleted";
pub const RENDER: &str = "tile-images.render";
pub const SWEEP: &str = "tile-images.sweep";
/// The CMS template of ads.
pub const TEMPLATE: &str = "baldosa.ad";
pub const SIGNATURE_HEADER: &str = "cms-signature";
pub const APP_HEADER: &str = "cms-app";

/// What the handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub public: S3Bucket,
    pub http: reqwest::Client,
}

impl Services {
    pub fn new(config: Arc<Config>, public: S3Bucket) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.limits.cms.request_timeout_secs))
                .build()?,
            config,
            public,
        })
    }
}

fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the CMS services"))
}

// --- Intake -----------------------------------------------------------------------------------------

/// `POST /internal/cms/events` on the internal listener.
pub fn router() -> Router<AppState> {
    Router::new().route("/internal/cms/events", post(events))
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

#[derive(Deserialize)]
struct Envelope {
    id: Uuid,
    topic: String,
    payload: Value,
}

/// Checks the CMS's signature and puts the event on Baldosa's bus, once (dedup `cms:<message id>`).
pub async fn events(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let production = state.config.environment == crate::config::Environment::Production;
    if !state.config.cms.enabled(production) {
        return answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "cms_disabled" }),
        );
    }
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Err(e) = bui_server::signing::verify(
        &state.config.cms.secret,
        headers.get(SIGNATURE_HEADER).and_then(|v| v.to_str().ok()),
        method.as_str(),
        target,
        &body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.cms.signature_tolerance_secs,
    ) {
        tracing::warn!(error = %e, "CMS event with a bad signature");
        return answer(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "invalid_signature" }),
        );
    }
    let Ok(env) = serde_json::from_slice::<Envelope>(&body) else {
        return answer(StatusCode::BAD_REQUEST, json!({ "error": "invalid" }));
    };
    let topic = match env.topic.as_str() {
        "document.saved" => DOCUMENT_SAVED,
        "document.deleted" => DOCUMENT_DELETED,
        _ => return answer(StatusCode::OK, json!({ "status": "ignored" })),
    };
    let key = env
        .payload
        .get("document_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let publisher = bus::Publisher::new(state.config.limits.bus.clone());
    let run = async {
        let mut tx = state.db.begin().await?;
        let p = publisher
            .publish(
                &mut tx,
                bus::Message::new(topic, env.payload)
                    .key(key)
                    .dedup(format!("cms:{}", env.id)),
            )
            .await?;
        tx.commit().await?;
        Ok::<bool, anyhow::Error>(p.duplicate)
    };
    match run.await {
        Ok(duplicate) => answer(
            StatusCode::OK,
            json!({ "status": if duplicate { "duplicate" } else { "accepted" } }),
        ),
        Err(e) => {
            tracing::error!(error = %e, "could not accept a CMS event");
            answer(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "error": "internal" }),
            )
        }
    }
}

// --- Projection -------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct TileImage {
    pub id: Uuid,
    pub status: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct Projection {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub tile_image: Option<TileImage>,
}

/// `document.saved` as the CMS sends it.
#[derive(Debug, Deserialize)]
pub struct SavedDoc {
    pub document_id: Uuid,
    pub template: String,
    pub owner_id: Uuid,
    pub version: i32,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub projection: Projection,
}

/// What [`apply_saved`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// The listing is written (and its picture queued when new).
    Projected { render: Option<Uuid> },
    /// Nothing to do: why.
    Skipped(String),
}

/// Writes the listing for `d` in `conn`'s transaction and queues the bucket updates. Ignores older
/// versions; an ad whose tile picture is not ready yet waits for the event that says it is.
pub async fn apply_saved(
    conn: &mut sqlx::PgConnection,
    d: &SavedDoc,
) -> Result<Applied, sqlx::Error> {
    if d.template != TEMPLATE {
        return Ok(Applied::Skipped(format!("{} is not an ad", d.template)));
    }
    let owner_known = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE id = $1) AS "e!""#,
        d.owner_id
    )
    .fetch_one(&mut *conn)
    .await?;
    if !owner_known {
        return Ok(Applied::Skipped(
            "the owner has not used Baldosa yet".into(),
        ));
    }
    let existing = sqlx::query!(
        "SELECT owner_id, cms_version, cms_hidden, moderation FROM listings WHERE id = $1 FOR UPDATE",
        d.document_id
    )
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(e) = &existing {
        if e.owner_id != d.owner_id {
            return Ok(Applied::Skipped("the ad changed owner".into()));
        }
        if e.cms_version > d.version {
            return Ok(Applied::Skipped(format!("version {} is older", d.version)));
        }
    }
    let tile = d
        .projection
        .tile_image
        .as_ref()
        .filter(|t| t.status == "ready");
    if existing.is_none() && tile.is_none() {
        return Ok(Applied::Skipped("waiting for its tile picture".into()));
    }
    let title = d
        .projection
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Ad");
    let accent = d
        .projection
        .accent
        .as_deref()
        .filter(|a| a.len() == 7 && a.starts_with('#'))
        .map(str::to_ascii_uppercase);
    let mut render = None;
    if let Some(t) = tile {
        let inserted = sqlx::query_scalar!(
            "INSERT INTO images (id, owner_id, status) VALUES ($1, $2, 'processing')
             ON CONFLICT (id) DO NOTHING RETURNING id",
            t.id,
            d.owner_id
        )
        .fetch_optional(&mut *conn)
        .await?;
        render = inserted;
    }
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title, accent_color, moderation, cms_version, cms_hidden)
         VALUES ($1, $2, $3, $4, CASE WHEN $6 THEN 'hidden' ELSE 'visible' END, $5, $6)
         ON CONFLICT (id) DO UPDATE SET
             title = EXCLUDED.title,
             accent_color = EXCLUDED.accent_color,
             cms_version = EXCLUDED.cms_version,
             moderation = CASE
                 WHEN EXCLUDED.cms_hidden THEN 'hidden'
                 WHEN listings.cms_hidden THEN 'visible'
                 ELSE listings.moderation END,
             cms_hidden = EXCLUDED.cms_hidden,
             updated_at = now()",
        d.document_id,
        d.owner_id,
        title,
        accent,
        d.version,
        d.hidden
    )
    .execute(&mut *conn)
    .await?;
    if let Some(t) = tile {
        let current = sqlx::query_scalar!(
            "SELECT image_id FROM listing_images WHERE listing_id = $1 AND position = 0",
            d.document_id
        )
        .fetch_optional(&mut *conn)
        .await?;
        if current != Some(t.id) {
            sqlx::query!(
                "DELETE FROM listing_images WHERE listing_id = $1",
                d.document_id
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query!(
                "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 0, $2)",
                d.document_id,
                t.id
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    let was_hidden = existing.as_ref().is_some_and(|e| e.moderation == "hidden");
    let now_hidden = sqlx::query_scalar!(
        "SELECT moderation = 'hidden' AS \"h!\" FROM listings WHERE id = $1",
        d.document_id
    )
    .fetch_one(&mut *conn)
    .await?;
    match (was_hidden, now_hidden) {
        (false, true) => outbox::listing_hidden(conn, d.document_id).await?,
        (true, false) => outbox::listing_unhidden(conn, d.document_id).await?,
        _ => outbox::listing_edited(conn, d.document_id).await?,
    };
    Ok(Applied::Projected { render })
}

#[derive(Debug, Deserialize)]
struct DeletedDoc {
    document_id: Uuid,
}

/// Takes the listing off the wall and deletes it (its rental keeps the tile, empty).
pub async fn apply_deleted(conn: &mut sqlx::PgConnection, id: Uuid) -> Result<bool, sqlx::Error> {
    let exists = sqlx::query_scalar!("SELECT id FROM listings WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_none() {
        return Ok(false);
    }
    outbox::withdraw_listings(conn, &[id]).await?;
    let tiles = sqlx::query!(
        "UPDATE rentals SET listing_id = NULL WHERE listing_id = $1 RETURNING x, y",
        id
    )
    .fetch_all(&mut *conn)
    .await?;
    sqlx::query!("DELETE FROM listings WHERE id = $1", id)
        .execute(&mut *conn)
        .await?;
    if !tiles.is_empty() {
        let t: Vec<(i32, i32)> = tiles.iter().map(|r| (r.x, r.y)).collect();
        outbox::rental_changed(conn, &[], &t).await?;
    }
    Ok(true)
}

/// `ads-project`: `cms.document.saved` and `cms.document.deleted`, in the delivery's transaction.
pub async fn project(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    if msg.topic == DOCUMENT_DELETED {
        let d: DeletedDoc = msg.payload_as()?;
        let done = apply_deleted(ctx.tx(), d.document_id).await?;
        return Ok(Outcome::done_with(json!({ "deleted": done })));
    }
    let d: SavedDoc = msg.payload_as()?;
    match apply_saved(ctx.tx(), &d).await? {
        Applied::Skipped(why) => Ok(Outcome::Skip(why)),
        Applied::Projected { render } => {
            if let Some(id) = render {
                ctx.publish(
                    bus::Message::new(RENDER, json!({ "image_id": id })).key(id.to_string()),
                )
                .await?;
            }
            Ok(Outcome::done_with(
                json!({ "listing": d.document_id, "render": render }),
            ))
        }
    }
}

// --- The CMS's internal API ---------------------------------------------------------------------------

/// Why a call to the CMS failed.
#[derive(Debug, thiserror::Error)]
pub enum CmsError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Unavailable(String),
}

/// A signed request to the CMS's internal API.
pub async fn call(
    http: &reqwest::Client,
    config: &Config,
    method: reqwest::Method,
    path: &str,
) -> Result<Vec<u8>, CmsError> {
    let url = format!("{}{path}", config.cms.internal_url.trim_end_matches('/'));
    let sig = bui_server::signing::sign(
        &config.cms.secret,
        OffsetDateTime::now_utc().unix_timestamp(),
        method.as_str(),
        path,
        b"",
    )
    .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    let res = http
        .request(method, url)
        .header(SIGNATURE_HEADER, sig)
        .header(APP_HEADER, "baldosa")
        .send()
        .await
        .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(CmsError::NotFound);
    }
    if !res.status().is_success() {
        return Err(CmsError::Unavailable(format!(
            "the CMS answered {}",
            res.status()
        )));
    }
    let max = config.limits.cms.master_bytes;
    if res.content_length().is_some_and(|n| n > max as u64) {
        return Err(CmsError::Unavailable("too large".into()));
    }
    let bytes = res
        .bytes()
        .await
        .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    if bytes.len() > max {
        return Err(CmsError::Unavailable("too large".into()));
    }
    Ok(bytes.to_vec())
}

/// Fetches an ad from the CMS and projects it now (attaching an ad whose event has not arrived yet).
pub async fn fetch_and_project(
    db: &sqlx::PgPool,
    config: &Config,
    id: Uuid,
) -> Result<Applied, CmsError> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(config.limits.cms.request_timeout_secs))
        .build()
        .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    let body = call(
        &http,
        config,
        reqwest::Method::GET,
        &format!("/internal/documents/{id}"),
    )
    .await?;
    let d: SavedDoc =
        serde_json::from_slice(&body).map_err(|e| CmsError::Unavailable(e.to_string()))?;
    let publisher = bus::Publisher::new(config.limits.bus.clone());
    let run = async {
        let mut tx = db.begin().await?;
        let applied = apply_saved(&mut tx, &d).await?;
        if let Applied::Projected { render: Some(img) } = &applied {
            publisher
                .publish(
                    &mut tx,
                    bus::Message::new(RENDER, json!({ "image_id": img })).key(img.to_string()),
                )
                .await?;
        }
        tx.commit().await?;
        Ok::<Applied, anyhow::Error>(applied)
    };
    run.await.map_err(|e| CmsError::Unavailable(e.to_string()))
}

// --- Rendering ----------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct RenderMsg {
    image_id: Uuid,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `tile-images.render`: fetches the CMS's master, renders Baldosa's sizes, writes them to the public
/// bucket and marks the picture ready (its listings are republished). Writing twice is harmless.
pub async fn render(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: RenderMsg = msg.payload_as()?;
    let s = services(ctx)?;
    let (config, public, http) = (s.config.clone(), s.public.clone(), s.http.clone());
    let status = sqlx::query_scalar!("SELECT status FROM images WHERE id = $1", m.image_id)
        .fetch_optional(ctx.tx())
        .await?;
    match status.as_deref() {
        None => return Ok(Outcome::Skip("no such picture".into())),
        Some("processing") => {}
        Some(other) => return Ok(Outcome::Skip(format!("already {other}"))),
    }
    let master = match call(
        &http,
        &config,
        reqwest::Method::GET,
        &format!("/internal/media/images/{}/master", m.image_id),
    )
    .await
    {
        Ok(b) => b,
        Err(CmsError::NotFound) => {
            images::mark_failed(
                ctx.tx(),
                m.image_id,
                "The picture is no longer available.",
                Some("the CMS has no master"),
            )
            .await?;
            outbox::image_failed(ctx.tx(), m.image_id).await?;
            return Ok(Outcome::done_with(json!({ "failed": "no master" })));
        }
        Err(CmsError::Unavailable(e)) => return Err(HandlerError::Retry(e)),
    };
    let sizes = config.limits.images.variant_sizes_px.clone();
    let (q, qs, max_side) = (
        config.media.webp_quality,
        config.media.webp_quality_small,
        config.limits.images.max_original_side_px,
    );
    let side = master.len();
    let rendered = tokio::task::spawn_blocking(move || {
        media::process::render(&master, &sizes, q, qs, max_side)
    })
    .await
    .map_err(HandlerError::retry)?
    .map_err(|e| HandlerError::Fatal(e.0))?;
    for (size, body) in &rendered.variants {
        public
            .put(
                &published::image_key(m.image_id, *size),
                body.clone(),
                WEBP,
                CACHE_IMMUTABLE,
            )
            .await
            .map_err(HandlerError::retry)?;
    }
    let largest = rendered.variants.last().map_or(0, |(s, _)| *s);
    images::mark_ready(
        ctx.tx(),
        m.image_id,
        &Ready {
            accent_color: rendered.accent_color.clone(),
            width: i32::try_from(largest).unwrap_or(i32::MAX),
            height: i32::try_from(largest).unwrap_or(i32::MAX),
            sha256: rendered.sha256.to_vec(),
            crop: CropJson {
                x: 0,
                y: 0,
                size: largest,
            },
            variants: "live",
        },
    )
    .await?;
    outbox::image_ready(ctx.tx(), m.image_id).await?;
    Ok(Outcome::done_with(json!({
        "accent_color": rendered.accent_color,
        "master_bytes": side,
        "master_sha256": hex(&rendered.sha256),
    })))
}

/// `tile-images.sweep`: pictures waiting for their sizes (new, or back on the wall after their
/// variants were purged) are queued for [`render`]; each is leased so it is queued once at a time.
pub async fn sweep(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    let batch = s.config.limits.cms.render_batch;
    let lease = i64::try_from(s.config.bus.lease_secs.saturating_mul(2)).unwrap_or(i64::MAX);
    let ids = sqlx::query_scalar!(
        "UPDATE images SET run_after = now() + make_interval(secs => $2::bigint::double precision)
         WHERE id IN (
             SELECT id FROM images WHERE status = 'processing' AND run_after <= now()
             ORDER BY run_after LIMIT $1 FOR UPDATE SKIP LOCKED
         )
         RETURNING id",
        batch,
        lease
    )
    .fetch_all(ctx.tx())
    .await?;
    for id in &ids {
        ctx.publish(bus::Message::new(RENDER, json!({ "image_id": id })).key(id.to_string()))
            .await?;
    }
    if ids.is_empty() {
        Ok(Outcome::Skip("nothing waiting".into()))
    } else {
        Ok(Outcome::done_with(json!({ "queued": ids.len() })))
    }
}
