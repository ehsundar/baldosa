//! Chunk versions (`chunks`) and the occupied tiles the publisher reads (`public_tiles` view).

use std::collections::BTreeSet;

use sqlx::{PgConnection, PgExecutor};
use tiles_core::grid::{ChunkCoord, chunk_of};
use time::OffsetDateTime;
use uuid::Uuid;

/// Version state of one chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkState {
    pub version: i64,
    pub published_version: Option<i64>,
}

/// Bumps the version of every given chunk (creating rows at `min_version`), in the caller's
/// transaction, and returns the new versions. New versions are at least `min_version`, so a fresh
/// database can continue numbering above versions already in the bucket (seed). Pass `1` normally.
pub async fn bump(
    db: impl PgExecutor<'_>,
    coords: &[ChunkCoord],
    min_version: i64,
) -> Result<Vec<(ChunkCoord, i64)>, sqlx::Error> {
    if coords.is_empty() {
        return Ok(Vec::new());
    }
    let cxs: Vec<i32> = coords.iter().map(|c| c.cx).collect();
    let cys: Vec<i32> = coords.iter().map(|c| c.cy).collect();
    let rows = sqlx::query!(
        "INSERT INTO chunks (cx, cy, version)
         SELECT DISTINCT cx, cy, GREATEST($3::bigint, 1) FROM UNNEST($1::int[], $2::int[]) AS t (cx, cy)
         ON CONFLICT (cx, cy) DO UPDATE SET version = GREATEST(chunks.version + 1, $3::bigint)
         RETURNING cx, cy, version",
        &cxs,
        &cys,
        min_version
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| (ChunkCoord { cx: r.cx, cy: r.cy }, r.version))
        .collect())
}

/// Bumps every chunk's version to at least `min_version` (full rebuild: every chunk document gets a
/// key never used before, even one above the database's versions after a restore). Returns every chunk.
pub async fn bump_all(
    db: impl PgExecutor<'_>,
    min_version: i64,
) -> Result<Vec<ChunkCoord>, sqlx::Error> {
    let rows = sqlx::query!(
        "UPDATE chunks SET version = GREATEST(version + 1, $1) RETURNING cx, cy",
        min_version
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| ChunkCoord { cx: r.cx, cy: r.cy })
        .collect())
}

pub async fn state(
    db: impl PgExecutor<'_>,
    coord: ChunkCoord,
) -> Result<Option<ChunkState>, sqlx::Error> {
    sqlx::query_as!(
        ChunkState,
        "SELECT version, published_version FROM chunks WHERE cx = $1 AND cy = $2",
        coord.cx,
        coord.cy
    )
    .fetch_optional(db)
    .await
}

/// Records that `c/{cx}_{cy}/v{version}.json` (with `tiles` tiles, shown or taken) is in the bucket. Never moves the
/// published version backwards.
pub async fn mark_published(
    db: impl PgExecutor<'_>,
    coord: ChunkCoord,
    version: i64,
    tiles: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE chunks SET published_version = $3, published_tiles = $4
         WHERE cx = $1 AND cy = $2 AND (published_version IS NULL OR published_version <= $3)",
        coord.cx,
        coord.cy,
        version,
        tiles
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Published, non-empty chunks for `world.json`: `(coord, published_version)`.
pub async fn published_non_empty(
    db: impl PgExecutor<'_>,
) -> Result<Vec<(ChunkCoord, i64)>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT cx, cy, published_version AS "version!" FROM chunks
           WHERE published_version IS NOT NULL AND published_tiles > 0
           ORDER BY cy, cx"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| (ChunkCoord { cx: r.cx, cy: r.cy }, r.version))
        .collect())
}

/// Every chunk that has ever held content.
pub async fn all(db: impl PgExecutor<'_>) -> Result<Vec<ChunkCoord>, sqlx::Error> {
    let rows = sqlx::query!("SELECT cx, cy FROM chunks ORDER BY cy, cx")
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| ChunkCoord { cx: r.cx, cy: r.cy })
        .collect())
}

