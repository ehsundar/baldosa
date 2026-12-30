//! `/report/{listing_id}`: somebody reports a picture (`listing.report`, `tiles/docs/api.md` §3.2), signed in or
//! not. The web app then hides it for them, on their device.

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
pub const KIND: &str = "kind";
pub const REASON: &str = "reason";
pub const LISTING_ID: &str = "listing_id";

/// What can be wrong with a picture: `(value, what the reporter picks, what the admin reads)`.
pub const KINDS: [(&str, &str, &str); 5] = [
    (
        "hateful",
        "It\u{2019}s hateful or violent",
        "Hateful or violent",
    ),
    ("sexual", "It\u{2019}s sexual", "Sexual"),
    ("scam", "It\u{2019}s a scam or spam", "A scam or spam"),
    (
        "not_theirs",
        "It shows me or my work without asking",
        "Shows somebody, or their work, without asking",
    ),
    ("other", "Something else", "Something else"),
];

/// What the admin reads for `kind`.
pub fn kind_label(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map_or("Something else", |(_, _, label)| label)
}

/// The report form; `listing.report` checks submissions with it.
pub fn report_form(config: &Config, listing: Uuid) -> Form {
    form(
        REPORT_FORM,
        ui![
            choice(
                KIND,
                "What\u{2019}s wrong with it?",
                KINDS
                    .iter()
                    .map(|(k, label, _)| option(*k, *label))
                    .collect(),
            )
            .style(ChoiceStyle::List)
            .required(),
            text_area(REASON, "Anything to add?")
                .max_len(config.limits.text.report_reason_max)
                .lines(3),
            hidden(LISTING_ID, listing.to_string()),
        ],
    )
    .on_submit(Action::submit("listing.report"))
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "listing_id")?;
        let l = listings::get(&ctx.state.db, id)
            .await?
            .ok_or(ApiError::NotFound)?;
        Ok(screen(ctx.config(), l.id))
    })
}

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, listing: Uuid) -> Screen {
    Screen::sheet("report", format!("/report/{listing}"))
        .title("Report a picture")
        .body(ui![
            report_form(config, listing),
            super::cms_copy(
                "report-policy",
                caption("A person looks at every report. The owner is never told who sent it."),
            ),
        ])
        .footer(ui![button(
            "Send report",
            Action::submit_form("listing.report", REPORT_FORM)
        )
        .primary()])
}
