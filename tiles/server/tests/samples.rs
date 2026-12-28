//! `baldosa tiles admin samples put|remove` (`tiles/docs/samples.md`) against real Postgres and a bucket
//! in memory.
#![allow(clippy::unwrap_used)]

mod common;

use sqlx::PgPool;
use tiles::{
    config::Config,
    db::MIGRATOR,
    published::{ChunkDocument, WorldDocument},
    publisher::Publisher,
    samples,
    storage::{MemoryStore, ObjectStore},
};
use uuid::Uuid;

fn config() -> Config {
    let mut config = Config::defaults().unwrap();
    config.coins.welcome_bonus = 0;
    config.pricing.first_tile_days = 0;
    // Small pictures: drawing them is tested on its own.
    config.limits.images.variant_sizes_px = vec![4, 8, 16];
    config
}

/// Every tile on the published wall, and the world's bounds.
async fn wall(store: &MemoryStore) -> (WorldDocument, ChunkTiles) {
    let world: WorldDocument =
        serde_json::from_slice(&store.get("world.json").await.unwrap().unwrap()).unwrap();
    let mut tiles = Vec::new();
    for (key, version) in &world.chunks {
        let key = format!("c/{}/v{version}.json", key.replace(',', "_"));
        let chunk: ChunkDocument =
            serde_json::from_slice(&store.get(&key).await.unwrap().unwrap()).unwrap();
        tiles.extend(
            chunk
                .tiles
                .into_iter()
                .map(|t| (t.x, t.y, t.listing, t.image)),
        );
    }
    (world, tiles)
}
type ChunkTiles = Vec<(i32, i32, Uuid, Uuid)>;

async fn count(pool: &PgPool) -> (i64, i64, i64, i64) {
    let r = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM rentals) AS "rentals!", (SELECT count(*) FROM listings) AS "listings!",
                  (SELECT count(*) FROM images) AS "images!", (SELECT count(*) FROM pass_grants) AS "grants!""#
    )
    .fetch_one(pool)
    .await
    .unwrap();
    (r.rentals, r.listings, r.images, r.grants)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn samples_fill_a_square_wall_and_go_again(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    common::world(&pool).await;
    let (config, store) = (config(), MemoryStore::new());

    let put = samples::put(&pool, store.clone(), &config, 400)
        .await
        .unwrap();
    assert!(put.created);
    let (world, tiles) = wall(&store).await;
    let b = &world.bounds;
    assert_eq!((b.min_x, b.max_x, b.min_y, b.max_y), (-32, 31, -32, 31));
    assert_eq!(tiles.len(), put.tiles);
    assert_eq!(put.tiles, samples::scene().len());
    for (_, _, _, image) in &tiles {
        for size in [4, 8, 16] {
            let key = format!("i/{image}/{size}.webp");
            assert!(store.get(&key).await.unwrap().is_some(), "{key}");
        }
    }

    // Again: nothing new, only published.
    let before = count(&pool).await;
    let again = samples::put(&pool, store.clone(), &config, 400)
        .await
        .unwrap();
    assert!(!again.created);
    assert_eq!(count(&pool).await, before);

    assert_eq!(samples::remove(&pool, &config).await.unwrap(), put.tiles);
    assert_eq!(count(&pool).await, (0, 0, 0, 0));
    assert_eq!(samples::remove(&pool, &config).await.unwrap(), 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn samples_leave_other_peoples_tiles_alone(pool: PgPool) {
    common::world(&pool).await;
    let (config, store) = (config(), MemoryStore::new());
    bus::migrate(&pool).await.unwrap();
    let ana = common::user(&pool, "ana").await;
    let picture = common::ready_image(&pool, ana, "#112233").await;
    // A tile that the samples would take.
    let spot = samples::scene()
        .into_iter()
        .find(|t| (-8..8).contains(&t.x) && (-8..8).contains(&t.y))
        .unwrap();
    let hers = common::placed_listing(&pool, ana, "Hers", &[picture], (spot.x, spot.y)).await;

    let put = samples::put(&pool, store.clone(), &config, 400)
        .await
        .unwrap();
    assert_eq!(put.tiles, samples::scene().len() - 1);
    let (_, tiles) = wall(&store).await;
    let there = tiles
        .iter()
        .find(|t| (t.0, t.1) == (spot.x, spot.y))
        .unwrap();
    assert_eq!(there.2, hers);

    samples::remove(&pool, &config).await.unwrap();
    // Every sample is asked off the wall, and hers is not (delivering thousands of messages one by one is
    // the publisher's own tests' business, so the wall is rebuilt at once here).
    let (mut unpublished, mut purged) = (0, 0);
    for (topic, listing) in common::queued_publishes(&pool).await {
        assert!(!(topic == "unpublish_listing" && listing == hers.to_string()));
        unpublished += usize::from(topic == "unpublish_listing");
        purged += usize::from(topic == "purge_image");
    }
    assert_eq!((unpublished, purged), (put.tiles, put.pictures));
    Publisher::new(pool.clone(), store.clone(), &config)
        .rebuild_all()
        .await
        .unwrap();
    let (_, tiles) = wall(&store).await;
    assert_eq!(tiles.iter().map(|t| t.2).collect::<Vec<_>>(), [hers]);
    let (rentals, listings, images, _) = count(&pool).await;
    assert_eq!((rentals, listings, images), (1, 1, 1));
}
