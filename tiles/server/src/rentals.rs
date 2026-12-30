//! Renting tiles (`tiles/docs/coins-and-rentals.md` §5–6): [`create`], [`renew`] and the [`sweep`] that
//! moves ended rentals through their grace window. Shared by the UI actions, the `rentals.sweep` bus
//! handler (`jobs`), `baldosa tiles admin sweep` and the seed.
//!
//! Coins are paid from the platform wallet (ADR-0026): the hold is placed before the transaction
//! (under a fresh store key), the transaction records it with the rental (`rentals.hold_id`, a
//! `wallet_holds` row) and queues its capture on the bus ([`crate::wallet`]), and a hold whose
//! transaction failed, or that was not needed (a replay), is released, so a refused rental (tile taken,
//! caps) never charges anything. A rental or extension may instead be paid with a pass from the store
//! (`tiles/docs/coins-and-rentals.md` §8): the pass use is written in the same transaction, under the same
//! idempotency key namespace as the coin payment. The database has the last word on overlap
//! (`rentals_no_overlap`): of two members racing for one tile, one insert waits for the other and
//! fails, and its transaction rolls back (its hold is released). Prices and every rental rule stay
//! here.

use anyhow::Context as _;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use tiles_core::{
    passes::PassKind,
    rentals::{self as rules, Pricing, RentalCaps, RentalError},
};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    events, mail,
    outbox::{self, Queued},
    publisher::Queue,
    repo::{
        listings, members, passes,
        rentals::{self as repo, NewRental, Rental},
        wallet::{self as holds, NewHold},
        world,
    },
    store::client::{Hold, StoreClient, WalletError},
    wallet,
};

/// SQLSTATE of an exclusion constraint violation (`rentals_no_overlap`).
const EXCLUSION_VIOLATION: &str = "23P01";
/// SQLSTATE of a unique violation (`rentals_one_live_per_listing`).
const UNIQUE_VIOLATION: &str = "23505";

#[derive(Debug, thiserror::Error)]
pub enum RentError {
    #[error(transparent)]
    Rule(#[from] RentalError),
    #[error("the tile is taken")]
    TileTaken {
        /// Until when it is taken (end of the paid period, or of the grace window when `reserved`).
        until: Option<OffsetDateTime>,
        /// In its previous renter's grace window.
        reserved: bool,
    },
    #[error("you already rent this tile")]
    AlreadyYours { rental: Uuid },
    #[error("insufficient funds: {price} needed, {balance} available")]
    InsufficientFunds { price: i64, balance: i64 },
    #[error("no {} of {days} days left", kind.name())]
    NoPass { kind: PassKind, days: u32 },
    #[error("no such listing")]
    NoSuchListing,
    #[error("the listing is already shown on tile {x}, {y}")]
    ListingInUse { x: i32, y: i32 },
    #[error("no such rental")]
    NoSuchRental,
    #[error("the world does not exist yet")]
    NoWorld,
    #[error("the idempotency key was already used for a different request")]
    IdempotencyConflict,
    /// The platform wallet could not be reached (nothing was charged or written).
    #[error("the wallet is unavailable: {0}")]
    WalletUnavailable(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

fn sqlstate(e: &sqlx::Error) -> Option<String> {
    e.as_database_error()
        .and_then(|d| d.code())
        .map(|c| c.into_owned())
}

/// `[pricing]` as the rules see it.
pub fn pricing(config: &Config) -> Pricing {
    Pricing {
        coins_per_day: config.pricing.coins_per_day,
        grace_days: config.pricing.grace_days,
    }
}

/// `[limits.rentals]` as the rules see it.
pub fn caps(config: &Config) -> RentalCaps {
    let r = &config.limits.rentals;
    RentalCaps {
        active_per_user: r.active_per_user,
        max_days: r.max_days,
        max_paid_ahead_days: r.max_paid_ahead_days,
    }
}

/// Whole seconds (periods are stored to the second).
pub fn truncate(t: OffsetDateTime) -> OffsetDateTime {
    t.replace_nanosecond(0).unwrap_or(t)
}

fn at(secs: i64) -> Result<OffsetDateTime, RentError> {
    OffsetDateTime::from_unix_timestamp(secs).map_err(|_| RentError::Rule(RentalError::Overflow))
}

/// How a rental or an extension is paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PayWith {
    /// Coins from the member's wallet, at `[pricing]`.
    #[default]
    Coins,
    /// One pass of exactly the requested days (a tile pass to buy, a renewal pass to extend).
    Pass,
}

/// What a rent or renewal did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rented {
    pub rental: Rental,
    /// How this request was paid.
    pub paid_with: PayWith,
    /// Coins charged by this request.
    pub price: i64,
    /// The member's balance afterwards.
    pub balance: i64,
    /// Bucket updates queued (empty for a replay).
    pub queued: Queued,
    /// `true` when this was a retry of an applied request (nothing was written).
    pub replayed: bool,
}

/// A request to rent a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RentRequest {
    /// Any coordinates; they are canonicalised into the world.
    pub x: i64,
    pub y: i64,
    pub days: u32,
    /// An archived listing of the renter's to show at once (else set up afterwards).
    pub listing: Option<Uuid>,
    pub pay_with: PayWith,
}

/// A request to extend a rental.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenewRequest {
    pub rental: Uuid,
    pub days: u32,
    pub pay_with: PayWith,
}

