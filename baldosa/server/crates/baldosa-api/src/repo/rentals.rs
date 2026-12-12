//! Rentals (migration 0010): which member holds which tile, for how long, showing which listing.
//! Periods are `tstzrange`s; Rust sees their bounds (`start`, `end`, `blocked_until`).

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

/// A rental row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rental {
    pub id: Uuid,
    pub x: i32,
    pub y: i32,
    pub renter_id: Uuid,
    pub listing_id: Option<Uuid>,
    /// Start of the paid period.
    pub start: OffsetDateTime,
    /// End of the paid period (exclusive).
    pub end: OffsetDateTime,
    /// End of the grace window (`end + grace`).
    pub blocked_until: OffsetDateTime,
    /// `active` · `grace` · `expired` · `cancelled`.
    pub status: String,
    /// Coins paid so far (0 for a rental bought with a tile pass and only extended with passes).
    pub price_paid: i64,
    /// The first coin payment; `None` when the rental was bought with a tile pass.
    pub transfer_id: Option<Uuid>,
}

/// A rental to insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRental {
    pub id: Uuid,
    pub x: i32,
    pub y: i32,
    pub renter_id: Uuid,
    pub listing_id: Option<Uuid>,
    pub start: OffsetDateTime,
    pub end: OffsetDateTime,
    pub blocked_until: OffsetDateTime,
    /// Coins paid (0 with a tile pass).
    pub price: i64,
    /// The coin payment in Baldosa's own ledger (`store.wallet = "local"`); `None` with a tile pass
    /// (the pass use must follow in the same transaction) or a wallet hold.
    pub transfer_id: Option<Uuid>,
    /// The hold in the platform wallet (`store.wallet = "store"`); its `wallet_holds` row must follow
    /// in the same transaction.
    pub hold_id: Option<Uuid>,
}

/// Inserts a rental. The database refuses overlapping blocking periods (`rentals_no_overlap`,
/// SQLSTATE 23P01) and a second live rental of the same listing (unique violation).
pub async fn insert(db: impl PgExecutor<'_>, r: &NewRental) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO rentals (id, x, y, renter_id, listing_id, period, blocking_period, price_paid,
                              transfer_id, hold_id)
         VALUES ($1, $2, $3, $4, $5, tstzrange($6, $7), tstzrange($6, $8), $9, $10, $11)",
        r.id,
        r.x,
        r.y,
        r.renter_id,
        r.listing_id,
        r.start,
        r.end,
        r.blocked_until,
        r.price,
        r.transfer_id,
        r.hold_id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The rental, locked for update.
pub async fn lock(conn: &mut PgConnection, id: Uuid) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals WHERE id = $1 FOR UPDATE"#,
        id
    )
    .fetch_optional(conn)
    .await
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals WHERE id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// The rental paid for by `transfer` (a replayed payment finds the rental it created).
pub async fn by_transfer(
    db: impl PgExecutor<'_>,
    transfer: Uuid,
) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals WHERE transfer_id = $1"#,
        transfer
    )
    .fetch_optional(db)
    .await
}

/// The non-cancelled rental of tile `(x, y)` whose blocking period has not ended at `now`.
pub async fn blocking(
    db: impl PgExecutor<'_>,
    x: i32,
    y: i32,
    now: OffsetDateTime,
) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals
           WHERE x = $1 AND y = $2 AND status <> 'cancelled' AND upper(blocking_period) > $3
           ORDER BY upper(blocking_period) DESC LIMIT 1"#,
        x,
        y,
        now
    )
    .fetch_optional(db)
    .await
}

/// How many of `user`'s rentals are paid and running at `now` (the `active_per_user` cap).
pub async fn active_count(
    db: impl PgExecutor<'_>,
    user: Uuid,
    now: OffsetDateTime,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM rentals
           WHERE renter_id = $1 AND status = 'active' AND upper(period) > $2"#,
        user,
        now
    )
    .fetch_one(db)
    .await
}

/// The live rental (`active` or `grace`) showing `listing`, locked for update.
pub async fn lock_live_of_listing(
    conn: &mut PgConnection,
    listing: Uuid,
) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals WHERE listing_id = $1 AND status IN ('active', 'grace') FOR UPDATE"#,
        listing
    )
    .fetch_optional(conn)
    .await
}

