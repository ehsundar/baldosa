//! Document screens (cms/docs/content-templates.md §5). Routes are the same standalone (`/content/…` on
//! the CMS's path, read-only) and mounted (the host app's `/content/…`, through the gateway).
//!
//! | Route | Shows | Needs (mounted in `<app>`) |
//! |---|---|---|
//! | `/content/documents/{id}` | the document | its template's `read` policy |
//! | `/content/documents/{id}/edit` | the edit form | the owner, `<app>.content.document.save` |
//! | `/content/new/{template}[?then=<action>&…]` | an empty form | `<app>.content.document.create` |
//! | `/content/mine/{template}[?page=N]` | your documents of a template | signed in |
//! | `/content/pick/{template}?then=<action>&…` | pick one of yours: runs the host's `then` action with `document_id` and the other parameters | signed in |

use std::collections::{BTreeMap, HashMap};

use bui::{Action, FormValue, Icon, Params, Screen, build::*};
use uuid::Uuid;

use super::{
    Place, can_read, permission,
    render::{self, View},
    repo::{self, Doc, ImageRow},
};
use crate::{
    error::ApiError,
    templates::{Create, Template, validate},
    ui::Ctx,
};

/// The host action a picker or a new document's form runs (`then`): an action id that is not ours.
pub fn then_action(query: &BTreeMap<String, String>) -> Result<Option<(String, Params)>, ApiError> {
    let Some(then) = query.get("then") else {
        return Ok(None);
    };
    let ok = !then.is_empty()
        && then.len() <= 100
        && !then.starts_with("content.")
        && then
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_');
    if !ok {
        return Err(ApiError::NotFound);
    }
    let params: Params = query
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "then" | "page" | "document_id"))
        .take(10)
        .map(|(k, v)| (k.clone(), FormValue::Text(v.clone())))
        .collect();
    Ok(Some((then.clone(), params)))
}

pub async fn build(
    ctx: &Ctx,
    place: &Place,
    rest: &[&str],
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    match rest {
        ["documents", id] => view(ctx, place, parse(id)?).await,
        ["documents", id, "edit"] => edit(ctx, place, parse(id)?).await,
        ["new", template] => new(ctx, place, template, query).await,
        ["mine", template] => mine(ctx, place, template, query).await,
        ["pick", template] => pick(ctx, place, template, query).await,
        _ => Err(ApiError::NotFound),
    }
}

fn parse(id: &str) -> Result<Uuid, ApiError> {
    id.parse().map_err(|_| ApiError::NotFound)
}

fn template<'a>(ctx: &'a Ctx, place: &Place, id: &str) -> Result<&'a Template, ApiError> {
    ctx.state
        .templates
        .get(id)
        .filter(|t| place.allows(t))
        .ok_or(ApiError::NotFound)
}

/// The pictures a document uses.
pub async fn images_of(
    ctx: &Ctx,
    t: &Template,
    docs: &[&Doc],
) -> Result<HashMap<Uuid, ImageRow>, ApiError> {
    let ids: Vec<Uuid> = docs
        .iter()
        .flat_map(|d| {
            t.fields
                .iter()
                .filter(|f| f.kind.is_image())
                .flat_map(|f| validate::image_ids(&d.data, &f.name))
        })
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(repo::images(ctx.db(), &ids)
        .await?
        .into_iter()
        .map(|i| (i.id, i))
        .collect())
}

/// The mounted app's permission for `action_id` (standalone: none may edit).
fn require(ctx: &Ctx, place: &Place, action_id: &str) -> Result<Uuid, ApiError> {
    let app = place.app().ok_or(ApiError::NotFound)?;
    Ok(ctx.require(&permission(app, action_id))?.user_id)
}

