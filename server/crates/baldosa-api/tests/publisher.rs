//! The publisher against real Postgres and an in-memory bucket: reference order, coalescing,
//! idempotency (no double publish), retries and unpublishing.
#![allow(clippy::unwrap_used)]

mod common;

use baldosa_api::{
    config::Config,
    db::MIGRATOR,
    published::{ChunkDocument, ListingDocument, WorldDocument},
    publisher::{self, Publisher},
    repo::publish_jobs::{self, JobKind},
    storage::{CACHE_IMMUTABLE, CACHE_MUTABLE, JSON, MemoryStore},
};
use baldosa_core::grid::{ChunkCoord, chunk_of};
use common::*;
use sqlx::PgPool;
use uuid::Uuid;

fn publisher(pool: &PgPool, store: &MemoryStore) -> Publisher<MemoryStore> {
    Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap())
}

fn json<T: serde::de::DeserializeOwned>(store: &MemoryStore, key: &str) -> T {
    serde_json::from_slice(&store.object(key).unwrap_or_else(|| panic!("{key}")).body).unwrap()
}

fn world_doc(store: &MemoryStore) -> WorldDocument {
    json(store, "world.json")
}

/// Two listings in chunk (0,0) and one in chunk (-1,-1).
async fn three_listings(pool: &PgPool) -> (Uuid, Uuid, Uuid) {
    world(pool).await;
    let ana = user(pool, "Ana").await;
    let i1 = ready_image(pool, ana, "#3B82F6").await;
    let i2 = ready_image(pool, ana, "#F59E0B").await;
    let i3 = ready_image(pool, ana, "#22C55E").await;
    let a = placed_listing(pool, ana, "Ana's bakery", &[i1], (3, 1)).await;
    let b = placed_listing(pool, ana, "Lisbon flat", &[i2], (1, 2)).await;
    let c = placed_listing(pool, ana, "Choir", &[i3], (-2, -3)).await;
    (a, b, c)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn publishes_listings_then_chunks_then_world_last(pool: PgPool) {
    let (a, b, c) = three_listings(&pool).await;
    let store = MemoryStore::new();
    let report = publisher(&pool, &store).drain().await.unwrap();
    // 3 listing jobs + 3 chunk jobs (two coalesce into chunk 0,0).
    assert_eq!(report.claimed, 6);
    assert_eq!(report.completed, 6);
    assert_eq!(report.failed, 0);
    assert_eq!(pending_jobs(&pool).await, 0);

    let puts = store.puts();
    assert_eq!(puts.len(), 3 + 2 + 1, "{puts:?}");
    assert_eq!(puts.last().unwrap(), "world.json");
    let first_chunk = puts.iter().position(|k| k.starts_with("c/")).unwrap();
    assert!(
        puts[..first_chunk].iter().all(|k| k.starts_with("l/")),
        "{puts:?}"
    );
    for id in [a, b, c] {
        assert!(puts.contains(&format!("l/{id}/r1.json")));
    }

    let world = world_doc(&store);
    assert_eq!(world.schema, 1);
    assert_eq!(world.world_version, 1);
    assert_eq!((world.bounds.min_x, world.bounds.max_y), (-8, 7));
    assert_eq!(world.chunks.len(), 2);
    assert_eq!(world.chunks["0,0"], 2); // two listings placed: bumped twice
    assert_eq!(world.chunks["-1,-1"], 1);
    assert_eq!(world.bui_baseline, baldosa_ui::BUI_VERSION);

    let chunk: ChunkDocument = json(&store, "c/0_0/v2.json");
    assert_eq!((chunk.cx, chunk.cy, chunk.version), (0, 0, 2));
    // Ordered by y, then x.
    let tiles: Vec<_> = chunk.tiles.iter().map(|t| (t.x, t.y, t.listing)).collect();
    assert_eq!(tiles, vec![(3, 1, a), (1, 2, b)]);
    assert_eq!(chunk.tiles[0].accent, "#3B82F6");
    assert_eq!(chunk.tiles[0].title, "Ana's bakery");

    let detail: ListingDocument = json(&store, &format!("l/{a}/r1.json"));
    assert_eq!((detail.tile.x, detail.tile.y, detail.rev), (3, 1, 1));
    assert_eq!(detail.owner.display_name, "Ana");
    assert_eq!(detail.images.len(), 1);
    assert_eq!(detail.rented_until, None);

    // Headers per docs/13 §2.
    let w = store.object("world.json").unwrap();
    assert_eq!(
        (w.content_type.as_str(), w.cache_control.as_str()),
        (JSON, CACHE_MUTABLE)
    );
    for key in puts.iter().filter(|k| *k != "world.json") {
        let o = store.object(key).unwrap();
        assert_eq!(
            (o.content_type.as_str(), o.cache_control.as_str()),
            (JSON, CACHE_IMMUTABLE)
        );
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn republishing_the_same_versions_writes_nothing_but_world(pool: PgPool) {
    three_listings(&pool).await;
    let store = MemoryStore::new();
    let p = publisher(&pool, &store);
    p.drain().await.unwrap();
    store.clear_puts();

    // Duplicate jobs for already-published versions: no immutable object is rewritten.
    publish_jobs::enqueue(&pool, JobKind::Chunk, "0,0")
        .await
        .unwrap();
    publish_jobs::enqueue(&pool, JobKind::Chunk, "0,0")
        .await
        .unwrap();
    let r = p.drain().await.unwrap();
    assert_eq!((r.claimed, r.completed), (2, 2));
    assert_eq!(store.puts(), vec!["world.json"]);

    // Nothing queued: nothing happens.
    store.clear_puts();
    assert_eq!(p.drain().await.unwrap().claimed, 0);
    assert!(store.puts().is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn edits_publish_new_versions_and_keep_old_ones(pool: PgPool) {
    let (a, _, _) = three_listings(&pool).await;
    let store = MemoryStore::new();
    let p = publisher(&pool, &store);
    p.drain().await.unwrap();
    store.clear_puts();

    // Ten edits in one chunk coalesce into one listing and one chunk publish.
    for i in 0..10 {
        retitle(
            &pool,
            a,
            &format!("Bakery {i}"),
            ChunkCoord { cx: 0, cy: 0 },
        )
        .await;
    }
    let r = p.drain().await.unwrap();
    assert_eq!(r.claimed, 20);
    assert_eq!(
        store.puts(),
        vec![
            format!("l/{a}/r11.json"),
            "c/0_0/v12.json".to_owned(),
            "world.json".to_owned()
        ]
    );
    let chunk: ChunkDocument = json(&store, "c/0_0/v12.json");
    let tile = chunk.tiles.iter().find(|t| t.listing == a).unwrap();
    assert_eq!((tile.title.as_str(), tile.rev), ("Bakery 9", 11));
    assert_eq!(world_doc(&store).chunks["0,0"], 12);
    // Old immutable versions stay for clients holding an older world.json.
    assert!(store.object("c/0_0/v2.json").is_some());
    assert!(store.object(&format!("l/{a}/r1.json")).is_some());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_chunk_job_alone_publishes_the_listing_documents_it_references(pool: PgPool) {
    let (a, b, _) = three_listings(&pool).await;
    sqlx::query!("DELETE FROM publish_jobs WHERE kind = 'listing'")
        .execute(&pool)
        .await
        .unwrap();
    let store = MemoryStore::new();
    publisher(&pool, &store).drain().await.unwrap();
    let puts = store.puts();
    let chunk_at = puts.iter().position(|k| k == "c/0_0/v2.json").unwrap();
    for id in [a, b] {
        let at = puts
            .iter()
            .position(|k| *k == format!("l/{id}/r1.json"))
            .unwrap();
        assert!(at < chunk_at, "{puts:?}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn failed_chunks_retry_and_world_never_references_them(pool: PgPool) {
    three_listings(&pool).await;
    let store = MemoryStore::new();
    store.fail_puts_matching("c/-1_-1/");
    let p = publisher(&pool, &store);
    let r = p.drain().await.unwrap();
    assert_eq!(r.failed, 1);

    // world.json lists only what exists in the bucket.
    let world = world_doc(&store);
    assert_eq!(world.chunks.keys().collect::<Vec<_>>(), vec!["0,0"]);
    let job = sqlx::query!(
        r#"SELECT key, attempts, last_error AS "last_error!", run_after > now() AS "later!" FROM publish_jobs"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (job.key.as_str(), job.attempts, job.later),
        ("-1,-1", 1, true)
    );
    assert!(
        job.last_error.contains("injected failure"),
        "{}",
        job.last_error
    );

    // Backing off: not retried until due.
    assert_eq!(p.drain().await.unwrap().claimed, 0);

    store.heal();
    make_jobs_due(&pool).await;
    let r = p.drain().await.unwrap();
    assert_eq!((r.completed, r.failed), (1, 0));
    assert_eq!(pending_jobs(&pool).await, 0);
    assert_eq!(world_doc(&store).chunks.len(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failed_world_write_keeps_its_jobs(pool: PgPool) {
    three_listings(&pool).await;
    let store = MemoryStore::new();
    store.fail_puts_matching("world.json");
    let p = publisher(&pool, &store);
    let r = p.drain().await.unwrap();
    // Listing jobs are done; chunk jobs wait for world.json.
    assert_eq!((r.completed, r.failed), (3, 3));
    store.heal();
    store.clear_puts();
    make_jobs_due(&pool).await;
    p.drain().await.unwrap();
    // Chunks were already published: only world.json is written.
    assert_eq!(store.puts(), vec!["world.json"]);
    assert_eq!(world_doc(&store).chunks.len(), 2);
    assert_eq!(pending_jobs(&pool).await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unpublishing_removes_listing_objects_and_the_tile(pool: PgPool) {
    let (a, _, c) = three_listings(&pool).await;
    let store = MemoryStore::new();
    let p = publisher(&pool, &store);
    p.drain().await.unwrap();
    assert!(store.object(&format!("l/{c}/r1.json")).is_some());

    // Hide (as moderation will in M4): hidden, chunk bumped, unpublish + chunk queued.
    let coord = chunk_of(-2, -3);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!("UPDATE listings SET moderation = 'hidden' WHERE id = $1", c)
        .execute(&mut *tx)
        .await
        .unwrap();
    baldosa_api::repo::chunks::bump(&mut *tx, &[coord], 1)
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::UnpublishListing, &c.to_string())
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Chunk, &coord.key())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    p.drain().await.unwrap();
    assert!(
        store
            .keys()
            .iter()
            .all(|k| !k.starts_with(&format!("l/{c}/")))
    );
    assert!(store.object(&format!("l/{a}/r1.json")).is_some());
    let empty: ChunkDocument = json(&store, "c/-1_-1/v2.json");
    assert!(empty.tiles.is_empty());
    // Empty chunks are left out of world.json.
    assert_eq!(
        world_doc(&store).chunks.keys().collect::<Vec<_>>(),
        vec!["0,0"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn full_rebuild_rewrites_every_object(pool: PgPool) {
    three_listings(&pool).await;
    let store = MemoryStore::new();
    let p = publisher(&pool, &store);
    p.drain().await.unwrap();
    let before = store.keys();

    // A bucket accident: everything is gone.
    let fresh = MemoryStore::new();
    let queued = publisher::enqueue_full_rebuild(&pool).await.unwrap();
    assert_eq!(queued, 3); // two chunks + world
    let r = publisher(&pool, &fresh).drain().await.unwrap();
    assert_eq!(r.failed, 0);
    assert_eq!(fresh.keys(), before);
    assert_eq!(fresh.puts().last().unwrap(), "world.json");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn world_growth_republishes_world_json(pool: PgPool) {
    world(&pool).await;
    let store = MemoryStore::new();
    let p = publisher(&pool, &store);
    let limits = baldosa_api::repo::world::growth_limits(&Config::defaults().unwrap());
    let mut tx = pool.begin().await.unwrap();
    baldosa_api::repo::world::grow(
        &mut tx,
        &[(baldosa_core::grid::Edge::East, 8)],
        &limits,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    p.drain().await.unwrap();
    let world = world_doc(&store);
    assert_eq!((world.world_version, world.bounds.max_x), (2, 15));
    assert!(world.chunks.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn invalid_jobs_fail_without_blocking_others(pool: PgPool) {
    world(&pool).await;
    // A valid-looking key for a chunk that has no row: nothing to publish, job completes.
    publish_jobs::enqueue(&pool, JobKind::Chunk, "99,99")
        .await
        .unwrap();
    let store = MemoryStore::new();
    let r = publisher(&pool, &store).drain().await.unwrap();
    assert_eq!((r.completed, r.failed), (1, 0));
    assert_eq!(store.puts(), vec!["world.json"]);
}