/// The price of `days` paid `with`: coins at `[pricing]`, or 0 for a pass.
fn price_of(
    pricing: &Pricing,
    caps: &RentalCaps,
    days: u32,
    with: PayWith,
) -> Result<i64, RentError> {
    Ok(match with {
        PayWith::Coins => pricing.quote(days, caps)?,
        PayWith::Pass => {
            rules::check_days(days, caps)?;
            0
        }
    })
}

/// Locks the member's user row, so their rentals serialise (the active cap holds under concurrency),
/// and answers the "balance" the hold left plus the price (so `balance - price` is the balance after
/// the hold), or 0 for a pass payment.
async fn lock_payer(
    conn: &mut PgConnection,
    user: Uuid,
    hold: Option<&Hold>,
    price: i64,
) -> Result<i64, RentError> {
    members::lock(&mut *conn, user)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no user {user}"))?;
    Ok(hold.map_or(0, |h| h.balance_after.saturating_add(price)))
}

/// The member's balance for a replayed answer (0 when the wallet cannot say right now: the answer
/// does not depend on it).
async fn balance_or_zero(client: &StoreClient, user: Uuid) -> i64 {
    match client.balance(user).await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(%user, error = %e, "balance unavailable for a replayed rental answer");
            0
        }
    }
}

/// Places the hold for a coin payment. The store key is fresh per attempt
/// (`{purpose}:{user}:{uuid}`), so a hold released after a failed attempt is never handed back to a
/// later one; Baldosa's own replays go by the action key in `wallet_holds`.
async fn place_hold(
    client: &StoreClient,
    purpose: &str,
    user: Uuid,
    price: i64,
    memo: &str,
) -> Result<Hold, RentError> {
    let key = format!("{purpose}:{user}:{}", Uuid::now_v7());
    client
        .place_hold(user, price, &key, memo)
        .await
        .map_err(|e| match e {
            WalletError::InsufficientFunds { balance } => {
                RentError::InsufficientFunds { price, balance }
            }
            e if e.is_transient() => RentError::WalletUnavailable(e.to_string()),
            e => RentError::Internal(anyhow::anyhow!("the store refused a hold: {e}")),
        })
}

/// Releases `hold` when the request did not keep it (an error, or a replay of an earlier request).
///
/// - kept (a first request): captured at once ([`wallet::capture_now`]; the queued message is the
///   fallback);
/// - not needed (a replay of an earlier request): released;
/// - an error: the transaction may still have committed (an error while committing), so the hold
///   is released only when its `wallet_holds` row is certainly absent; when it is there the hold is
///   captured like a kept one (and the caller answers the replay), and when the database cannot say,
///   the hold is left to the store's expiry rather than risk a free tile.
pub async fn finish_hold(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    hold: &Hold,
    result: &Result<Rented, RentError>,
) {
    match result {
        Ok(r) if !r.replayed => wallet::capture_now(db, client, hold.hold_id).await,
        Ok(_) => wallet::release_now_or_later(db, config, client, hold.hold_id).await,
        Err(_) => match holds::hold(db, hold.hold_id).await {
            Ok(Some(_)) => wallet::capture_now(db, client, hold.hold_id).await,
            Ok(None) => wallet::release_now_or_later(db, config, client, hold.hold_id).await,
            Err(e) => tracing::warn!(
                hold = %hold.hold_id,
                error = %e,
                "cannot tell whether the rental committed; leaving the hold to the store's expiry"
            ),
        },
    }
}

/// Records the hold of a coin payment and queues its capture, in the rental's transaction.
#[allow(clippy::too_many_arguments)]
async fn record_hold(
    conn: &mut PgConnection,
    config: &Config,
    hold: &Hold,
    key: &str,
    user: Uuid,
    rental: Uuid,
    purpose: &str,
    price: i64,
    days: u32,
) -> Result<(), RentError> {
    holds::insert_hold(
        &mut *conn,
        &NewHold {
            hold_id: hold.hold_id,
            idempotency_key: key,
            user_id: user,
            rental_id: rental,
            purpose,
            amount: price,
            days: i32::try_from(days).map_err(|_| RentalError::Overflow)?,
        },
    )
    .await?;
    wallet::queue_capture(conn, config, hold.hold_id)
        .await
        .map_err(|e| anyhow::anyhow!("queueing the capture of {}: {e}", hold.hold_id))?;
    Ok(())
}

/// Puts `listing` (owned by `user`) on a new rental: it must exist, and not be shown by another live
/// rental whose paid period still runs. A listing still attached to a rental in its grace window is
/// moved (detached from the old rental). Returns the tile it was detached from.
async fn take_listing(
    conn: &mut PgConnection,
    user: Uuid,
    listing: Uuid,
    now: OffsetDateTime,
) -> Result<Option<(i32, i32)>, RentError> {
    match listings::lock(&mut *conn, listing).await? {
        Some(l) if l.owner_id == user => {}
        _ => return Err(RentError::NoSuchListing),
    }
    let Some(old) = repo::lock_live_of_listing(&mut *conn, listing).await? else {
        return Ok(None);
    };
    if old.end > now {
        return Err(RentError::ListingInUse { x: old.x, y: old.y });
    }
    repo::set_listing(conn, old.id, None).await?;
    Ok(Some((old.x, old.y)))
}

