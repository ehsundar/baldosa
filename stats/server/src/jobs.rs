//! Stats' part of the bus (bus/docs/bus.md): everything is counted here, each message once, in the transaction
//! that marks it done.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `stats.events` | `stats.tiles.#` (what the web apps sent) | [`count_event`] |
//! | `stats.people` | `identity.user.*` | [`count_person`] |
//! | `stats.rentals` | `tiles.rental.*` | [`note_rental`] |
//! | `stats.wall` | `tiles.wall.measured` | [`note_wall`] |

use bus::{Bus, Ctx, Delivered, HandlerError, HandlerResult, Message, Outcome};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    SCHEMA,
    config::Config,
    events::{self, Event},
};

/// Declares stats' subscriptions on the (migrated) database and returns the bus to run.
pub async fn build(db: PgPool, config: &Config) -> Result<Bus, bus::Error> {
    Bus::builder(db, SCHEMA, config.bus.clone(), config.limits.bus.clone())
        .subscribe("events", events::SENT, count_event)
        .subscribe("people", "identity.user.*", count_person)
        .subscribe("rentals", "tiles.rental.*", note_rental)
        .subscribe("wall", "tiles.wall.measured", note_wall)
        .build()
        .await
}

/// One more of `metric` on the UTC day of `at`.
async fn count(
    conn: &mut PgConnection,
    metric: &str,
    at: OffsetDateTime,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO daily (metric, day, count) VALUES ($1, ($2::timestamptz AT TIME ZONE 'UTC')::date, 1)
         ON CONFLICT (metric, day) DO UPDATE SET count = daily.count + 1",
        metric,
        at
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn count_event(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let event = msg.payload_as::<Event>()?;
    count(ctx.tx(), event.name(), msg.published_at).await?;
    if let Some(listing) = event.listing() {
        // Only tiles that stats has heard of: anybody can send an event about any id
        sqlx::query!(
            "INSERT INTO listing_counts (listing_id, metric, count)
             SELECT $1, $2, 1 WHERE EXISTS (SELECT 1 FROM rentals WHERE listing_id = $1)
             ON CONFLICT (listing_id, metric) DO UPDATE SET count = listing_counts.count + 1",
            listing,
            event.name()
        )
        .execute(ctx.tx())
        .await?;
    }
    Ok(Outcome::done())
}

#[derive(Deserialize)]
struct PersonCreated {
    signed_in: bool,
}

#[derive(Deserialize)]
struct PersonErased {
    user_id: Uuid,
}

/// Their tiles still count, as one person's, but nobody can say whose they were (ADR-0070).
async fn forget(ctx: &mut Ctx, person: Uuid) -> HandlerResult {
    let n = sqlx::query!(
        "UPDATE rentals SET renter_id = $2 WHERE renter_id = $1",
        person,
        Uuid::now_v7()
    )
    .execute(ctx.tx())
    .await?
    .rows_affected();
    Ok(Outcome::done_with(json!({ "tiles": n })))
}

/// Somebody signs in for the first time. People who were only invited or imported have not come yet.
pub async fn count_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    if msg.topic == "identity.user.erased" {
        return forget(ctx, msg.payload_as::<PersonErased>()?.user_id).await;
    }
    let came = match msg.topic.as_str() {
        "identity.user.created" => msg.payload_as::<PersonCreated>()?.signed_in,
        "identity.user.first_sign_in" => true,
        _ => false,
    };
    if came {
        count(ctx.tx(), events::NEW_PEOPLE, msg.published_at).await?;
    }
    Ok(Outcome::done())
}

/// What `tiles.rental.*` says; every message has some of it.
#[derive(Deserialize)]
struct Rental {
    rental_id: Uuid,
    renter_id: Uuid,
    listing_id: Option<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    started: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    until: Option<OffsetDateTime>,
}

/// A person's messages come in order (they are the key), so the last one is right.
pub async fn note_rental(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let r = msg.payload_as::<Rental>()?;
    match msg.topic.as_str() {
        "tiles.rental.started" | "tiles.rental.renewed" | "tiles.rental.restated" => {
            let until = r
                .until
                .ok_or_else(|| HandlerError::fatal(format!("{} without `until`", msg.topic)))?;
            sqlx::query!(
                "INSERT INTO rentals (id, renter_id, listing_id, started_at, until)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (id) DO UPDATE SET until = EXCLUDED.until,
                     ended_at = CASE WHEN $6 THEN rentals.ended_at END,
                     listing_id = COALESCE(EXCLUDED.listing_id, rentals.listing_id)",
                r.rental_id,
                r.renter_id,
                r.listing_id,
                r.started.unwrap_or(msg.published_at),
                until,
                // Only says what was up a moment ago; the tile may have come down since
                msg.topic == "tiles.rental.restated"
            )
            .execute(ctx.tx())
            .await?;
        }
        "tiles.rental.listing_changed" => {
            sqlx::query!(
                "UPDATE rentals SET listing_id = $2 WHERE id = $1",
                r.rental_id,
                r.listing_id
            )
            .execute(ctx.tx())
            .await?;
        }
        // Twice for one tile: when its time is over, and when nobody else may have it any more
        "tiles.rental.ended" => {
            sqlx::query!(
                "UPDATE rentals SET ended_at = COALESCE(ended_at, $2) WHERE id = $1",
                r.rental_id,
                msg.published_at
            )
            .execute(ctx.tx())
            .await?;
        }
        _ => {}
    }
    Ok(Outcome::done())
}

#[derive(Deserialize)]
struct Wall {
    tiles: i64,
    lit: i64,
}

/// The first time, stats also asks which tiles are up already: it was not there when they went up.
pub async fn note_wall(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let w = msg.payload_as::<Wall>()?;
    let first = sqlx::query_scalar!(
        r#"INSERT INTO wall (tiles, lit, measured_at) VALUES ($1, $2, $3)
           ON CONFLICT (one) DO UPDATE SET tiles = EXCLUDED.tiles, lit = EXCLUDED.lit,
               measured_at = EXCLUDED.measured_at
           RETURNING (xmax = 0) AS "first!""#,
        w.tiles,
        w.lit,
        msg.published_at
    )
    .fetch_one(ctx.tx())
    .await?;
    if first {
        ctx.publish(Message::new(events::RENTALS_WANTED, json!({})))
            .await?;
    }
    Ok(Outcome::done())
}
