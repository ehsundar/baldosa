//! Document actions (cms/docs/content-templates.md §5), answered at `/v1/mounts/{app}/ui/actions/{id}`
//! (the gateway's `cms_content` mount of the app's `/v1/ui/actions/content.*`). Each needs
//! `<app>.<action id>` (`tiles.content.document.save`), as the gateway sends only the app's
//! permissions.
//!
//! | Action | Params | |
//! |---|---|---|
//! | `content.document.create` | `template`, the fields, optional `then` + `then_*` | a new document; with `then`, runs the host's action with `document_id` |
//! | `content.document.save` | `id`, `version`, the fields | the next version (`stale` if someone saved meanwhile) |
//! | `content.document.delete` | `id`, `version` | deletes it |
//!
//! [`create`], [`save`] and [`delete`] are shared with the internal API apps call.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{Action, ActionResult, FormValue, Params, Tone};
use uuid::Uuid;

use super::{events, permission, repo};
use crate::{
    app::AppState,
    auth::MaybeViewer,
    content::{self, policy},
    error::{ActionError, ApiError, invalid},
    templates::{Create, Template, validate},
    ui::{Ctx, run_idempotent},
};

pub const ACTIONS: &[&str] = &[
    "content.document.create",
    "content.document.save",
    "content.document.delete",
];

/// Why a document was not written.
#[derive(Debug)]
pub enum WriteError {
    /// Fields to fix.
    Fields(Vec<validate::Problem>),
    /// Someone saved a newer version meanwhile.
    Stale,
    /// A cap (`max_per_owner`).
    Limit(String),
    NotFound,
    Internal(ApiError),
}

impl From<sqlx::Error> for WriteError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl From<bus::Error> for WriteError {
    fn from(e: bus::Error) -> Self {
        Self::Internal(ApiError::Internal(e.into()))
    }
}

impl From<WriteError> for ActionError {
    fn from(e: WriteError) -> Self {
        match e {
            WriteError::Fields(p) => ActionError::Fields(p),
            WriteError::Stale => ActionError::Business {
                code: "stale",
                text:
                    "This was changed elsewhere meanwhile. It has been reloaded; please try again."
                        .into(),
            },
            WriteError::Limit(text) => ActionError::Business {
                code: "limit",
                text,
            },
            WriteError::NotFound => ActionError::Api(ApiError::NotFound),
            WriteError::Internal(e) => ActionError::Api(e),
        }
    }
}

/// Checks `params` and that every picture exists, belongs to `owner` (any owner for an editor
/// document) and did not fail.
async fn check(
    state: &AppState,
    t: &Template,
    owner: Option<Uuid>,
    params: &Params,
) -> Result<validate::Checked, WriteError> {
    let checked =
        validate::check(t, params, &state.config.limits.documents).map_err(WriteError::Fields)?;
    if checked.images.is_empty() {
        return Ok(checked);
    }
    let found = repo::images(&state.db, &checked.images).await?;
    for f in t.fields.iter().filter(|f| f.kind.is_image()) {
        for id in validate::image_ids(&checked.data, &f.name) {
            let ok = found.iter().find(|i| i.id == id).is_some_and(|i| {
                owner.is_none_or(|o| i.owner_id == o)
                    && i.shape == "square"
                    && i.status != "failed"
                    && i.withdrawn_at.is_none()
            });
            if !ok {
                return Err(WriteError::Fields(vec![(
                    f.name.clone(),
                    "A picture can't be used. Remove it or upload it again.".into(),
                )]));
            }
        }
    }
    Ok(checked)
}

/// The field an editor document's `external_ref` is entered in (admin screens).
pub const EXTERNAL_REF: &str = "external_ref";

/// Checks an `external_ref`: 1 to 200 characters, no spaces, not used by another document of `t`.
pub async fn check_ref(state: &AppState, t: &Template, r: &str) -> Result<(), WriteError> {
    let n = r.chars().count();
    if n == 0 || n > 200 || r.chars().any(char::is_whitespace) {
        return Err(WriteError::Fields(vec![(
            EXTERNAL_REF.into(),
            "Use 1 to 200 characters without spaces.".into(),
        )]));
    }
    if repo::by_ref(&state.db, &t.id, r).await?.is_some() {
        return Err(WriteError::Fields(vec![(
            EXTERNAL_REF.into(),
            format!("Another {} is named {r}.", t.noun()),
        )]));
    }
    Ok(())
}

