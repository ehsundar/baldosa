//! Reading the counts. Days are UTC days; a week is the last seven of them, today included.

use sqlx::PgPool;
use time::Date;
use uuid::Uuid;

/// Something in the last seven days, and in the seven before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Week {
    pub now: i64,
    pub before: i64,
}

/// People whose first `first_days` have ended, and how many of them kept a tile up, or put up another, after that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stayed {
    pub stayed: i64,
    pub people: i64,
}

pub async fn stayed(db: &PgPool, first_days: i32) -> Result<Stayed, sqlx::Error> {
    sqlx::query_as!(
        Stayed,
        r#"WITH firsts AS (
               SELECT renter_id, min(started_at) + make_interval(days => $1) AS first_over
                 FROM rentals GROUP BY renter_id
           )
           SELECT count(*) AS "people!",
                  count(*) FILTER (WHERE EXISTS (
                      SELECT 1 FROM rentals r
                       WHERE r.renter_id = f.renter_id AND LEAST(r.until, r.ended_at) > f.first_over
                  )) AS "stayed!"
             FROM firsts f WHERE f.first_over <= now()"#,
        first_days
    )
    .fetch_one(db)
    .await
}

pub async fn counted(db: &PgPool, metric: &str) -> Result<Week, sqlx::Error> {
    sqlx::query_as!(
        Week,
        r#"SELECT COALESCE(sum(count) FILTER (WHERE day > t.today - 7), 0)::bigint AS "now!",
                  COALESCE(sum(count) FILTER (WHERE day <= t.today - 7), 0)::bigint AS "before!"
             FROM daily, (SELECT (now() AT TIME ZONE 'UTC')::date AS today) t
            WHERE metric = $1 AND day > t.today - 14"#,
        metric
    )
    .fetch_one(db)
    .await
}

pub async fn went_up(db: &PgPool) -> Result<Week, sqlx::Error> {
    sqlx::query_as!(
        Week,
        r#"SELECT count(*) FILTER (WHERE d.day > t.today - 7) AS "now!",
                  count(*) FILTER (WHERE d.day <= t.today - 7) AS "before!"
             FROM (SELECT (started_at AT TIME ZONE 'UTC')::date AS day FROM rentals
                    WHERE started_at > now() - interval '15 days') d,
                  (SELECT (now() AT TIME ZONE 'UTC')::date AS today) t
            WHERE d.day > t.today - 14"#
    )
    .fetch_one(db)
    .await
}

pub async fn came_down(db: &PgPool) -> Result<Week, sqlx::Error> {
    sqlx::query_as!(
        Week,
        r#"SELECT count(*) FILTER (WHERE d.day > t.today - 7) AS "now!",
                  count(*) FILTER (WHERE d.day <= t.today - 7) AS "before!"
             FROM (SELECT (ended_at AT TIME ZONE 'UTC')::date AS day FROM rentals
                    WHERE ended_at > now() - interval '15 days') d,
                  (SELECT (now() AT TIME ZONE 'UTC')::date AS today) t
            WHERE d.day > t.today - 14"#
    )
    .fetch_one(db)
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub day: Date,
    pub tiles: i64,
}

/// Tiles that went up on each of the last `days` days, oldest first.
pub async fn going_up(db: &PgPool, days: i32) -> Result<Vec<Day>, sqlx::Error> {
    sqlx::query_as!(
        Day,
        r#"SELECT t.today - back AS "day!", count(r.id) AS "tiles!"
             FROM (SELECT (now() AT TIME ZONE 'UTC')::date AS today) t
            CROSS JOIN generate_series(0, $1 - 1) AS back
             LEFT JOIN rentals r ON (r.started_at AT TIME ZONE 'UTC')::date = t.today - back
            GROUP BY 1 ORDER BY 1"#,
        days
    )
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wall {
    pub tiles: i64,
    pub lit: i64,
}

/// `None` until Baldosa has measured it once.
pub async fn wall(db: &PgPool) -> Result<Option<Wall>, sqlx::Error> {
    sqlx::query_as!(Wall, "SELECT tiles, lit FROM wall")
        .fetch_optional(db)
        .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub opened: i64,
    pub followed: i64,
}

/// The numbers of the tile where `listing` hangs or hung; `None` unless `person` put it up.
pub async fn own_tile(
    db: &PgPool,
    listing: Uuid,
    person: Uuid,
) -> Result<Option<Tile>, sqlx::Error> {
    let row = sqlx::query!(
        r#"SELECT EXISTS (SELECT 1 FROM rentals WHERE listing_id = $1 AND renter_id = $2) AS "own!",
                  COALESCE((SELECT count FROM listing_counts WHERE listing_id = $1 AND metric = $3), 0) AS "opened!",
                  COALESCE((SELECT count FROM listing_counts WHERE listing_id = $1 AND metric = $4), 0) AS "followed!""#,
        listing,
        person,
        crate::events::TILE_OPENED,
        crate::events::LINK_FOLLOWED
    )
    .fetch_one(db)
    .await?;
    Ok(row.own.then_some(Tile {
        opened: row.opened,
        followed: row.followed,
    }))
}
