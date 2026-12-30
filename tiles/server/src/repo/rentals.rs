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
    /// Since when its days wait, because its picture was taken off the wall ([`pause`]).
    pub paused_at: Option<OffsetDateTime>,
    /// How much of that is in `end` already.
    pub pause_secs: Option<i64>,
}

impl Rental {
    /// When its days would be over if its picture were back on the wall `now`: what people are told. While a pause
    /// runs, `end` is later than that ([`pause`]).
    pub fn light_end(&self, now: OffsetDateTime) -> OffsetDateTime {
        let (Some(at), Some(secs)) = (self.paused_at, self.pause_secs) else {
            return self.end;
        };
        let unused = secs.saturating_sub((now - at).whole_seconds()).max(0);
        self.end - time::Duration::seconds(unused)
    }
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
    /// The coin payment's hold in the platform wallet; its `wallet_holds` row must follow in the same
    /// transaction. `None` with a tile pass (the pass use must follow in the same transaction).
    pub hold_id: Option<Uuid>,
}

/// Inserts a rental. The database refuses overlapping blocking periods (`rentals_no_overlap`,
/// SQLSTATE 23P01) and a second live rental of the same listing (unique violation).
pub async fn insert(db: impl PgExecutor<'_>, r: &NewRental) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO rentals (id, x, y, renter_id, listing_id, period, blocking_period, price_paid,
                              hold_id)
         VALUES ($1, $2, $3, $4, $5, tstzrange($6, $7), tstzrange($6, $8), $9, $10)",
        r.id,
        r.x,
        r.y,
        r.renter_id,
        r.listing_id,
        r.start,
        r.end,
        r.blocked_until,
        r.price,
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
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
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
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
           FROM rentals WHERE id = $1"#,
        id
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
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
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

/// Whether a live rental of `user` ends before `soon`, or has ended and is held for them at `now`.
pub async fn any_ending(
    db: impl PgExecutor<'_>,
    user: Uuid,
    now: OffsetDateTime,
    soon: OffsetDateTime,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM rentals
               WHERE renter_id = $1 AND status IN ('active', 'grace')
                 AND upper(blocking_period) > $2 AND upper(period) < $3) AS "e!""#,
        user,
        now,
        soon
    )
    .fetch_one(db)
    .await
}

/// The first of `tiles` that is free at `now`.
pub async fn first_free(
    db: impl PgExecutor<'_>,
    tiles: &[(i32, i32)],
    now: OffsetDateTime,
) -> Result<Option<(i32, i32)>, sqlx::Error> {
    let (xs, ys): (Vec<i32>, Vec<i32>) = tiles.iter().copied().unzip();
    let found = sqlx::query!(
        r#"SELECT c.x AS "x!", c.y AS "y!"
           FROM unnest($1::int[], $2::int[]) WITH ORDINALITY AS c (x, y, n)
           WHERE NOT EXISTS (
               SELECT 1 FROM rentals r
               WHERE r.x = c.x AND r.y = c.y AND r.status <> 'cancelled'
                 AND upper(r.blocking_period) > $3)
           ORDER BY c.n LIMIT 1"#,
        &xs,
        &ys,
        now
    )
    .fetch_optional(db)
    .await?;
    Ok(found.map(|t| (t.x, t.y)))
}

/// Whether `user` has ever had a tile, also one that has reset or was cancelled.
pub async fn had_any(db: impl PgExecutor<'_>, user: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM rentals WHERE renter_id = $1) AS "e!""#,
        user
    )
    .fetch_one(db)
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
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
           FROM rentals WHERE listing_id = $1 AND status IN ('active', 'grace') FOR UPDATE"#,
        listing
    )
    .fetch_optional(conn)
    .await
}

