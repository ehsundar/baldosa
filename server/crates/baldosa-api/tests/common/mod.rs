//! Fixtures shared by the integration tests: rows written with plain SQL, as a writer would.
#![allow(dead_code, clippy::unwrap_used)]

use baldosa_api::repo::{
    chunks,
    publish_jobs::{self, JobKind},
};
use baldosa_core::grid::{ChunkCoord, chunk_of};
use sqlx::PgPool;
use uuid::Uuid;

pub const CHECK_VIOLATION: &str = "23514";
pub const UNIQUE_VIOLATION: &str = "23505";
pub const EXCLUSION_VIOLATION: &str = "23P01";
pub const FOREIGN_KEY_VIOLATION: &str = "23503";

pub fn sqlstate(err: &sqlx::Error) -> Option<String> {
    err.as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
}

/// A 16 × 16 world, `[-8, 7]²`.
pub async fn world(pool: &PgPool) {
    sqlx::query!("INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (1, -8, 7, -8, 7)")
        .execute(pool)
        .await
        .unwrap();
}

pub async fn user(pool: &PgPool, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)",
        id,
        format!("{}@example.com", name.to_lowercase()),
        name
    )
    .execute(pool)
    .await
    .unwrap();
    id
}

pub async fn ready_image(pool: &PgPool, owner: Uuid, accent: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO images (id, owner_id, status, accent_color, ready_at) VALUES ($1, $2, 'ready', $3, now())",
        id,
        owner,
        accent
    )
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A listing with `images` (position order) placed on `(x, y)`, its chunk bumped and publish jobs
/// queued — everything a writer does in one transaction.
pub async fn placed_listing(
    pool: &PgPool,
    owner: Uuid,
    title: &str,
    images: &[Uuid],
    (x, y): (i32, i32),
) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, $3)",
        id,
        owner,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (pos, image) in (0i32..).zip(images) {
        sqlx::query!(
            "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, $2, $3)",
            id,
            pos,
            image
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    rent_tile(&mut tx, owner, Some(id), (x, y), 30).await;
    let coord = chunk_of(x, y);
    chunks::bump(&mut *tx, &[coord], 1).await.unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Listing, &id.to_string())
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Chunk, &coord.key())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

/// A paid rental of `(x, y)` for `days` days from now, as the rent flow writes it: the renter gets a
/// grant covering the price, pays a `rent` transfer, and the rental row shows `listing`. No outbox
/// work (callers decide). Returns the rental id.
pub async fn rent_tile(
    conn: &mut sqlx::PgConnection,
    renter: Uuid,
    listing: Option<Uuid>,
    tile: (i32, i32),
    days: i64,
) -> Uuid {
    try_rent_tile(conn, renter, listing, tile, days)
        .await
        .unwrap()
}

/// [`rent_tile`], returning the database's refusal of the rental row (overlap, listing in use).
pub async fn try_rent_tile(
    conn: &mut sqlx::PgConnection,
    renter: Uuid,
    listing: Option<Uuid>,
    (x, y): (i32, i32),
    days: i64,
) -> Result<Uuid, sqlx::Error> {
    use baldosa_api::{
        ledger::{self, MINT, REVENUE, TransferRequest},
        repo::{
            ledger as accounts,
            rentals::{self, NewRental},
        },
    };
    use baldosa_core::ledger::TransferKind;
    use time::{Duration, OffsetDateTime};

    let price = 10 * days;
    let account = accounts::ensure_member_account(&mut *conn, renter)
        .await
        .unwrap();
    let key = Uuid::now_v7();
    let max = i64::MAX / 4;
    for (kind, from, to, k) in [
        (
            TransferKind::Grant,
            MINT,
            account,
            format!("test:grant:{key}"),
        ),
        (
            TransferKind::Rent,
            account,
            REVENUE,
            format!("test:rent:{key}"),
        ),
    ] {
        ledger::transfer(
            &mut *conn,
            &TransferRequest {
                kind,
                idempotency_key: k,
                created_by: None,
                memo: None,
                from,
                to,
                amount: price,
            },
            max,
        )
        .await
        .unwrap();
    }
    let transfer = accounts::find_transfer(&mut *conn, &format!("test:rent:{key}"))
        .await
        .unwrap()
        .unwrap();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let end = now + Duration::days(days);
    let id = Uuid::now_v7();
    rentals::insert(
        &mut *conn,
        &NewRental {
            id,
            x,
            y,
            renter_id: renter,
            listing_id: listing,
            start: now,
            end,
            blocked_until: end + Duration::days(3),
            price,
            transfer_id: transfer.id,
        },
    )
    .await?;
    Ok(id)
}

/// A listing with `images` that is on no tile (a draft or archived listing).
pub async fn draft_listing(pool: &PgPool, owner: Uuid, title: &str, images: &[Uuid]) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, $3)",
        id,
        owner,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (pos, image) in (0i32..).zip(images) {
        sqlx::query!(
            "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, $2, $3)",
            id,
            pos,
            image
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    id
}

/// Moves every rental `days` into the past (the clock cannot be changed, so time travels this way).
pub async fn age_rentals(pool: &PgPool, days: i32) {
    sqlx::query!(
        "UPDATE rentals SET period = tstzrange(lower(period) - make_interval(days => $1),
                                             upper(period) - make_interval(days => $1)),
                            blocking_period = tstzrange(lower(blocking_period) - make_interval(days => $1),
                                                        upper(blocking_period) - make_interval(days => $1))",
        days
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Edits a listing's title the way a writer would: bump `rev` and the chunk, queue jobs.
pub async fn retitle(pool: &PgPool, listing: Uuid, title: &str, coord: ChunkCoord) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET title = $2, rev = rev + 1, updated_at = now() WHERE id = $1",
        listing,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    chunks::bump(&mut *tx, &[coord], 1).await.unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Listing, &listing.to_string())
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Chunk, &coord.key())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

pub async fn pending_jobs(pool: &PgPool) -> i64 {
    sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM publish_jobs"#)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Makes every backed-off job due now.
pub async fn make_jobs_due(pool: &PgPool) {
    sqlx::query!("UPDATE publish_jobs SET run_after = now()")
        .execute(pool)
        .await
        .unwrap();
}
