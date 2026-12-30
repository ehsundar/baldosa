//! The CMS's subscriptions on the one bus (ADR-0027, ADR-0034, bus/docs/bus.md, cms/docs/content-templates.md
//! §7–8): pictures are processed through it, and every document change is published on it as
//! `cms.document.*` for the apps to subscribe to. Subscription names are `cms.<name>`.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `media-process` | `cms.media.image.submitted` | [`process_image`]: original → variants (public), master (private) |
//! | `documents-image-settled` | `cms.media.image.settled` | [`image_settled`]: documents using the picture publish `cms.document.saved` again |
//! | `media-cleanup` | `cms.media.cleanup` (schedule, every `media.cleanup_interval_secs`) | [`cleanup`] |
//! | `shares-forget-people` | `identity.user.erased` | [`forget_person`]: the pages shared with a person identity erased forget them |
//!
//! `cms resend` publishes a document's state again.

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
use uuid::Uuid;

use crate::{
    app::Buckets,
    config::Config,
    documents::{events, repo},
    media_routes::{Shape, master_key, original_key, variant_key},
    templates::Templates,
};

pub const IMAGE_SUBMITTED: &str = "cms.media.image.submitted";
pub const IMAGE_SETTLED: &str = "cms.media.image.settled";
pub const CLEANUP: &str = "cms.media.cleanup";
/// Identity erased a person who never signed in (ADR-0031).
pub const USER_ERASED: &str = "identity.user.erased";

/// What handlers share.
pub struct Services {
    pub config: Arc<Config>,
    pub templates: Arc<Templates>,
    pub buckets: Buckets,
    pub publisher: bus::Publisher,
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
    Bus::builder(
        pool,
        crate::SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(Arc::new(Services {
        config: config.clone(),
        templates,
        buckets,
        publisher: bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone()),
    }))
    .subscribe("people", kit::people::TOPICS, crate::people::on_identity)
    .subscribe("media-process", IMAGE_SUBMITTED, process_image)
    .subscribe("documents-image-settled", IMAGE_SETTLED, image_settled)
    .subscribe("media-cleanup", CLEANUP, cleanup)
    .subscribe("shares-forget-people", USER_ERASED, forget_person)
    .schedule(
        "media-cleanup",
        CLEANUP,
        Every(Duration::from_secs(config.media.cleanup_interval_secs)),
    )
    .build()
    .await
}

#[derive(Deserialize)]
struct UserMsg {
    user_id: Uuid,
}

/// `identity.user.erased`: removes the person from every page shared with them (their id and email), and what is
/// theirs: their documents (the apps that show them hear of it) and pictures. `cleanup` takes the files.
pub async fn forget_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: UserMsg = msg.payload_as()?;
    let shares = crate::content::repo::erase_shares_of(ctx.tx(), m.user_id).await?;
    let s = ctx
        .state::<Arc<Services>>()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the CMS's services"))?
        .clone();
    let documents = crate::documents::repo::ids_of(ctx.tx(), m.user_id).await?;
    for id in &documents {
        let Some(doc) = crate::documents::repo::lock(ctx.tx(), *id).await? else {
            continue;
        };
        let Some(t) = s.templates.get(&doc.template) else {
            continue;
        };
        crate::documents::repo::delete(ctx.tx(), *id).await?;
        crate::documents::events::deleted(ctx.tx(), &s.publisher, t, &doc).await?;
    }
    // The next clean-up takes what nothing else shows, however new it is.
    sqlx::query!(
        "UPDATE images SET created_at = '2000-01-01T00:00:00Z' WHERE owner_id = $1",
        m.user_id
    )
    .execute(ctx.tx())
    .await?;
    Ok(Outcome::done_with(
        json!({ "shares": shares, "documents": documents.len() }),
    ))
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

