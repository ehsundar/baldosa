//! The admin screens (see [`super`] for the routes).

use std::collections::BTreeMap;

use bui::{Icon, Screen, Tone, build::*, ui};

use crate::{auth::ADMIN_VIEW, error::ApiError, ui::Ctx};

/// The screen at `path` (an `/admin/…` route).
pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    ctx.require(ADMIN_VIEW)?;
    if path == bus::admin::ROUTE || path.starts_with(&format!("{}/", bus::admin::ROUTE)) {
        return bus_screen(ctx, path, query).await;
    }
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["admin"] => overview(ctx).await,
        ["admin", "templates"] => super::templates::templates_list(ctx).await,
        ["admin", "templates", id] => super::templates::detail(ctx, id).await,
        ["admin", "templates", id, "copies", document, rev] => {
            super::templates::revision(ctx, id, document, rev).await
        }
        _ => Err(ApiError::NotFound),
    }
}

fn bus_error(e: bus::Error) -> ApiError {
    ApiError::Internal(e.into())
}

async fn overview(ctx: &Ctx) -> Result<Screen, ApiError> {
    let problems: Vec<_> = ctx
        .config()
        .problems()
        .iter()
        .map(|p| row(p.to_string()).icon(Icon::Warning))
        .collect();
    let statuses = crate::cms::statuses(ctx.db()).await?;
    let copy: Vec<_> = ctx
        .state
        .templates
        .all()
        .filter_map(|t| {
            let s = statuses.iter().find(|s| s.template == t.id);
            let why = match s {
                Some(s) if s.newest_refused => "Its newest copy was refused.",
                Some(s) if s.in_use.is_some() => return None,
                _ => "No valid copy: its messages wait.",
            };
            Some(
                row(t.id.clone())
                    .subtitle(why)
                    .icon(Icon::Warning)
                    .action(bui::Action::navigate(format!("/admin/templates/{}", t.id))),
            )
        })
        .collect();
    let mut body = Vec::new();
    if !problems.is_empty() {
        body.push(
            banner(
                Tone::Warning,
                "Parts of messaging are switched off by their configuration.",
            )
            .into(),
        );
    }
    body.push(
        section(
            "Configuration",
            ui![list(problems).empty(empty_state("Every part is configured").icon(Icon::Check))],
        )
        .into(),
    );
    body.push(
        section(
            "Copy",
            ui![list(copy).empty(empty_state("Every template has valid copy").icon(Icon::Check))],
        )
        .into(),
    );
    Ok(Screen::root("messaging_admin", "/admin")
        .title("Messaging")
        .refresh_on([super::key()])
        .body(body))
}

/// `/admin/bus/…`: the bus's ready-made screens.
async fn bus_screen(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let db = ctx.db();
    let page = usize::try_from(ctx.config().limits.admin.page_size).unwrap_or(100);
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
