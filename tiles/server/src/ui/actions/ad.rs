//! `rental.attach_ad {rental_id, document_id}` and `listing.report {listing_id, reason}`
//! (`tiles/docs/api.md` §3.2). Ads are CMS documents (ADR-0029): they are written in the CMS's mounted
//! screens, and this only puts one on a tile. An ad whose `cms.document.saved` event has not arrived
//! yet is fetched from the CMS and projected first.

use bui::{Action, ActionResult, Key, Params, Tone};
use futures::future::BoxFuture;
use time::OffsetDateTime;

use crate::{
    ads::{self, Applied, CmsError},
    error::ApiError,
    listings::{self, ListingError, fields},
    repo,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, text, uuid, with_queued},
        screens::{
            my_tiles::my_tiles_key,
            report::{LISTING_ID, REASON, report_form},
        },
    },
};

/// The CMS document id field of `rental.attach_ad`.
pub const DOCUMENT_ID: &str = "document_id";

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

/// `rental.attach_ad`.
pub fn attach<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let config = ctx.config();
        let not_found = || ActionResult::error("not_found", "That ad no longer exists.");
        let (Some(rental), Some(ad)) =
            (uuid(&values, fields::RENTAL_ID), uuid(&values, DOCUMENT_ID))
        else {
            return Ok(not_found());
        };
        if repo::listings::get(&ctx.state.db, ad).await?.is_none() {
            let production = config.environment == crate::config::Environment::Production;
            if !config.cms.enabled(production) {
                return Ok(ActionResult::error(
                    "unavailable",
                    "Ads cannot be attached right now. Try again later.",
                ));
            }
            match ads::fetch_and_project(&ctx.state.db, config, ad).await {
                Ok(Applied::Projected { .. }) => {}
                Ok(Applied::Skipped(why)) => {
                    tracing::info!(%ad, %why, "ad not projected on attach");
                    return Ok(not_found());
                }
                Err(CmsError::NotFound) => return Ok(not_found()),
                Err(CmsError::Unavailable(e)) => {
                    tracing::warn!(%ad, error = %e, "could not fetch an ad from the CMS");
                    return Ok(ActionResult::error(
                        "unavailable",
                        "Ads cannot be attached right now. Try again later.",
                    ));
                }
            }
        }
        match listings::attach(
            &ctx.state.db,
            config,
            user.user_id,
            rental,
            ad,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(saved) => {
                let mut keys = vec![Key::listing(saved.listing), my_tiles_key()];
                if let Some((x, y)) = saved.tile {
                    keys.push(Key::tile(x, y));
                }
                Ok(with_queued(
                    ActionResult::ok()
                        .toast(
                            "Ad attached. Your tile shows it once its picture is ready.",
                            Tone::Positive,
                        )
                        .invalidate(keys)
                        .then(Action::navigate_as("/me/tiles", bui::Presentation::Replace)),
                    &saved.queued,
                ))
            }
            Err(ListingError::NoSuchListing) => Ok(not_found()),
            Err(ListingError::NoSuchRental) => Ok(ActionResult::error(
                "not_found",
                "That tile has reset. Buy it again to show an ad on it.",
            )),
            Err(ListingError::ListingInUse { x, y }) => Ok(ActionResult::error(
                "listing_in_use",
                format!("This ad is already on tile {x}, {y}."),
            )),
            Err(ListingError::Database(e)) => Err(e.into()),
            Err(e) => Err(ApiError::Internal(anyhow::anyhow!(e))),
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