async fn view(ctx: &Ctx, place: &Place, id: Uuid) -> Result<Screen, ApiError> {
    let doc = repo::get(ctx.db(), id).await?.ok_or(ApiError::NotFound)?;
    let t = template(ctx, place, &doc.template)?;
    if !can_read(t, &doc, ctx.viewer.as_ref()) {
        return Err(ApiError::NotFound);
    }
    let images = images_of(ctx, t, &[&doc]).await?;
    let owner = ctx
        .viewer
        .as_ref()
        .is_some_and(|v| doc.owner_id == Some(v.user_id));
    let can_edit = owner
        && place.app().is_some_and(|app| {
            ctx.viewer
                .as_ref()
                .is_some_and(|v| v.can(&permission(app, "content.document.save")))
        });
    Ok(render::view_screen(
        ctx.config(),
        &View {
            template: t,
            doc: &doc,
            images: &images,
            route: format!("/content/documents/{id}"),
            edit_route: can_edit.then(|| format!("/content/documents/{id}/edit")),
        },
    ))
}

async fn edit(ctx: &Ctx, place: &Place, id: Uuid) -> Result<Screen, ApiError> {
    let user = require(ctx, place, "content.document.save")?;
    let doc = repo::get(ctx.db(), id).await?.ok_or(ApiError::NotFound)?;
    let t = template(ctx, place, &doc.template)?;
    if doc.owner_id != Some(user) {
        return Err(ApiError::NotFound);
    }
    let images = images_of(ctx, t, &[&doc]).await?;
    let values = validate::to_params(t, &doc.data);
    let form = render::form_of(
        ctx.config(),
        t,
        t.form_fields(),
        &values,
        &images,
        vec![
            ("id".into(), FormValue::Text(id.to_string())),
            ("version".into(), FormValue::Integer(doc.version.into())),
        ],
        "content.document.save",
    );
    let delete = t.policy.create != Create::App
        && ctx.viewer.as_ref().is_some_and(|v| {
            v.can(&permission(
                place.app().unwrap_or(""),
                "content.document.delete",
            ))
        });
    Ok(render::editor_screen(
        t,
        form,
        format!("/content/documents/{id}/edit"),
        "content.document.save",
        Some(&doc),
        Some(format!("/content/documents/{id}")),
        delete,
    ))
}

async fn new(
    ctx: &Ctx,
    place: &Place,
    template_id: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let t = template(ctx, place, template_id)?;
    if !matches!(t.policy.create, Create::Member) {
        return Err(ApiError::NotFound);
    }
    require(ctx, place, "content.document.create")?;
    let mut extra = vec![("template".to_owned(), FormValue::Text(t.id.clone()))];
    let mut route = format!("/content/new/{}", t.id);
    if let Some((then, params)) = then_action(query)? {
        route.push_str(&format!("?then={then}"));
        extra.push(("then".into(), FormValue::Text(then)));
        for (k, v) in params {
            if let FormValue::Text(s) = &v {
                route.push_str(&format!("&{k}={s}"));
            }
            extra.push((format!("then_{k}"), v));
        }
    }
    let form = render::form_of(
        ctx.config(),
        t,
        t.new_fields(),
        &Params::new(),
        &HashMap::new(),
        extra,
        "content.document.create",
    );
    Ok(render::editor_screen(
        t,
        form,
        route,
        "content.document.create",
        None,
        None,
        false,
    ))
}

async fn page_of(
    ctx: &Ctx,
    t: &Template,
    user: Uuid,
    query: &BTreeMap<String, String>,
) -> Result<(Vec<Doc>, i64, bool), ApiError> {
    let size = ctx.config().limits.documents.list_page_size;
    let page: i64 = match query.get("page") {
        None => 1,
        Some(p) => p
            .parse()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or(ApiError::NotFound)?,
    };
    let mut docs = repo::list_owned(
        ctx.db(),
        user,
        &t.id,
        size + 1,
        (page - 1).saturating_mul(size),
    )
    .await?;
    let more = docs.len() > usize::try_from(size).unwrap_or(usize::MAX);
    docs.truncate(usize::try_from(size).unwrap_or(0));
    Ok((docs, page, more))
}

