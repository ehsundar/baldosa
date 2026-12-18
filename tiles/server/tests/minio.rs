//! End to end against the local MinIO (`just infra-up`): `baldosa tiles seed` + the publisher write real
//! objects with the documented headers (`tiles/docs/published-content.md` §2).
//!
//! Each test uses its own throw-away bucket, so it never touches `baldosa-public`. When MinIO is not
//! reachable the test is skipped with a note; set `REQUIRE_MINIO_TESTS=1` (CI with MinIO) to make
//! that a failure instead.
#![allow(clippy::unwrap_used)]

use sqlx::PgPool;
use tiles::{
    config::Config,
    db::MIGRATOR,
    published::{ChunkDocument, ListingDocument, WorldDocument},
    seed::{self, SeedOptions},
    storage::{
        CACHE_IMMUTABLE, CACHE_MUTABLE, JSON, ObjectMeta, ObjectStore, S3Bucket, Storage, WEBP,
    },
};
use uuid::Uuid;

/// A fresh bucket on the local MinIO, or `None` (skip) when MinIO is unreachable.
async fn test_bucket(storage: &Storage) -> Option<(String, S3Bucket)> {
    let name = format!("baldosa-test-{}", Uuid::now_v7().simple());
    match storage.create_bucket(&name).await {
        Ok(bucket) => Some((name, bucket)),
        Err(err) => {
            assert!(
                std::env::var("REQUIRE_MINIO_TESTS").as_deref() != Ok("1"),
                "MinIO is required but unreachable: {err}"
            );
            eprintln!("skipping: MinIO not reachable ({err}); run `just infra-up`");
            None
        }
    }
}

async fn meta(bucket: &S3Bucket, key: &str) -> ObjectMeta {
    bucket
        .head(key)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("missing object {key}"))
}

async fn json<T: serde::de::DeserializeOwned>(bucket: &S3Bucket, key: &str) -> T {
    serde_json::from_slice(&bucket.get(key).await.unwrap().unwrap()).unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn seed_and_publish_to_minio(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let config = Config::defaults().unwrap();
    let storage = Storage::new(&config.storage);
    let Some((name, bucket)) = test_bucket(&storage).await else {
        return;
    };
    let options = SeedOptions {
        width: 40,
        height: 40,
        members: 3,
        listings: 12,
        reset: false,
        rng_seed: 7,
    };
    let report = seed::run(&pool, bucket.clone(), &config, options)
        .await
        .unwrap();
    assert!(report.created);
    assert_eq!(report.listings, 12);
    assert_eq!(report.image_objects, report.images * 3);

    // world.json: mutable, short cache.
    let world_meta = meta(&bucket, "world.json").await;
    assert_eq!(world_meta.content_type.as_deref(), Some(JSON));
    assert_eq!(world_meta.cache_control.as_deref(), Some(CACHE_MUTABLE));
    let world: WorldDocument = json(&bucket, "world.json").await;
    assert_eq!((world.bounds.min_x, world.bounds.max_x), (-20, 19));
    assert!(!world.chunks.is_empty());

    // Every reference resolves, with immutable headers.
    let mut tiles = 0;
    for (key, version) in &world.chunks {
        let (cx, cy) = key.split_once(',').unwrap();
        let chunk_key = format!("c/{cx}_{cy}/v{version}.json");
        let m = meta(&bucket, &chunk_key).await;
        assert_eq!(m.content_type.as_deref(), Some(JSON));
        assert_eq!(m.cache_control.as_deref(), Some(CACHE_IMMUTABLE));
        let chunk: ChunkDocument = json(&bucket, &chunk_key).await;
        for tile in &chunk.tiles {
            tiles += 1;
            for size in [64, 256, 1024] {
                let m = meta(&bucket, &format!("i/{}/{size}.webp", tile.image)).await;
                assert_eq!(m.content_type.as_deref(), Some(WEBP));
                assert_eq!(m.cache_control.as_deref(), Some(CACHE_IMMUTABLE));
                assert!(m.size > 0);
            }
            let detail: ListingDocument =
                json(&bucket, &format!("l/{}/r{}.json", tile.listing, tile.rev)).await;
            assert_eq!(detail.images[0], tile.image);
            assert_eq!((detail.tile.x, detail.tile.y), (tile.x, tile.y));
            // The pre-built public tile sheet sits beside it (docs/13 §4).
            let sheet_key = format!("l/{}/r{}.bui-1.json", tile.listing, tile.rev);
            let m = meta(&bucket, &sheet_key).await;
            assert_eq!(m.content_type.as_deref(), Some(JSON));
            assert_eq!(m.cache_control.as_deref(), Some(CACHE_IMMUTABLE));
            let sheet: bui::Screen = json(&bucket, &sheet_key).await;
            assert_eq!(sheet.route, format!("/tile/{}/{}", tile.x, tile.y));
        }
    }
    assert_eq!(tiles, 12);

    // Re-running leaves the data alone; --reset recreates it with higher chunk versions.
    let again = seed::run(&pool, bucket.clone(), &config, options)
        .await
        .unwrap();
    assert!(!again.created);
    let reset = SeedOptions {
        reset: true,
        ..options
    };
    seed::run(&pool, bucket.clone(), &config, reset)
        .await
        .unwrap();
    let after: WorldDocument = json(&bucket, "world.json").await;
    assert!(
        after.chunks.values().min() > world.chunks.values().max(),
        "{:?} then {:?}",
        world.chunks,
        after.chunks
    );

    storage.delete_bucket(&name).await.unwrap();
}
