//! `account.rename {name}` and `account.delete {}` (ADR-0070). Identity does both and tells every app.

use bui::{Action, ActionResult, Params, Tone, build::Key};
use futures::future::BoxFuture;

use super::{FIX_FIELDS, text};
use crate::{
    error::ApiError,
    ui::{
        UiCtx,
        screens::me::{NAME, name_form},
    },
};

pub fn rename<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        if let Some(r) = name_form(ctx.config(), "").invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let name = text(&values, NAME).trim().to_owned();
        if name.is_empty() || !ctx.state.identity.rename(user.user_id, &name).await? {
            return Ok(ActionResult::invalid(
                [(NAME.to_owned(), "Type a name.".to_owned())],
                FIX_FIELDS,
            ));
        }
        Ok(ActionResult::ok()
            .toast("Saved.", Tone::Neutral)
            .invalidate([Key::me()])
            .then(Action::dismiss()))
    })
}

pub fn delete<'a>(ctx: &'a UiCtx, _: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        if !ctx.state.identity.delete_account(user.user_id).await? {
            return Ok(ActionResult::error(
                "has_roles",
                "You help to run baldosa.app. Give that up first, then delete your account.",
            ));
        }
        Ok(ActionResult::ok()
            .toast(
                "Your account is gone. Thank you for hanging something here.",
                Tone::Neutral,
            )
            .then(Action::sign_out()))
    })
}
