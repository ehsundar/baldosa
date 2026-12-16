//! The CMS's side (docs/23-messaging.md §3): its events arrive at `POST /internal/cms/events` (signed
//! with `cms.secret`, header `Cms-Signature`), are put on messaging's bus as `cms.document.saved` /
//! `cms.document.deleted` (dedup `cms:<message id>`, key = the document id), and `copy-check` keeps every
//! revision of every `messaging.copy` document in `copies`, valid or refused.
//!
//! The receiver does nothing else, so it cannot fail half-way: `200 {"status": "accepted" | "duplicate" |
//! "ignored"}`, `401` for a bad signature, `503` while the CMS link is switched off by the configuration.

use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use bus::{Ctx, Delivered, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    copy::{self, CMS_TEMPLATE, CopyFields, REF_PREFIX},
    jobs::services,
};

/// The CMS's signature header.
pub const SIGNATURE_HEADER: &str = "cms-signature";
pub const DOCUMENT_SAVED: &str = "cms.document.saved";
pub const DOCUMENT_DELETED: &str = "cms.document.deleted";

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

#[derive(Deserialize)]
struct Envelope {
    id: Uuid,
    topic: String,
    payload: Value,
}

/// `POST /internal/cms/events`: checks the CMS's signature and puts the event on messaging's bus, once.
pub async fn events(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = state.config.cms_secret() else {
        return answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "cms_disabled" }),
        );
    };
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Err(e) = bui_server::signing::verify(
        secret,
        headers.get(SIGNATURE_HEADER).and_then(|v| v.to_str().ok()),
        method.as_str(),
        target,
        &body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.messaging.signature_tolerance_secs,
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
    let run = async {
        let mut tx = state.db.begin().await?;
        let p = state
            .publisher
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
                StatusCode::SERVICE_UNAVAILABLE,
                json!({ "error": "unavailable" }),
            )
        }
    }
}

#[derive(Deserialize)]
struct Saved {
    document_id: Uuid,
    template: String,
    #[serde(default)]
    external_ref: Option<String>,
    version: i32,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    projection: Value,
}

#[derive(Deserialize)]
struct Deleted {
    document_id: Uuid,
}

/// `cms.document.*` → `copy-check`: stores the revision as `valid` or `refused` (with the problems, for
/// the admin), or withdraws a deleted document's revisions. A hidden document's revisions are withdrawn
/// until it is shown again. Re-delivered revisions are checked again (a deploy may have changed the
/// template), so `cms resend --app messaging` also re-checks.
pub async fn copy_check(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    if msg.topic == DOCUMENT_DELETED {
        let d: Deleted = msg.payload_as()?;
        let n = withdraw(ctx.tx(), d.document_id).await?;
        return Ok(Outcome::done_with(json!({ "withdrawn": n })));
    }
    let s: Saved = msg.payload_as()?;
    if s.template != CMS_TEMPLATE {
        return Ok(Outcome::Skip(format!("{} is not message copy", s.template)));
    }
    let Some(template_id) = s
        .external_ref
        .as_deref()
        .and_then(|r| r.strip_prefix(REF_PREFIX))
        .filter(|id| !id.is_empty())
    else {
        return Ok(Outcome::Skip(format!(
            "no external_ref {REF_PREFIX}<template id>"
        )));
    };
    let services = services(ctx)?;
    let fields = CopyFields::from_json(&s.projection);
    let problems = match services.templates.get(template_id) {
        Some(t) => copy::check(t, &fields),
        None => vec![format!(
            "There is no message template {template_id}: check the document's name in the CMS."
        )],
    };
    let status = if problems.is_empty() {
        "valid"
    } else {
        "refused"
    };
    let tx = ctx.tx();
    sqlx::query!(
        "INSERT INTO copies (document_id, rev, template, fields, status, problems)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (document_id, rev) DO UPDATE
            SET template = EXCLUDED.template, fields = EXCLUDED.fields,
                status = EXCLUDED.status, problems = EXCLUDED.problems",
        s.document_id,
        s.version,
        template_id,
        json!(fields),
        status,
        json!(problems),
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE copies
            SET withdrawn_at = CASE WHEN $2 THEN coalesce(withdrawn_at, now()) ELSE NULL END
          WHERE document_id = $1",
        s.document_id,
        s.hidden,
    )
    .execute(&mut *tx)
    .await?;
    Ok(Outcome::done_with(json!({
        "template": template_id,
        "rev": s.version,
        "status": status,
        "problems": problems,
        "hidden": s.hidden,
    })))
}