/// Shows `listing` (or nothing) on the rental.
pub async fn set_listing(
    db: impl PgExecutor<'_>,
    rental: Uuid,
    listing: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE rentals SET listing_id = $2, updated_at = now() WHERE id = $1",
        rental,
        listing
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Extends a rental to `end` (blocking until `blocked_until`), back to `active`, adding `price`.
pub async fn extend(
    db: impl PgExecutor<'_>,
    rental: Uuid,
    end: OffsetDateTime,
    blocked_until: OffsetDateTime,
    price: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE rentals
         SET period = tstzrange(lower(period), $2), blocking_period = tstzrange(lower(period), $3),
             status = 'active', price_paid = price_paid + $4, updated_at = now()
         WHERE id = $1",
        rental,
        end,
        blocked_until,
        price
    )
    .execute(db)
    .await?;
    Ok(())
}

/// A rental moved by the sweeper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swept {
    pub id: Uuid,
    pub x: i32,
    pub y: i32,
    pub listing_id: Option<Uuid>,
}

/// `active` rentals whose paid period ended by `now`: the sweeper's candidates for `grace`. Nothing is
/// locked; each one is moved in its own transaction ([`lock_skip_locked`], then [`set_grace`]).
pub async fn ended(
    db: impl PgExecutor<'_>,
    now: OffsetDateTime,
) -> Result<Vec<Swept>, sqlx::Error> {
    sqlx::query_as!(
        Swept,
        "SELECT id, x, y, listing_id FROM rentals
         WHERE status = 'active' AND upper(period) <= $1
         ORDER BY id",
        now
    )
    .fetch_all(db)
    .await
}

/// The rental, locked for update, or `None` if it does not exist or another transaction holds it
/// (`SKIP LOCKED`: the sweeper never waits for a rental, it takes it on the next pass).
pub async fn lock_skip_locked(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Option<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, transfer_id
           FROM rentals WHERE id = $1 FOR UPDATE SKIP LOCKED"#,
        id
    )
    .fetch_optional(conn)
    .await
}

/// `active` → `grace` (the caller holds the row lock and has checked the period ended).
pub async fn set_grace(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE rentals SET status = 'grace', updated_at = now() WHERE id = $1 AND status = 'active'",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// `grace` rentals whose blocking period ended by `now` → `expired`. Rows another transaction holds
/// are skipped (`SKIP LOCKED`), so this never waits and never deadlocks; they expire on the next pass.
pub async fn expire(
    db: impl PgExecutor<'_>,
    now: OffsetDateTime,
) -> Result<Vec<Swept>, sqlx::Error> {
    sqlx::query_as!(
        Swept,
        "UPDATE rentals SET status = 'expired', updated_at = now()
         WHERE id IN (
             SELECT id FROM rentals
             WHERE status = 'grace' AND upper(blocking_period) <= $1
             FOR UPDATE SKIP LOCKED
         )
         RETURNING id, x, y, listing_id",
        now
    )
    .fetch_all(db)
    .await
}

/// One of a member's tiles, for "My tiles".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyTile {
    pub rental_id: Uuid,
    pub x: i32,
    pub y: i32,
    pub end: OffsetDateTime,
    pub blocked_until: OffsetDateTime,
    pub listing_id: Option<Uuid>,
    pub title: Option<String>,
    /// The listing's tile picture (position 0) once it is processed.
    pub tile_image_id: Option<Uuid>,
    /// The tile colour: the owner's override, else the tile picture's accent.
    pub accent: Option<String>,
}

/// `user`'s live rentals (`active` or `grace`, blocking period not over at `now`), ending soonest
/// first.
pub async fn live_of(
    db: impl PgExecutor<'_>,
    user: Uuid,
    now: OffsetDateTime,
) -> Result<Vec<MyTile>, sqlx::Error> {
    sqlx::query_as!(
        MyTile,
        r#"SELECT r.id AS rental_id, r.x, r.y, upper(r.period) AS "end!",
                  upper(r.blocking_period) AS "blocked_until!", r.listing_id,
                  l.title AS "title?",
                  i.id AS "tile_image_id?",
                  COALESCE(l.accent_color, i.accent_color) AS "accent?"
           FROM rentals r
           LEFT JOIN listings l ON l.id = r.listing_id
           LEFT JOIN listing_images li ON li.listing_id = l.id AND li.position = 0
           LEFT JOIN images i ON i.id = li.image_id AND i.status = 'ready'
           WHERE r.renter_id = $1 AND r.status IN ('active', 'grace')
             AND upper(r.blocking_period) > $2
           ORDER BY upper(r.period), r.id"#,
        user,
        now
    )
    .fetch_all(db)
    .await
}
