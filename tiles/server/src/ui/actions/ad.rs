//! `rental.choose_ad {x, y, document_id}`, `rental.attach_ad {rental_id, document_id}` and `listing.report {listing_id, reason}`
//! (`tiles/docs/api.md` §3.2). Ads are CMS documents (ADR-0029): they are written in the CMS's mounted
//! screens, and this only puts one on a tile. An ad whose `cms.document.saved` event has not arrived
//! yet is fetched from the CMS and projected first.

use bui::{Action, ActionResult, Key, Params, Tone};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    ads::{self, Applied, CmsError},
    error::ApiError,
    listings::{self, ListingError, fields},
    repo,
    ui::{
        UiCtx,
        actions::{
            FIX_FIELDS,
            rental::{int, nearest_free},
            text, uuid, with_queued,
        },
        screens::{
            first_tile::confirm_route,
            my_tiles::my_tiles_key,
            rent::{X, Y},
            report::{KIND, LISTING_ID, REASON, report_form},
        },
    },
};

/// The CMS document id field of `rental.attach_ad`.
pub const DOCUMENT_ID: &str = "document_id";

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

fn not_found() -> ActionResult {
    ActionResult::error("not_found", "That ad no longer exists.")
}

fn unavailable() -> ActionResult {
    ActionResult::error(
        "unavailable",
        "Ads cannot be attached right now. Try again later.",
    )
}

/// Makes sure Baldosa has `ad`: an ad saved a moment ago may be ahead of its event, so it is fetched
/// from the CMS and projected now. `Some` is the refusal to answer with.
async fn known(ctx: &UiCtx, ad: Uuid) -> Result<Option<ActionResult>, ApiError> {
    let config = ctx.config();
    if repo::listings::get(&ctx.state.db, ad).await?.is_none() {
        let production = config.environment == crate::config::Environment::Production;
        if !config.cms.enabled(production) {
            return Ok(Some(unavailable()));
        }
        match ads::fetch_and_project(&ctx.state.db, config, ad).await {
            Ok(Applied::Projected { .. }) => {}
            Ok(Applied::Skipped(why)) => {
                tracing::info!(%ad, %why, "ad not projected on attach");
                return Ok(Some(not_found()));
            }
            Err(CmsError::NotFound) => return Ok(Some(not_found())),
            Err(CmsError::Unavailable(e)) => {
                tracing::warn!(%ad, error = %e, "could not fetch an ad from the CMS");
                return Ok(Some(unavailable()));
            }
        }
    }
    Ok(None)
}

/// `rental.choose_ad {x, y, document_id}`: the ad for a tile that is not bought yet, or for the nearest
/// free one when that has gone. It changes nothing; the next screen shows the ad, the price and the button that pays.
pub fn choose<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        ctx.user()?;
        let (Some(x), Some(y)) = (int(&values, X), int(&values, Y)) else {
            return Err(ApiError::InvalidRequest("x and y are required".to_owned()));
        };
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return Err(ApiError::InvalidRequest(
                "x and y are out of range".to_owned(),
            ));
        };
        let Some(ad) = uuid(&values, DOCUMENT_ID) else {
            return Ok(not_found());
        };
        if let Some(refused) = known(ctx, ad).await? {
            return Ok(refused);
        }
        // Signing in and sending the picture took a while: the tile may have gone meanwhile.
        let route = match nearest_free(ctx, x.into(), y.into()).await? {
            Some(((x, y), (nx, ny))) if (x, y) != (nx, ny) && !own_tile(ctx, x, y).await? => {
                format!("{}?from_x={x}&from_y={y}", confirm_route(nx, ny, ad))
            }
            _ => confirm_route(x, y, ad),
        };
        Ok(ActionResult::ok().then(Action::navigate_as(route, bui::Presentation::Replace)))
    })
}

/// Whether the caller has this tile: its screen then extends it, and moves nobody.
async fn own_tile(ctx: &UiCtx, x: i32, y: i32) -> Result<bool, ApiError> {
    let user = ctx.user()?.user_id;
    let now = OffsetDateTime::now_utc();
    let blocking = repo::rentals::blocking(&ctx.state.db, x, y, now).await?;
    Ok(blocking.is_some_and(|r| r.renter_id == user))
}

/// `rental.attach_ad`.
pub fn attach<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let config = ctx.config();
        let (Some(rental), Some(ad)) =
            (uuid(&values, fields::RENTAL_ID), uuid(&values, DOCUMENT_ID))
        else {
            return Ok(not_found());
        };
        if let Some(refused) = known(ctx, ad).await? {
            return Ok(refused);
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
                // On the wall, at the tile; without one (it cannot happen for a rental), the list.
                let then = match saved.tile {
                    Some((x, y)) => Action::grid_focus(x, y, Some(bui::GridZoom::Medium)),
                    None => Action::navigate_as("/me/tiles", bui::Presentation::Replace),
                };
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
                        .then(then),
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

/// The address a report counts for when nothing says where it came from.
const NOWHERE: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);

/// `listing.report {listing_id, kind, reason}`, signed in or not.
pub fn report<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.viewer.as_ref().map(|v| v.user_id);
        let not_found = || ActionResult::error("not_found", "That picture is no longer here.");
        let Some(listing) = uuid(&values, LISTING_ID) else {
            return Ok(not_found());
        };
        if let Some(r) = report_form(ctx.config(), listing).invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let from = ctx.client_ip.map_or(NOWHERE, crate::ratelimit::ip_key);
        if ctx
            .state
            .reporters
            .check_at(from, std::time::Instant::now())
            .is_err()
        {
            return Ok(ActionResult::error(
                "rate_limited",
                "That\u{2019}s a lot of reports for one day. If something is urgent, write to us.",
            ));
        }
        let (kind, reason) = (text(&values, KIND), text(&values, REASON));
        match listings::report(&ctx.state.db, ctx.config(), user, listing, &kind, &reason).await {
            // Twice is as good as once: it is hidden for them either way.
            Ok(_) => Ok(ActionResult::ok()
                .toast("Thank you. A person will look at it today.", Tone::Neutral)
                .invalidate([Key::admin("reports"), Key::listing(listing)])
                .then(Action::dismiss())),
            Err(ListingError::Field { field, message }) => Ok(invalid(field, message)),
            Err(ListingError::NoSuchListing) => Ok(not_found()),
            Err(ListingError::OwnListing) => Ok(ActionResult::error(
                "own_listing",
                "This one is yours. You can take it down yourself.",
            )),
            Err(ListingError::Database(e)) => Err(e.into()),
            Err(e) => Err(ApiError::Internal(anyhow::anyhow!(e))),
        }
    })
}