async fn withdraw(conn: &mut PgConnection, document: Uuid) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "UPDATE copies SET withdrawn_at = now() WHERE document_id = $1 AND withdrawn_at IS NULL",
        document
    )
    .execute(conn)
    .await?
    .rows_affected())
}

/// One stored revision.
#[derive(Debug, Clone)]
pub struct CopyRow {
    pub document_id: Uuid,
    pub rev: i32,
    pub template: String,
    pub fields: CopyFields,
    pub valid: bool,
    pub problems: Vec<String>,
    pub received_at: OffsetDateTime,
    pub withdrawn_at: Option<OffsetDateTime>,
}

struct Raw {
    document_id: Uuid,
    rev: i32,
    template: String,
    fields: Value,
    status: String,
    problems: Value,
    received_at: OffsetDateTime,
    withdrawn_at: Option<OffsetDateTime>,
}

impl From<Raw> for CopyRow {
    fn from(r: Raw) -> Self {
        Self {
            document_id: r.document_id,
            rev: r.rev,
            template: r.template,
            fields: CopyFields::from_json(&r.fields),
            valid: r.status == "valid",
            problems: serde_json::from_value(r.problems).unwrap_or_default(),
            received_at: r.received_at,
            withdrawn_at: r.withdrawn_at,
        }
    }
}

/// The copy a message of `template` uses now: the newest valid revision that is not withdrawn.
pub async fn in_use<'e>(
    db: impl sqlx::PgExecutor<'e>,
    template: &str,
) -> Result<Option<CopyRow>, sqlx::Error> {
    let r = sqlx::query_as!(
        Raw,
        "SELECT document_id, rev, template, fields, status, problems, received_at, withdrawn_at
           FROM copies
          WHERE template = $1 AND status = 'valid' AND withdrawn_at IS NULL
          ORDER BY received_at DESC, rev DESC
          LIMIT 1",
        template
    )
    .fetch_optional(db)
    .await?;
    Ok(r.map(CopyRow::from))
}

/// The newest revisions of `template`, newest first (the admin).
pub async fn revisions(
    db: &PgPool,
    template: &str,
    limit: i64,
) -> Result<Vec<CopyRow>, sqlx::Error> {
    let rows = sqlx::query_as!(
        Raw,
        "SELECT document_id, rev, template, fields, status, problems, received_at, withdrawn_at
           FROM copies
          WHERE template = $1
          ORDER BY received_at DESC, rev DESC
          LIMIT $2",
        template,
        limit
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(CopyRow::from).collect())
}

/// One revision (the admin, and messages naming their copy).
pub async fn revision(
    db: &PgPool,
    document: Uuid,
    rev: i32,
) -> Result<Option<CopyRow>, sqlx::Error> {
    let r = sqlx::query_as!(
        Raw,
        "SELECT document_id, rev, template, fields, status, problems, received_at, withdrawn_at
           FROM copies WHERE document_id = $1 AND rev = $2",
        document,
        rev
    )
    .fetch_optional(db)
    .await?;
    Ok(r.map(CopyRow::from))
}

/// Per template: whether its newest revision is refused, and the revision in use (the admin's lists).
#[derive(Debug, Clone)]
pub struct Status {
    pub template: String,
    pub in_use: Option<i32>,
    pub newest_refused: bool,
}

pub async fn statuses(db: &PgPool) -> Result<Vec<Status>, sqlx::Error> {
    sqlx::query_as!(
        Status,
        r#"SELECT t.template AS "template!",
                  (SELECT c.rev FROM copies c
                    WHERE c.template = t.template AND c.status = 'valid' AND c.withdrawn_at IS NULL
                    ORDER BY c.received_at DESC, c.rev DESC LIMIT 1) AS in_use,
                  coalesce((SELECT c.status = 'refused' FROM copies c
                    WHERE c.template = t.template AND c.withdrawn_at IS NULL
                    ORDER BY c.received_at DESC, c.rev DESC LIMIT 1), false) AS "newest_refused!"
             FROM (SELECT DISTINCT template FROM copies) t
            ORDER BY t.template"#
    )
    .fetch_all(db)
    .await
}
