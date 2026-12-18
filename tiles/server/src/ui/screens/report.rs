//! `/report/{listing_id}`: a member reports a listing (`listing.report`, `tiles/docs/api.md` §3.2).

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::listings,
    ui::{RouteParams, UiCtx, screens::admin::uuid_param},
};

pub const REPORT_FORM: &str = "report";
pub const REASON: &str = "reason";
pub const LISTING_ID: &str = "listing_id";

/// The report form; `listing.report` checks submissions with it.
pub fn report_form(config: &Config, listing: Uuid) -> Form {
    form(
        REPORT_FORM,
        ui![
            text_area(REASON, "What is wrong with it?")
                .placeholder("Spam, something offensive, a broken link…")
                .required()
                .max_len(config.limits.text.report_reason_max)
                .lines(5),
            hidden(LISTING_ID, listing.to_string()),
        ],
    )
    .on_submit(Action::submit("listing.report"))
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        ctx.user()?;
        let id = uuid_param(p, "listing_id")?;
        let l = listings::get(&ctx.state.db, id)
            .await?
            .ok_or(ApiError::NotFound)?;
        Ok(screen(ctx.config(), l.id, &l.title))
    })
}

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, listing: Uuid, title: &str) -> Screen {
    Screen::sheet("report", format!("/report/{listing}"))
        .title("Report listing")
        .body(ui![
            text(format!("Reporting “{title}”.")),
            report_form(config, listing),
            super::cms_copy(
                "report-policy",
                caption("An admin reads every report. The owner is not told who reported."),
            ),
        ])
        .footer(ui![button(
            "Send report",
            Action::submit_form("listing.report", REPORT_FORM)
        )
        .primary()
        .icon(Icon::Flag)])
}
