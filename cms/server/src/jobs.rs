//! The CMS's bus (ADR-0027, bus/docs/bus.md, cms/docs/content-templates.md §7–8): pictures are processed,
//! and every document change reaches the apps, through it. What runs, retries or died is in the admin
//! screens at `/admin/bus`.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `media-process` | `media.image.submitted` | [`process_image`]: original → variants (public), master (private) |
//! | `documents-image-settled` | `media.image.settled` | [`image_settled`]: documents using the picture publish `document.saved` again |
//! | `deliver.<app>` (one per connected `[apps.<app>]`) | `document.*` | [`deliver`]: `POST` to the app's `events_url`, signed |
//! | `media-cleanup` | `media.cleanup` (schedule, every `media.cleanup_interval_secs`) | [`cleanup`] |
//!
//! An app answers `2xx` once it has the event (on its own bus); anything else is retried with back-off
//! until it dies, and a person sees it here. `cms admin resend` publishes a document's state again.

use std::{sync::Arc, time::Duration};

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use media::{
    image::{Crop, ImageFormat},
    process::{self, Settings},
    storage::{CACHE_IMMUTABLE, ObjectStore, WEBP},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::Buckets,
    config::Config,
    documents::{events, repo},
    media_routes::{master_key, original_key, variant_key},
    templates::Templates,
};

pub const IMAGE_SUBMITTED: &str = "media.image.submitted";
pub const IMAGE_SETTLED: &str = "media.image.settled";
pub const CLEANUP: &str = "media.cleanup";

/// Header carrying the CMS's signature on events (`t=…,v1=…`, `bui_server::signing`).
pub const SIGNATURE_HEADER: &str = "cms-signature";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub templates: Arc<Templates>,
    pub buckets: Buckets,
    pub publisher: bus::Publisher,
    pub http: reqwest::Client,
}

fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the CMS's services"))
}

/// Declares the CMS's subscriptions and schedules on `pool` (migrated) and returns the bus to run.
pub async fn build(
    pool: PgPool,
    config: Arc<Config>,
    templates: Arc<Templates>,
    buckets: Buckets,
) -> Result<Bus, bus::Error> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(
            config.limits.documents.event_timeout_secs,
        ))
        .build()
        .map_err(|e| bus::Error::Config(e.to_string()))?;
    let mut b = Bus::builder(pool, config.bus.clone(), config.limits.bus.clone())
        .state(Arc::new(Services {
            config: config.clone(),
            templates,
            buckets,
            publisher: bus::Publisher::new(config.limits.bus.clone()),
            http,
        }))
        .subscribe("media-process", IMAGE_SUBMITTED, process_image)
        .subscribe("documents-image-settled", IMAGE_SETTLED, image_settled)
        .subscribe("media-cleanup", CLEANUP, cleanup)
        .schedule(
            "media-cleanup",
            CLEANUP,
            Every(Duration::from_secs(config.media.cleanup_interval_secs)),
        );
    for app in config.apps.keys() {
        if config.app(app).is_some() {
            b = b.subscribe(&format!("deliver.{app}"), "document.*", deliver);
        }
    }
    b.build().await
}

