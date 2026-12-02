//! Renting tiles (`docs/05-coins-and-rentals.md` §5–6): [`create`], [`renew`] and the [`sweep`] that
//! moves ended rentals through their grace window. Shared by the UI actions, the sweeper task in
//! `serve`, `baldosa admin sweep` and the seed.
//!
//! Every payment goes through [`crate::ledger::transfer`] in the same transaction as the rental row, so
//! a refused rental (tile taken, caps) never charges anything. The database has the last word on
//! overlap (`rentals_no_overlap`): two members racing for one tile both pay inside their transaction,
//! one insert waits for the other and fails, and its transaction (payment included) rolls back.

use baldosa_core::{
    ledger::{LedgerError, TransferKind},
    rentals::{self as rules, Pricing, RentalCaps, RentalError},
};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    ledger::{self, Outcome, REVENUE, TransferError, TransferRequest},
    outbox::{self, Queued},
    repo::{
        ledger as accounts, listings,
        rentals::{self as repo, NewRental, Rental},
        world,
    },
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
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<TransferError> for RentError {
    fn from(e: TransferError) -> Self {
        match e {
            TransferError::Rule(LedgerError::InsufficientFunds { balance, needed }) => {
                Self::InsufficientFunds {
                    price: balance.saturating_add(needed),
                    balance,
                }
            }
            TransferError::Rule(r) => Self::Internal(anyhow::anyhow!("ledger refused a rent: {r}")),
            TransferError::IdempotencyConflict => Self::IdempotencyConflict,
            TransferError::UnknownAccount(id) => {
                Self::Internal(anyhow::anyhow!("unknown account {id}"))
            }
            TransferError::Database(d) => Self::Database(d),
        }
    }
}

fn sqlstate(e: &sqlx::Error) -> Option<String> {
    e.as_database_error()
        .and_then(|d| d.code())
        .map(|c| c.into_owned())
}

/// `[pricing]` as the rules see it.
pub fn pricing(config: &Config) -> Pricing<'_> {
    Pricing {
        coins_per_day: config.pricing.coins_per_day,
        durations_days: &config.pricing.durations_days,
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

/// What a rent or renewal did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rented {
    pub rental: Rental,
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
}

/// Locks the revenue account and the member's (creating it), in id order like every transfer, so a
/// member's rentals serialise (the active cap holds under concurrency) and never deadlock.
async fn lock_wallet(conn: &mut PgConnection, user: Uuid) -> Result<(Uuid, i64), RentError> {
    let account = accounts::ensure_member_account(&mut *conn, user).await?;
    let locked = accounts::lock_accounts(&mut *conn, &[REVENUE, account]).await?;
    let balance = locked
        .iter()
        .find(|a| a.id == account)
        .map(|a| a.balance)
        .ok_or_else(|| anyhow::anyhow!("member account {account} vanished"))?;
    Ok((account, balance))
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
    repo::set_listing(&mut *conn, old.id, None).await?;
    Ok(Some((old.x, old.y)))
}

/// Rents an empty tile for `req.days` days (`rental.create`): one transaction that checks the tile
/// and the caps, debits the price to revenue and inserts the rental (and shows `req.listing` at once
/// if given). `key` is the client's idempotency key (namespaced as `rent:{user}:{key}`).
pub async fn create(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    req: RentRequest,
    key: &str,
    now: OffsetDateTime,
) -> Result<Rented, RentError> {
    let now = truncate(now);
    let pricing = pricing(config);
    let caps = caps(config);
    let price = pricing.quote(req.days, &caps)?;
    let w = world::get(db)
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .ok_or(RentError::NoWorld)?;
    let (x, y) = w.bounds.canonical(req.x, req.y);

    let mut tx = db.begin().await?;
    let (account, balance) = lock_wallet(&mut tx, user).await?;
    let memo = format!("Tile {x}, {y} · {} days", req.days);
    let request = TransferRequest {
        kind: TransferKind::Rent,
        idempotency_key: format!("rent:{user}:{key}"),
        created_by: Some(user),
        memo: Some(&memo),
        from: account,
        to: REVENUE,
        amount: price,
    };
    if accounts::find_transfer(&mut tx, &request.idempotency_key)
        .await?
        .is_some()
    {
        // A retry: the ledger replays the same request (or refuses another one under this key); the
        // answer is the rental that payment made.
        let outcome =
            ledger::transfer(&mut tx, &request, config.limits.coins.member_balance_max).await?;
        let r = repo::by_transfer(&mut *tx, outcome.transfer().id)
            .await?
            .ok_or(RentError::IdempotencyConflict)?;
        drop(tx);
        return Ok(Rented {
            price: 0,
            balance: accounts::balance_of(db, user).await?,
            rental: r,
            queued: Queued::default(),
            replayed: true,
        });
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
    if balance < price {
        return Err(RentError::InsufficientFunds { price, balance });
    }
    let moved_from = match req.listing {
        Some(l) => take_listing(&mut tx, user, l, now).await?,
        None => None,
    };

    let (start, end) = rules::new_period(now.unix_timestamp(), req.days)?;
    let blocked_until = end
        .checked_add(pricing.grace_secs())
        .ok_or(RentalError::Overflow)?;
    let outcome =
        ledger::transfer(&mut tx, &request, config.limits.coins.member_balance_max).await?;
    let Outcome::Posted(transfer) = outcome else {
        // Only reachable if a concurrent retry committed between our look-up and the transfer.
        return Err(RentError::IdempotencyConflict);
    };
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
        transfer_id: transfer.id,
    };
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
    let mut tiles = vec![(x, y)];
    tiles.extend(moved_from);
    let queued = match req.listing {
        Some(l) => outbox::rental_changed(&mut tx, &[l], &tiles).await?,
        None => Queued::default(),
    };
    let row = repo::get(&mut *tx, rental.id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("rental {} vanished", rental.id))?;
    tx.commit().await?;
    Ok(Rented {
        rental: row,
        price,
        balance: balance - price,
        queued,
        replayed: false,
    })
}

