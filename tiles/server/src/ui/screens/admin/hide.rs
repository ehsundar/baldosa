//! `/admin/listings/{id}/hide`: taking a picture off the wall (`admin.listing.hide`) means telling its owner
//! why. Each reason brings a sentence, which the admin's own words replace.

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::{listings, people},
    ui::{RouteParams, UiCtx},
};

use super::uuid_param;

pub const HIDE_FORM: &str = "hide";
pub const WHY: &str = "why";
pub const WORDS: &str = "words";
pub const LISTING_ID: &str = "listing_id";

/// `(value, what the admin picks, what the owner reads unless the admin writes something else)`.
pub const REASONS: [(&str, &str, &str); 4] = [
    (
        "scam",
        "The link looks like a scam",
        "Your link asks people for things it shouldn\u{2019}t, like bank details. Change it, then ask us to look again.",
    ),
    (
        "rules",
        "The picture breaks the rules",
        "Your picture shows something we don\u{2019}t hang on the wall: hate, violence or sex. Choose another one.",
    ),
    (
        "not_theirs",
        "It isn\u{2019}t theirs to use",
        "Somebody told us that this picture is theirs, or shows them, and that you didn\u{2019}t ask. Choose another one.",
    ),
    ("other", "Something else", ""),
];

/// What the owner reads: the admin's own `words`, else the sentence of `why`; `None` when there is neither.
pub fn sentence(why: &str, words: &str) -> Option<String> {
    // One line: it stands in a paragraph of the email.
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if !words.is_empty() {
        return Some(words);
    }
    REASONS
        .iter()
        .find(|(value, _, sentence)| *value == why && !sentence.is_empty())
        .map(|(_, _, sentence)| (*sentence).to_owned())
}

pub fn route(listing: Uuid) -> String {
    format!("/admin/listings/{listing}/hide")
}

/// The form; `admin.listing.hide` checks submissions with it.
pub fn hide_form(config: &Config, listing: Uuid) -> Form {
    let options = REASONS
        .iter()
        .map(|(value, label, words)| {
            let o = option(*value, *label);
            if words.is_empty() {
                o
            } else {
                o.shows(ui![
                    caption("They will read:"),
                    text(*words).tone(TextTone::Secondary)
                ])
            }
        })
        .collect();
    form(
        HIDE_FORM,
        ui![
            choice(WHY, "Why", options)
                .style(ChoiceStyle::List)
                .required(),
            text_area(WORDS, "Or in your own words")
                .max_len(config.limits.text.hidden_reason_max)
                .lines(3),
            hidden(LISTING_ID, listing.to_string()),
        ],
    )
    .on_submit(Action::submit("admin.listing.hide"))
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        let l = listings::get(&ctx.state.db, id)
            .await?
            .ok_or(ApiError::NotFound)?;
        let owner = people::display_name(&ctx.state.db, l.owner_id).await?;
        Ok(screen(ctx.config(), id, owner.as_deref()))
    })
}

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, listing: Uuid, owner: Option<&str>) -> Screen {
    let who = owner.unwrap_or("them");
    Screen::sheet("admin_hide", route(listing))
        .title(format!("Tell {who} why"))
        .body(ui![
            hide_form(config, listing),
            caption("It leaves the wall at once, and the tile\u{2019}s days wait. You can put it back later."),
        ])
        .footer(ui![
            button(
                format!("Take it off and tell {who}"),
                Action::submit_form("admin.listing.hide", HIDE_FORM)
            )
            .destructive()
        ])
}