#[derive(Deserialize)]
struct ImageMsg {
    image_id: Uuid,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Marks the picture failed and says so, in the delivery's transaction.
async fn fail(ctx: &mut Ctx, id: Uuid, reason: &str) -> HandlerResult {
    sqlx::query!(
        "UPDATE images SET status = 'failed', failure_reason = $2, settled_at = now()
         WHERE id = $1 AND status = 'processing'",
        id,
        reason
    )
    .execute(ctx.tx())
    .await?;
    ctx.publish(
        bus::Message::new(IMAGE_SETTLED, json!({ "image_id": id, "status": "failed" }))
            .key(id.to_string()),
    )
    .await?;
    Ok(Outcome::done_with(json!({ "failed": reason })))
}

/// `media.image.submitted`: reads the original, checks and crops it, writes the variants and the master
/// and marks the picture ready (or failed, for a picture that can never work). Storage problems are
/// retried by the bus; writing the same objects twice is harmless.
pub async fn process_image(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: ImageMsg = msg.payload_as()?;
    let s = services(ctx)?;
    let (config, buckets) = (s.config.clone(), s.buckets.clone());
    let row = sqlx::query!(
        "SELECT i.status, i.crop, i.upload_id, u.content_type, u.actual_bytes
         FROM images i JOIN uploads u ON u.id = i.upload_id
         WHERE i.id = $1",
        m.image_id
    )
    .fetch_optional(ctx.tx())
    .await?;
    let Some(row) = row else {
        return Ok(Outcome::Skip("no such picture".into()));
    };
    if row.status != "processing" {
        return Ok(Outcome::Skip(format!("already {}", row.status)));
    }
    let Some(declared) = ImageFormat::from_content_type(&row.content_type) else {
        return fail(ctx, m.image_id, process::NOT_AN_IMAGE).await;
    };
    let Some(bytes) = buckets
        .private
        .get(&original_key(row.upload_id))
        .await
        .map_err(HandlerError::retry)?
    else {
        return fail(
            ctx,
            m.image_id,
            "The original of this picture is no longer available. Upload it again.",
        )
        .await;
    };
    if row.actual_bytes != i64::try_from(bytes.len()).ok() {
        return fail(
            ctx,
            m.image_id,
            "The picture changed after it was uploaded. Upload it again.",
        )
        .await;
    }
    let crop: Option<Crop> = row.crop.and_then(|c| {
        Some(Crop {
            x: u32::try_from(c.get("x")?.as_u64()?).ok()?,
            y: u32::try_from(c.get("y")?.as_u64()?).ok()?,
            size: u32::try_from(c.get("size")?.as_u64()?).ok()?,
        })
    });
    let limits = config.limits.images.media();
    let (quality, quality_small, master_side) = (
        config.media.webp_quality,
        config.media.webp_quality_small,
        config.media.master_side_px,
    );
    let work = tokio::task::spawn_blocking(move || {
        process::process(
            &bytes,
            crop,
            &Settings {
                limits: &limits,
                declared,
                quality,
                quality_small,
                master_side_px: master_side,
            },
        )
    });
    let timeout = Duration::from_secs(config.limits.images.processing_timeout_secs);
    let processed = match tokio::time::timeout(timeout, work).await {
        Err(_) => {
            return fail(
                ctx,
                m.image_id,
                "This picture took too long to process. Try a smaller one.",
            )
            .await;
        }
        Ok(Err(e)) => return Err(HandlerError::retry(e)),
        Ok(Ok(Err(rejected))) => return fail(ctx, m.image_id, &rejected.0).await,
        Ok(Ok(Ok(p))) => p,
    };
    for (size, body) in &processed.variants {
        buckets
            .public
            .put(
                &variant_key(m.image_id, *size),
                body.clone(),
                WEBP,
                CACHE_IMMUTABLE,
            )
            .await
            .map_err(HandlerError::retry)?;
    }
    let master_sha = hex(&Sha256::digest(&processed.master));
    buckets
        .private
        .put(
            &master_key(m.image_id),
            processed.master.clone(),
            WEBP,
            CACHE_IMMUTABLE,
        )
        .await
        .map_err(HandlerError::retry)?;
    let c = processed.crop;
    sqlx::query!(
        "UPDATE images
         SET status = 'ready', accent_color = $2, master_sha256 = $3, crop = $4,
             original_width = $5, original_height = $6, settled_at = now()
         WHERE id = $1 AND status = 'processing'",
        m.image_id,
        processed.accent_color,
        master_sha,
        json!({ "x": c.x, "y": c.y, "size": c.size }),
        i32::try_from(processed.width).unwrap_or(i32::MAX),
        i32::try_from(processed.height).unwrap_or(i32::MAX),
    )
    .execute(ctx.tx())
    .await?;
    ctx.publish(
        bus::Message::new(
            IMAGE_SETTLED,
            json!({ "image_id": m.image_id, "status": "ready" }),
        )
        .key(m.image_id.to_string()),
    )
    .await?;
    Ok(Outcome::done_with(
        json!({ "accent_color": processed.accent_color }),
    ))
}

/// Publishes `document.saved` for `id` as it is now (its projection follows its pictures).
pub async fn republish(
    conn: &mut sqlx::PgConnection,
    publisher: &bus::Publisher,
    config: &Config,
    templates: &Templates,
    id: Uuid,
) -> Result<bool, HandlerError> {
    let doc = sqlx::query!(
        "SELECT template, owner_id, external_ref, version, data, hidden_at FROM documents WHERE id = $1",
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    let Some(doc) = doc else { return Ok(false) };
    let Some(t) = templates.get(&doc.template) else {
        return Ok(false);
    };
    let data = match doc.data {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    events::saved(
        conn,
        publisher,
        config,
        t,
        &events::Saved {
            id,
            owner: doc.owner_id,
            external_ref: doc.external_ref.as_deref(),
            version: doc.version,
            hidden: doc.hidden_at.is_some(),
            data: &data,
        },
    )
    .await?;
    Ok(true)
}

/// `media.image.settled`: every document using the picture says so again (apps see it ready).
pub async fn image_settled(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: ImageMsg = msg.payload_as()?;
    let s = services(ctx)?;
    let (config, templates, publisher) =
        (s.config.clone(), s.templates.clone(), s.publisher.clone());
    let docs = repo::documents_using(ctx.tx(), m.image_id).await?;
    for id in &docs {
        republish(ctx.tx(), &publisher, &config, &templates, *id).await?;
    }
    Ok(Outcome::done_with(json!({ "documents": docs.len() })))
}

/// `deliver.<app>`: sends a document event to the app owning its template.
pub async fn deliver(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let app = msg
        .subscription
        .strip_prefix("deliver.")
        .ok_or_else(|| HandlerError::fatal("not a deliver.<app> subscription"))?
        .to_owned();
    let s = services(ctx)?;
    let Some(a) = s.config.app(&app).cloned() else {
        return Err(HandlerError::retry(format!("{app} is not connected")));
    };
    let template = msg
        .payload
        .get("template")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !a.templates.iter().any(|t| t == template) {
        return Ok(Outcome::Skip(format!("{template} is not {app}'s")));
    }
    let body = serde_json::to_vec(&json!({
        "id": msg.message_id,
        "topic": msg.topic,
        "payload": msg.payload,
    }))
    .map_err(HandlerError::fatal)?;
    let url = reqwest::Url::parse(&a.events_url).map_err(HandlerError::fatal)?;
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let sig = bui_server::signing::sign(
        &a.secret,
        OffsetDateTime::now_utc().unix_timestamp(),
        "POST",
        &target,
        &body,
    )
    .map_err(HandlerError::fatal)?;
    let res = s
        .http
        .post(url)
        .header(SIGNATURE_HEADER, sig)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| HandlerError::retry(format!("{app}: {e}")))?;
    let status = res.status();
    if status.is_success() {
        Ok(Outcome::done_with(json!({ "status": status.as_u16() })))
    } else {
        Err(HandlerError::retry(format!("{app} answered {status}")))
    }
}

/// `media.cleanup`: deletes failed pictures, pictures no document has used for a while and abandoned
/// upload slots, objects first (a failure is retried; deleting twice is harmless).
pub async fn cleanup(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    let (config, buckets) = (s.config.clone(), s.buckets.clone());
    let m = &config.media;
    let images = sqlx::query!(
        r#"SELECT i.id FROM images i
           WHERE NOT EXISTS (SELECT 1 FROM document_images d WHERE d.image_id = i.id)
             AND ((i.status = 'failed' AND i.created_at < now() - make_interval(days => $1::int))
               OR (i.status = 'ready' AND i.created_at < now() - make_interval(days => $2::int)))
           LIMIT 500"#,
        i32::try_from(m.failed_retention_days).unwrap_or(i32::MAX),
        i32::try_from(m.unreferenced_retention_days).unwrap_or(i32::MAX),
    )
    .fetch_all(ctx.pool())
    .await?;
    let sizes = config.limits.images.variant_sizes_px.clone();
    for i in &images {
        let mut keys: Vec<String> = sizes.iter().map(|s| variant_key(i.id, *s)).collect();
        buckets
            .public
            .delete(&keys)
            .await
            .map_err(HandlerError::retry)?;
        keys = vec![master_key(i.id)];
        buckets
            .private
            .delete(&keys)
            .await
            .map_err(HandlerError::retry)?;
    }
    let ids: Vec<Uuid> = images.iter().map(|i| i.id).collect();
    sqlx::query!("DELETE FROM images WHERE id = ANY($1)", &ids)
        .execute(ctx.tx())
        .await?;
    // Uploads with no picture left: abandoned slots and originals of deleted pictures.
    let uploads = sqlx::query_scalar!(
        r#"SELECT u.id FROM uploads u
           WHERE NOT EXISTS (SELECT 1 FROM images i WHERE i.upload_id = u.id)
             AND u.created_at < now() - make_interval(days => $1::int)
           LIMIT 500"#,
        i32::try_from(m.abandoned_upload_retention_days).unwrap_or(i32::MAX),
    )
    .fetch_all(ctx.pool())
    .await?;
    let keys: Vec<String> = uploads.iter().map(|u| original_key(*u)).collect();
    buckets
        .private
        .delete(&keys)
        .await
        .map_err(HandlerError::retry)?;
    sqlx::query!(
        "DELETE FROM uploads u WHERE u.id = ANY($1)
           AND NOT EXISTS (SELECT 1 FROM images i WHERE i.upload_id = u.id)",
        &uploads
    )
    .execute(ctx.tx())
    .await?;
    Ok(Outcome::done_with(json!({
        "images": images.len(),
        "uploads": uploads.len(),
    })))
}