/// Shows `listing` (or nothing) on the rental. Its days go on, if they waited for the picture before.
pub async fn set_listing(
    conn: &mut PgConnection,
    rental: Uuid,
    listing: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    resume(&mut *conn, rental).await?;
    sqlx::query!(
        "UPDATE rentals SET listing_id = $2, updated_at = now() WHERE id = $1",
        rental,
        listing
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Lets the days of the lit rental showing `listing` wait, for at most `max_secs`: its end moves on by that
/// much now, and [`resume`] takes back what was not needed. Returns the rental, if one was lit.
pub async fn pause(
    db: impl PgExecutor<'_>,
    listing: Uuid,
    max_secs: i64,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "UPDATE rentals
            SET paused_at = now(), pause_secs = $2, updated_at = now(),
                period = tstzrange(lower(period), upper(period) + make_interval(secs => $2::bigint)),
                blocking_period = tstzrange(lower(period),
                                            upper(blocking_period) + make_interval(secs => $2::bigint))
          WHERE listing_id = $1 AND status = 'active' AND upper(period) > now() AND paused_at IS NULL
      RETURNING id",
        listing,
        max_secs
    )
    .fetch_optional(db)
    .await
}

/// Ends the pause of a rental, if it has one: it keeps exactly the days it had left.
pub async fn resume(db: impl PgExecutor<'_>, rental: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE rentals r
            SET paused_at = NULL, pause_secs = NULL, updated_at = now(),
                period = tstzrange(lower(period), upper(period) - u.unused),
                blocking_period = tstzrange(lower(period), upper(blocking_period) - u.unused)
           FROM (SELECT id, make_interval(secs => greatest(0, pause_secs
                            - extract(epoch FROM now() - paused_at))::double precision) AS unused
                   FROM rentals WHERE id = $1 AND paused_at IS NOT NULL) u
          WHERE r.id = u.id",
        rental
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
    pub renter_id: Uuid,
    pub x: i32,
    pub y: i32,
    pub listing_id: Option<Uuid>,
}

/// How many tiles people keep lit now, without `samples`' ones.
pub async fn count_lit(db: impl PgExecutor<'_>, samples: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM rentals
            WHERE status = 'active' AND period @> now() AND renter_id <> $1"#,
        samples
    )
    .fetch_one(db)
    .await
}

/// Those tiles, oldest first.
pub async fn lit(db: impl PgExecutor<'_>, samples: Uuid) -> Result<Vec<Rental>, sqlx::Error> {
    sqlx::query_as!(
        Rental,
        r#"SELECT id, x, y, renter_id, listing_id, lower(period) AS "start!", upper(period) AS "end!",
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
             FROM rentals
            WHERE status = 'active' AND period @> now() AND renter_id <> $1
            ORDER BY lower(period), id"#,
        samples
    )
    .fetch_all(db)
    .await
}

