//! `/admin/reports` (open reports, oldest first, paginated with `?after={id}`) and
//! `/admin/reports/{id}`: read a report, take the picture off the wall ([`super::hide`]) or put it back (`admin.listing.hide` /
//! `admin.listing.unhide`), or resolve it without action (`admin.report.resolve`).

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::reports::{self, Report},
    ui::{RouteParams, UiCtx},
};

use super::{
    super::{long_day, my_tiles::picture_url, report::kind_label, short_date},
    area_key, item_key, uuid_param,
};

/// Id of the paginated report list.
pub const REPORT_LIST: &str = "reports";

pub fn build_list<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let after = p
            .query("after")
            .map(|v| v.parse::<Uuid>().map_err(|_| ApiError::NotFound))
            .transpose()?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let rows = reports::open(&ctx.state.db, after, page as i64 + 1).await?;
        let (rows, more) = super::super::split_page(rows, page);
        let next = more
            .then(|| {
                rows.last()
                    .map(|r| format!("/admin/reports?after={}", r.id))
            })
            .flatten();
        let route = after.map_or_else(
            || "/admin/reports".to_owned(),
            |a| format!("/admin/reports?after={a}"),
        );
        Ok(list_screen(&route, &rows, next))
    })
}

/// What is wrong with it, inside a sentence.
pub fn kind_line(kind: &str) -> String {
    let label = kind_label(kind);
    let mut c = label.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

fn report_row(r: &Report) -> Row {
    row(r.listing_title.clone())
        .icon(Icon::Flag)
        .subtitle(format!(
            "{} · {}",
            kind_label(&r.kind),
            short_date(r.created_at)
        ))
        .action(Action::navigate(format!("/admin/reports/{}", r.id)))
}

/// The queue (pure: snapshot-tested).
pub fn list_screen(route: &str, rows: &[Report], next: Option<String>) -> Screen {
    let mut l = list(rows.iter().map(report_row).collect())
        .id(REPORT_LIST)
        .empty(
            empty_state("No open reports")
                .icon(Icon::Check)
                .message("What people report appears here."),
        );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    Screen::push("admin_reports", route)
        .title("Reports")
        .refresh_on([area_key("reports")])
        .body(ui![l])
}

pub fn build_detail<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        let r = reports::get(&ctx.state.db, id)
            .await?
            .ok_or(ApiError::NotFound)?;
        Ok(detail_screen(ctx.config(), &r))
    })
}

/// "By Sam, their first tile, up since 3 March".
fn about(r: &Report) -> String {
    let mut line = format!("By {}", r.owner_name);
    match r.up_since.filter(|_| r.shown) {
        Some(since) => {
            if r.first_tile {
                line.push_str(", their first tile");
            }
            line.push_str(", up since ");
            line.push_str(&long_day(since));
        }
        None => line.push_str(", not on the wall now"),
    }
    line
}

/// One report (pure: snapshot-tested). Who sent it is not said, so that it cannot slip out.
pub fn detail_screen(config: &Config, r: &Report) -> Screen {
    let hidden = r.listing_moderation == "hidden";
    let open = r.status == "open";
    let mut body: Vec<Component> = Vec::new();
    // Off the wall, the picture is not in the public bucket either.
    if let Some(id) = r.image_id.filter(|_| r.shown) {
        body.push(
            image(
                picture_url(&config.into(), id),
                format!("The picture \u{201c}{}\u{201d}", r.listing_title),
            )
            .into(),
        );
    }
    body.push(text(r.listing_title.clone()).style(TextStyle::Title).into());
    body.push(caption(about(r)).into());
    let said = if r.reason.is_empty() {
        "They added nothing.".to_owned()
    } else {
        format!("\u{201c}{}\u{201d}", r.reason)
    };
    body.push(
        banner(Tone::Neutral, said)
            .title(kind_label(&r.kind))
            .into(),
    );
    body.push(caption(format!("Reported on {}.", long_day(r.created_at))).into());
    let mut rows: Vec<Component> = Vec::new();
    if let Some(link) = &r.link_url {
        rows.push(
            row(link.clone())
                .icon(Icon::External)
                .subtitle("Open it before you decide")
                .action(Action::open_url(link.clone()))
                .into(),
        );
    }
    rows.push(
        row(r.owner_name.clone())
            .icon(Icon::User)
            .subtitle("Whose picture it is")
            .action(Action::navigate(format!("/admin/users/{}", r.owner_id)))
            .into(),
    );
    body.push(group(rows).into());
    if !open {
        body.push(caption("This report is resolved.").into());
    }
    let listing = r.listing_id.to_string();
    let mut footer: Vec<Component> = Vec::new();
    if open {
        footer.push(
            button(
                "It\u{2019}s fine, leave it up",
                Action::call("admin.report.resolve").param("report_id", r.id.to_string()),
            )
            .into(),
        );
    }
    footer.push(if hidden {
        button(
            "Put it back on the wall",
            Action::call("admin.listing.unhide").param("listing_id", listing),
        )
        .icon(Icon::Show)
        .into()
    } else {
        button(
            "Take it off the wall",
            Action::navigate(super::hide::route(r.listing_id)),
        )
        .destructive()
        .into()
    });
    Screen::push("admin_report", format!("/admin/reports/{}", r.id))
        .title("Report")
        .refresh_on([
            area_key("reports"),
            item_key("reports", r.id),
            Key::listing(r.listing_id),
        ])
        .body(body)
        .footer(footer)
}
