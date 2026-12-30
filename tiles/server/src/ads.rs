//! Ads come from the CMS (ADR-0029, cms/docs/content-templates.md §9). People write ads in the CMS
//! (inside Baldosa, through the gateway's `cms_content` mount); Baldosa keeps what the wall needs as a
//! listing (same id) and renders its own tile sizes from the CMS's master pictures. Everything runs on
//! Baldosa's bus, so either side can be down and catch up:
//!
//! ```text
//! cms.document.saved       ──▶ `tiles.ads-project`        ([`project`]): upsert the listing, queue its picture
//! cms.document.deleted     ──▶ `tiles.ads-project`        ([`project`]): withdraw and delete the listing
//! tiles.tile-images.render ──▶ `tiles.tile-images-render` ([`render`]): master → i/{id}/{size}.webp, ready
//! ```
//!
//! A render is asked for when a picture is new or comes back on the wall after moderation
//! ([`queue_renders`]); the bus retries it and dead-letters what keeps failing.
//!
//! The CMS's events come from the one bus (ADR-0034); documents of other templates are skipped, and
//! `cms resend` there publishes them again.

use std::{sync::Arc, time::Duration};

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    outbox, published,
    publisher::Queue,
    repo::images::{self, CropJson, Ready},
    storage::{CACHE_IMMUTABLE, ObjectStore, S3Bucket, WEBP},
};

pub const DOCUMENT_SAVED: &str = "cms.document.saved";
pub const DOCUMENT_DELETED: &str = "cms.document.deleted";
pub const RENDER: &str = "tiles.tile-images.render";
/// The CMS template of ads.
pub const TEMPLATE: &str = "tiles.ad";
pub const SIGNATURE_HEADER: &str = "cms-signature";
pub const APP_HEADER: &str = "cms-app";

/// What the handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub public: S3Bucket,
    pub http: reqwest::Client,
    pub queue: Queue,
}

impl Services {
    pub fn new(config: Arc<Config>, public: S3Bucket) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.limits.cms.request_timeout_secs))
                .build()?,
            queue: Queue::new(&config.limits.bus),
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
    /// None for what editors own, such as the wording of messages. An ad always has one.
    pub owner_id: Option<Uuid>,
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
    q: &Queue,
    conn: &mut sqlx::PgConnection,
    d: &SavedDoc,
) -> Result<Applied, sqlx::Error> {
    if d.template != TEMPLATE {
        return Ok(Applied::Skipped(format!("{} is not an ad", d.template)));
    }
    let Some(owner_id) = d.owner_id else {
        return Ok(Applied::Skipped("an ad without an owner".into()));
    };
    let owner_known = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM members WHERE user_id = $1) AS "e!""#,
        owner_id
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
        if e.owner_id != owner_id {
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
            owner_id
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
        owner_id,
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
        (false, true) => outbox::listing_hidden(q, conn, d.document_id).await?,
        (true, false) => {
            // It is on the wall again, so its tile's days run again, whoever had hidden it.
            if let Some(live) =
                crate::repo::rentals::lock_live_of_listing(&mut *conn, d.document_id).await?
            {
                crate::repo::rentals::resume(&mut *conn, live.id).await?;
            }
            sqlx::query!(
                "UPDATE listings SET hidden_reason = NULL WHERE id = $1",
                d.document_id
            )
            .execute(&mut *conn)
            .await?;
            outbox::listing_unhidden(q, conn, d.document_id).await?
        }
        _ => outbox::listing_edited(q, conn, d.document_id).await?,
    };
    Ok(Applied::Projected { render })
}

#[derive(Debug, Deserialize)]
struct DeletedDoc {
    document_id: Uuid,
}

/// Takes the listing off the wall and deletes it (its rental keeps the tile, empty).
pub async fn apply_deleted(
    q: &Queue,
    conn: &mut sqlx::PgConnection,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    let exists = sqlx::query_scalar!("SELECT id FROM listings WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(&mut *conn)
        .await?;
    if exists.is_none() {
        return Ok(false);
    }
    outbox::withdraw_listings(q, conn, &[id]).await?;
    if let Some(live) = crate::repo::rentals::lock_live_of_listing(&mut *conn, id).await? {
        crate::repo::rentals::resume(&mut *conn, live.id).await?;
    }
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
        outbox::rental_changed(q, conn, &[], &t).await?;
    }
    Ok(true)
}

/// `ads-project`: `cms.document.saved` and `cms.document.deleted`, in the delivery's transaction.
pub async fn project(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let q = services(ctx)?.queue.clone();
    if msg.topic == DOCUMENT_DELETED {
        let d: DeletedDoc = msg.payload_as()?;
        let done = apply_deleted(&q, ctx.tx(), d.document_id).await?;
        return Ok(Outcome::done_with(json!({ "deleted": done })));
    }
    let d: SavedDoc = msg.payload_as()?;
    match apply_saved(&q, ctx.tx(), &d).await? {
        Applied::Skipped(why) => Ok(Outcome::Skip(why)),
        Applied::Projected { render } => {
            if let Some(id) = render {
                queue_renders(&q, ctx.tx(), &[id]).await?;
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
        .header(APP_HEADER, "tiles")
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
    let queue = Queue::new(&config.limits.bus);
    let run = async {
        let mut tx = db.begin().await?;
        let applied = apply_saved(&queue, &mut tx, &d).await?;
        if let Applied::Projected { render: Some(img) } = &applied {
            queue_renders(&queue, &mut tx, &[*img]).await?;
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
    let (config, public, http, queue) = (
        s.config.clone(),
        s.public.clone(),
        s.http.clone(),
        s.queue.clone(),
    );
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
            outbox::image_failed(&queue, ctx.tx(), m.image_id).await?;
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
    outbox::image_ready(&queue, ctx.tx(), m.image_id).await?;
    Ok(Outcome::done_with(json!({
        "accent_color": rendered.accent_color,
        "master_bytes": side,
        "master_sha256": hex(&rendered.sha256),
    })))
}

/// Asks for a render of each picture (`tiles.tile-images.render`), in `conn`'s transaction. One
/// picture's renders run in order (key = its id); a render of a picture that is no longer waiting
/// does nothing.
pub async fn queue_renders(
    q: &Queue,
    conn: &mut sqlx::PgConnection,
    images: &[Uuid],
) -> Result<(), sqlx::Error> {
    for id in images {
        q.publish(
            &mut *conn,
            bus::Message::new(RENDER, json!({ "image_id": id })).key(id.to_string()),
        )
        .await?;
    }
    Ok(())
}
