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
    sqlx::query!(
        "INSERT INTO seed_placements (x, y, listing_id) VALUES ($1, $2, $3)",
        x,
        y,
        id
    )
    .execute(&mut *tx)
    .await
    .unwrap();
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
