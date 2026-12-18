//! Documents and the bus in the admin screens (cms/docs/content-templates.md §9.6, bus/docs/bus.md).
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/documents[?template=…&page=N]` | every document, newest first |
//! | `/admin/documents/{id}` | one document as people see it, with Hide / Unhide / Delete (and Edit for an editor document) |
//! | `/admin/documents/new/{template}` | a new editor document (`create = "editor"` templates), with its `external_ref` |
//! | `/admin/documents/{id}/edit` | an editor document's form |
//! | `/admin/bus/…` | the bus's screens (`bus::admin`) |
//!
//! | Action | Params | |
//! |---|---|---|
//! | `admin.document.create` | `template`, `external_ref`, the fields | a new editor document, owned by nobody |
//! | `admin.document.save` | `id`, `version`, the fields | the next version of an editor document (`stale` if someone saved meanwhile) |
//! | `admin.document.hide` | `id`, `reason` | hidden from everyone but its owner; apps are told (`document.saved`, `hidden`) |
//! | `admin.document.unhide` | `id` | shown again |
//! | `admin.document.delete` | `id` | deleted; apps are told (`document.deleted`) |
//! | `admin.bus.*` | | the bus's actions (`bus::admin`) |

use std::collections::BTreeMap;

use bui::{Action, ActionResult, FormValue, Icon, Params, Screen, Tone, build::*};
use uuid::Uuid;

use super::{id, key, text};
use crate::{
    documents::{
        self,
        actions::{self as doc_actions, Actor},
        render::{self, View},
        repo,
        screens::images_of,
    },
    error::{ActionError, ApiError, invalid},
    jobs,
    templates::{Create, Template, validate},
    ui::Ctx,
};

pub const ACTIONS: [&str; 5] = [
    "admin.document.create",
    "admin.document.save",
    "admin.document.hide",
    "admin.document.unhide",
    "admin.document.delete",
];

/// Who a document belongs to, for editors.
fn owner_label(d: &repo::Doc) -> String {
    match (&d.owner_name, d.owner_id) {
        (Some(n), _) if !n.trim().is_empty() => n.clone(),
        (_, Some(id)) => id.to_string(),
        (_, None) => "Editors".to_owned(),
    }
}

fn bus_error(e: bus::Error) -> ApiError {
    ApiError::Internal(e.into())
}

pub async fn documents_list(
    ctx: &Ctx,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.content.admin_page_size;
    let page: i64 = match query.get("page") {
        None => 1,
        Some(p) => p
            .parse()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or(ApiError::NotFound)?,
    };
    let template = query.get("template").map(String::as_str);
    let mut docs = repo::list_all(
        ctx.db(),
        template,
        size + 1,
        (page - 1).saturating_mul(size),
    )
    .await?;
    let more = docs.len() > usize::try_from(size).unwrap_or(usize::MAX);
    docs.truncate(usize::try_from(size).unwrap_or(0));
    let mut rows = Vec::new();
    for d in &docs {
        let Some(t) = ctx.state.templates.get(&d.template) else {
            continue;
        };
        let images = images_of(ctx, t, &[d]).await?;
        rows.push(
            render::list_row(
                ctx.config(),
                t,
                d,
                &images,
                Action::navigate(format!("/admin/documents/{}", d.id)),
            )
            .subtitle(format!(
                "{} · {}{}",
                d.external_ref.as_deref().unwrap_or(&t.name),
                owner_label(d),
                if d.hidden_at.is_some() {
                    " · hidden"
                } else {
                    ""
                }
            )),
        );
    }
    let filters: Vec<bui::Component> = ctx
        .state
        .templates
        .all()
        .map(|t| {
            row(format!("{} ({})", t.plural, t.id))
                .icon(Icon::Filter)
                .action(Action::navigate(format!(
                    "/admin/documents?template={}",
                    t.id
                )))
                .into()
        })
        .collect();
    let mut l = list(rows)
        .id("documents")
        .empty(empty_state("No documents").icon(Icon::Inbox));
    if more {
        let t = template
            .map(|t| format!("template={t}&"))
            .unwrap_or_default();
        l = l.next(format!("/admin/documents?{t}page={}", page + 1), 3);
    }
    let route = match template {
        Some(t) => format!("/admin/documents?template={t}"),
        None => "/admin/documents".to_owned(),
    };
    let mut screen = Screen::push("cms_admin_documents", route)
        .title("Documents")
        .refresh_on([key()])
        .body(ui![section("Templates", filters), l]);
    if let Some(t) = template
        .and_then(|t| ctx.state.templates.get(t))
        .filter(|t| t.policy.create == Create::Editor)
    {
        screen = screen.toolbar(ui![icon_button(
            Icon::Add,
            format!("New {}", t.noun()),
            Action::navigate(format!("/admin/documents/new/{}", t.id))
        )]);
    }
    Ok(screen)
}

pub async fn detail(ctx: &Ctx, doc_id: Uuid) -> Result<Screen, ApiError> {
    let doc = repo::get(ctx.db(), doc_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let t = ctx
        .state
        .templates
        .get(&doc.template)
        .ok_or(ApiError::NotFound)?;
    let images = images_of(ctx, t, &[&doc]).await?;
    let view = render::body(
        ctx.config(),
        &View {
            template: t,
            doc: &doc,
            images: &images,
            route: String::new(),
            edit_route: None,
        },
    );
    let mut body: Vec<bui::Component> = Vec::new();
    if let Some(at) = doc.hidden_at {
        body.push(
            banner(
                Tone::Danger,
                doc.hidden_reason
                    .clone()
                    .unwrap_or_else(|| "Hidden.".into()),
            )
            .title(format!("Hidden {}", crate::content::render::rfc3339(at)))
            .into(),
        );
    }
    body.push(
        key_value([
            ("Template".to_owned(), bui::DisplayValue::text(t.id.clone())),
            (
                "Owner".to_owned(),
                bui::DisplayValue::text(owner_label(&doc)),
            ),
            (
                "Version".to_owned(),
                bui::DisplayValue::text(doc.version.to_string()),
            ),
            (
                "Name in the app".to_owned(),
                bui::DisplayValue::text(doc.external_ref.clone().unwrap_or_else(|| "—".into())),
            ),
        ])
        .into(),
    );
    body.push(section("As people see it", view).into());
    let mut buttons: Vec<bui::Component> = Vec::new();
    if doc.hidden_at.is_some() {
        buttons.push(
            button(
                "Unhide",
                Action::call("admin.document.unhide").param("id", doc.id.to_string()),
            )
            .into(),
        );
    } else {
        buttons.push(
            form(
                "hide",
                ui![
                    hidden("id", doc.id.to_string()),
                    text_field("reason", "Reason shown to the owner")
                        .value("A moderator hid this. Only you can see it.")
                        .required()
                        .max_len(200),
                    button("Hide", Action::submit("admin.document.hide")).destructive()
                ],
            )
            .into(),
        );
    }
    buttons.push(
        button(
            "Delete",
            Action::call("admin.document.delete").param("id", doc.id.to_string()),
        )
        .destructive()
        .confirm(
            confirm("Delete this document?", "Delete", "Keep")
                .message("Apps showing it are told to drop it. This cannot be undone.")
                .destructive(),
        )
        .into(),
    );
    body.push(section("Moderation", buttons).into());
    let mut screen = Screen::push("cms_admin_document", format!("/admin/documents/{doc_id}"))
        .title(format!("{} {}", t.name, &doc_id.to_string()[..8]))
        .refresh_on([key(), documents::key(doc_id)])
        .body(body);
    if t.policy.create == Create::Editor {
        screen = screen.toolbar(ui![icon_button(
            Icon::Edit,
            "Edit",
            Action::navigate(format!("/admin/documents/{doc_id}/edit"))
        )]);
    }
    Ok(screen)
}

/// An editor template (`create = "editor"`), or 404.
fn editor_template<'a>(ctx: &'a Ctx, id: &str) -> Result<&'a Template, ApiError> {
    ctx.state
        .templates
        .get(id)
        .filter(|t| t.policy.create == Create::Editor)
        .ok_or(ApiError::NotFound)
}

/// `/admin/documents/new/{template}`: the template's form, after the document's name in the app.
pub async fn new_document(ctx: &Ctx, template_id: &str) -> Result<Screen, ApiError> {
    let t = editor_template(ctx, template_id)?;
    let mut form = render::form_of(
        ctx.config(),
        t,
        &Params::new(),
        &std::collections::HashMap::new(),
        vec![("template".to_owned(), FormValue::Text(t.id.clone()))],
        "admin.document.create",
    );
    form.children.insert(
        1,
        text_field(doc_actions::EXTERNAL_REF, "Name in the app")
            .help(
                "How the app finds it, such as message:platform.invitation. It can't change later.",
            )
            .max_len(200)
            .into(),
    );
    Ok(render::editor_screen(
        t,
        form,
        format!("/admin/documents/new/{}", t.id),
        "admin.document.create",
        None,
        None,
        false,
    ))
}

/// `/admin/documents/{id}/edit`: an editor document's form.
pub async fn edit_document(ctx: &Ctx, doc_id: Uuid) -> Result<Screen, ApiError> {
    let doc = repo::get(ctx.db(), doc_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let t = editor_template(ctx, &doc.template)?;
    let images = images_of(ctx, t, &[&doc]).await?;
    let form = render::form_of(
        ctx.config(),
        t,
        &validate::to_params(t, &doc.data),
        &images,
        vec![
            ("id".into(), FormValue::Text(doc_id.to_string())),
            ("version".into(), FormValue::Integer(doc.version.into())),
        ],
        "admin.document.save",
    );
    Ok(render::editor_screen(
        t,
        form,
        format!("/admin/documents/{doc_id}/edit"),
        "admin.document.save",
        Some(&doc),
        Some(format!("/admin/documents/{doc_id}")),
        false,
    ))
}

pub async fn bus_screen(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let db = ctx.db();
    let page = usize::try_from(ctx.config().limits.content.admin_page_size).unwrap_or(100);
    let get = |k: &str| query.get(k).cloned();
    let rest = path.trim_start_matches(bus::admin::ROUTE).trim_matches('/');
    let segments: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('/').collect()
    };
    let screen = match segments.as_slice() {
        [] => Some(bus::admin::overview(db, page).await),
        ["messages"] => {
            let f = bus::admin::message_filter(get).ok_or(ApiError::NotFound)?;
            Some(bus::admin::messages(db, &f, page).await)
        }
        ["messages", id] => bus::admin::message(db, id.parse().map_err(|_| ApiError::NotFound)?)
            .await
            .transpose(),
        ["deliveries"] => {
            let f = bus::admin::delivery_filter(get).ok_or(ApiError::NotFound)?;
            Some(bus::admin::deliveries(db, &f, page).await)
        }
        ["deliveries", id] => bus::admin::delivery(db, id.parse().map_err(|_| ApiError::NotFound)?)
            .await
            .transpose(),
        ["timeline", id] => Some(
            bus::admin::timeline(db, id.parse().map_err(|_| ApiError::NotFound)?, page * 4).await,
        ),
        ["schedules"] => Some(bus::admin::schedules(db).await),
        ["schedules", name] => bus::admin::schedule(db, name).await.transpose(),
        ["log"] => {
            let before = match query.get("before") {
                Some(b) => Some(b.parse::<i64>().map_err(|_| ApiError::NotFound)?),
                None => None,
            };
            Some(bus::admin::log(db, before, page).await)
        }
        _ => None,
    };
    screen.ok_or(ApiError::NotFound)?.map_err(bus_error)
}

pub async fn run(ctx: &Ctx, action_id: &str, p: &Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    if bus::admin::ACTIONS.contains(&action_id) {
        return bus::admin::action(ctx.db(), &user.to_string(), action_id, p)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .map(|r| r.invalidate([key()]))
            .ok_or_else(|| ApiError::NotFound.into());
    }
    let state = &ctx.state;
    if action_id == "admin.document.create" {
        let t = editor_template(ctx, &text(p, "template")?)?;
        let external_ref = text(p, doc_actions::EXTERNAL_REF)?;
        let external_ref = Some(external_ref.trim()).filter(|r| !r.is_empty());
        let doc_id = doc_actions::create(state, t, None, external_ref, p).await?;
        let mut tx = ctx.db().begin().await?;
        repo::audit(
            &mut tx,
            Some(user),
            "create_document",
            doc_id,
            &format!(
                "Created {} {}",
                t.id,
                external_ref.map_or_else(|| doc_id.to_string(), str::to_owned)
            ),
        )
        .await?;
        tx.commit().await?;
        return Ok(ActionResult::ok()
            .toast(format!("{} saved.", t.name), Tone::Positive)
            .invalidate([key(), documents::list_key(&t.id)])
            .then(Action::navigate(format!("/admin/documents/{doc_id}"))));
    }
    let doc_id = id(p, "id")?;
    match action_id {
        "admin.document.save" => {
            let expected = super::version(p)?;
            let v =
                doc_actions::save(state, doc_id, Actor::Editor(user), Some(expected), p).await?;
            let mut tx = ctx.db().begin().await?;
            repo::audit(
                &mut tx,
                Some(user),
                "save_document",
                doc_id,
                &format!("Saved document {doc_id} (version {v})"),
            )
            .await?;
            tx.commit().await?;
            Ok(ActionResult::ok()
                .toast("Saved.", Tone::Positive)
                .invalidate([key(), documents::key(doc_id)])
                .then(Action::dismiss()))
        }
        "admin.document.hide" | "admin.document.unhide" => {
            let hide = action_id == "admin.document.hide";
            let reason = text(p, "reason")?;
            if hide && (reason.trim().is_empty() || reason.chars().count() > 200) {
                return Err(invalid(
                    "reason",
                    "Give a reason of at most 200 characters.",
                ));
            }
            let mut tx = ctx.db().begin().await?;
            if !repo::set_hidden(&mut tx, doc_id, hide.then_some(reason.trim())).await? {
                return Err(ApiError::NotFound.into());
            }
            repo::audit(
                &mut tx,
                Some(user),
                if hide {
                    "hide_document"
                } else {
                    "unhide_document"
                },
                doc_id,
                &format!("{} document {doc_id}", if hide { "Hid" } else { "Unhid" }),
            )
            .await?;
            jobs::republish(
                &mut tx,
                &state.publisher,
                &state.config,
                &state.templates,
                doc_id,
            )
            .await
            .map_err(|e| ApiError::Internal(anyhow::anyhow!("{e}")))?;
            tx.commit().await?;
            Ok(ActionResult::ok()
                .toast(if hide { "Hidden" } else { "Shown again" }, Tone::Positive)
                .invalidate([key(), documents::key(doc_id)]))
        }
        "admin.document.delete" => {
            let doc = repo::get(ctx.db(), doc_id)
                .await?
                .ok_or(ApiError::NotFound)?;
            let space = doc.space.clone();
            doc_actions::delete(state, doc_id, Actor::App(&space), None).await?;
            let mut tx = ctx.db().begin().await?;
            repo::audit(
                &mut tx,
                Some(user),
                "delete_document",
                doc_id,
                &format!("Deleted document {doc_id}"),
            )
            .await?;
            tx.commit().await?;
            Ok(ActionResult::ok()
                .toast("Deleted", Tone::Positive)
                .invalidate([key()])
                .then(Action::dismiss()))
        }
        _ => Err(ApiError::NotFound.into()),
    }
}
