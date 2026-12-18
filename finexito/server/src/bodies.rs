//! Task descriptions are CMS documents (ADR-0029, `cms/docs/content-templates.md` §2.2): template
//! `finexito.task-body`, one per task, owned by its owner. Finexito keeps the text as `description`
//! (search, previews, and the task screen's fallback) and the CMS holds the document; the task
//! screen embeds the CMS's view of it. Everything runs on Finexito's bus, so either side can be down
//! and catch up:
//!
//! ```text
//! task.update (description) ── body_pending, publish task-body.sync ──▶ `task-body-sync` ([`sync`]):
//!     create, update or delete the CMS document; clears body_pending
//! CMS ── POST /internal/cms/events (signed) ──▶ [`events`] ── publish cms.document.* (dedup cms:<id>)
//!     cms.document.saved / deleted ──▶ `task-body-project` ([`project`]): description from the CMS
//!     (edited in the CMS's own form), unless an edit made here is still on its way
//! task-bodies.sweep ──▶ `task-bodies-sweep` ([`sweep`], every cms.sweep_secs): descriptions still
//!     waiting are queued again; documents of deleted tasks (cms_deletions) are deleted in the CMS
//! ```

use std::time::Duration;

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
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::{Config, Environment},
};

pub const SYNC: &str = "task-body.sync";
pub const SWEEP: &str = "task-bodies.sweep";
pub const DOCUMENT_SAVED: &str = "cms.document.saved";
pub const DOCUMENT_DELETED: &str = "cms.document.deleted";
/// The CMS template of task descriptions.
pub const TEMPLATE: &str = "finexito.task-body";
pub const SIGNATURE_HEADER: &str = "cms-signature";
pub const APP_HEADER: &str = "cms-app";
const APP: &str = "finexito";

/// Whether the CMS link is on.
pub fn enabled(config: &Config) -> bool {
    config
        .cms
        .enabled(config.environment == Environment::Production)
}

/// What the handlers share.
pub struct Services {
    pub config: std::sync::Arc<Config>,
    pub http: reqwest::Client,
}

impl Services {
    pub fn new(config: std::sync::Arc<Config>) -> anyhow::Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.limits.cms.request_timeout_secs))
                .build()?,
            config,
        })
    }
}

fn services(ctx: &Ctx) -> Result<&Services, HandlerError> {
    ctx.state::<std::sync::Arc<Services>>()
        .map(AsRef::as_ref)
        .ok_or_else(|| HandlerError::fatal("the bus was built without the CMS services"))
}

/// Marks a task's description as changed here and queues it for the CMS, in `c`'s transaction.
pub async fn queue(c: &mut PgConnection, config: &Config, task: i64) -> Result<(), bus::Error> {
    sqlx::query!("UPDATE tasks SET body_pending = true WHERE id = $1", task)
        .execute(&mut *c)
        .await?;
    bus::Publisher::new(config.limits.bus.clone())
        .publish(
            c,
            bus::Message::new(SYNC, json!({ "task_id": task })).key(task.to_string()),
        )
        .await?;
    Ok(())
}

// --- Intake -----------------------------------------------------------------------------------------

/// `POST /internal/cms/events` on the internal listener.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/internal/cms/events", post(events))
        .with_state(state)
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

