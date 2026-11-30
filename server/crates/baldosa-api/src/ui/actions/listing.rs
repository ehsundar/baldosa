//! `listing.save {listing_id?, rental_id?, title, description, link_url, contact, image_ids[],
//! accent_color?}` and `listing.report {listing_id, reason}` (`docs/06-api.md` §3.2).

use baldosa_ui::{Action, ActionResult, FormValue, Key, Params, Tone};
use futures::future::BoxFuture;
use time::OffsetDateTime;

use crate::{
    error::ApiError,
    listings::{self, ListingError, ListingInput, fields},
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, text, uuid, with_queued},
        screens::{
            listing::{EditorView, editor_form},
            my_tiles::my_tiles_key,
            report::{LISTING_ID, REASON, report_form},
        },
    },
};

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

fn list(values: &Params, name: &str) -> Vec<String> {
    match values.get(name) {
        Some(FormValue::List(ids)) => ids.clone(),
        _ => Vec::new(),
    }
}

/// An optional UUID field: absent or empty is `None`, anything else must parse.
fn optional_uuid(values: &Params, name: &str) -> Result<Option<uuid::Uuid>, ()> {
    if text(values, name).trim().is_empty() {
        return Ok(None);
    }
    uuid(values, name).map(Some).ok_or(())
}

/// `listing.save`.
pub fn save<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let config = ctx.config();
        if let Some(r) =
            editor_form(config, &EditorView::default()).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let not_found = || ActionResult::error("not_found", "That listing no longer exists.");
        let Ok(listing) = optional_uuid(&values, fields::LISTING_ID) else {
            return Ok(not_found());
        };
        let Ok(rental) = optional_uuid(&values, fields::RENTAL_ID) else {
            return Ok(not_found());
        };
        let input = ListingInput {
            listing,
            rental,
            title: text(&values, fields::TITLE),
            description: text(&values, fields::DESCRIPTION),
            link_url: text(&values, fields::LINK_URL),
            contact: text(&values, fields::CONTACT),
            accent_color: text(&values, fields::ACCENT),
            image_ids: list(&values, fields::IMAGES),
        };
        match listings::save(
            &ctx.state.db,
            config,
            user.user_id,
            &input,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(saved) => {
                let mut keys = vec![Key::listing(saved.listing), my_tiles_key()];
                if let Some((x, y)) = saved.tile {
                    keys.push(Key::tile(x, y));
                }
                let toast = match (saved.created, saved.tile) {
                    (true, Some(_)) => {
                        "Listing created. Your tile appears once its picture is ready."
                    }
                    (true, None) => "Listing saved. Pick it when you rent a tile.",
                    (false, _) => "Listing saved.",
                };
                let mut result = with_queued(
                    ActionResult::ok()
                        .toast(toast, Tone::Positive)
                        .invalidate(keys),
                    &saved.queued,
                );
                if saved.created {
                    // Keep editing the listing that now exists.
                    result = result.then(Action::navigate_as(
                        format!("/listing/edit?listing={}", saved.listing),
                        baldosa_ui::Presentation::Replace,
                    ));
                }
                Ok(result)
            }
            Err(ListingError::Field { field, message }) => Ok(invalid(field, message)),
            Err(ListingError::NoSuchListing) => Ok(not_found()),
            Err(ListingError::NoSuchRental) => Ok(ActionResult::error(
                "not_found",
                "That rental has ended. Rent the tile again to show a listing on it.",
            )),
            Err(ListingError::TooManyListings { max }) => Ok(ActionResult::error(
                "listing_limit",
                format!("You can have up to {max} listings. Reuse an archived one instead."),
            )),
            Err(ListingError::ListingInUse { x, y }) => Ok(ActionResult::error(
                "listing_in_use",
                format!("This listing is already on tile {x}, {y}."),
            )),
            Err(ListingError::OwnListing) => Err(ApiError::Internal(anyhow::anyhow!(
                "unexpected own-listing error on save"
            ))),
            Err(ListingError::Database(e)) => Err(e.into()),
        }
    })
}

/// `listing.report`.
pub fn report<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let not_found = || ActionResult::error("not_found", "That listing no longer exists.");
        let Some(listing) = uuid(&values, LISTING_ID) else {
            return Ok(not_found());
        };
        if let Some(r) = report_form(ctx.config(), listing).invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let reason = text(&values, REASON);
        match listings::report(&ctx.state.db, ctx.config(), user.user_id, listing, &reason).await {
            Ok(filed) => Ok(ActionResult::ok()
                .toast(
                    if filed {
                        "Thanks: an admin will look at it."
                    } else {
                        "You have already reported this listing."
                    },
                    Tone::Neutral,
                )
                .invalidate([Key::admin("reports")])
                .then(Action::dismiss())),
            Err(ListingError::Field { field, message }) => Ok(invalid(field, message)),
            Err(ListingError::NoSuchListing) => Ok(not_found()),
            Err(ListingError::OwnListing) => Ok(ActionResult::error(
                "own_listing",
                "You cannot report your own listing.",
            )),
            Err(ListingError::Database(e)) => Err(e.into()),
            Err(e) => Err(ApiError::Internal(anyhow::anyhow!(e))),
        }
    })
}