/// Rents an empty tile for `req.days` days (`rental.create`): one transaction that checks the tile
/// and the caps, debits the price to revenue (or uses one of the member's tile passes of exactly
/// `req.days`) and inserts the rental (and shows `req.listing` at once if given). `key` is the client's
/// idempotency key (namespaced as `rent:{user}:{key}`, for the coin payment and the pass use alike).
///
/// Builds a store client from `config`; servers pass theirs to [`create_in`].
pub async fn create(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    req: RentRequest,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    create_in(db, config, &StoreClient::new(config), user, req, key, now).await
}

/// [`create`] with the given store client. A coin payment places a hold first (after a replay check
/// and an unlocked look at the tile and the caps, so obvious refusals hold nothing).
pub async fn create_in(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    user: Uuid,
    req: RentRequest,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    if req.pay_with == PayWith::Pass {
        return create_tx(db, config, client, user, req, key, now, None).await;
    }
    let t = truncate(now);
    let caps = caps(config);
    let price = price_of(&pricing(config), &caps, req.days, req.pay_with)?;
    let w = world::get(db)
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .ok_or(RentError::NoWorld)?;
    let (x, y) = w.bounds.canonical(req.x, req.y);
    let ns = format!("rent:{user}:{key}");
    if let Some(done) = replay_rent_hold(db, client, user, (x, y), req.days, &ns).await? {
        return Ok(done);
    }
    // The key already paid with a pass: never a coin payment under it.
    if passes::use_by_key(db, &ns).await?.is_some() {
        return Err(RentError::IdempotencyConflict);
    }
    if let Some(b) = repo::blocking(db, x, y, t).await? {
        if b.renter_id == user {
            // A concurrent request under the same key may have committed since the check above: its
            // rental is this request's answer, not a refusal.
            if let Some(done) = replay_rent_hold(db, client, user, (x, y), req.days, &ns).await? {
                return Ok(done);
            }
            return Err(RentError::AlreadyYours { rental: b.id });
        }
        let reserved = b.end <= t;
        return Err(RentError::TileTaken {
            until: Some(if reserved { b.blocked_until } else { b.end }),
            reserved,
        });
    }
    let active = repo::active_count(db, user, t).await?;
    rules::check_active_cap(u32::try_from(active).unwrap_or(u32::MAX), &caps)?;
    let memo = memo(db, req.listing, (x, y), &days_words(req.days)).await?;
    let hold = place_hold(client, "rent", user, price, &memo).await?;
    let result = create_tx(db, config, client, user, req, key, now, Some(&hold)).await;
    finish_hold(db, config, client, &hold, &result).await;
    match result {
        // A concurrent request under the same key may have won.
        Err(e) => match replay_rent_hold(db, client, user, (x, y), req.days, &ns).await? {
            Some(done) => Ok(done),
            None => Err(e),
        },
        ok => ok,
    }
}

/// The answer to a retried `rental.create` whose coins were held in the wallet; `None` when the key
/// holds nothing, a conflict when it paid for something else.
async fn replay_rent_hold(
    db: &PgPool,
    client: &StoreClient,
    user: Uuid,
    tile: (i32, i32),
    days: u32,
    ns: &str,
) -> Result<Option<Rented>, RentError> {
    let Some(h) = holds::hold_by_key(db, ns).await? else {
        return Ok(None);
    };
    let r = repo::get(db, h.rental_id).await?;
    let same = h.purpose == "rent" && h.user_id == user && u32::try_from(h.days).ok() == Some(days);
    let Some(r) = r.filter(|r| same && (r.x, r.y) == tile) else {
        return Err(RentError::IdempotencyConflict);
    };
    Ok(Some(Rented {
        rental: r,
        paid_with: PayWith::Coins,
        price: 0,
        balance: balance_or_zero(client, user).await,
        queued: Queued::default(),
        replayed: true,
    }))
}

