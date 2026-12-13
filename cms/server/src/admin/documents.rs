//! Documents and the bus in the admin screens (docs/22-content-templates.md §9.6, docs/21-bus.md).
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/documents[?template=…&page=N]` | every document, newest first |
//! | `/admin/documents/{id}` | one document as people see it, with Hide / Unhide / Delete |
//! | `/admin/bus/…` | the bus's screens (`bus::admin`) |
//!
//! | Action | Params | |
//! |---|---|---|
//! | `admin.document.hide` | `id`, `reason` | hidden from everyone but its owner; apps are told (`document.saved`, `hidden`) |
//! | `admin.document.unhide` | `id` | shown again |
//! | `admin.document.delete` | `id` | deleted; apps are told (`document.deleted`) |
//! | `admin.bus.*` | | the bus's actions (`bus::admin`) |

use std::collections::BTreeMap;

use bui::{Action, ActionResult, Icon, Params, Screen, Tone, build::*};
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
    ui::Ctx,
};

pub const ACTIONS: [&str; 3] = [
    "admin.document.hide",
    "admin.document.unhide",
    "admin.document.delete",
];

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
                t.name,
                d.owner_name
                    .clone()
                    .unwrap_or_else(|| d.owner_id.to_string()),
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
    Ok(Screen::push("cms_admin_documents", route)
        .title("Documents")
        .refresh_on([key()])
        .body(ui![section("Templates", filters), l]))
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
                bui::DisplayValue::text(
                    doc.owner_name
                        .clone()
                        .unwrap_or_else(|| doc.owner_id.to_string()),
                ),
            ),
            (
                "Version".to_owned(),
                bui::DisplayValue::text(doc.version.to_string()),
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
    Ok(
        Screen::push("cms_admin_document", format!("/admin/documents/{doc_id}"))
            .title(format!("{} {}", t.name, &doc_id.to_string()[..8]))
            .refresh_on([key(), documents::key(doc_id)])
            .body(body),
    )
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
    let doc_id = id(p, "id")?;
    let state = &ctx.state;
    match action_id {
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
