//! The `world` row (bounds + version) and its growth history.

use serde_json::json;
use sqlx::{PgConnection, PgExecutor, PgPool};
use tiles_core::grid::{Edge, GridError, GrowthLimits, WorldBounds};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::publisher::Queue;

/// The world row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct World {
    pub bounds: WorldBounds,
    pub version: i64,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, thiserror::Error)]
pub enum WorldError {
    #[error("the world has not been created yet")]
    Missing,
    #[error(transparent)]
    Grid(#[from] GridError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn bounds(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> Result<WorldBounds, WorldError> {
    Ok(WorldBounds::new(min_x, max_x, min_y, max_y)?)
}

pub async fn get(db: impl PgExecutor<'_>) -> Result<Option<World>, WorldError> {
    let row = sqlx::query!(
        "SELECT min_x, max_x, min_y, max_y, version, updated_at FROM world WHERE id = 1"
    )
    .fetch_optional(db)
    .await?;
    row.map(|r| {
        Ok(World {
            bounds: bounds(r.min_x, r.max_x, r.min_y, r.max_y)?,
            version: r.version,
            updated_at: r.updated_at,
        })
    })
    .transpose()
}

/// Creates the world with `initial` bounds if it does not exist yet (and queues its first publish).
/// Returns `true` if it was created.
pub async fn ensure(
    pool: &PgPool,
    config: &crate::config::Config,
    initial: WorldBounds,
) -> Result<bool, WorldError> {
    let mut tx = pool.begin().await?;
    let created = sqlx::query!(
        "INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (1, $1, $2, $3, $4)
         ON CONFLICT (id) DO NOTHING",
        initial.min_x(),
        initial.max_x(),
        initial.min_y(),
        initial.max_y()
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if created {
        Queue::new(&config.limits.bus)
            .world(&mut tx, world_debounce(config))
            .await?;
    }
    tx.commit().await?;
    Ok(created)
}

/// Creates the world from `[world]` config if none exists yet (on `serve` and admin commands).
pub async fn ensure_from_config(
    pool: &PgPool,
    config: &crate::config::Config,
) -> Result<bool, WorldError> {
    let initial = WorldBounds::centred(
        std::num::NonZeroU32::new(config.world.initial_width).ok_or(GridError::TooLarge)?,
        std::num::NonZeroU32::new(config.world.initial_height).ok_or(GridError::TooLarge)?,
        &growth_limits(config),
    )?;
    ensure(pool, config, initial).await
}

/// How long `world.json` requests are coalesced (`publisher.world_debounce_secs`).
fn world_debounce(config: &crate::config::Config) -> std::time::Duration {
    std::time::Duration::from_secs(config.publisher.world_debounce_secs)
}

/// `[limits.world]` as the grid's growth limits.
pub fn growth_limits(config: &crate::config::Config) -> GrowthLimits {
    let w = &config.limits.world;
    GrowthLimits {
        max_width: w.max_width,
        max_height: w.max_height,
        grow_per_edge_max: w.grow_per_edge_max,
    }
}

/// Grows the world edge by edge (each edge within `limits`), records the change and queues a
/// `world` publish, all in the caller's transaction. Returns `(before, after)`.
pub async fn grow(
    config: &crate::config::Config,
    conn: &mut PgConnection,
    growth: &[(Edge, u32)],
    limits: &GrowthLimits,
    admin_id: Option<Uuid>,
) -> Result<(WorldBounds, WorldBounds), WorldError> {
    let row = sqlx::query!("SELECT min_x, max_x, min_y, max_y FROM world WHERE id = 1 FOR UPDATE")
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(WorldError::Missing)?;
    let before = bounds(row.min_x, row.max_x, row.min_y, row.max_y)?;
    let mut after = before;
    for &(edge, by) in growth.iter().filter(|(_, by)| *by > 0) {
        after = after.grow(edge, by, limits)?;
    }
    if after == before {
        return Err(GridError::ZeroGrowth.into());
    }
    set_bounds(&mut *conn, after).await?;
    sqlx::query!(
        "INSERT INTO world_changes (admin_id, before, after) VALUES ($1, $2, $3)",
        admin_id,
        bounds_json(before),
        bounds_json(after)
    )
    .execute(&mut *conn)
    .await?;
    Queue::new(&config.limits.bus)
        .world(conn, world_debounce(config))
        .await?;
    Ok((before, after))
}

/// Writes new bounds and bumps the version. The database refuses shrinking.
pub async fn set_bounds(db: impl PgExecutor<'_>, b: WorldBounds) -> Result<(), WorldError> {
    let updated = sqlx::query!(
        "UPDATE world SET min_x = $1, max_x = $2, min_y = $3, max_y = $4,
                          version = version + 1, updated_at = now()
         WHERE id = 1",
        b.min_x(),
        b.max_x(),
        b.min_y(),
        b.max_y()
    )
    .execute(db)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(WorldError::Missing);
    }
    Ok(())
}

fn bounds_json(b: WorldBounds) -> serde_json::Value {
    json!({ "min_x": b.min_x(), "max_x": b.max_x(), "min_y": b.min_y(), "max_y": b.max_y() })
}