/// Checks the CMS's signature and puts the event on Finexito's bus, once (dedup `cms:<message id>`).
pub async fn events(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !enabled(&state.config) {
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

// --- The CMS's internal API ---------------------------------------------------------------------------

/// Why a call to the CMS failed.
#[derive(Debug, thiserror::Error)]
pub enum CmsError {
    #[error("not found")]
    NotFound,
    /// The CMS refused the request itself (4xx other than 404): retrying will not help.
    #[error("refused: {0}")]
    Refused(String),
    #[error("{0}")]
    Unavailable(String),
}

impl From<CmsError> for HandlerError {
    fn from(e: CmsError) -> Self {
        match e {
            CmsError::Refused(_) => HandlerError::fatal(e),
            _ => HandlerError::retry(e),
        }
    }
}

/// A signed request to the CMS's internal API; the JSON answer.
pub async fn call(
    http: &reqwest::Client,
    config: &Config,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, CmsError> {
    let bytes = match body {
        Some(b) => serde_json::to_vec(b).map_err(|e| CmsError::Unavailable(e.to_string()))?,
        None => Vec::new(),
    };
    let sig = bui_server::signing::sign(
        &config.cms.secret,
        OffsetDateTime::now_utc().unix_timestamp(),
        method.as_str(),
        path,
        &bytes,
    )
    .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    let url = format!("{}{path}", config.cms.internal_url.trim_end_matches('/'));
    let mut req = http
        .request(method, url)
        .header(SIGNATURE_HEADER, sig)
        .header(APP_HEADER, APP);
    if body.is_some() {
        req = req.header("content-type", "application/json").body(bytes);
    }
    let res = req
        .send()
        .await
        .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    let status = res.status();
    let text = res
        .text()
        .await
        .map_err(|e| CmsError::Unavailable(e.to_string()))?;
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(CmsError::NotFound);
    }
    if status.is_client_error() && status != reqwest::StatusCode::UNAUTHORIZED {
        return Err(CmsError::Refused(format!("{status}: {text}")));
    }
    if !status.is_success() {
        return Err(CmsError::Unavailable(format!("{status}: {text}")));
    }
    serde_json::from_str(&text).map_err(|e| CmsError::Unavailable(e.to_string()))
}

// --- Handlers ---------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct SyncMsg {
    task_id: i64,
}

fn version_of(v: &Value) -> i32 {
    v.get("version")
        .and_then(Value::as_i64)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or(0)
}

/// `task-body.sync`: puts a description edited here into the CMS (creating, updating or deleting its
/// document), holding the task's row so a newer edit waits for it.
pub async fn sync(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let m: SyncMsg = msg.payload_as()?;
    let (config, http) = {
        let s = services(ctx)?;
        (s.config.clone(), s.http.clone())
    };
    let Some(t) = sqlx::query!(
        "SELECT t.id, t.description, t.body_document, t.body_pending, u.id AS owner, u.email
         FROM tasks t JOIN users u ON u.id = t.user_id
         WHERE t.id = $1 FOR UPDATE OF t",
        m.task_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(Outcome::Skip("the task is gone".into()));
    };
    if !t.body_pending {
        return Ok(Outcome::Skip("already in the CMS".into()));
    }
    let data = json!({ "body": t.description });
    let mut document = t.body_document;
    let mut version = 0;
    if t.description.is_empty() {
        if let Some(id) = document {
            match call(
                &http,
                &config,
                reqwest::Method::DELETE,
                &format!("/internal/documents/{id}"),
                None,
            )
            .await
            {
                Ok(_) | Err(CmsError::NotFound) => {}
                Err(e) => return Err(e.into()),
            }
            document = None;
        }
    } else {
        if let Some(id) = document {
            match call(
                &http,
                &config,
                reqwest::Method::PUT,
                &format!("/internal/documents/{id}"),
                Some(&json!({ "data": data })),
            )
            .await
            {
                Ok(v) => version = version_of(&v),
                // Deleted in the CMS meanwhile: a new one.
                Err(CmsError::NotFound) => document = None,
                Err(e) => return Err(e.into()),
            }
        }
        if document.is_none() {
            let v = call(
                &http,
                &config,
                reqwest::Method::POST,
                "/internal/documents",
                Some(&json!({
                    "template": TEMPLATE,
                    "owner": { "id": t.owner, "email": t.email },
                    "data": data,
                })),
            )
            .await?;
            let id = v
                .get("document_id")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<Uuid>().ok())
                .ok_or_else(|| HandlerError::retry("the CMS answered without a document id"))?;
            document = Some(id);
            version = version_of(&v);
        }
    }
    sqlx::query!(
        "UPDATE tasks SET body_document = $2, body_version = $3, body_pending = false WHERE id = $1",
        t.id,
        document,
        version
    )
    .execute(ctx.tx())
    .await?;
    Ok(Outcome::done_with(
        json!({ "task": t.id, "document": document, "version": version }),
    ))
}

#[derive(Deserialize)]
struct SavedDoc {
    document_id: Uuid,
    template: String,
    version: i32,
    #[serde(default)]
    projection: Projection,
}

#[derive(Default, Deserialize)]
struct Projection {
    #[serde(default)]
    body: Option<String>,
}

#[derive(Deserialize)]
struct DeletedDoc {
    document_id: Uuid,
}