/// Creates a document of `t` owned by `owner`, or by nobody (`None`, only for `create = "editor"`
/// templates), optionally named `external_ref`.
pub async fn create(
    state: &AppState,
    t: &Template,
    owner: Option<Uuid>,
    external_ref: Option<&str>,
    params: &Params,
) -> Result<Uuid, WriteError> {
    let limits = &state.config.limits.documents;
    match owner {
        Some(owner) => {
            let max = t
                .policy
                .max_per_owner
                .unwrap_or(limits.documents_per_owner)
                .min(limits.documents_per_owner);
            if repo::count_owned(&state.db, owner, &t.id).await? >= i64::from(max) {
                return Err(WriteError::Limit(format!(
                    "You have {max} {} already. Delete one to make another.",
                    t.plural.to_lowercase()
                )));
            }
        }
        None if t.policy.create == Create::Editor => {}
        None => return Err(WriteError::NotFound),
    }
    if let Some(r) = external_ref {
        check_ref(state, t, r).await?;
    }
    let checked = check(state, t, owner, params).await?;
    let id = Uuid::now_v7();
    let mut tx = state.db.begin().await?;
    repo::insert(
        &mut tx,
        id,
        &t.id,
        &t.space,
        owner,
        external_ref,
        &checked.data,
    )
    .await?;
    repo::set_images(&mut tx, id, &checked.images).await?;
    events::saved(
        &mut tx,
        &state.publisher,
        &state.config,
        t,
        &events::Saved {
            id,
            owner,
            external_ref,
            version: 1,
            hidden: false,
            data: &checked.data,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// Who is changing a document: its owner (`Person`), an editor (`Editor`: documents of
/// `create = "editor"` templates, admin screens) or the app of its space (internal API, and admin
/// deletion).
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    Person(Uuid),
    Editor(Uuid),
    App(&'a str),
}

/// Saves a new version of `id`; `expected` (the version the editor loaded) guards against lost
/// updates. Returns the new version.
pub async fn save(
    state: &AppState,
    id: Uuid,
    actor: Actor<'_>,
    expected: Option<i32>,
    params: &Params,
) -> Result<i32, WriteError> {
    let doc = repo::get(&state.db, id)
        .await?
        .ok_or(WriteError::NotFound)?;
    let t = state
        .templates
        .get(&doc.template)
        .ok_or(WriteError::NotFound)?;
    authorise(t, &doc, actor)?;
    let checked = check(state, t, doc.owner_id, params).await?;
    let mut tx = state.db.begin().await?;
    let doc = repo::lock(&mut tx, id).await?.ok_or(WriteError::NotFound)?;
    if expected.is_some_and(|v| v != doc.version) {
        return Err(WriteError::Stale);
    }
    if doc.data == checked.data {
        return Ok(doc.version);
    }
    let saved_by = match actor {
        Actor::Person(u) | Actor::Editor(u) => Some(u),
        Actor::App(_) => None,
    };
    let version = repo::update(
        &mut tx,
        &doc,
        &checked.data,
        saved_by,
        state.config.limits.documents.revisions_kept,
    )
    .await?;
    repo::set_images(&mut tx, id, &checked.images).await?;
    events::saved(
        &mut tx,
        &state.publisher,
        &state.config,
        t,
        &events::Saved {
            id,
            owner: doc.owner_id,
            external_ref: doc.external_ref.as_deref(),
            version,
            hidden: doc.hidden_at.is_some(),
            data: &checked.data,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(version)
}

fn authorise(t: &Template, doc: &repo::Doc, actor: Actor<'_>) -> Result<(), WriteError> {
    let ok = match actor {
        Actor::Person(u) => doc.owner_id == Some(u),
        Actor::Editor(_) => t.policy.create == Create::Editor,
        Actor::App(app) => app == t.space,
    };
    if ok {
        Ok(())
    } else {
        Err(WriteError::NotFound)
    }
}

/// Deletes `id`. Returns `false` when it did not exist.
pub async fn delete(
    state: &AppState,
    id: Uuid,
    actor: Actor<'_>,
    expected: Option<i32>,
) -> Result<bool, WriteError> {
    let Some(doc) = repo::get(&state.db, id).await? else {
        return Ok(false);
    };
    let t = state
        .templates
        .get(&doc.template)
        .ok_or(WriteError::NotFound)?;
    authorise(t, &doc, actor)?;
    let mut tx = state.db.begin().await?;
    let Some(doc) = repo::lock(&mut tx, id).await? else {
        return Ok(false);
    };
    if expected.is_some_and(|v| v != doc.version) {
        return Err(WriteError::Stale);
    }
    repo::delete(&mut tx, id).await?;
    events::deleted(&mut tx, &state.publisher, t, &doc).await?;
    tx.commit().await?;
    Ok(true)
}

fn text<'a>(p: &'a Params, name: &str) -> Option<&'a str> {
    match p.get(name) {
        Some(FormValue::Text(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn id_param(p: &Params) -> Result<Uuid, ActionError> {
    text(p, "id")
        .and_then(|s| s.parse().ok())
        .ok_or(ActionError::Api(ApiError::NotFound))
}

fn version_param(p: &Params) -> Result<i32, ActionError> {
    match p.get("version") {
        Some(FormValue::Integer(n)) => {
            i32::try_from(*n).map_err(|_| invalid("version", "Reload and try again."))
        }
        Some(FormValue::Text(s)) => s
            .parse()
            .map_err(|_| invalid("version", "Reload and try again.")),
        _ => Err(invalid("version", "Reload and try again.")),
    }
}

/// Runs a mounted action (`app` is the host; its permission was checked).
pub async fn run(
    ctx: &Ctx,
    app: &str,
    action_id: &str,
    params: Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    match action_id {
        "content.document.create" => {
            let t = text(&params, "template")
                .and_then(|id| ctx.state.templates.get(id))
                .filter(|t| t.space == app && t.policy.create == Create::Member)
                .ok_or(ActionError::Api(ApiError::NotFound))?;
            let id = create(&ctx.state, t, Some(user), None, &params).await?;
            let done = ActionResult::ok().invalidate([super::list_key(&t.id)]);
            Ok(match text(&params, "then") {
                Some(then) if !then.starts_with("content.") && !then.is_empty() => {
                    let mut a = Action::call(then.to_owned()).param("document_id", id.to_string());
                    for (k, v) in &params {
                        if let Some(name) = k.strip_prefix("then_") {
                            a = a.param(name.to_owned(), v.clone());
                        }
                    }
                    done.then(a)
                }
                // On its own, the save is the news; with a `then`, what comes next is.
                _ => done
                    .toast(format!("{} saved.", t.name), Tone::Positive)
                    .then(Action::navigate(format!("/content/documents/{id}"))),
            })
        }
        "content.document.save" => {
            let id = id_param(&params)?;
            let version = version_param(&params)?;
            let doc = repo::get(ctx.db(), id)
                .await?
                .ok_or(ActionError::Api(ApiError::NotFound))?;
            let t = ctx
                .state
                .templates
                .get(&doc.template)
                .filter(|t| t.space == app)
                .ok_or(ActionError::Api(ApiError::NotFound))?;
            save(&ctx.state, id, Actor::Person(user), Some(version), &params).await?;
            Ok(ActionResult::ok()
                .toast("Saved.", Tone::Positive)
                .invalidate([super::key(id), super::list_key(&t.id)])
                .then(Action::dismiss()))
        }
        "content.document.delete" => {
            let id = id_param(&params)?;
            let version = version_param(&params)?;
            let doc = repo::get(ctx.db(), id)
                .await?
                .ok_or(ActionError::Api(ApiError::NotFound))?;
            let t = ctx
                .state
                .templates
                .get(&doc.template)
                .filter(|t| t.space == app && t.policy.create != Create::App)
                .ok_or(ActionError::Api(ApiError::NotFound))?;
            delete(&ctx.state, id, Actor::Person(user), Some(version)).await?;
            Ok(ActionResult::ok()
                .toast(format!("{} deleted.", t.name), Tone::Positive)
                .invalidate([super::key(id), super::list_key(&t.id)])
                .then(Action::dismiss()))
        }
        _ => Err(ActionError::Api(ApiError::NotFound)),
    }
}

/// `POST /v1/mounts/{app}/ui/actions/{action_id}`.
pub async fn post_mounted_action(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path((app, action_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    if !ACTIONS.contains(&action_id.as_str()) {
        return Err(ApiError::NotFound);
    }
    let ctx = Ctx::new(state, viewer);
    content::repo::space(ctx.db(), &app)
        .await?
        .filter(|s| s.mounted)
        .ok_or(ApiError::NotFound)?;
    let viewer = ctx.signed_in()?;
    if !viewer.can(&permission(&app, &action_id)) {
        return Ok((
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(ActionResult::error(
                "forbidden",
                "You don't have permission to do this.",
            )),
        )
            .into_response());
    }
    let user = viewer.user_id;
    let params: Params = if body.iter().all(u8::is_ascii_whitespace) {
        Params::new()
    } else {
        serde_json::from_slice(&body).map_err(|e| {
            ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}"))
        })?
    };
    let key = bui_server::http::idempotency_key(
        &headers,
        ctx.config().limits.api.idempotency_key_max_bytes,
    )?;
    let mut result =
        run_idempotent(&ctx, user, Some(&app), &action_id, key.as_deref(), params).await?;
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response())
}
