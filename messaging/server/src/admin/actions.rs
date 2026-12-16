//! The admin actions. Each needs `messaging.<action id>` (checked in [`crate::ui::post_action`]).
//!
//! | Action | Does |
//! |---|---|
//! | `admin.bus.*` | the bus's actions (`bus::admin`): replay, skip, pause, run a schedule |

use bui::{ActionResult, Params};

use crate::{
    error::{ActionError, ApiError},
    ui::Ctx,
};

/// Every admin action messaging answers.
pub fn exists(action_id: &str) -> bool {
    bus::admin::ACTIONS.contains(&action_id)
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
    Err(ApiError::NotFound.into())
}
