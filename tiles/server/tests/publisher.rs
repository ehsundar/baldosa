//! The publisher on the bus (ADR-0041) against real Postgres and an in-memory bucket: reference
//! order, coalescing, idempotency (no double publish), retries, dead letters and unpublishing.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use serde_json::json;
use sqlx::PgPool;
use tiles::{
    config::Config,
    db::MIGRATOR,
    outbox,
    published::{ChunkDocument, ListingDocument, TilePosition, WorldDocument},
    publisher::{self, Publisher},
    storage::{CACHE_IMMUTABLE, CACHE_MUTABLE, JSON, MemoryStore},
};
use tiles_core::grid::{ChunkCoord, chunk_of};
use uuid::Uuid;

/// The publisher's bus over `store`. Built before the changes it publishes.
async fn bus_for(pool: &PgPool, store: &MemoryStore) -> bus::Bus {
    publisher_bus(pool, store.clone(), &Config::defaults().unwrap()).await
}

/// Runs only what is due without forcing retries: a failed delivery keeps backing off.
async fn run_due(pool: &PgPool, bus: &bus::Bus) {
    loop {
        sqlx::query(
            "UPDATE bus.deliveries SET next_attempt_at = now()
             WHERE subscription = 'tiles.publisher' AND status = 'pending'",
        )
        .execute(pool)
        .await
        .unwrap();
        if bus.drain().await.unwrap() == 0 {
            return;
        }
    }
}

/// The publisher's delivery of the latest message on `topic`: `(status, attempts, last_error)`.
async fn delivery(pool: &PgPool, topic: &str) -> (String, i32, Option<String>) {
    sqlx::query_as(
        "SELECT d.status, d.attempts, d.last_error FROM bus.deliveries d
         JOIN bus.messages m ON m.id = d.message_id
         WHERE d.subscription = 'tiles.publisher' AND m.topic = $1
         ORDER BY d.id DESC LIMIT 1",
    )
    .bind(topic)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Queues `chunk` for publishing, as a writer would.
async fn queue_chunk(pool: &PgPool, chunk: ChunkCoord) {
    let mut tx = pool.begin().await.unwrap();
    queue().chunks(&mut tx, &[chunk]).await.unwrap();
    tx.commit().await.unwrap();
}

async fn chunk_version(pool: &PgPool, (cx, cy): (i32, i32)) -> i64 {
    sqlx::query_scalar!(
        "SELECT version FROM chunks WHERE cx = $1 AND cy = $2",
        cx,
        cy
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Hides a listing the way moderation will (M4), through the outbox helper.
async fn hide(pool: &PgPool, listing: Uuid) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
        listing
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_hidden(&queue(), &mut tx, listing)
        .await
        .unwrap();
    tx.commit().await.unwrap();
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
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, b, c) = three_listings(&pool).await;
    // 3 listing + 3 chunk messages (the second chunk (0,0) finds its version written), and one
    // world.json for the three requests the chunks made.
    run_publisher(&pool, &bus).await;
    assert_eq!(pending_publishes(&pool).await, 0);
    assert_eq!(dead_publishes(&pool).await, 0);

    let puts = store.puts();
    // Per listing: the tile detail and its pre-built BUI sheet; then 2 chunks and world.json.
    assert_eq!(puts.len(), 3 * 2 + 2 + 1, "{puts:?}");
    assert_eq!(puts.last().unwrap(), "world.json");
    let first_chunk = puts.iter().position(|k| k.starts_with("c/")).unwrap();
    assert!(
        puts[..first_chunk].iter().all(|k| k.starts_with("l/")),
        "{puts:?}"
    );
    for id in [a, b, c] {
        assert!(puts.contains(&format!("l/{id}/r1.json")));
        assert!(puts.contains(&format!("l/{id}/r1.bui-1.json")));
    }
    // The sheet is a baseline BUI screen for the tile (docs/13 §4).
    let sheet: bui::Screen = json(&store, &format!("l/{a}/r1.bui-1.json"));
    assert_eq!(
        (sheet.id.as_str(), sheet.route.as_str()),
        ("tile", "/tile/3/1")
    );
    assert_eq!(sheet.title.as_deref(), Some("Ana's bakery"));
    assert_eq!(
        sheet.clone().for_client(&bui::Capabilities::baseline()),
        sheet
    );

    let world = world_doc(&store);
    assert_eq!(world.schema, 1);
    assert_eq!(world.world_version, 1);
    assert_eq!((world.bounds.min_x, world.bounds.max_y), (-8, 7));
    assert_eq!(world.chunks.len(), 2);
    assert_eq!(world.chunks["0,0"], 2); // two listings placed: bumped twice
    assert_eq!(world.chunks["-1,-1"], 1);
    assert_eq!(world.bui_baseline, bui::BUI_BASELINE);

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
    // The end of the paid rental period (the fixture rents for 30 days).
    assert!(detail.rented_until.is_some());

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

/// A tile that is paid for but shows nothing is listed as taken, and keeps its chunk in `world.json`
/// even when nothing else is there.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_hidden_listings_tile_is_published_as_taken(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, _, c) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    let chunk = |key: &str, path: &str| -> ChunkDocument {
        let v = world_doc(&store).chunks[key];
        json(&store, &format!("c/{path}/v{v}.json"))
    };
    assert!(chunk("0,0", "0_0").taken.is_empty());

    hide(&pool, a).await;
    hide(&pool, c).await;
    run_publisher(&pool, &bus).await;
    let doc = chunk("0,0", "0_0");
    assert_eq!(doc.tiles.len(), 1);
    assert_eq!(doc.taken, [TilePosition { x: 3, y: 1 }]);
    let doc = chunk("-1,-1", "-1_-1");
    assert!(doc.tiles.is_empty());
    assert_eq!(doc.taken, [TilePosition { x: -2, y: -3 }]);
}

