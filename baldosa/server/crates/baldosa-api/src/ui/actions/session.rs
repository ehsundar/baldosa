//! `session.revoke_all {}` (`docs/07-auth.md` §4): "Sign out everywhere" ends every platform
//! session of the user, on every device and app, at the identity service.

use baldosa_ui::{Action, ActionResult, Params, Tone};
use futures::future::BoxFuture;

use crate::{error::ApiError, ui::UiCtx};

/// "Sign out everywhere", including this device.
pub fn revoke_all<'a>(ctx: &'a UiCtx, _: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        ctx.state.identity.sign_out_everywhere(user.user_id).await?;
        Ok(ActionResult::ok()
            .toast("Signed out everywhere.", Tone::Neutral)
            .then(Action::sign_out()))
    })
}
