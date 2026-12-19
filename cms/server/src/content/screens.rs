//! Public screens (cms/docs/cms.md §2). Anyone may read published public content; a restricted page
//! (cms/docs/shared-pages-and-print.md §1) is 401 signed out, 404 to anyone it is not shared with, and
//! shown to the people it is shared with and to editors, never stored by a cache.
//!
//! | Route | Shows |
//! |---|---|
//! | `/` | the `site` page `home` |
//! | `/blog[?page=N]` | published posts of `site`, newest first |
//! | `/{path}` | the `site` page at `path` |
//! | `/spaces/{space}/{path}` | any space's page, standalone in the CMS |
//! | `/mounts/{app}/pages/{path}` | a mounted space's page, as the gateway sends `/<app>/api/v1/ui/screens/pages/{path}`; its route is the host's `/pages/{path}` |
//! | `/content/…`, `/mounts/{app}/content/…` | documents (`crate::documents::screens`), standalone or inside an app |

use std::collections::BTreeMap;

use bui::{DateStyle, DisplayValue, Icon, Presentation, Screen, build::*};

use super::{Kind, SITE, Visibility, check_path, render, repo};
use crate::{error::ApiError, ui::Ctx};

pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        [""] => page(ctx, SITE, "home", "/".into(), Presentation::Root).await,
        ["blog"] => blog(ctx, query).await,
        ["spaces", space, rest @ ..] if !rest.is_empty() => {
            page(
                ctx,
                space,
                &rest.join("/"),
                path.to_owned(),
                Presentation::Push,
            )
            .await
        }
        ["mounts", app, "content", rest @ ..] => {
            repo::space(ctx.db(), app)
                .await?
                .filter(|s| s.mounted)
                .ok_or(ApiError::NotFound)?;
            let place = crate::documents::Place::Mounted((*app).to_owned());
            crate::documents::screens::build(ctx, &place, rest, query).await
        }
        ["content", rest @ ..] => {
            crate::documents::screens::build(ctx, &crate::documents::Place::Standalone, rest, query)
                .await
        }
        ["mounts", space, "pages", rest @ ..] if !rest.is_empty() => {
            let space_row = repo::space(ctx.db(), space)
                .await?
                .filter(|s| s.mounted)
                .ok_or(ApiError::NotFound)?;
            let path = rest.join("/");
            let route = space_row.route_of(&path);
            page(ctx, &space_row.id, &path, route, Presentation::Push).await
        }
        _ => {
            let path = segments.join("/");
            page(ctx, SITE, &path, format!("/{path}"), Presentation::Push).await
        }
    }
}

/// A published page; 404 when the path is malformed, missing or not published.
async fn page(
    ctx: &Ctx,
    space: &str,
    path: &str,
    route: String,
    presentation: Presentation,
) -> Result<Screen, ApiError> {
    let config = ctx.config();
    if path != "home" || space != SITE {
        check_path(&config.limits.content, space, path).map_err(|_| ApiError::NotFound)?;
    }
    let space = repo::space(ctx.db(), space)
        .await?
        .ok_or(ApiError::NotFound)?;
    let p = repo::published(ctx.db(), &space.id, path)
        .await?
        .ok_or(ApiError::NotFound)?;
    let kind = Kind::parse(&p.kind).ok_or(ApiError::NotFound)?;
    if Visibility::parse(&p.visibility) != Some(Visibility::Public) {
        may_read_restricted(ctx, p.page_id).await?;
    }
    let includes = render::includes(ctx.db(), &space.id, &p.blocks).await?;
    Ok(render::page_screen(
        config,
        &render::PageView {
            space: &space,
            path,
            route,
            presentation,
            page_id: p.page_id,
            kind,
            title: &p.title,
            summary: &p.summary,
            blocks: &p.blocks,
            layout: &p.layout,
            first_published_at: p.first_published_at.or(Some(p.published_at)),
            notice: None,
            shareable: true,
        },
        &includes,
    ))
}

/// Whether the viewer may read a restricted page: signed out → 401 (the client signs in and asks
/// again), editors and the people it is shared with → yes, anyone else → 404 (as if it did not exist).
async fn may_read_restricted(ctx: &Ctx, page: uuid::Uuid) -> Result<(), ApiError> {
    ctx.mark_no_store();
    let viewer = ctx.signed_in()?;
    if viewer.can(crate::auth::ADMIN_VIEW)
        || repo::is_shared(ctx.db(), page, viewer.user_id).await?
    {
        Ok(())
    } else {
        Err(ApiError::NotFound)
    }
}

/// The blog: published posts of `site`, newest first, a page at a time.
async fn blog(ctx: &Ctx, query: &BTreeMap<String, String>) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.content.blog_page_size;
    let page: i64 = match query.get("page") {
        None => 1,
        Some(p) => p
            .parse()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or(ApiError::NotFound)?,
    };
    let offset = (page - 1).saturating_mul(size);
    let mut posts = repo::posts(ctx.db(), SITE, size + 1, offset).await?;
    let more = posts.len() > usize::try_from(size).unwrap_or(usize::MAX);
    posts.truncate(usize::try_from(size).unwrap_or(0));
    let rows = posts
        .into_iter()
        .map(|p| {
            let mut r = row(p.title).action(bui::Action::navigate(format!("/{}", p.path)));
            if !p.summary.is_empty() {
                r = r.subtitle(p.summary);
            }
            if let Some(at) = p.first_published_at {
                r = r.trailing_value(DisplayValue::datetime(render::rfc3339(at), DateStyle::Date));
            }
            r
        })
        .collect();
    let mut list = list(rows).id("posts").empty(
        empty_state("No posts yet")
            .icon(Icon::Edit)
            .message("Posts appear here once they are published."),
    );
    if more {
        list = list.next(format!("/blog?page={}", page + 1), 3);
    }
    let route = if page == 1 {
        "/blog".to_owned()
    } else {
        format!("/blog?page={page}")
    };
    Ok(Screen::root("cms_blog", route)
        .title("Blog")
        .refresh_on([bui::Key("blog".into())])
        .body(ui![list]))
}
