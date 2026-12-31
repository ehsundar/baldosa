//! What a person can do on the web, as BUI actions: search and delete. Deleting twice is the same as once, so there
//! is nothing to remember about an action.

use bui::{ActionResult, FormValue, Params, Presentation, Tone, build::*};

use crate::{
    error::ApiError,
    repo,
    screens::{self, iso},
    ui::Ctx,
};

pub const ACTIONS: [&str; 3] = ["search", "conversation.delete", "day.delete"];

fn text<'p>(p: &'p Params, key: &str) -> Result<&'p str, ApiError> {
    match p.get(key) {
        Some(FormValue::Text(s)) => Ok(s.trim()),
        _ => Err(ApiError::InvalidRequest(format!("{key} must be text"))),
    }
}

pub async fn run(ctx: &Ctx, action_id: &str, p: &Params) -> Result<ActionResult, ApiError> {
    let (db, user) = (&ctx.state.db, ctx.viewer.user_id);
    let deleted = || {
        ActionResult::ok()
            .invalidate([screens::key()])
            .toast("Deleted", Tone::Neutral)
    };
    match action_id {
        "search" => {
            let q = text(p, "q")?;
            let route = if q.is_empty() {
                "/scribe".to_owned()
            } else {
                format!("/scribe/search?q={}", encode(q))
            };
            Ok(ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace)))
        }
        "conversation.delete" => {
            let id = text(p, "id")?.parse().map_err(|_| ApiError::NotFound)?;
            repo::delete_conversation(db, user, id).await?;
            // From its own page: back to the list
            Ok(deleted().then(Action::dismiss()))
        }
        "day.delete" => {
            let day = iso(text(p, "day")?).ok_or(ApiError::NotFound)?;
            repo::delete_day(db, user, day).await?;
            Ok(deleted())
        }
        _ => Err(ApiError::NotFound),
    }
}

/// Percent-encodes a query value (unreserved characters stay).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