async fn mine(
    ctx: &Ctx,
    place: &Place,
    template_id: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let t = template(ctx, place, template_id)?;
    let user = ctx.signed_in()?.user_id;
    let (docs, page, more) = page_of(ctx, t, user, query).await?;
    let refs: Vec<&Doc> = docs.iter().collect();
    let images = images_of(ctx, t, &refs).await?;
    let rows = docs
        .iter()
        .map(|d| {
            render::list_row(
                ctx.config(),
                t,
                d,
                &images,
                Action::navigate(format!("/content/documents/{}", d.id)),
            )
        })
        .collect();
    let can_create = t.policy.create == Create::Member
        && place.app().is_some_and(|app| {
            ctx.viewer
                .as_ref()
                .is_some_and(|v| v.can(&permission(app, "content.document.create")))
        });
    let mut empty = empty_state(format!("No {} yet", t.plural.to_lowercase()))
        .icon(Icon::Inbox)
        .message(t.description.clone());
    if can_create {
        empty = empty.button(button(
            format!("New {}", t.noun()),
            Action::navigate(format!("/content/new/{}", t.id)),
        ));
    }
    let mut l = list(rows).id("documents").empty(empty);
    if more {
        l = l.next(format!("/content/mine/{}?page={}", t.id, page + 1), 3);
    }
    let mut s = Screen::push("content_mine", format!("/content/mine/{}", t.id))
        .title(format!("Your {}", t.plural.to_lowercase()))
        .refresh_on([super::list_key(&t.id)])
        .body(ui![l]);
    if can_create {
        s = s.toolbar(ui![icon_button(
            Icon::Add,
            format!("New {}", t.noun()),
            Action::navigate(format!("/content/new/{}", t.id))
        )]);
    }
    Ok(s)
}

async fn pick(
    ctx: &Ctx,
    place: &Place,
    template_id: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let t = template(ctx, place, template_id)?;
    let user = ctx.signed_in()?.user_id;
    let (then, params) = then_action(query)?.ok_or(ApiError::NotFound)?;
    let (docs, page, more) = page_of(ctx, t, user, query).await?;
    let refs: Vec<&Doc> = docs.iter().collect();
    let images = images_of(ctx, t, &refs).await?;
    let rows = docs
        .iter()
        .filter(|d| d.hidden_at.is_none())
        .map(|d| {
            let mut a = Action::call(then.clone());
            for (k, v) in &params {
                a = a.param(k.clone(), v.clone());
            }
            render::list_row(
                ctx.config(),
                t,
                d,
                &images,
                a.param("document_id", d.id.to_string()),
            )
        })
        .collect();
    let mut passthrough = format!("then={then}");
    for (k, v) in &params {
        if let FormValue::Text(s) = v {
            passthrough.push_str(&format!("&{k}={s}"));
        }
    }
    let new_route = format!("/content/new/{}?{passthrough}", t.id);
    let mut l = list(rows).id("documents").empty(
        empty_state(format!("No {} yet", t.plural.to_lowercase()))
            .icon(Icon::Inbox)
            .message(format!("Make a new {} to use here.", t.noun()))
            .button(button(
                format!("New {}", t.noun()),
                Action::navigate(new_route.clone()),
            )),
    );
    if more {
        l = l.next(
            format!("/content/pick/{}?{passthrough}&page={}", t.id, page + 1),
            3,
        );
    }
    Ok(Screen::push(
        "content_pick",
        format!("/content/pick/{}?{passthrough}", t.id),
    )
    .title(format!("Choose {}", t.noun()))
    .refresh_on([super::list_key(&t.id)])
    .body(ui![
        caption(format!("Pick one of your {}.", t.plural.to_lowercase())),
        l
    ])
    .toolbar(ui![icon_button(
        Icon::Add,
        format!("New {}", t.noun()),
        Action::navigate(new_route)
    )]))
}