/// `cms.media.image.submitted`: reads the original, checks and crops it, writes the variants and the master
/// and marks the picture ready (or failed, for a picture that can never work). Storage problems are
/// retried by the bus; writing the same objects twice is harmless.
pub async fn process_image(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: ImageMsg = msg.payload_as()?;
    let s = services(ctx)?;
    let (config, buckets) = (s.config.clone(), s.buckets.clone());
    let row = sqlx::query!(
        "SELECT i.status, i.crop, i.shape, i.upload_id, u.content_type, u.actual_bytes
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
    if Shape::parse(&row.shape) == Shape::Original {
        return scale_image(ctx, &config, &buckets, m.image_id, bytes, declared).await;
    }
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

/// [`process_image`] for a picture in text: its own shape in a few widths, no crop and no master.
async fn scale_image(
    ctx: &mut Ctx,
    config: &Config,
    buckets: &Buckets,
    id: Uuid,
    bytes: Vec<u8>,
    declared: ImageFormat,
) -> HandlerResult {
    let limits = config.limits.images.media();
    let widths = config.limits.images.original_widths_px.clone();
    let (quality, quality_small, master_side_px) = (
        config.media.webp_quality,
        config.media.webp_quality_small,
        config.media.master_side_px,
    );
    let work = tokio::task::spawn_blocking(move || {
        process::scale(
            &bytes,
            &widths,
            &Settings {
                limits: &limits,
                declared,
                quality,
                quality_small,
                master_side_px,
            },
        )
    });
    let timeout = Duration::from_secs(config.limits.images.processing_timeout_secs);
    let scaled = match tokio::time::timeout(timeout, work).await {
        Err(_) => {
            return fail(
                ctx,
                id,
                "This picture took too long to process. Try a smaller one.",
            )
            .await;
        }
        Ok(Err(e)) => return Err(HandlerError::retry(e)),
        Ok(Ok(Err(rejected))) => return fail(ctx, id, &rejected.0).await,
        Ok(Ok(Ok(s))) => s,
    };
    for (width, body) in &scaled.variants {
        buckets
            .public
            .put(
                &variant_key(id, *width),
                body.clone(),
                WEBP,
                CACHE_IMMUTABLE,
            )
            .await
            .map_err(HandlerError::retry)?;
    }
    sqlx::query!(
        "UPDATE images
         SET status = 'ready', accent_color = $2, original_width = $3, original_height = $4,
             settled_at = now()
         WHERE id = $1 AND status = 'processing'",
        id,
        scaled.accent_color,
        i32::try_from(scaled.width).unwrap_or(i32::MAX),
        i32::try_from(scaled.height).unwrap_or(i32::MAX),
    )
    .execute(ctx.tx())
    .await?;
    ctx.publish(
        bus::Message::new(IMAGE_SETTLED, json!({ "image_id": id, "status": "ready" }))
            .key(id.to_string()),
    )
    .await?;
    Ok(Outcome::done_with(
        json!({ "accent_color": scaled.accent_color }),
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

/// `cms.media.image.settled`: every document using the picture says so again (apps see it ready).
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

/// `cms.media.cleanup`: deletes failed pictures, pictures nothing has used for a while (a picture in its own
/// shape is used while a page's draft, one of its revisions or a document's text names it) and abandoned
/// upload slots, objects first (a failure is retried; deleting twice is harmless).
pub async fn cleanup(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let s = services(ctx)?;
    let (config, buckets) = (s.config.clone(), s.buckets.clone());
    let m = &config.media;
    let images = sqlx::query!(
        r#"SELECT i.id, i.shape FROM images i
           WHERE NOT EXISTS (SELECT 1 FROM document_images d WHERE d.image_id = i.id)
             AND (i.shape = 'square' OR i.status = 'failed' OR NOT (
                   EXISTS (SELECT 1 FROM pages p WHERE strpos(p.blocks::text, i.id::text) > 0)
                OR EXISTS (SELECT 1 FROM page_revisions r WHERE strpos(r.blocks::text, i.id::text) > 0)
                OR EXISTS (SELECT 1 FROM documents d WHERE strpos(d.data::text, i.id::text) > 0)))
             AND ((i.status = 'failed' AND i.created_at < now() - make_interval(days => $1::int))
               OR (i.status = 'ready' AND i.created_at < now() - make_interval(days => $2::int)))
           LIMIT 500"#,
        i32::try_from(m.failed_retention_days).unwrap_or(i32::MAX),
        i32::try_from(m.unreferenced_retention_days).unwrap_or(i32::MAX),
    )
    .fetch_all(ctx.pool())
    .await?;
    for i in &images {
        let sizes = Shape::parse(&i.shape).sizes(&config.limits.images);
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