/// `active` rentals whose paid period ended by `now`: the sweeper's candidates for `grace`. Nothing is
/// locked; each one is moved in its own transaction ([`lock_skip_locked`], then [`set_grace`]).
pub async fn ended(
    db: impl PgExecutor<'_>,
    now: OffsetDateTime,
) -> Result<Vec<Swept>, sqlx::Error> {
    sqlx::query_as!(
        Swept,
        "SELECT id, renter_id, x, y, listing_id FROM rentals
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
                  upper(blocking_period) AS "blocked_until!", status, price_paid, paused_at, pause_secs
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

/// A live rental → `cancelled`: its tile is free at once (the caller holds the row lock).
pub async fn cancel(db: impl PgExecutor<'_>, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE rentals SET status = 'cancelled', updated_at = now() WHERE id = $1",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The tile `user` had last, however it ended.
pub async fn last_tile(
    db: impl PgExecutor<'_>,
    user: Uuid,
) -> Result<Option<(i32, i32)>, sqlx::Error> {
    let r = sqlx::query!(
        "SELECT x, y FROM rentals WHERE renter_id = $1 ORDER BY lower(period) DESC LIMIT 1",
        user
    )
    .fetch_optional(db)
    .await?;
    Ok(r.map(|r| (r.x, r.y)))
}

/// `grace` rentals whose blocking period ended by `now`: the sweeper's candidates for [`expire`].
pub async fn grace_over(
    db: impl PgExecutor<'_>,
    now: OffsetDateTime,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        "SELECT id FROM rentals WHERE status = 'grace' AND upper(blocking_period) <= $1 ORDER BY id",
        now
    )
    .fetch_all(db)
    .await
}

/// One `grace` rental whose blocking period ended by `now` → `expired`. `None` when it is not one any
/// more, or another transaction holds it (`SKIP LOCKED`: it expires on the next pass).
pub async fn expire(
    db: impl PgExecutor<'_>,
    id: Uuid,
    now: OffsetDateTime,
) -> Result<Option<Swept>, sqlx::Error> {
    sqlx::query_as!(
        Swept,
        "UPDATE rentals SET status = 'expired', updated_at = now()
         WHERE id IN (
             SELECT id FROM rentals
             WHERE id = $1 AND status = 'grace' AND upper(blocking_period) <= $2
             FOR UPDATE SKIP LOCKED
         )
         RETURNING id, renter_id, x, y, listing_id",
        id,
        now
    )
    .fetch_optional(db)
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
    /// Its picture was taken off the wall and its days wait.
    pub paused: bool,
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
                  COALESCE(l.accent_color, i.accent_color) AS "accent?",
                  r.paused_at IS NOT NULL AS "paused!"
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

/// A rental whose renter is to be reminded that its paid period ends at `ends_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub id: Uuid,
    pub renter_id: Uuid,
    pub x: i32,
    pub y: i32,
    pub ends_at: OffsetDateTime,
    /// The name of the picture on the tile, and the picture, if any.
    pub ad_title: Option<String>,
    pub image_id: Option<Uuid>,
}

/// Marks up to `limit` `active` rentals whose paid period ends within `lead_secs` of `now` (and lasts
/// longer than that) as reminded of that end, and returns them; one not yet reminded of its current end
/// only. Rows another transaction holds are skipped (`SKIP LOCKED`) and taken on the next pass. Run it
/// in the transaction that asks for the messages, so a rental is marked if and only if its message is.
pub async fn remind(
    conn: &mut PgConnection,
    now: OffsetDateTime,
    lead_secs: i64,
    limit: i64,
) -> Result<Vec<Reminder>, sqlx::Error> {
    sqlx::query_as!(
        Reminder,
        r#"WITH due AS (
               SELECT id FROM rentals
                WHERE status = 'active'
                  AND (paused_at IS NULL OR paused_at + make_interval(secs => pause_secs::double precision) <= $1)
                  AND upper(period) > $1
                  AND upper(period) <= $1 + make_interval(secs => $2)
                  AND upper(period) - lower(period) > make_interval(secs => $2)
                  AND reminded_until IS DISTINCT FROM upper(period)
                ORDER BY upper(period), id
                LIMIT $3
                FOR UPDATE SKIP LOCKED
           )
           UPDATE rentals r SET reminded_until = upper(r.period)
             FROM due
            WHERE r.id = due.id
        RETURNING r.id, r.renter_id, r.x, r.y, upper(r.period) AS "ends_at!",
                  (SELECT l.title FROM listings l WHERE l.id = r.listing_id) AS ad_title,
                  (SELECT i.id FROM listing_images li JOIN images i ON i.id = li.image_id AND i.status = 'ready'
                    WHERE li.listing_id = r.listing_id AND li.position = 0) AS image_id"#,
        now,
        lead_secs as f64,
        limit
    )
    .fetch_all(conn)
    .await
}

/// The live rentals of a person, locked in the order of their ids.
pub async fn lock_live_of(
    conn: &mut PgConnection,
    renter: Uuid,
) -> Result<Vec<Swept>, sqlx::Error> {
    sqlx::query_as!(
        Swept,
        "SELECT id, renter_id, x, y, listing_id FROM rentals
          WHERE renter_id = $1 AND status IN ('active', 'grace') ORDER BY id FOR UPDATE",
        renter
    )
    .fetch_all(conn)
    .await
}
