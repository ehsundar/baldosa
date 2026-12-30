//! `rental.create {x, y, days, listing_id?, pay_with?}` and `rental.renew {rental_id, days, pay_with?}`
//! (`tiles/docs/api.md` §3.2). `pay_with` is `coins` (the default) or `pass`: one of the member's tile or
//! renewal passes of exactly `days` (`tiles/docs/coins-and-rentals.md` §8), so paying with a pass needs no
//! permission of its own. Both move coins or passes, so both need an `Idempotency-Key`. Results carry the
//! queued chunk versions (`published`) and invalidation keys for the tile, its chunk, the listing, the
//! wallet and "My tiles".

use bui::{Action, ActionResult, FormValue, Key, Params, Tone};
use futures::future::BoxFuture;
use tiles_core::{
    grid::chunk_of,
    passes::{PassKind, day_count},
    rentals::RentalError,
};
use time::OffsetDateTime;

use crate::{
    error::ApiError,
    passes::{self, PassBalance},
    rentals::{self, PayWith, RenewRequest, RentError, RentRequest, Rented},
    repo::listings,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, reused_key, text, uuid, with_queued},
        screens::{
            first_tile::{confirm_route, up_route},
            my_tiles::my_tiles_key,
            rent::{
                DAYS, LISTING_ID, PAY_WITH, PAY_WITH_PASS, RENTAL_ID, X, Y, ad_picker_route,
                is_first_tile, new_ad_route, renew_form, renew_pass_form, rent_form,
                rent_pass_form,
            },
            short_date,
        },
    },
};

pub(super) fn int(values: &Params, name: &str) -> Option<i64> {
    match values.get(name) {
        Some(FormValue::Integer(n)) => Some(*n),
        Some(FormValue::Text(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

/// `pay_with`: `coins` when absent or empty, `pass`; `None` for anything else.
fn pay_with(values: &Params) -> Option<PayWith> {
    match text(values, PAY_WITH).trim() {
        "" | "coins" => Some(PayWith::Coins),
        PAY_WITH_PASS => Some(PayWith::Pass),
        _ => None,
    }
}

fn no_pass(kind: PassKind, days: u32) -> ActionResult {
    invalid(
        DAYS,
        format!(
            "You have no {} of {} left.",
            kind.name().to_lowercase(),
            day_count(days)
        ),
    )
}

/// The member's passes of `kind`, checked to include one of `days` (else an `invalid` result).
async fn held_passes(
    ctx: &UiCtx,
    user: uuid::Uuid,
    kind: PassKind,
    days: u32,
) -> Result<Result<Vec<PassBalance>, ActionResult>, ApiError> {
    let held = passes::of_kind(&passes::balances(&ctx.state.db, user).await?, kind);
    Ok(if held.iter().any(|b| b.days == days) {
        Ok(held)
    } else {
        Err(no_pass(kind, days))
    })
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
        RentError::NoPass { kind, days } => no_pass(kind, days),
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
        RentError::WalletUnavailable(e) => {
            tracing::warn!(error = %e, "wallet unavailable for a rental");
            ActionResult::error(
                "wallet_unavailable",
                "Your wallet can't be reached right now. Nothing was charged; please try again in a \
                 moment.",
            )
        }
        RentError::Database(e) => return Err(e.into()),
        RentError::Internal(e) => return Err(ApiError::Internal(e)),
    })
}

/// Whether a pass was already used under the action's key (`rent:` / `renew:{user}:{key}`).
async fn pass_used(ctx: &UiCtx, key: &str) -> Result<bool, ApiError> {
    Ok(crate::repo::passes::use_by_key(&ctx.state.db, key)
        .await?
        .is_some())
}

fn rented(r: &Rented, toast: Option<String>) -> ActionResult {
    let mut keys = tile_keys(r.rental.x, r.rental.y);
    if let Some(l) = r.rental.listing_id {
        keys.push(Key::listing(l));
    }
    let mut done = ActionResult::ok().invalidate(keys);
    if let Some(toast) = toast {
        done = done.toast(toast, Tone::Positive);
    }
    with_queued(done, &r.queued)
}

/// `rental.create {x, y, days, listing_id?, pay_with?}`.
pub fn create<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        let config = ctx.config();
        let Some(pay_with) = pay_with(&values) else {
            return Ok(invalid(PAY_WITH, "Choose coins or a pass."));
        };
        if pay_with == PayWith::Coins
            && let Some(r) =
                rent_form(config, 0, 0, &[], None, &|_| None).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let (Some(x), Some(y)) = (int(&values, X), int(&values, Y)) else {
            return Err(ApiError::InvalidRequest("x and y are required".to_owned()));
        };
        let Some(days) = int(&values, DAYS).and_then(|d| u32::try_from(d).ok()) else {
            return Ok(invalid(DAYS, "Choose how long to buy the tile for."));
        };
        // A first tile has one length; its screens offer no other, and neither does the server.
        let first = pay_with == PayWith::Coins
            && is_first_tile(
                &ctx.state.db,
                config,
                user.user_id,
                &passes::balances(&ctx.state.db, user.user_id).await?,
            )
            .await?;
        if first && days != config.pricing.first_tile_days {
            return Ok(invalid(
                DAYS,
                format!(
                    "Your first tile is for {}.",
                    day_count(config.pricing.first_tile_days)
                ),
            ));
        }
        // A retry of a request that already used its pass skips the "pass left" check: the rental
        // answers the replay.
        if pay_with == PayWith::Pass
            && !pass_used(ctx, &format!("rent:{}:{key}", user.user_id)).await?
        {
            let held = match held_passes(ctx, user.user_id, PassKind::Tile, days).await? {
                Ok(h) => h,
                Err(r) => return Ok(r),
            };
            if let Some(r) = rent_pass_form(0, 0, &held, &[], None, &|_| None)
                .invalid_result(&values, FIX_FIELDS)
            {
                return Ok(r);
            }
        }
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
            pay_with,
        };
        match rentals::create_in(
            &ctx.state.db,
            config,
            &ctx.state.wallet,
            user.user_id,
            req,
            key,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(r) => {
                let how = match r.paid_with {
                    PayWith::Coins => "",
                    PayWith::Pass => " with a tile pass",
                };
                let (x, y, end) = (r.rental.x, r.rental.y, short_date(r.rental.end));
                let (toast, then) = match r.rental.listing_id {
                    // An ad next, in place of the buy screen: one of theirs, or a new one when they
                    // have none to pick.
                    None => {
                        let any = !listings::archived_of(
                            &ctx.state.db,
                            user.user_id,
                            OffsetDateTime::now_utc(),
                            1,
                        )
                        .await?
                        .is_empty();
                        let route = if any {
                            ad_picker_route(r.rental.id)
                        } else {
                            new_ad_route(r.rental.id)
                        };
                        (
                            format!("Tile {x}, {y} is yours{how}. It resets on {end}."),
                            Action::navigate_as(route, bui::Presentation::Replace),
                        )
                    }
                    // Done: on the wall, with the lights on it.
                    Some(_) => {
                        let up = Action::navigate_as(up_route(x, y), bui::Presentation::Replace);
                        return Ok(rented(&r, None).then(up));
                    }
                };
                Ok(rented(&r, Some(toast)).then(then))
            }
            // The length is fixed: "choose fewer days" would be no help.
            Err(RentError::InsufficientFunds { price, balance }) if first => {
                Ok(ActionResult::error(
                    "insufficient_funds",
                    format!(
                        "Your first tile costs {price} coins; you have {balance}. Coins are added in \
                         your wallet.",
                    ),
                ))
            }
            // They came with a picture: offer it the nearest free tile instead.
            Err(RentError::TileTaken { until, reserved }) if listing.is_some() => {
                match nearest_free(ctx, x, y).await?.zip(listing) {
                    Some((((x, y), (nx, ny)), ad)) => {
                        let route = format!("{}?from_x={x}&from_y={y}", confirm_route(nx, ny, ad));
                        let moved = ActionResult::ok()
                            .invalidate(tile_keys(x, y))
                            .then(Action::navigate_as(route, bui::Presentation::Replace));
                        Ok(if first {
                            moved
                        } else {
                            moved.toast(
                                "That tile has just gone. Here is the nearest free one; nothing was \
                                 charged.",
                                Tone::Neutral,
                            )
                        })
                    }
                    None => refused(RentError::TileTaken { until, reserved }),
                }
            }
            Err(e) => refused(e),
        }
    })
}