/// Extends the member's rental by `days` (`rental.renew`): from its end while it is paid, from now in
/// its grace window; at most `limits.rentals.max_paid_ahead_days` ahead. Renewing in the grace window
/// puts the tile back on the wall, so it counts against `limits.rentals.active_per_user` like a new
/// rental.
///
/// Locks in the global order (wallet, listing, rental — like `listing.save` and the sweeper), and is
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
    let mut retries = config.database.deadlock_retries;
    loop {
        match renew_once(db, config, user, rental, days, key, now).await {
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
async fn renew_once(
    db: &PgPool,
    config: &Config,
    user: Uuid,
    rental: Uuid,
    days: u32,
    key: &str,
    now: OffsetDateTime,
) -> Result<Option<Rented>, RentError> {
    let now = truncate(now);
    let pricing = pricing(config);
    let caps = caps(config);
    let price = pricing.quote(days, &caps)?;

    let mut tx = db.begin().await?;
    let (account, balance) = lock_wallet(&mut tx, user).await?;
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
    // The memo names the tile, so the ledger's request hash tells renewals of different tiles apart.
    let memo = format!("Tile {}, {} · extended by {days} days", r.x, r.y);
    let request = TransferRequest {
        kind: TransferKind::Rent,
        idempotency_key: format!("renew:{user}:{key}"),
        created_by: Some(user),
        memo: Some(&memo),
        from: account,
        to: REVENUE,
        amount: price,
    };
    if accounts::find_transfer(&mut tx, &request.idempotency_key)
        .await?
        .is_some()
    {
        // A retry: the ledger replays it (or refuses a different request); nothing else is written.
        ledger::transfer(&mut tx, &request, config.limits.coins.member_balance_max).await?;
        drop(tx);
        return Ok(Some(Rented {
            rental: r,
            price: 0,
            balance: accounts::balance_of(db, user).await?,
            queued: Queued::default(),
            replayed: true,
        }));
    }
    if !matches!(r.status.as_str(), "active" | "grace") {
        return Err(RentalError::NotRenewable.into());
    }
    if r.end <= now {
        // Out of its paid period: renewing puts the tile back on the wall, so it counts like a new
        // rental (the wallet lock serialises the member's rentals).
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
    if balance < price {
        return Err(RentError::InsufficientFunds { price, balance });
    }
    let blocked_until = new_end
        .checked_add(pricing.grace_secs())
        .ok_or(RentalError::Overflow)?;
    ledger::transfer(&mut tx, &request, config.limits.coins.member_balance_max).await?;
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
    let queued = outbox::rental_changed(&mut tx, &listings, &[(r.x, r.y)]).await?;
    let row = repo::get(&mut *tx, r.id)
        .await?
        .ok_or(RentError::NoSuchRental)?;
    tx.commit().await?;
    Ok(Some(Rented {
        rental: row,
        price,
        balance: balance - price,
        queued,
        replayed: false,
    }))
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
/// `grace` rentals whose blocking period ended move to `expired`. Visibility never depends on this
/// (`public_tiles` checks the period itself); it keeps the published chunks fresh.
///
/// Locks follow the global order, listing before rental (as in `listing.save`, `rental.create` and
/// `rental.renew`): candidates are read without locks, then each ended rental is moved in its own
/// transaction that locks its listing, then the rental with `SKIP LOCKED`, and re-checks it. A rental
/// that is busy, changed meanwhile, or whose transaction lost a deadlock is left for the next pass.
pub async fn sweep(db: &PgPool, now: OffsetDateTime) -> Result<Sweep, sqlx::Error> {
    let mut out = Sweep::default();
    for candidate in repo::ended(db, now).await? {
        match end_paid_period(db, candidate, now).await {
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
    out.expired = repo::expire(db, now).await?.len();
    Ok(out)
}

/// Moves one ended rental to `grace` and republishes its listing; `None` when it was skipped.
async fn end_paid_period(
    db: &PgPool,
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
    let queued = match r.listing_id {
        Some(listing) => outbox::rental_changed(&mut tx, &[listing], &[(r.x, r.y)]).await?,
        None => Queued::default(),
    };
    tx.commit().await?;
    Ok(Some(queued))
}

/// Runs [`sweep`] every `sweeper.interval_secs` until `shutdown`.
pub async fn run_sweeper(
    db: PgPool,
    config: std::sync::Arc<Config>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let mut tick =
        tokio::time::interval(std::time::Duration::from_secs(config.sweeper.interval_secs));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => match sweep(&db, OffsetDateTime::now_utc()).await {
                Ok(s) if s.ended + s.expired == 0 => {}
                Ok(s) => tracing::info!(ended = s.ended, expired = s.expired, "swept rentals"),
                Err(e) => tracing::warn!(error = %e, "rental sweep failed"),
            },
            _ = shutdown.changed() => return,
        }
    }
}
