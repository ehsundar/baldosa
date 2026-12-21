//! `profile.update {display_name}`: renames the signed-in user and republishes their tiles (the owner
//! name is in every tile document they own).

use bui::{ActionResult, FormValue, Key, Params, Tone};
use futures::future::BoxFuture;

use crate::{
    error::ApiError,
    outbox,
    repo::members,
    ui::{
        UiCtx,
        screens::me::{DISPLAY_NAME, profile_form},
    },
};

const FIX_FIELDS: &str = "Please fix the highlighted fields.";

pub fn update<'a>(
    ctx: &'a UiCtx,
    mut values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        // Surrounding spaces are not part of a name; check what will be stored.
        let name = match values.get(DISPLAY_NAME) {
            Some(FormValue::Text(v)) => v.trim().to_owned(),
            _ => String::new(),
        };
        if values.contains_key(DISPLAY_NAME)
            && matches!(values.get(DISPLAY_NAME), Some(FormValue::Text(_)))
        {
            values.insert(DISPLAY_NAME.to_owned(), FormValue::Text(name.clone()));
        }
        if let Some(invalid) =
            profile_form(ctx.config(), &user.display_name).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(invalid);
        }
        if name.chars().any(char::is_control) {
            return Ok(ActionResult::invalid(
                [(
                    DISPLAY_NAME.to_owned(),
                    "Display name cannot contain control characters.".to_owned(),
                )],
                FIX_FIELDS,
            ));
        }
        if name == user.display_name {
            return Ok(ActionResult::ok().toast("Name unchanged.", Tone::Neutral));
        }
        let mut tx = ctx.state.db.begin().await?;
        if !members::set_display_name(&mut *tx, user.user_id, &name).await? {
            return Err(ApiError::Unauthenticated);
        }
        let queued = outbox::owner_profile_changed(
            &crate::publisher::Queue::new(&ctx.config().limits.bus),
            &mut tx,
            user.user_id,
        )
        .await?;
        tx.commit().await?;

        let mut result = ActionResult::ok()
            .toast("Name updated.", Tone::Positive)
            .invalidate([Key::me()])
            .invalidate(queued.chunks.keys().map(|c| Key::chunk(c.cx, c.cy)))
            .invalidate(queued.listings.keys().map(|id| Key::listing(*id)));
        for (c, v) in &queued.chunks {
            result = result.published_chunk(c.cx, c.cy, *v);
        }
        Ok(result)
    })
}