/// The tile `(x, y)` and the free one nearest to it (itself when it is free), within `limits.rentals.move_steps`.
pub(super) async fn nearest_free(
    ctx: &UiCtx,
    x: i64,
    y: i64,
) -> Result<Option<((i32, i32), (i32, i32))>, ApiError> {
    let db = &ctx.state.db;
    let world = crate::repo::world::get(db)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .ok_or(ApiError::NotFound)?;
    let (x, y) = world.bounds.canonical(x, y);
    let near = world
        .bounds
        .around(x, y, ctx.config().limits.rentals.move_steps);
    let free = crate::repo::rentals::first_free(db, &near, OffsetDateTime::now_utc()).await?;
    Ok(free.map(|to| ((x, y), to)))
}

/// `rental.renew {rental_id, days, pay_with?}`.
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
        let Some(pay_with) = pay_with(&values) else {
            return Ok(invalid(PAY_WITH, "Choose coins or a pass."));
        };
        if pay_with == PayWith::Coins
            && let Some(r) = renew_form(config, rental, &config.pricing.durations_days, &|_| None)
                .invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let Some(days) = int(&values, DAYS).and_then(|d| u32::try_from(d).ok()) else {
            return Ok(invalid(DAYS, "Choose how long to extend for."));
        };
        if pay_with == PayWith::Pass
            && !pass_used(ctx, &format!("renew:{}:{key}", user.user_id)).await?
        {
            let held = match held_passes(ctx, user.user_id, PassKind::Renewal, days).await? {
                Ok(h) => h,
                Err(r) => return Ok(r),
            };
            if let Some(r) =
                renew_pass_form(rental, &held, &|_| None).invalid_result(&values, FIX_FIELDS)
            {
                return Ok(r);
            }
        }
        let req = RenewRequest {
            rental,
            days,
            pay_with,
        };
        match rentals::renew_in(
            &ctx.state.db,
            config,
            &ctx.state.wallet,
            user.user_id,
            req,
            key,
            OffsetDateTime::now_utc(),
        )
        .await
        {
            Ok(r) => {
                let how = match r.paid_with {
                    PayWith::Coins => "Extended",
                    PayWith::Pass => "Extended with a renewal pass",
                };
                let toast = format!(
                    "{how}: tile {}, {} resets on {}.",
                    r.rental.x,
                    r.rental.y,
                    short_date(r.rental.end)
                );
                Ok(rented(&r, Some(toast)))
            }
            Err(e) => refused(e),
        }
    })
}
