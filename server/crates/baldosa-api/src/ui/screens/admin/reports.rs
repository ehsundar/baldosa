//! `/admin/reports` (open reports, oldest first, paginated with `?after={id}`) and
//! `/admin/reports/{id}`: read a report, hide or unhide the listing (`admin.listing.hide` /
//! `admin.listing.unhide`), or resolve it without action (`admin.report.resolve`).

use baldosa_ui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    error::ApiError,
    repo::reports::{self, Report},
    ui::{RouteParams, UiCtx},
};

use super::{super::short_date, area_key, item_key, uuid_param};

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

fn report_row(r: &Report) -> Row {
    let mut reason: String = r.reason.chars().take(80).collect();
    if r.reason.chars().count() > 80 {
        reason.push('…');
    }
    row(r.listing_title.clone())
        .icon(Icon::Flag)
        .subtitle(format!(
            "{} · {} · {reason}",
            short_date(r.created_at),
            r.reporter_name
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
                .message("Reports from members appear here."),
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
        Ok(detail_screen(&r))
    })
}

/// One report (pure: snapshot-tested).
pub fn detail_screen(r: &Report) -> Screen {
    let hidden = r.listing_moderation == "hidden";
    let open = r.status == "open";
    let mut body: Vec<Component> = vec![
        key_value([
            (
                "Listing".to_owned(),
                DisplayValue::text(r.listing_title.clone()),
            ),
            ("Owner".to_owned(), DisplayValue::text(r.owner_name.clone())),
            (
                "Reported by".to_owned(),
                DisplayValue::text(r.reporter_name.clone()),
            ),
            (
                "Reported".to_owned(),
                DisplayValue::datetime(super::super::rfc3339(r.created_at), DateStyle::DateTime),
            ),
            (
                "Status".to_owned(),
                DisplayValue::text(if open { "Open" } else { "Resolved" }),
            ),
            (
                "Listing visibility".to_owned(),
                DisplayValue::text(if hidden { "Hidden" } else { "Visible" }),
            ),
        ])
        .into(),
        section("Reason", ui![text(r.reason.clone())]).into(),
        group(ui![
            row("Owner")
                .icon(Icon::User)
                .subtitle(r.owner_name.clone())
                .action(Action::navigate(format!("/admin/users/{}", r.owner_id))),
            row("Reporter")
                .icon(Icon::User)
                .subtitle(r.reporter_name.clone())
                .action(Action::navigate(format!("/admin/users/{}", r.reporter_id))),
        ])
        .into(),
    ];
    if !open {
        body.push(caption("This report is resolved.").into());
    }
    let listing = r.listing_id.to_string();
    let mut footer: Vec<Component> = Vec::new();
    if hidden {
        footer.push(
            button(
                "Unhide listing",
                Action::call("admin.listing.unhide").param("listing_id", listing),
            )
            .icon(Icon::Show)
            .into(),
        );
    } else {
        footer.push(
            button(
                "Hide listing",
                Action::call("admin.listing.hide").param("listing_id", listing),
            )
            .destructive()
            .icon(Icon::Hide)
            .confirm(
                confirm("Hide this listing?", "Hide", "Cancel")
                    .message(
                        "It leaves the wall at once and its open reports are resolved. You can \
                         unhide it later.",
                    )
                    .destructive(),
            )
            .into(),
        );
    }
    if open {
        footer.push(
            button(
                "Resolve without action",
                Action::call("admin.report.resolve").param("report_id", r.id.to_string()),
            )
            .icon(Icon::Check)
            .into(),
        );
    }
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
