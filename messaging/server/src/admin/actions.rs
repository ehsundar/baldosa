//! The admin actions. Each needs `messaging.<action id>` (checked in [`crate::ui::post_action`]).
//!
//! | Action | Does |
//! |---|---|
//! | `admin.messages.search` | `template`, `user`, `status`, `app` → the Messages screen with those filters |
//! | `admin.suppressions.search` · `admin.suppression.lift` | [`super::suppressions`] |
//! | `admin.contact.answer` · `admin.contact.close` | [`super::contact`] |
//! | `admin.campaign.*` | [`super::campaigns`] |

use bui::{Action, ActionResult, Params};

use crate::{
    error::{ActionError, ApiError},
    ui::Ctx,
};

/// Every admin action messaging answers.
pub fn exists(action_id: &str) -> bool {
    matches!(
        action_id,
        "admin.messages.search"
            | "admin.contact.answer"
            | "admin.contact.close"
            | "admin.suppressions.search"
            | "admin.suppression.lift"
    ) || super::campaigns::ACTIONS.contains(&action_id)
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    ctx.signed_in()?;
    match action_id {
        "admin.contact.answer" => return super::contact::answer(ctx, &p).await,
        "admin.contact.close" => return super::contact::close(ctx, &p).await,
        "admin.suppressions.search" => return super::suppressions::search(ctx, &p).await,
        "admin.suppression.lift" => return super::suppressions::lift(ctx, &p).await,
        a if super::campaigns::ACTIONS.contains(&a) => {
            return super::campaigns::run(ctx, a, &p).await;
        }
        _ => {}
    }
    if action_id == "admin.messages.search" {
        let mut q = Vec::new();
        for k in ["template", "user", "status", "app", "campaign"] {
            let v = super::text(&p, k)?;
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            if !v
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            {
                return Err(crate::error::invalid(
                    k,
                    "Letters, digits, dots and dashes only.",
                ));
            }
            q.push(format!("{k}={v}"));
        }
        let route = if q.is_empty() {
            "/admin/messages".to_owned()
        } else {
            format!("/admin/messages?{}", q.join("&"))
        };
        return Ok(ActionResult::ok().then(Action::navigate(route)));
    }
    Err(ApiError::NotFound.into())
}