/// The transaction of [`create_in`]; `hold` is the coin payment's hold (`None` for a pass).
#[allow(clippy::too_many_arguments)]
async fn create_tx(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    user: Uuid,
    req: RentRequest,
    key: &str,
    now: OffsetDateTime,
    hold: Option<&Hold>,
) -> Result<Rented, RentError> {
    let now = truncate(now);
    let pricing = pricing(config);
    let caps = caps(config);
    let price = price_of(&pricing, &caps, req.days, req.pay_with)?;
    let w = world::get(db)
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .ok_or(RentError::NoWorld)?;
    let (x, y) = w.bounds.canonical(req.x, req.y);

    let mut tx = db.begin().await?;
    let balance = lock_payer(&mut tx, user, hold, price).await?;
    let ns = format!("rent:{user}:{key}");
    // The key already paid with a wallet hold (another request, or a concurrent one that committed
    // first): never a second payment under it. The caller answers the replay when it is the same
    // request.
    if holds::hold_by_key(&mut *tx, &ns).await?.is_some() {
        return Err(RentError::IdempotencyConflict);
    }
    match (req.pay_with, passes::use_by_key(&mut *tx, &ns).await?) {
        (PayWith::Pass, Some(u)) => {
            // A retry of a rental paid with a tile pass: the same pass use, for the same tile.
            let r = repo::get(&mut *tx, u.rental_id).await?;
            let same = u.user_id == user
                && u.kind == PassKind::Tile.as_str()
                && u32::try_from(u.days).ok() == Some(req.days);
            let Some(r) = r.filter(|r| same && (r.x, r.y) == (x, y)) else {
                return Err(RentError::IdempotencyConflict);
            };
            drop(tx);
            return Ok(Rented {
                paid_with: PayWith::Pass,
                price: 0,
                balance: balance_or_zero(client, user).await,
                rental: r,
                queued: Queued::default(),
                replayed: true,
            });
        }
        (_, None) => {}
        // The key paid for something else (a pass, now coins).
        (PayWith::Coins, Some(_)) => return Err(RentError::IdempotencyConflict),
    }
    if let Some(b) = repo::blocking(&mut *tx, x, y, now).await? {
        if b.renter_id == user {
            return Err(RentError::AlreadyYours { rental: b.id });
        }
        let reserved = b.end <= now;
        return Err(RentError::TileTaken {
            until: Some(if reserved { b.blocked_until } else { b.end }),
            reserved,
        });
    }
    let active = repo::active_count(&mut *tx, user, now).await?;
    rules::check_active_cap(u32::try_from(active).unwrap_or(u32::MAX), &caps)?;
    let pass = match (req.pay_with, hold) {
        (PayWith::Coins, None) => {
            return Err(anyhow::anyhow!("a coin payment without a wallet hold").into());
        }
        (PayWith::Coins, Some(_)) => None,
        (PayWith::Pass, _) => Some(take_pass(&mut tx, user, PassKind::Tile, req.days).await?),
    };
    let moved_from = match req.listing {
        Some(l) => take_listing(&mut tx, user, l, now).await?,
        None => None,
    };

    let (start, end) = rules::new_period(now.unix_timestamp(), req.days)?;
    let blocked_until = end
        .checked_add(pricing.grace_secs())
        .ok_or(RentalError::Overflow)?;
    let rental = NewRental {
        id: Uuid::now_v7(),
        x,
        y,
        renter_id: user,
        listing_id: req.listing,
        start: at(start)?,
        end: at(end)?,
        blocked_until: at(blocked_until)?,
        price,
        hold_id: hold.filter(|_| pass.is_none()).map(|h| h.hold_id),
    };
    let first = !repo::had_any(&mut *tx, user).await?;
    match repo::insert(&mut *tx, &rental).await {
        Ok(()) => {}
        Err(e) if sqlstate(&e).as_deref() == Some(EXCLUSION_VIOLATION) => {
            // Someone else's rental of this tile committed first; ours (payment too) rolls back.
            return Err(RentError::TileTaken {
                until: None,
                reserved: false,
            });
        }
        Err(e) if sqlstate(&e).as_deref() == Some(UNIQUE_VIOLATION) => {
            return Err(RentError::ListingInUse { x, y });
        }
        Err(e) => return Err(e.into()),
    }
    if let Some(grant) = pass {
        use_pass(
            &mut tx,
            grant,
            user,
            PassKind::Tile,
            req.days,
            rental.id,
            &ns,
        )
        .await?;
    } else if let Some(h) = hold {
        record_hold(
            &mut tx, config, h, &ns, user, rental.id, "rent", price, req.days,
        )
        .await?;
    }
    if first && let Some(l) = req.listing {
        let shown = listings::get(&mut *tx, l).await?;
        let tile = mail::Tile {
            x,
            y,
            name: shown.as_ref().map(|l| l.title.as_str()),
            picture: listings::picture(&mut *tx, l).await?,
        };
        let message = mail::first_up(config, user, rental.id, tile, rental.end);
        events::send(&mut tx, &config.limits.bus, message).await?;
    }
    let mut tiles = vec![(x, y)];
    tiles.extend(moved_from);
    // Also without an ad: the wall shows that the tile is taken.
    let listings: Vec<Uuid> = req.listing.into_iter().collect();
    let queued =
        outbox::rental_changed(&Queue::new(&config.limits.bus), &mut tx, &listings, &tiles).await?;
    let row = repo::get(&mut *tx, rental.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("rental {} vanished", rental.id))?;
    events::publish(
        &mut tx,
        &config.limits.bus,
        events::RENTAL_STARTED,
        user.to_string(),
        json!({
            "rental_id": rental.id, "renter_id": user, "x": x, "y": y, "listing_id": req.listing,
            "started": events::moment(rental.start), "until": events::moment(rental.end),
            "paid_with": paid_with_name(req.pay_with),
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Rented {
        rental: row,
        paid_with: req.pay_with,
        price,
        balance: balance - price,
        queued,
        replayed: false,
    })
}

/// Locks the member's oldest lot of `kind` passes of exactly `days` with one left.
async fn take_pass(
    conn: &mut PgConnection,
    user: Uuid,
    kind: PassKind,
    days: u32,
) -> Result<Uuid, RentError> {
    let d = i32::try_from(days).map_err(|_| RentError::NoPass { kind, days })?;
    passes::lock_oldest_available(conn, user, kind.as_str(), d)
        .await?
        .ok_or(RentError::NoPass { kind, days })
}

/// Records the pass of `grant` as used for `rental` (the database counts it against the lot).
async fn use_pass(
    conn: &mut PgConnection,
    grant: Uuid,
    user: Uuid,
    kind: PassKind,
    days: u32,
    rental: Uuid,
    key: &str,
) -> Result<(), RentError> {
    let d = i32::try_from(days).map_err(|_| RentError::NoPass { kind, days })?;
    passes::insert_use(conn, grant, user, kind.as_str(), d, rental, key).await?;
    Ok(())
}

/// Extends the member's rental by `days` (`rental.renew`): from its end while it is paid, from now in
/// its grace window; at most `limits.rentals.max_paid_ahead_days` ahead. Renewing in the grace window
/// puts the tile back on the wall, so it counts against `limits.rentals.active_per_user` like a new
/// rental.
///
/// Locks in the global order (user, listing, rental — like `listing.save` and the sweeper), and is
/// retried up to `database.deadlock_retries` times when chosen as a deadlock victim or when the
/// rental's listing changed between the look-up and the lock.
pub async fn renew(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    rental: Uuid,
    days: u32,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    let req = RenewRequest {
        rental,
        days,
        pay_with: PayWith::Coins,
    };
    renew_with(db, config, user, req, key, now).await
}

/// [`renew`], paid with coins or with one of the member's renewal passes of exactly `req.days`.
pub async fn renew_with(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    req: RenewRequest,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    renew_in(db, config, &StoreClient::new(config), user, req, key, now).await
}

/// [`renew_with`] with the given store client. A coin payment places a hold first (after a replay
/// check and an unlocked look at the rental and the caps).
pub async fn renew_in(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    user: Uuid,
    req: RenewRequest,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    if req.pay_with == PayWith::Pass {
        return renew_loop(db, config, client, user, req, key, now, None).await;
    }
    let ns = format!("renew:{user}:{key}");
    if let Some(done) = replay_renew_hold(db, client, user, req, &ns).await? {
        return Ok(done);
    }
    if passes::use_by_key(db, &ns).await?.is_some() {
        return Err(RentError::IdempotencyConflict);
    }
    let (price, memo) = precheck_renewal(db, config, user, req, truncate(now)).await?;
    let hold = place_hold(client, "renew", user, price, &memo).await?;
    let result = renew_loop(db, config, client, user, req, key, now, Some(&hold)).await;
    finish_hold(db, config, client, &hold, &result).await;
    match result {
        Err(e) => match replay_renew_hold(db, client, user, req, &ns).await? {
            Some(done) => Ok(done),
            None => Err(e),
        },
        ok => ok,
    }
}

/// The answer to a retried `rental.renew` whose coins were held in the wallet.
async fn replay_renew_hold(
    db: &PgPool,
    client: &StoreClient,
    user: Uuid,
    req: RenewRequest,
    ns: &str,
) -> Result<Option<Rented>, RentError> {
    let Some(h) = holds::hold_by_key(db, ns).await? else {
        return Ok(None);
    };
    let same = h.purpose == "renew"
        && h.user_id == user
        && h.rental_id == req.rental
        && u32::try_from(h.days).ok() == Some(req.days);
    let Some(r) = repo::get(db, h.rental_id).await?.filter(|_| same) else {
        return Err(RentError::IdempotencyConflict);
    };
    Ok(Some(Rented {
        rental: r,
        paid_with: PayWith::Coins,
        price: 0,
        balance: balance_or_zero(client, user).await,
        queued: Queued::default(),
        replayed: true,
    }))
}

fn days_words(days: u32) -> String {
    match days {
        1 => "1 day".to_owned(),
        n => format!("{n} days"),
    }
}

/// What the member's coins history says: "Glaze workshop, 30 days", or the tile when nothing hangs there.
async fn memo(
    db: &PgPool,
    listing: Option<Uuid>,
    (x, y): (i32, i32),
    what: &str,
) -> Result<String, sqlx::Error> {
    let title = match listing {
        Some(id) => crate::repo::listings::get(db, id).await?.map(|l| l.title),
        None => None,
    };
    Ok(match title.filter(|t| !t.trim().is_empty()) {
        Some(title) => format!("{title}, {what}"),
        None => format!("Tile {x}, {y}, {what}"),
    })
}

/// The renewal's price and memo, after the checks that need no lock (the transaction repeats them
/// under its locks): the rental is the member's and renewable, and the new end respects the caps.
async fn precheck_renewal(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    req: RenewRequest,
    now: OffsetDateTime,
) -> Result<(i64, String), RentError> {
    let caps = caps(config);
    let price = price_of(&pricing(config), &caps, req.days, req.pay_with)?;
    let r = match repo::get(db, req.rental).await? {
        Some(r) if r.renter_id == user => r,
        _ => return Err(RentError::NoSuchRental),
    };
    if !matches!(r.status.as_str(), "active" | "grace") {
        return Err(RentalError::NotRenewable.into());
    }
    if r.end <= now {
        let active = repo::active_count(db, user, now).await?;
        rules::check_active_cap(u32::try_from(active).unwrap_or(u32::MAX), &caps)?;
    }
    let grace = r.blocked_until.unix_timestamp() - r.end.unix_timestamp();
    rules::renew(
        r.end.unix_timestamp(),
        grace,
        now.unix_timestamp(),
        req.days,
        &caps,
    )?;
    Ok((
        price,
        memo(
            db,
            r.listing_id,
            (r.x, r.y),
            &format!("{} more", days_words(req.days)),
        )
        .await?,
    ))
}

/// The deadlock-retrying loop of [`renew_in`]; `hold` is the coin payment's hold (`None` for a pass).
#[allow(clippy::too_many_arguments)]
async fn renew_loop(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    user: Uuid,
    req: RenewRequest,
    key: &str,
    now: OffsetDateTime,
    hold: Option<&Hold>,
) -> Result<Rented, RentError> {
    let rental = req.rental;
    let mut retries = config.database.deadlock_retries;
    loop {
        match renew_once(db, config, client, user, req, key, now, hold).await {
            Ok(Some(done)) => return Ok(done),
            Err(RentError::Database(e)) if crate::db::is_deadlock(&e) && retries > 0 => {
                tracing::info!(%rental, "rental.renew was a deadlock victim; retrying");
            }
            Ok(None) if retries > 0 => {}
            Ok(None) => {
                return Err(anyhow::anyhow!("rental {rental} kept changing while renewed").into());
            }
            Err(e) => return Err(e),
        }
        retries -= 1;
    }
}

/// One attempt of [`renew`]; `Ok(None)` when the rental's listing changed before it was locked.
#[allow(clippy::too_many_arguments)]
async fn renew_once(
    db: &PgPool,
    config: &Config,
    client: &StoreClient,
    user: Uuid,
    req: RenewRequest,
    key: &str,
    now: OffsetDateTime,
    hold: Option<&Hold>,
) -> Result<Option<Rented>, RentError> {
    let RenewRequest {
        rental,
        days,
        pay_with,
    } = req;
    let now = truncate(now);
    let pricing = pricing(config);
    let caps = caps(config);
    let price = price_of(&pricing, &caps, days, pay_with)?;

    let mut tx = db.begin().await?;
    let balance = lock_payer(&mut tx, user, hold, price).await?;
    // Listing before rental: the rental's listing is republished below.
    let shown = match repo::get(&mut *tx, rental).await? {
        Some(r) if r.renter_id == user => r.listing_id,
        _ => return Err(RentError::NoSuchRental),
    };
    if let Some(listing) = shown {
        listings::lock(&mut tx, listing).await?;
    }
    let r = match repo::lock(&mut tx, rental).await? {
        Some(r) if r.renter_id == user => r,
        _ => return Err(RentError::NoSuchRental),
    };
    if r.listing_id != shown {
        return Ok(None);
    }
    let ns = format!("renew:{user}:{key}");
    // The key already paid with a wallet hold (another request, or a concurrent one that committed
    // first): never a second payment under it. The caller answers the replay when it is the same
    // request.
    if holds::hold_by_key(&mut *tx, &ns).await?.is_some() {
        return Err(RentError::IdempotencyConflict);
    }
    match (pay_with, passes::use_by_key(&mut *tx, &ns).await?) {
        (PayWith::Pass, Some(u))
            if u.rental_id == r.id
                && u.kind == PassKind::Renewal.as_str()
                && u32::try_from(u.days).ok() == Some(days) => {}
        (_, None) => {
            return renew_now(config, user, req, r, &ns, price, balance, now, hold, tx).await;
        }
        _ => return Err(RentError::IdempotencyConflict),
    }
    drop(tx);
    Ok(Some(Rented {
        rental: r,
        paid_with: pay_with,
        price: 0,
        balance: balance_or_zero(client, user).await,
        queued: Queued::default(),
        replayed: true,
    }))
}

/// The rest of [`renew_once`] for a first (not replayed) request, with the user, listing and rental
/// locked in `tx`.
#[allow(clippy::too_many_arguments)]
async fn renew_now(
    config: &Config,
    user: Uuid,
    req: RenewRequest,
    r: Rental,
    key: &str,
    price: i64,
    balance: i64,
    now: OffsetDateTime,
    hold: Option<&Hold>,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Option<Rented>, RentError> {
    let RenewRequest { days, pay_with, .. } = req;
    let pricing = pricing(config);
    let caps = caps(config);
    if !matches!(r.status.as_str(), "active" | "grace") {
        return Err(RentalError::NotRenewable.into());
    }
    if r.end <= now {
        // Out of its paid period: renewing puts the tile back on the wall, so it counts like a new
        // rental (the user lock serialises the member's rentals).
        let active = repo::active_count(&mut *tx, user, now).await?;
        rules::check_active_cap(u32::try_from(active).unwrap_or(u32::MAX), &caps)?;
    }
    let grace = r.blocked_until.unix_timestamp() - r.end.unix_timestamp();
    let new_end = rules::renew(
        r.end.unix_timestamp(),
        grace,
        now.unix_timestamp(),
        days,
        &caps,
    )?;
    let pass = match (pay_with, hold) {
        (PayWith::Coins, None) => {
            return Err(anyhow::anyhow!("a coin payment without a wallet hold").into());
        }
        (PayWith::Coins, Some(_)) => None,
        (PayWith::Pass, _) => Some(take_pass(&mut tx, user, PassKind::Renewal, days).await?),
    };
    let blocked_until = new_end
        .checked_add(pricing.grace_secs())
        .ok_or(RentalError::Overflow)?;
    match pass {
        Some(grant) => {
            use_pass(&mut tx, grant, user, PassKind::Renewal, days, r.id, key).await?;
        }
        None => {
            if let Some(h) = hold {
                record_hold(&mut tx, config, h, key, user, r.id, "renew", price, days).await?;
            }
        }
    }
    match repo::extend(&mut *tx, r.id, at(new_end)?, at(blocked_until)?, price).await {
        Ok(()) => {}
        Err(e) if sqlstate(&e).as_deref() == Some(EXCLUSION_VIOLATION) => {
            return Err(RentError::TileTaken {
                until: None,
                reserved: false,
            });
        }
        Err(e) => return Err(e.into()),
    }
    let listings: Vec<Uuid> = r.listing_id.into_iter().collect();
    let queued = outbox::rental_changed(
        &Queue::new(&config.limits.bus),
        &mut tx,
        &listings,
        &[(r.x, r.y)],
    )
    .await?;
    let row = repo::get(&mut *tx, r.id)
        .await?
        .ok_or(RentError::NoSuchRental)?;
    events::publish(
        &mut tx,
        &config.limits.bus,
        events::RENTAL_RENEWED,
        user.to_string(),
        json!({
            "rental_id": r.id, "renter_id": user, "x": r.x, "y": r.y, "listing_id": r.listing_id,
            "started": events::moment(r.start), "until": events::moment(at(new_end)?),
            "paid_with": paid_with_name(pay_with),
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Some(Rented {
        rental: row,
        paid_with: pay_with,
        price,
        balance: balance - price,
        queued,
        replayed: false,
    }))
}

/// What [`take_down`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenDown {
    pub rental: Rental,
    pub queued: Queued,
}

/// Takes the member's tile down before its time (`rental.take_down`, ADR-0065): the rental is `cancelled`,
/// which frees the tile at once, and its ad is theirs to put up again. No coins come back. Locks and
/// retries like [`renew`]. One that is over already is no such rental.
pub async fn take_down(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    rental: Uuid,
) -> Result<TakenDown, RentError> {
    let mut retries = config.database.deadlock_retries;
    loop {
        match take_down_once(db, config, user, rental).await {
            Ok(Some(done)) => return Ok(done),
            Err(RentError::Database(e)) if crate::db::is_deadlock(&e) && retries > 0 => {
                tracing::info!(%rental, "rental.take_down was a deadlock victim; retrying");
            }
            Ok(None) if retries > 0 => {}
            Ok(None) => {
                return Err(
                    anyhow::anyhow!("rental {rental} kept changing while taken down").into(),
                );
            }
            Err(e) => return Err(e),
        }
        retries -= 1;
    }
}

/// One attempt of [`take_down`]; `Ok(None)` when the rental's listing changed before it was locked.
async fn take_down_once(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    rental: Uuid,
) -> Result<Option<TakenDown>, RentError> {
    let mut tx = db.begin().await?;
    members::lock(&mut tx, user).await?;
    let shown = match repo::get(&mut *tx, rental).await? {
        Some(r) if r.renter_id == user => r.listing_id,
        _ => return Err(RentError::NoSuchRental),
    };
    if let Some(listing) = shown {
        listings::lock(&mut tx, listing).await?;
    }
    let r = match repo::lock(&mut tx, rental).await? {
        Some(r) if matches!(r.status.as_str(), "active" | "grace") => r,
        _ => return Err(RentError::NoSuchRental),
    };
    if r.listing_id != shown {
        return Ok(None);
    }
    repo::cancel(&mut *tx, r.id).await?;
    let swept = repo::Swept {
        id: r.id,
        renter_id: r.renter_id,
        x: r.x,
        y: r.y,
        listing_id: r.listing_id,
    };
    ended_event(&mut tx, &config.limits.bus, &swept, "cancelled").await?;
    let listings: Vec<Uuid> = r.listing_id.into_iter().collect();
    let queued = outbox::rental_changed(
        &Queue::new(&config.limits.bus),
        &mut tx,
        &listings,
        &[(r.x, r.y)],
    )
    .await?;
    tx.commit().await?;
    Ok(Some(TakenDown { rental: r, queued }))
}

/// Takes every tile of `user` down, in the caller's transaction (their account is gone); how many.
pub async fn take_down_all(
    q: &Queue,
    limits: &bus::Limits,
    conn: &mut sqlx::PgConnection,
    user: Uuid,
) -> Result<usize, sqlx::Error> {
    members::lock(conn, user).await?;
    let live = repo::lock_live_of(conn, user).await?;
    for r in &live {
        repo::cancel(&mut *conn, r.id).await?;
        ended_event(conn, limits, r, "cancelled").await?;
    }
    let listings: Vec<Uuid> = live.iter().filter_map(|r| r.listing_id).collect();
    let tiles: Vec<(i32, i32)> = live.iter().map(|r| (r.x, r.y)).collect();
    if !tiles.is_empty() {
        outbox::rental_changed(q, conn, &listings, &tiles).await?;
    }
    Ok(live.len())
}

fn paid_with_name(p: PayWith) -> &'static str {
    match p {
        PayWith::Coins => "coins",
        PayWith::Pass => "pass",
    }
}

/// One pass of the `rentals-remind` schedule at `now`, in the caller's transaction: marks the rentals
/// whose paid period ends within `limits.rentals.expiry_reminder_secs` as reminded of that end
/// ([`repo::remind`]) and returns one message per rental ([`mail::comes_down`]), for the caller to publish in
/// the same transaction. It says what the renter's coins can do, so a wallet that does not answer fails the
/// pass, and the next one tries again. A renewal moves the end, so the renter is reminded again before the
/// new one.
pub async fn remind(
    conn: &mut PgConnection,
    config: &Config,
    client: &StoreClient,
    now: OffsetDateTime,
) -> anyhow::Result<Vec<bus::Message>> {
    let limits = &config.limits.rentals;
    let due = repo::remind(
        conn,
        now,
        i64::try_from(limits.expiry_reminder_secs).unwrap_or(i64::MAX),
        i64::from(limits.reminders_per_pass),
    )
    .await?;
    let mut out = Vec::with_capacity(due.len());
    for r in due {
        let balance = client
            .balance(r.renter_id)
            .await
            .context("the renter's coins")?;
        let tile = mail::Tile {
            x: r.x,
            y: r.y,
            name: r.ad_title.as_deref(),
            picture: r.image_id,
        };
        out.push(mail::comes_down(
            config,
            r.renter_id,
            r.id,
            tile,
            r.ends_at,
            balance,
        ));
    }
    Ok(out)
}

/// What one sweep did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sweep {
    /// Rentals whose paid period ended (now in their grace window).
    pub ended: usize,
    /// Rentals whose grace window ended.
    pub expired: usize,
    pub queued: Queued,
}

/// One sweeper pass at `now`: `active` rentals whose period ended move to `grace` (their listing is
/// republished — it leaves the wall and is archived for re-use — and their chunk is bumped), then
/// `grace` rentals whose blocking period ended move to `expired` (their chunks are bumped too: the tiles
/// are free again). Visibility never depends on this
/// (`public_tiles` checks the period itself); it keeps the published chunks fresh.
///
/// Locks follow the global order, listing before rental (as in `listing.save`, `rental.create` and
/// `rental.renew`): candidates are read without locks, then each rental is moved in its own
/// transaction that locks its listing, then the rental with `SKIP LOCKED`, and re-checks it. A rental
/// that is busy, changed meanwhile, or whose transaction lost a deadlock is left for the next pass.
pub async fn sweep(
    db: &PgPool,
    limits: &bus::Limits,
    now: OffsetDateTime,
) -> Result<Sweep, sqlx::Error> {
    let mut out = Sweep::default();
    for candidate in repo::ended(db, now).await? {
        match end_paid_period(db, limits, candidate, now).await {
            Ok(Some(queued)) => {
                out.ended += 1;
                out.queued.merge(queued);
            }
            Ok(None) => {}
            Err(e) if crate::db::is_deadlock(&e) => {
                tracing::info!(rental = %candidate.id, "sweep lost a deadlock; next pass");
            }
            Err(e) => return Err(e),
        }
    }
    for id in repo::grace_over(db, now).await? {
        match end_grace(db, limits, id, now).await {
            Ok(Some(queued)) => {
                out.expired += 1;
                out.queued.merge(queued);
            }
            Ok(None) => {}
            Err(e) if crate::db::is_deadlock(&e) => {
                tracing::info!(rental = %id, "sweep lost a deadlock; next pass");
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// `rental.ended` ([`crate::events`]).
async fn ended_event(
    conn: &mut sqlx::PgConnection,
    limits: &bus::Limits,
    r: &repo::Swept,
    status: &str,
) -> Result<(), sqlx::Error> {
    events::publish(
        conn,
        limits,
        events::RENTAL_ENDED,
        r.renter_id.to_string(),
        json!({
            "rental_id": r.id, "renter_id": r.renter_id, "x": r.x, "y": r.y,
            "listing_id": r.listing_id, "status": status,
        }),
    )
    .await
}

/// Moves one rental to `expired` and republishes its chunk, where its tile is free again; `None` when it
/// was skipped.
async fn end_grace(
    db: &PgPool,
    limits: &bus::Limits,
    id: Uuid,
    now: OffsetDateTime,
) -> Result<Option<Queued>, sqlx::Error> {
    let mut tx = db.begin().await?;
    let Some(r) = repo::expire(&mut *tx, id, now).await? else {
        return Ok(None);
    };
    ended_event(&mut tx, limits, &r, "expired").await?;
    let queued = outbox::rental_changed(&Queue::new(limits), &mut tx, &[], &[(r.x, r.y)]).await?;
    tx.commit().await?;
    Ok(Some(queued))
}

/// Moves one ended rental to `grace` and republishes its listing; `None` when it was skipped.
async fn end_paid_period(
    db: &PgPool,
    limits: &bus::Limits,
    candidate: repo::Swept,
    now: OffsetDateTime,
) -> Result<Option<Queued>, sqlx::Error> {
    let mut tx = db.begin().await?;
    if let Some(listing) = candidate.listing_id {
        listings::lock(&mut tx, listing).await?;
    }
    let Some(r) = repo::lock_skip_locked(&mut tx, candidate.id).await? else {
        return Ok(None);
    };
    if r.status != "active" || r.end > now || r.listing_id != candidate.listing_id {
        // Renewed, cancelled or given another listing meanwhile.
        return Ok(None);
    }
    repo::set_grace(&mut *tx, r.id).await?;
    ended_event(&mut tx, limits, &candidate, "grace").await?;
    let listings: Vec<Uuid> = r.listing_id.into_iter().collect();
    let queued =
        outbox::rental_changed(&Queue::new(limits), &mut tx, &listings, &[(r.x, r.y)]).await?;
    tx.commit().await?;
    Ok(Some(queued))
}