/// `task-body-project`: `cms.document.saved` and `cms.document.deleted`, in the delivery's
/// transaction. An edit made here and not yet in the CMS wins over the event.
pub async fn project(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    if msg.topic == DOCUMENT_DELETED {
        let d: DeletedDoc = msg.payload_as()?;
        let n = sqlx::query!(
            "UPDATE tasks SET body_document = NULL, body_version = 0,
                    description = CASE WHEN body_pending THEN description ELSE '' END
             WHERE body_document = $1",
            d.document_id
        )
        .execute(ctx.tx())
        .await?
        .rows_affected();
        return Ok(Outcome::done_with(json!({ "tasks": n })));
    }
    let d: SavedDoc = msg.payload_as()?;
    if d.template != TEMPLATE {
        return Ok(Outcome::Skip(format!("{} is not a task body", d.template)));
    }
    let n = sqlx::query!(
        "UPDATE tasks SET description = $2, body_version = $3
         WHERE body_document = $1 AND NOT body_pending AND body_version < $3",
        d.document_id,
        d.projection.body.unwrap_or_default(),
        d.version
    )
    .execute(ctx.tx())
    .await?
    .rows_affected();
    if n == 0 {
        Ok(Outcome::Skip("in step already".into()))
    } else {
        Ok(Outcome::done_with(
            json!({ "document": d.document_id, "version": d.version }),
        ))
    }
}

/// `task-bodies.sweep`: descriptions still waiting for the CMS are queued again, and the documents
/// of deleted tasks are deleted in the CMS.
pub async fn sweep(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let (config, http) = {
        let s = services(ctx)?;
        (s.config.clone(), s.http.clone())
    };
    let limits = &config.limits.cms;
    let waiting = sqlx::query_scalar!(
        "SELECT id FROM tasks
         WHERE body_pending AND updated_at < now() - make_interval(secs => $1::bigint::double precision)
         ORDER BY updated_at LIMIT $2",
        limits.resync_after_secs,
        limits.sweep_batch
    )
    .fetch_all(ctx.tx())
    .await?;
    // One retry per task and period, however often the sweep runs while the CMS is away.
    let period = OffsetDateTime::now_utc().unix_timestamp() / limits.resync_after_secs.max(1);
    for id in &waiting {
        ctx.publish(
            bus::Message::new(SYNC, json!({ "task_id": id }))
                .key(id.to_string())
                .dedup(format!("resync:{id}:{period}")),
        )
        .await?;
    }
    let doomed = sqlx::query_scalar!(
        "SELECT document_id FROM cms_deletions ORDER BY created_at LIMIT $1 FOR UPDATE SKIP LOCKED",
        limits.sweep_batch
    )
    .fetch_all(ctx.tx())
    .await?;
    let mut deleted = 0;
    for id in &doomed {
        match call(
            &http,
            &config,
            reqwest::Method::DELETE,
            &format!("/internal/documents/{id}"),
            None,
        )
        .await
        {
            Ok(_) | Err(CmsError::NotFound) => {
                sqlx::query!("DELETE FROM cms_deletions WHERE document_id = $1", id)
                    .execute(ctx.tx())
                    .await?;
                deleted += 1;
            }
            Err(e) => {
                tracing::warn!(document = %id, error = %e, "could not delete a task body in the CMS")
            }
        }
    }
    if waiting.is_empty() && doomed.is_empty() {
        Ok(Outcome::Skip("nothing waiting".into()))
    } else {
        Ok(Outcome::done_with(
            json!({ "requeued": waiting.len(), "deleted": deleted, "left": doomed.len() - deleted }),
        ))
    }
}

/// Finexito's bus: the CMS link's subscriptions and schedule (when it is on).
pub async fn build_bus(pool: sqlx::PgPool, config: &Config) -> anyhow::Result<bus::Bus> {
    let mut b = bus::Bus::builder(pool, config.bus.clone(), config.limits.bus.clone());
    if enabled(config) {
        let shared = std::sync::Arc::new(config.clone());
        b = b
            .state(std::sync::Arc::new(Services::new(shared)?))
            .subscribe("task-body-sync", SYNC, sync)
            .subscribe("task-body-project", "cms.document.*", project)
            .subscribe("task-bodies-sweep", SWEEP, sweep)
            .schedule(
                "task-bodies-sweep",
                SWEEP,
                bus::Every(Duration::from_secs(config.cms.sweep_secs)),
            );
    } else {
        tracing::warn!(
            "CMS link off ([cms] secret missing): task descriptions stay here until it is on"
        );
    }
    Ok(b.build().await?)
}
