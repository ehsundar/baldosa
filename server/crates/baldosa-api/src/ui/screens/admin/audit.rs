//! `/admin/audit`: every admin action, newest first, paginated.

use baldosa_ui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    error::ApiError,
    repo::audit::{self, Entry},
    ui::{
        RouteParams, UiCtx,
        screens::{cursor, short_date, split_page},
    },
};

use super::area_key;

pub const AUDIT_LIST: &str = "audit";

fn text_of<'a>(e: &'a Entry, field: &str) -> Option<&'a str> {
    e.details.get(field).and_then(serde_json::Value::as_str)
}

fn id_of(e: &Entry, field: &str) -> Option<Uuid> {
    text_of(e, field).and_then(|s| s.parse().ok())
}

/// One audit line: what, who and when, linking to the user or voucher concerned.
pub fn entry_row(e: &Entry) -> Row {
    let email = text_of(e, "email").unwrap_or_default();
    let (title, icon, what) = match e.action.as_str() {
        "grant" => {
            let amount = e.details.get("amount").and_then(serde_json::Value::as_i64);
            let memo = text_of(e, "memo").unwrap_or_default();
            (
                "Granted coins",
                Icon::Gift,
                format!("{} coins to {email} · {memo}", amount.unwrap_or_default()),
            )
        }
        "voucher.create" => (
            "Created voucher",
            Icon::Ticket,
            text_of(e, "code").unwrap_or_default().to_owned(),
        ),
        "voucher.disable" => (
            "Disabled voucher",
            Icon::Ticket,
            text_of(e, "code").unwrap_or_default().to_owned(),
        ),
        "user.suspend" => ("Suspended user", Icon::Lock, email.to_owned()),
        "user.reactivate" => ("Reactivated user", Icon::User, email.to_owned()),
        "listing.hide" => (
            "Hid listing",
            Icon::Hide,
            text_of(e, "title").unwrap_or_default().to_owned(),
        ),
        "listing.unhide" => (
            "Unhid listing",
            Icon::Show,
            text_of(e, "title").unwrap_or_default().to_owned(),
        ),
        "report.resolve" => ("Resolved report", Icon::Flag, String::new()),
        "world.grow" => ("Grew the world", Icon::Grid, String::new()),
        other => (other, Icon::Info, String::new()),
    };
    let who = e.actor_name.clone().unwrap_or_else(|| "CLI".to_owned());
    let mut subtitle = format!("{} · {who}", short_date(e.created_at));
    if !what.is_empty() {
        subtitle.push_str(&format!(" · {what}"));
    }
    let r = row(title).icon(icon).subtitle(subtitle);
    if let Some(user) = id_of(e, "user_id") {
        r.action(Action::navigate(format!("/admin/users/{user}")))
    } else if let Some(owner) = id_of(e, "owner_id") {
        r.action(Action::navigate(format!("/admin/users/{owner}")))
    } else if let Some(report) = id_of(e, "report_id") {
        r.action(Action::navigate(format!("/admin/reports/{report}")))
    } else if let Some(v) = id_of(e, "voucher_id") {
        r.action(Action::navigate(format!("/admin/vouchers/{v}")))
    } else {
        r
    }
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let before = cursor::<i64>(p)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let rows = audit::list(&ctx.state.db, before, page as i64 + 1).await?;
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| rows.last().map(|e| format!("/admin/audit?before={}", e.id)))
            .flatten();
        Ok(screen(before, &rows, next))
    })
}

/// The audit log (pure: snapshot-tested).
pub fn screen(before: Option<i64>, rows: &[Entry], next: Option<String>) -> Screen {
    let route = before.map_or_else(
        || "/admin/audit".to_owned(),
        |b| format!("/admin/audit?before={b}"),
    );
    let mut l = list(rows.iter().map(entry_row).collect())
        .id(AUDIT_LIST)
        .empty(
            empty_state("Nothing yet")
                .icon(Icon::History)
                .message("Grants, vouchers and suspensions are recorded here."),
        );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    Screen::push("admin_audit", route)
        .title("Audit log")
        .refresh_on([area_key("audit")])
        .body(ui![l])
}
