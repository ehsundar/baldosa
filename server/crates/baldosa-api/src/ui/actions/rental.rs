//! `rental.create {x, y, days, listing_id?}` and `rental.renew {rental_id, days}`
//! (`docs/06-api.md` §3.2). Both move coins, so both need an `Idempotency-Key`. Results carry the
//! queued chunk versions (`published`) and invalidation keys for the tile, its chunk, the listing, the
//! wallet and "My tiles".

use baldosa_core::{grid::chunk_of, rentals::RentalError};
use baldosa_ui::{Action, ActionResult, FormValue, Key, Params, Tone};
use futures::future::BoxFuture;
use time::OffsetDateTime;

use crate::{
    error::ApiError,
    rentals::{self, RentError, RentRequest, Rented},
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, reused_key, text, uuid, with_queued},
        screens::{
            my_tiles::my_tiles_key,
            rent::{DAYS, LISTING_ID, RENTAL_ID, X, Y, renew_form, rent_form},
            short_date,
        },
    },
};

fn int(values: &Params, name: &str) -> Option<i64> {
    match values.get(name) {
        Some(FormValue::Integer(n)) => Some(*n),
        Some(FormValue::Text(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

fn tile_keys(x: i32, y: i32) -> Vec<Key> {
    let c = chunk_of(x, y);
    vec![
        Key::tile(x, y),
        Key::chunk(c.cx, c.cy),
        Key::wallet(),
        my_tiles_key(),
    ]
}

/// Business failures as results; transport failures stay errors.
fn refused(e: RentError) -> Result<ActionResult, ApiError> {
    Ok(match e {
        RentError::Rule(RentalError::DurationNotOffered { .. }) => {
            invalid(DAYS, "Choose one of the offered durations.")
        }
        RentError::Rule(RentalError::TooLong { max }) => invalid(
            DAYS,
            format!("A tile can be bought for at most {max} days."),
        ),
        RentError::Rule(RentalError::TooManyActive { max }) => ActionResult::error(
            "rental_limit",
            format!("You can own up to {max} tiles at a time."),
        ),
        RentError::Rule(RentalError::PaidAheadTooFar { max_days }) => invalid(
            DAYS,
            format!("A tile can be paid for at most {max_days} days ahead. Choose fewer days."),
        ),
        RentError::Rule(RentalError::NotRenewable) => ActionResult::error(
            "rental_ended",
            "This tile has reset. If it is free, buy it again.",
        ),
        RentError::Rule(e @ (RentalError::Pricing(_) | RentalError::Overflow)) => {
            return Err(ApiError::Internal(anyhow::anyhow!(e)));
        }
        RentError::InsufficientFunds { price, balance } => ActionResult::invalid(
            [(
                DAYS.to_owned(),
                format!("This costs {price} coins; your balance is {balance}."),
            )],
            format!(
                "Not enough coins: you need {} more. Choose fewer days, or add coins in your \
                 wallet.",
                price - balance
            ),
        ),
        RentError::TileTaken { until, reserved } => {
            let text = match (until, reserved) {
                (Some(t), true) => format!(
                    "This tile is held for its previous owner until {}.",
                    short_date(t)
                ),
                (Some(t), false) => {
                    format!("This tile is taken; it resets on {}.", short_date(t))
                }
                (None, _) => "Someone else has just bought this tile.".to_owned(),
            };
            ActionResult::error("tile_taken", text)
        }
        RentError::AlreadyYours { .. } => ActionResult::error(
            "already_yours",
            "This tile is already yours: extend it instead.",
        ),
        RentError::NoSuchListing => invalid(LISTING_ID, "Choose one of your listings."),
        RentError::ListingInUse { x, y } => invalid(
            LISTING_ID,
            format!("That listing is already on tile {x}, {y}."),
        ),
        RentError::NoSuchRental => {
            ActionResult::error("not_found", "That rental no longer exists.")
        }
        RentError::NoWorld => return Err(ApiError::NotFound),
        RentError::IdempotencyConflict => reused_key(),
        RentError::Database(e) => return Err(e.into()),
        RentError::Internal(e) => return Err(ApiError::Internal(e)),
    })
}

fn rented(r: &Rented, toast: String) -> ActionResult {
    let mut keys = tile_keys(r.rental.x, r.rental.y);
    if let Some(l) = r.rental.listing_id {
        keys.push(Key::listing(l));
    }
    with_queued(
        ActionResult::ok()
            .toast(toast, Tone::Positive)
            .invalidate(keys),
        &r.queued,
    )
}

/// `rental.create {x, y, days, listing_id?}`.
pub fn create<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        let config = ctx.config();
        if let Some(r) = rent_form(config, 0, 0, &[], &|_| None).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let (Some(x), Some(y)) = (int(&values, X), int(&values, Y)) else {
            return Err(ApiError::InvalidRequest("x and y are required".to_owned()));
        };
        let Some(days) = int(&values, DAYS).and_then(|d| u32::try_from(d).ok()) else {
            return Ok(invalid(DAYS, "Choose how long to buy the tile for."));
        };
        let listing = if text(&values, LISTING_ID).trim().is_empty() {
            None
        } else {
            match uuid(&values, LISTING_ID) {
                Some(id) => Some(id),
                None => return Ok(invalid(LISTING_ID, "Choose one of your listings.")),
            }
        };
        let req = RentRequest {
            x,
            y,
            days,
            listing,
        };
        match rentals::create(
            &ctx.state.db,
            config,
            user.user_id,
            req,
            key,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(r) => {
                let toast = format!(
                    "Tile {}, {} is yours. It resets on {}.",
                    r.rental.x,
                    r.rental.y,
                    short_date(r.rental.end)
                );
                let then = match r.rental.listing_id {
                    // Set up the listing next, in place of the buy screen.
                    None => Action::navigate_as(
                        format!("/listing/edit?rental={}", r.rental.id),
                        baldosa_ui::Presentation::Replace,
                    ),
                    Some(_) => Action::dismiss(),
                };
                Ok(rented(&r, toast).then(then))
            }
            Err(e) => refused(e),
        }
    })
}

/// `rental.renew {rental_id, days}`.
pub fn renew<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        let config = ctx.config();
        let Some(rental) = uuid(&values, RENTAL_ID) else {
            return Ok(ActionResult::error(
                "not_found",
                "That rental no longer exists.",
            ));
        };
        if let Some(r) = renew_form(config, rental, &config.pricing.durations_days, &|_| None)
            .invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let Some(days) = int(&values, DAYS).and_then(|d| u32::try_from(d).ok()) else {
            return Ok(invalid(DAYS, "Choose how long to extend for."));
        };
        match rentals::renew(
            &ctx.state.db,
            config,
            user.user_id,
            rental,
            days,
            key,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(r) => {
                let toast = format!(
                    "Extended: tile {}, {} resets on {}.",
                    r.rental.x,
                    r.rental.y,
                    short_date(r.rental.end)
                );
                Ok(rented(&r, toast))
            }
            Err(e) => refused(e),
        }
    })
}