/// One occupied tile with everything its chunk entry and tile-detail document need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicTile {
    pub x: i32,
    pub y: i32,
    pub listing_id: Uuid,
    pub rev: i32,
    pub published_rev: Option<i32>,
    pub title: String,
    pub description: String,
    pub link_url: Option<String>,
    pub contact: Option<String>,
    pub accent: String,
    pub tile_image_id: Uuid,
    pub image_ids: Vec<Uuid>,
    pub owner_display_name: String,
    pub owner_avatar_url: Option<String>,
    pub rented_until: Option<OffsetDateTime>,
}

/// Occupied tiles with `x0 ≤ x ≤ x1`, `y0 ≤ y ≤ y1`, ordered by `y` then `x`.
pub async fn tiles_in(
    db: impl PgExecutor<'_>,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
) -> Result<Vec<PublicTile>, sqlx::Error> {
    sqlx::query_as!(
        PublicTile,
        r#"SELECT x AS "x!", y AS "y!", listing_id AS "listing_id!", rev AS "rev!", published_rev,
                  title AS "title!", description AS "description!", link_url, contact,
                  accent AS "accent!", tile_image_id AS "tile_image_id!", image_ids AS "image_ids!",
                  owner_display_name AS "owner_display_name!", owner_avatar_url, rented_until
           FROM public_tiles
           WHERE x BETWEEN $1 AND $3 AND y BETWEEN $2 AND $4
           ORDER BY y, x"#,
        x0,
        y0,
        x1,
        y1
    )
    .fetch_all(db)
    .await
}

/// Tiles in the same range that show nothing but cannot be rented: paid for or in their grace window,
/// and not in `public_tiles`. Ordered by `y` then `x`.
pub async fn taken_in(
    db: impl PgExecutor<'_>,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
) -> Result<Vec<(i32, i32)>, sqlx::Error> {
    let rows = sqlx::query!(
        "SELECT r.x, r.y FROM rentals r
         JOIN world w ON r.x BETWEEN w.min_x AND w.max_x AND r.y BETWEEN w.min_y AND w.max_y
         WHERE r.x BETWEEN $1 AND $3 AND r.y BETWEEN $2 AND $4
           AND r.status IN ('active', 'grace') AND r.blocking_period @> now()
           AND NOT EXISTS (SELECT 1 FROM public_tiles t WHERE t.x = r.x AND t.y = r.y)
         ORDER BY r.y, r.x",
        x0,
        y0,
        x1,
        y1
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.x, r.y)).collect())
}

/// Adds the missing rows of chunks with a live rental. A rental that never showed anything may have none
/// (before v0.1.27 nothing published it); a full rebuild calls this first.
pub async fn add_missing(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    let coords: BTreeSet<ChunkCoord> =
        sqlx::query!("SELECT x, y FROM rentals WHERE status IN ('active', 'grace')")
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .map(|r| chunk_of(r.x, r.y))
            .collect();
    let cxs: Vec<i32> = coords.iter().map(|c| c.cx).collect();
    let cys: Vec<i32> = coords.iter().map(|c| c.cy).collect();
    sqlx::query!(
        "INSERT INTO chunks (cx, cy, version)
         SELECT cx, cy, 1 FROM UNNEST($1::int[], $2::int[]) AS t (cx, cy)
         ON CONFLICT (cx, cy) DO NOTHING",
        &cxs,
        &cys
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// The tile showing `listing`, if it is currently on the wall.
pub async fn tile_of_listing(
    db: impl PgExecutor<'_>,
    listing: Uuid,
) -> Result<Option<PublicTile>, sqlx::Error> {
    sqlx::query_as!(
        PublicTile,
        r#"SELECT x AS "x!", y AS "y!", listing_id AS "listing_id!", rev AS "rev!", published_rev,
                  title AS "title!", description AS "description!", link_url, contact,
                  accent AS "accent!", tile_image_id AS "tile_image_id!", image_ids AS "image_ids!",
                  owner_display_name AS "owner_display_name!", owner_avatar_url, rented_until
           FROM public_tiles
           WHERE listing_id = $1"#,
        listing
    )
    .fetch_optional(db)
    .await
}

/// Records that `l/{listing}/r{rev}.json` is in the bucket (`None` after unpublishing).
pub async fn mark_listing_published(
    db: impl PgExecutor<'_>,
    listing: Uuid,
    rev: Option<i32>,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE listings SET published_rev = $2 WHERE id = $1 AND ($2::int IS NULL OR $2 <= rev)",
        listing,
        rev
    )
    .execute(db)
    .await?;
    Ok(())
}
