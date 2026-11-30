//! `session.revoke {session_id}` and `session.revoke_all {}` (`docs/07-auth.md` §4).

use baldosa_ui::{Action, ActionResult, FormValue, Key, Params, Tone};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{error::ApiError, repo::sessions, ui::UiCtx};

/// Ends one of the user's sessions. Ending the current one signs this device out.
pub fn revoke<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let id = match values.get("session_id") {
            Some(FormValue::Text(s)) => s.parse::<Uuid>().ok(),
            _ => None,
        };
        let Some(id) = id else {
            return Ok(
                ActionResult::error("invalid_session", "That session could not be found.")
                    .invalidate([Key::me()]),
            );
        };
        if !sessions::delete(&ctx.state.db, user.user_id, id).await? {
            return Ok(
                ActionResult::error("session_not_found", "That session has already ended.")
                    .invalidate([Key::me()]),
            );
        }
        ctx.state.sessions.evict_session(id);
        if id == user.session_id {
            return Ok(ActionResult::ok()
                .toast("Signed out.", Tone::Neutral)
                .then(Action::sign_out()));
        }
        Ok(ActionResult::ok()
            .toast("That device is signed out.", Tone::Positive)
            .invalidate([Key::me()]))
    })
}

/// "Sign out everywhere": ends every session of the user, including this one.
pub fn revoke_all<'a>(ctx: &'a UiCtx, _: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        sessions::delete_all(&ctx.state.db, user.user_id).await?;
        ctx.state.sessions.evict_user(user.user_id);
        Ok(ActionResult::ok()
            .toast("Signed out everywhere.", Tone::Neutral)
            .then(Action::sign_out()))
    })
}
