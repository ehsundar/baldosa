//! The admin actions. Each needs `messaging.<action id>` (checked in [`crate::ui::post_action`]).
//!
//! | Action | Does |
//! |---|---|
//! | `admin.messages.search` | `template`, `user`, `status`, `app` → the Messages screen with those filters |
//! | `admin.bus.*` | the bus's actions (`bus::admin`): replay, skip, pause, run a schedule |

use bui::{Action, ActionResult, Params};

use crate::{
    error::{ActionError, ApiError},
    ui::Ctx,
};

/// Every admin action messaging answers.
pub fn exists(action_id: &str) -> bool {
    action_id == "admin.messages.search" || bus::admin::ACTIONS.contains(&action_id)
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    if bus::admin::ACTIONS.contains(&action_id) {
        return bus::admin::action(ctx.db(), &user.to_string(), action_id, &p)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .map(|r| r.invalidate([super::key()]))
            .ok_or_else(|| ApiError::NotFound.into());
    }
    if action_id == "admin.messages.search" {
        let mut q = Vec::new();
        for k in ["template", "user", "status", "app"] {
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
