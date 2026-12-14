//! Database invariants and repositories for the world, chunks, images, listings and the outbox
//! (migrations 0002–0005).
#![allow(clippy::unwrap_used)]

mod common;

use baldosa_api::{
    config::Config,
    db::MIGRATOR,
    repo::{
        chunks,
        publish_jobs::{self, JobKind},
        world,
    },
};
use baldosa_core::grid::{ChunkCoord, Edge, GridError, WorldBounds};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn world_is_a_single_row_containing_the_origin(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let second =
        sqlx::query!("INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (2, 0, 0, 0, 0)")
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(sqlstate(&second).as_deref(), Some(CHECK_VIOLATION));
    sqlx::query!("DELETE FROM world")
        .execute(&pool)
        .await
        .unwrap();
    let off_origin =
        sqlx::query!("INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (1, 1, 5, 0, 0)")
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(sqlstate(&off_origin).as_deref(), Some(CHECK_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_world_never_shrinks(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let err = sqlx::query!("UPDATE world SET max_x = 6")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    sqlx::query!("UPDATE world SET max_x = 9")
        .execute(&pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ensure_creates_the_world_once_and_queues_a_publish(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let config = Config::defaults().unwrap();
    assert!(world::ensure_from_config(&pool, &config).await.unwrap());
    assert!(!world::ensure_from_config(&pool, &config).await.unwrap());
    let w = world::get(&pool).await.unwrap().unwrap();
    assert_eq!(w.bounds, WorldBounds::new(-8, 7, -8, 7).unwrap());
    assert_eq!(w.version, 1);
    assert_eq!(pending_jobs(&pool).await, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn growth_records_history_bumps_the_version_and_queues_world(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let limits = world::growth_limits(&Config::defaults().unwrap());
    let mut tx = pool.begin().await.unwrap();
    let (before, after) = world::grow(
        &mut tx,
        &[(Edge::East, 8), (Edge::South, 4), (Edge::North, 0)],
        &limits,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(before, WorldBounds::new(-8, 7, -8, 7).unwrap());
    assert_eq!(after, WorldBounds::new(-8, 15, -8, 11).unwrap());
    let w = world::get(&pool).await.unwrap().unwrap();
    assert_eq!((w.bounds, w.version), (after, 2));
    let changes = sqlx::query!(r#"SELECT after AS "after!" FROM world_changes"#)
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].after["max_x"], 15);
    let job = sqlx::query!("SELECT kind, key FROM publish_jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((job.kind.as_str(), job.key.as_str()), ("world", ""));

    let mut tx = pool.begin().await.unwrap();
    let too_big = world::grow(&mut tx, &[(Edge::West, 257)], &limits, None).await;
    assert!(matches!(
        too_big,
        Err(world::WorldError::Grid(GridError::GrowthTooLarge { .. }))
    ));
    let nothing = world::grow(&mut tx, &[(Edge::West, 0)], &limits, None).await;
    assert!(matches!(
        nothing,
        Err(world::WorldError::Grid(GridError::ZeroGrowth))
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn chunk_bumps_create_increment_and_respect_a_floor(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let a = ChunkCoord { cx: 0, cy: -1 };
    let b = ChunkCoord { cx: -1, cy: 0 };
    chunks::bump(&pool, &[a, a], 1).await.unwrap();
    assert_eq!(chunks::state(&pool, a).await.unwrap().unwrap().version, 1);
    chunks::bump(&pool, &[a], 1).await.unwrap();
    chunks::bump(&pool, &[b], 40).await.unwrap();
    assert_eq!(chunks::state(&pool, a).await.unwrap().unwrap().version, 2);
    assert_eq!(chunks::state(&pool, b).await.unwrap().unwrap().version, 40);
    chunks::bump(&pool, &[a, b], 10).await.unwrap();
    assert_eq!(chunks::state(&pool, a).await.unwrap().unwrap().version, 10);
    assert_eq!(chunks::state(&pool, b).await.unwrap().unwrap().version, 41);

    // The published version can never run ahead of the version.
    let err = sqlx::query!("UPDATE chunks SET published_version = 99 WHERE cx = 0 AND cy = -1")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ready_images_need_an_accent_and_failed_ones_a_reason(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let owner = user(&pool, "Ana").await;
    let no_accent = sqlx::query!(
        "INSERT INTO images (id, owner_id, status, ready_at) VALUES ($1, $2, 'ready', now())",
        Uuid::now_v7(),
        owner
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&no_accent).as_deref(), Some(CHECK_VIOLATION));
    let no_reason = sqlx::query!(
        "INSERT INTO images (id, owner_id, status) VALUES ($1, $2, 'failed')",
        Uuid::now_v7(),
        owner
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&no_reason).as_deref(), Some(CHECK_VIOLATION));
    let lower_case = sqlx::query!(
        "INSERT INTO images (id, owner_id, accent_color) VALUES ($1, $2, '#3b82f6')",
        Uuid::now_v7(),
        owner
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&lower_case).as_deref(), Some(CHECK_VIOLATION));
    ready_image(&pool, owner, "#3B82F6").await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn listings_need_a_tile_image_at_commit(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let owner = user(&pool, "Ana").await;
    let image = ready_image(&pool, owner, "#3B82F6").await;

    // No position 0 at commit: refused by the deferred trigger.
    let mut tx = pool.begin().await.unwrap();
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, 'x')",
        id,
        owner
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let err = tx.commit().await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));

    // With position 0 in the same transaction: fine.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, 'x')",
        id,
        owner
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 0, $2)",
        id,
        image
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Removing the tile image is refused; deleting the listing (cascade) is fine.
    let err = sqlx::query!("DELETE FROM listing_images WHERE listing_id = $1", id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    sqlx::query!("DELETE FROM listings WHERE id = $1", id)
        .execute(&pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn listing_images_belong_to_the_listing_owner(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let ana = user(&pool, "Ana").await;
    let ben = user(&pool, "Ben").await;
    let ana_image = ready_image(&pool, ana, "#3B82F6").await;
    let ben_image = ready_image(&pool, ben, "#F59E0B").await;
    let listing = placed_listing(&pool, ana, "Ana's bakery", &[ana_image], (0, 0)).await;
    let err = sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 1, $2)",
        listing,
        ben_image
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    let dup = sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 1, $2)",
        listing,
        ana_image
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&dup).as_deref(), Some(UNIQUE_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_a_user_removes_their_content_but_tile_images_stay_required(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let tile = ready_image(&pool, ana, "#3B82F6").await;
    let detail = ready_image(&pool, ana, "#F59E0B").await;
    // A listing on no tile: users who rented (paid) keep their ledger rows and cannot be deleted.
    let listing = draft_listing(&pool, ana, "Ana's bakery", &[tile, detail]).await;

    // A detail image can go; the tile image cannot (the listing would have no position 0).
    sqlx::query!("DELETE FROM images WHERE id = $1", detail)
        .execute(&pool)
        .await
        .unwrap();
    let err = sqlx::query!("DELETE FROM images WHERE id = $1", tile)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));

    sqlx::query!("DELETE FROM users WHERE id = $1", ana)
        .execute(&pool)
        .await
        .unwrap();
    let left = sqlx::query_scalar!(
        r#"SELECT (SELECT COUNT(*) FROM listings WHERE id = $1)
                + (SELECT COUNT(*) FROM images) AS "n!""#,
        listing
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_tile_holds_one_listing_and_a_listing_one_tile(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let i1 = ready_image(&pool, ana, "#3B82F6").await;
    let i2 = ready_image(&pool, ana, "#F59E0B").await;
    let l1 = placed_listing(&pool, ana, "One", &[i1], (1, 1)).await;
    let l2 = draft_listing(&pool, ana, "Two", &[i2]).await;
    // The tile is taken (blocking periods overlap): exclusion violation.
    let mut tx = pool.begin().await.unwrap();
    let same_tile = try_rent_tile(&mut tx, ana, Some(l2), (1, 1), 7)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&same_tile).as_deref(), Some(EXCLUSION_VIOLATION));
    drop(tx);
    // The listing is already on a live rental: unique violation.
    let mut tx = pool.begin().await.unwrap();
    let same_listing = try_rent_tile(&mut tx, ana, Some(l1), (2, 2), 7)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&same_listing).as_deref(), Some(UNIQUE_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn public_tiles_show_only_visible_ready_listings_inside_the_world(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let tile = ready_image(&pool, ana, "#3B82F6").await;
    let detail = ready_image(&pool, ana, "#F59E0B").await;
    let shown = placed_listing(&pool, ana, "Shown", &[tile, detail], (3, -5)).await;

    let rows = chunks::tiles_in(&pool, (-32, -32, 31, 31)).await.unwrap();
    assert_eq!(rows.len(), 1);
    let t = &rows[0];
    assert_eq!((t.x, t.y, t.listing_id, t.rev), (3, -5, shown, 1));
    assert_eq!(t.accent, "#3B82F6");
    assert_eq!(t.tile_image_id, tile);
    assert_eq!(t.image_ids, vec![tile, detail]);
    assert_eq!(t.owner_display_name, "Ana");
    assert_eq!(t.published_rev, None);

    // The listing's own colour overrides the image's.
    sqlx::query!(
        "UPDATE listings SET accent_color = '#111111' WHERE id = $1",
        shown
    )
    .execute(&pool)
    .await
    .unwrap();
    let t = chunks::tile_of_listing(&pool, shown)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(t.accent, "#111111");

    // Hidden listings, suspended owners and tiles outside the world are not shown.
    sqlx::query!(
        "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
        shown
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        chunks::tile_of_listing(&pool, shown)
            .await
            .unwrap()
            .is_none()
    );
    sqlx::query!(
        "UPDATE listings SET moderation = 'visible' WHERE id = $1",
        shown
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!("UPDATE users SET status = 'suspended' WHERE id = $1", ana)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        chunks::tile_of_listing(&pool, shown)
            .await
            .unwrap()
            .is_none()
    );
    sqlx::query!("UPDATE users SET status = 'active' WHERE id = $1", ana)
        .execute(&pool)
        .await
        .unwrap();
    let outside = ready_image(&pool, ana, "#22C55E").await;
    let far = placed_listing(&pool, ana, "Far", &[outside], (20, 20)).await;
    assert!(chunks::tile_of_listing(&pool, far).await.unwrap().is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn outbox_keys_are_validated(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    for (kind, key) in [
        ("chunk", "0;1"),
        ("listing", "not-a-uuid"),
        ("world", "x"),
        ("nope", ""),
    ] {
        let err = sqlx::query!(
            "INSERT INTO publish_jobs (kind, key) VALUES ($1, $2)",
            kind,
            key
        )
        .execute(&pool)
        .await
        .unwrap_err();
        assert_eq!(
            sqlstate(&err).as_deref(),
            Some(CHECK_VIOLATION),
            "{kind} {key}"
        );
    }
    publish_jobs::enqueue(&pool, JobKind::Chunk, "-1,0")
        .await
        .unwrap();
    publish_jobs::enqueue_many(
        &pool,
        JobKind::Listing,
        &[Uuid::now_v7().to_string(), Uuid::now_v7().to_string()],
    )
    .await
    .unwrap();
    assert_eq!(pending_jobs(&pool).await, 3);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn claimed_jobs_are_skipped_by_other_publishers(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    for key in ["0,0", "1,0", "2,0"] {
        publish_jobs::enqueue(&pool, JobKind::Chunk, key)
            .await
            .unwrap();
    }
    let mut first = pool.begin().await.unwrap();
    let a = publish_jobs::claim(&mut first, 2).await.unwrap();
    let mut second = pool.begin().await.unwrap();
    let b = publish_jobs::claim(&mut second, 10).await.unwrap();
    assert_eq!(
        a.iter().map(|j| j.key.as_str()).collect::<Vec<_>>(),
        ["0,0", "1,0"]
    );
    assert_eq!(
        b.iter().map(|j| j.key.as_str()).collect::<Vec<_>>(),
        ["2,0"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn failures_back_off_exponentially_up_to_the_cap(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    publish_jobs::enqueue(&pool, JobKind::World, "")
        .await
        .unwrap();
    let mut delays = Vec::new();
    for _ in 0..5 {
        let mut tx = pool.begin().await.unwrap();
        let ids: Vec<i64> = sqlx::query_scalar!("SELECT id FROM publish_jobs")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        publish_jobs::fail(&mut tx, &ids, "boom", 2, 10)
            .await
            .unwrap();
        let delay = sqlx::query_scalar!(
            r#"SELECT EXTRACT(EPOCH FROM run_after - now())::float8 AS "d!" FROM publish_jobs"#
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        delays.push(delay.round() as i64);
    }
    assert_eq!(delays, vec![2, 4, 8, 10, 10]);
    let status = publish_jobs::status(&pool).await.unwrap();
    assert_eq!(
        (status.pending, status.failing, status.max_attempts),
        (1, 1, 5)
    );
    assert_eq!(status.last_error.as_deref(), Some("boom"));
    // Not due yet: nothing to claim.
    let mut tx = pool.begin().await.unwrap();
    assert!(publish_jobs::claim(&mut tx, 10).await.unwrap().is_empty());
}