/// Rentals from before taken tiles were published may have no chunk row: a full rebuild finds them.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_full_rebuild_finds_taken_tiles_nothing_ever_published(pool: PgPool) {
    let store = MemoryStore::new();
    let _bus = bus_for(&pool, &store).await;
    let (_, _, c) = three_listings(&pool).await;
    sqlx::query("UPDATE rentals SET listing_id = NULL WHERE listing_id = $1")
        .bind(c)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chunks")
        .execute(&pool)
        .await
        .unwrap();
    let p = Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap());
    p.rebuild_all().await.unwrap();
    let v = world_doc(&store).chunks["-1,-1"];
    let doc: ChunkDocument = json(&store, &format!("c/-1_-1/v{v}.json"));
    assert_eq!(doc.taken, [TilePosition { x: -2, y: -3 }]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn republishing_the_same_versions_writes_nothing_but_world(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    store.clear_puts();

    // Duplicate requests for already-published versions: no immutable object is rewritten.
    queue_chunk(&pool, ChunkCoord { cx: 0, cy: 0 }).await;
    queue_chunk(&pool, ChunkCoord { cx: 0, cy: 0 }).await;
    assert_eq!(run_publisher(&pool, &bus).await, 3); // two chunks, one world.json
    assert_eq!(store.puts(), vec!["world.json"]);

    // Nothing queued: nothing happens.
    store.clear_puts();
    assert_eq!(run_publisher(&pool, &bus).await, 0);
    assert!(store.puts().is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn edits_publish_new_versions_and_keep_old_ones(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, _, _) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    store.clear_puts();

    // Ten edits in one chunk: the first listing and chunk messages write the latest versions, the
    // other nine of each find them written, and one world.json follows.
    for i in 0..10 {
        retitle(
            &pool,
            a,
            &format!("Bakery {i}"),
            ChunkCoord { cx: 0, cy: 0 },
        )
        .await;
    }
    run_publisher(&pool, &bus).await;
    assert_eq!(
        store.puts(),
        vec![
            format!("l/{a}/r11.json"),
            format!("l/{a}/r11.bui-1.json"),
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
async fn a_chunk_alone_publishes_the_listing_documents_it_references(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, b, _) = three_listings(&pool).await;
    sqlx::query("DELETE FROM bus.messages WHERE topic = $1")
        .bind(publisher::LISTING)
        .execute(&pool)
        .await
        .unwrap();
    run_publisher(&pool, &bus).await;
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
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    three_listings(&pool).await;
    store.fail_puts_matching("c/-1_-1/");
    run_due(&pool, &bus).await;

    // world.json lists only what exists in the bucket.
    let world = world_doc(&store);
    assert_eq!(world.chunks.keys().collect::<Vec<_>>(), vec!["0,0"]);
    let (status, attempts, error) = delivery(&pool, publisher::CHUNK).await;
    assert_eq!((status.as_str(), attempts), ("failed", 1));
    assert!(error.unwrap_or_default().contains("injected failure"));

    // Backing off: not retried until due.
    run_due(&pool, &bus).await;
    assert_eq!(delivery(&pool, publisher::CHUNK).await.1, 1);

    store.heal();
    run_publisher(&pool, &bus).await;
    assert_eq!(pending_publishes(&pool).await, 0);
    assert_eq!(world_doc(&store).chunks.len(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failed_world_write_is_retried(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    three_listings(&pool).await;
    store.fail_puts_matching("world.json");
    run_due(&pool, &bus).await;
    assert_eq!(delivery(&pool, publisher::WORLD).await.0, "failed");
    store.heal();
    store.clear_puts();
    run_publisher(&pool, &bus).await;
    // Chunks were already published: only world.json is written.
    assert_eq!(store.puts(), vec!["world.json"]);
    assert_eq!(world_doc(&store).chunks.len(), 2);
    assert_eq!(pending_publishes(&pool).await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unpublishing_removes_listing_objects_and_the_tile(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, _, c) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    assert!(store.object(&format!("l/{c}/r1.json")).is_some());

    // Hide (as moderation does): hidden, chunk bumped, unpublish + chunk queued.
    hide(&pool, c).await;

    run_publisher(&pool, &bus).await;
    assert!(
        store
            .keys()
            .iter()
            .all(|k| !k.starts_with(&format!("l/{c}/")))
    );
    assert!(store.object(&format!("l/{a}/r1.json")).is_some());
    let empty: ChunkDocument = json(&store, "c/-1_-1/v2.json");
    assert!(empty.tiles.is_empty());
    // Its tile is still rented; once it is free too, the empty chunk is left out of world.json.
    assert!(world_doc(&store).chunks.contains_key("-1,-1"));
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE rentals SET status = 'cancelled' WHERE listing_id = $1")
        .bind(c)
        .execute(&mut *tx)
        .await
        .unwrap();
    outbox::rental_changed(&queue(), &mut tx, &[], &[(-2, -3)])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    run_publisher(&pool, &bus).await;
    assert_eq!(
        world_doc(&store).chunks.keys().collect::<Vec<_>>(),
        vec!["0,0"]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn full_rebuild_rewrites_every_object_under_new_keys(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, b, c) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    let p = Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap());
    let before = store.keys();
    let old_bodies: Vec<_> = before.iter().map(|k| store.object(k).unwrap()).collect();
    store.clear_puts();

    let r = p.rebuild_all().await.unwrap();
    assert_eq!(r.objects, 9);

    // Every chunk and listing document was written under a key never used before.
    let mut expected = vec![
        format!("l/{a}/r2.json"),
        format!("l/{b}/r2.json"),
        format!("l/{c}/r2.json"),
        format!("l/{a}/r2.bui-1.json"),
        format!("l/{b}/r2.bui-1.json"),
        format!("l/{c}/r2.bui-1.json"),
        "c/-1_-1/v3.json".to_owned(),
        "c/0_0/v3.json".to_owned(),
        "world.json".to_owned(),
    ];
    let mut puts = store.puts();
    assert_eq!(puts.last().unwrap(), "world.json");
    puts.sort();
    expected.sort();
    assert_eq!(puts, expected);
    // Old immutable objects are untouched; nothing immutable was rewritten.
    for (key, body) in before.iter().zip(&old_bodies) {
        if key != "world.json" {
            assert_eq!(&store.object(key).unwrap(), body, "{key}");
        }
    }
    assert!(store.rewritten_immutable().is_empty());

    // world.json references the new versions, and the chunks reference the new revisions.
    let world = world_doc(&store);
    assert_eq!(world.chunks["0,0"], 3);
    assert_eq!(world.chunks["-1,-1"], 3); // above every version in the bucket (v2)
    let chunk: ChunkDocument = json(&store, "c/0_0/v3.json");
    assert!(chunk.tiles.iter().all(|t| t.rev == 2));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn full_rebuild_after_a_database_restore_skips_keys_already_in_the_bucket(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (a, _, _) = three_listings(&pool).await;
    // The bucket holds versions written after the dump the database was restored from.
    let store = MemoryStore::new();
    for key in ["c/0_0/v9.json".to_owned(), format!("l/{a}/r7.json")] {
        tiles::storage::ObjectStore::put(&store, &key, b"{}".to_vec(), JSON, CACHE_IMMUTABLE)
            .await
            .unwrap();
    }
    Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap())
        .rebuild_all()
        .await
        .unwrap();
    assert!(store.rewritten_immutable().is_empty());
    let world = world_doc(&store);
    assert_eq!((world.chunks["0,0"], world.chunks["-1,-1"]), (10, 10));
    let chunk: ChunkDocument = json(&store, "c/0_0/v10.json");
    assert!(chunk.tiles.iter().all(|t| t.rev == 8), "{chunk:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn restore_missing_writes_only_absent_keys(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (a, b, _) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    let p = Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap());
    let complete: Vec<_> = store
        .keys()
        .into_iter()
        .filter(|k| k != "world.json")
        .map(|k| (k.clone(), store.object(&k).unwrap()))
        .collect();

    // A bucket accident loses one chunk and one tile detail.
    store.lose("c/0_0/v2.json");
    store.lose(&format!("l/{a}/r1.json"));
    store.clear_puts();
    let r = p.restore_missing().await.unwrap();
    let mut puts = store.puts();
    puts.sort();
    let mut expected = vec![
        format!("l/{a}/r1.json"),
        "c/0_0/v2.json".to_owned(),
        "world.json".to_owned(),
    ];
    expected.sort();
    assert_eq!(puts, expected);
    assert_eq!(r.objects, 3);
    // Restored with exactly the content they had; no version moved.
    for (key, object) in &complete {
        assert_eq!(&store.object(key).unwrap(), object, "{key}");
    }
    assert!(store.object(&format!("l/{b}/r1.json")).is_some());
    assert_eq!(world_doc(&store).chunks["0,0"], 2);
    assert_eq!(chunk_version(&pool, (0, 0)).await, 2);

    // Nothing missing: only world.json is written.
    store.clear_puts();
    p.restore_missing().await.unwrap();
    assert_eq!(store.puts(), vec!["world.json"]);

    // Only the tile sheet lost: only it is rewritten, the tile detail is left alone.
    store.lose(&format!("l/{b}/r1.bui-1.json"));
    store.clear_puts();
    p.restore_missing().await.unwrap();
    assert_eq!(
        store.puts(),
        vec![format!("l/{b}/r1.bui-1.json"), "world.json".to_owned()]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_retried_unpublish_keeps_a_listing_that_is_back_on_the_wall(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (_, _, c) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    let current = format!("l/{c}/r1.json");

    // Hide; the unpublish fails, the chunk without the tile is published.
    hide(&pool, c).await;
    store.fail_deletes_matching(&format!("l/{c}/"));
    run_due(&pool, &bus).await;
    assert_eq!(delivery(&pool, publisher::UNPUBLISH).await.0, "failed");
    assert!(store.object(&current).is_some());
    assert!(
        json::<ChunkDocument>(&store, "c/-1_-1/v2.json")
            .tiles
            .is_empty()
    );

    // Unhide with the most minimal writer possible (no new rev), then publish the chunk again: it
    // references r1, which is recorded as published and still in the bucket.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'visible' WHERE id = $1",
        c
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tiles::repo::chunks::bump(&mut *tx, &[chunk_of(-2, -3)], 1)
        .await
        .unwrap();
    queue()
        .chunks(&mut tx, &[ChunkCoord { cx: -1, cy: -1 }])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    run_due(&pool, &bus).await; // the chunk (the unpublish backs off)
    assert_eq!(delivery(&pool, publisher::CHUNK).await.0, "done");

    // The unpublish retry must not delete what the wall references now.
    store.heal();
    run_publisher(&pool, &bus).await;
    assert_eq!(delivery(&pool, publisher::UNPUBLISH).await.0, "done");
    assert!(store.object(&current).is_some());
    let world = world_doc(&store);
    let chunk: ChunkDocument = json(&store, &format!("c/-1_-1/v{}.json", world.chunks["-1,-1"]));
    let tile = chunk.tiles.iter().find(|t| t.listing == c).unwrap();
    assert!(store.object(&format!("l/{c}/r{}.json", tile.rev)).is_some());
    let published_rev = sqlx::query_scalar!("SELECT published_rev FROM listings WHERE id = $1", c)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(published_rev, Some(1));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unpublish_then_chunk_then_world(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    let (_, _, c) = three_listings(&pool).await;
    run_publisher(&pool, &bus).await;
    store.clear_puts();

    // In publish order: the unpublish, the purge of its picture (which writes nothing here: the test
    // images have no variants), the chunk, then world.json.
    hide(&pool, c).await;
    run_publisher(&pool, &bus).await;
    assert_eq!(
        store.ops(),
        vec![
            format!("delete l/{c}/r1.bui-1.json"),
            format!("delete l/{c}/r1.json"),
            "put c/-1_-1/v2.json".to_owned(),
            "put world.json".to_owned(),
        ]
    );
    // The tile shows nothing but is still rented, so the chunk stays, to say that it is taken.
    assert_eq!(world_doc(&store).chunks["-1,-1"], 2);
    let doc: ChunkDocument = json(&store, "c/-1_-1/v2.json");
    assert_eq!(doc.taken, [TilePosition { x: -2, y: -3 }]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_publishers_never_rewrite_or_regress(pool: PgPool) {
    let store = MemoryStore::new();
    let (bus1, bus2) = (bus_for(&pool, &store).await, bus_for(&pool, &store).await);
    let (a, b, _) = three_listings(&pool).await;
    for i in 0..12 {
        let listing = if i % 2 == 0 { a } else { b };
        retitle(
            &pool,
            listing,
            &format!("Edit {i}"),
            ChunkCoord { cx: 0, cy: 0 },
        )
        .await;
    }
    let (r1, r2) = tokio::join!(run_publisher(&pool, &bus1), run_publisher(&pool, &bus2));
    assert!(r1 + r2 > 0);
    assert_eq!(pending_publishes(&pool).await, 0);

    // No immutable key was ever written with different content.
    assert!(
        store.rewritten_immutable().is_empty(),
        "{:?}",
        store.rewritten_immutable()
    );
    // Every chunk document's body matches its key.
    for key in store.keys().iter().filter(|k| k.starts_with("c/0_0/")) {
        let doc: ChunkDocument = json(&store, key);
        assert_eq!(key, &format!("c/0_0/v{}.json", doc.version));
    }
    // The final world.json lists the latest version of every chunk, and what it references exists.
    let world = world_doc(&store);
    assert_eq!(world.chunks["0,0"], chunk_version(&pool, (0, 0)).await);
    assert_eq!(world.chunks["-1,-1"], chunk_version(&pool, (-1, -1)).await);
    for (key, v) in &world.chunks {
        let coord = ChunkCoord::parse_key(key).unwrap();
        let chunk: ChunkDocument = json(&store, &coord.object_key(v.unsigned_abs()));
        for t in &chunk.tiles {
            assert!(
                store
                    .object(&format!("l/{}/r{}.json", t.listing, t.rev))
                    .is_some()
            );
        }
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn world_growth_republishes_world_json(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    world(&pool).await;
    let config = Config::defaults().unwrap();
    let limits = tiles::repo::world::growth_limits(&config);
    let mut tx = pool.begin().await.unwrap();
    tiles::repo::world::grow(
        &config,
        &mut tx,
        &[(tiles_core::grid::Edge::East, 8)],
        &limits,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    run_publisher(&pool, &bus).await;
    let world = world_doc(&store);
    assert_eq!((world.world_version, world.bounds.max_x), (2, 15));
    assert!(world.chunks.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn invalid_messages_die_without_blocking_others(pool: PgPool) {
    let store = MemoryStore::new();
    let bus = bus_for(&pool, &store).await;
    world(&pool).await;
    // A valid-looking chunk that has no row: nothing to publish, done.
    queue_chunk(&pool, ChunkCoord { cx: 99, cy: 99 }).await;
    // A payload the publisher cannot read: dead at once.
    let mut tx = pool.begin().await.unwrap();
    bus::Publisher::new("tiles", Config::defaults().unwrap().limits.bus)
        .publish(
            &mut tx,
            bus::Message::new(publisher::LISTING, json!({ "listing": "nope" })).key("listing:nope"),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    run_publisher(&pool, &bus).await;
    assert_eq!(store.puts(), vec!["world.json"]);
    assert_eq!(delivery(&pool, publisher::LISTING).await.0, "dead");
    assert_eq!(dead_publishes(&pool).await, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_invalid_tile_sheet_blocks_only_its_chunk_until_replayed(pool: PgPool) {
    // Listing c's sheet exceeds the BUI document cap: the publisher refuses to write it
    // (`PublishError::InvalidSheet`, fatal), so its chunk (-1,-1) cannot reference it.
    let mut capped = Config::defaults().unwrap();
    capped.limits.api.bui_screen_bytes = 8_000;
    let store = MemoryStore::new();
    let bus = publisher_bus(&pool, store.clone(), &capped).await;
    let (a, _b, c) = three_listings(&pool).await;
    sqlx::query!(
        "UPDATE listings SET description = repeat('x', 20000) WHERE id = $1",
        c
    )
    .execute(&pool)
    .await
    .unwrap();
    run_publisher(&pool, &bus).await;

    // Chunk (0,0) and its listings are out; (-1,-1) is not, and world.json does not reference it.
    assert_eq!(
        world_doc(&store).chunks.keys().collect::<Vec<_>>(),
        vec!["0,0"]
    );
    assert!(store.object(&format!("l/{a}/r1.bui-1.json")).is_some());
    assert!(store.object(&format!("l/{c}/r1.bui-1.json")).is_none());
    let errors: Vec<String> = sqlx::query_scalar(
        "SELECT last_error FROM bus.deliveries
         WHERE subscription = 'tiles.publisher' AND status = 'dead'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        errors.iter().any(|e| e.contains("tile sheet")),
        "{errors:?}"
    );

    // Once the sheet fits (here: the default cap), replaying the dead deliveries publishes the chunk.
    let bus = bus_for(&pool, &store).await;
    let dead: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM bus.deliveries WHERE subscription = 'tiles.publisher' AND status = 'dead'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    for id in dead {
        assert!(bus::ops::replay(&pool, "test", id, None).await.unwrap());
    }
    run_publisher(&pool, &bus).await;
    assert_eq!(pending_publishes(&pool).await, 0);
    assert_eq!(dead_publishes(&pool).await, 0);
    assert_eq!(world_doc(&store).chunks.len(), 2);
    assert!(store.object(&format!("l/{c}/r1.bui-1.json")).is_some());
}
