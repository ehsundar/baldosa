//! The writers' outbox helpers (`tiles/docs/published-content.md` §5.1) against real Postgres: what each
//! change bumps and queues, and what the bucket shows after the publisher drains it.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use sqlx::{PgConnection, PgPool};
use tiles::{
    config::Config,
    db::MIGRATOR,
    outbox::{self, Queued},
    published::{ChunkDocument, ListingDocument, WorldDocument},
    publisher::Publisher,
    storage::MemoryStore,
};
use tiles_core::grid::ChunkCoord;
use uuid::Uuid;

struct Wall {
    pool: PgPool,
    store: MemoryStore,
    publisher: Publisher<MemoryStore>,
    ana: Uuid,
    /// Ana's listing at (3, 1), chunk (0,0).
    bakery: Uuid,
    bakery_image: Uuid,
    /// Ben's listing at (1, 2), chunk (0,0).
    flat: Uuid,
}

const ORIGIN: ChunkCoord = ChunkCoord { cx: 0, cy: 0 };

impl Wall {
    /// A purged picture back on the wall is rendered again from the CMS's master
    /// (`tile-images.render`); this stands in for it, then publishes.
    async fn rerender(&self, image: Uuid) {
        self.change(async |c| {
            let n = sqlx::query!(
                "UPDATE images SET status = 'ready', variants = 'live' WHERE id = $1 AND status = 'processing'",
                image
            )
            .execute(&mut *c)
            .await?
            .rows_affected();
            assert_eq!(n, 1, "the picture was queued to be rendered again");
            outbox::image_ready(c, image).await
        })
        .await;
        self.publish().await;
    }

    async fn new(pool: PgPool) -> Self {
        world(&pool).await;
        let ana = user(&pool, "Ana").await;
        let ben = user(&pool, "Ben").await;
        let bakery_image = ready_image(&pool, ana, "#3B82F6").await;
        let flat_image = ready_image(&pool, ben, "#F59E0B").await;
        let bakery = placed_listing(&pool, ana, "Ana's bakery", &[bakery_image], (3, 1)).await;
        let flat = placed_listing(&pool, ben, "Lisbon flat", &[flat_image], (1, 2)).await;
        let store = MemoryStore::new();
        let publisher = Publisher::new(pool.clone(), store.clone(), &Config::defaults().unwrap());
        let wall = Self {
            pool,
            store,
            publisher,
            ana,
            bakery,
            bakery_image,
            flat,
        };
        wall.publish().await;
        wall
    }

    async fn publish(&self) {
        let r = self.publisher.drain().await.unwrap();
        assert_eq!(r.failed, 0);
        assert_eq!(pending_jobs(&self.pool).await, 0);
        assert!(self.store.rewritten_immutable().is_empty());
    }

    /// Runs `write` (the change, then its outbox helper) in one transaction, as a writer would.
    async fn change<F>(&self, write: F) -> Queued
    where
        F: AsyncFnOnce(&mut PgConnection) -> Result<Queued, sqlx::Error>,
    {
        let mut tx = self.pool.begin().await.unwrap();
        let queued = write(&mut tx).await.unwrap();
        tx.commit().await.unwrap();
        queued
    }

    fn json<T: serde::de::DeserializeOwned>(&self, key: &str) -> T {
        serde_json::from_slice(
            &self
                .store
                .object(key)
                .unwrap_or_else(|| panic!("{key}"))
                .body,
        )
        .unwrap()
    }

    fn world(&self) -> WorldDocument {
        self.json("world.json")
    }

    /// The current published chunk (0,0).
    fn origin_chunk(&self) -> ChunkDocument {
        let v = self.world().chunks["0,0"];
        self.json(&format!("c/0_0/v{v}.json"))
    }

    fn tile_detail(&self, listing: Uuid) -> Option<ListingDocument> {
        let tile = self
            .origin_chunk()
            .tiles
            .into_iter()
            .find(|t| t.listing == listing)?;
        Some(self.json(&format!("l/{listing}/r{}.json", tile.rev)))
    }

    fn listing_objects(&self, listing: Uuid) -> Vec<String> {
        let prefix = format!("l/{listing}/");
        self.store
            .keys()
            .into_iter()
            .filter(|k| k.starts_with(&prefix))
            .collect()
    }

    async fn jobs(&self) -> Vec<(String, String)> {
        sqlx::query!("SELECT kind, key FROM publish_jobs ORDER BY kind, key")
            .fetch_all(&self.pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.kind, r.key))
            .collect()
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_accent_change_republishes_listing_and_chunk(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let bakery = w.bakery;
    let q = w
        .change(async |c| {
            sqlx::query!(
                "UPDATE listings SET accent_color = '#111111' WHERE id = $1",
                bakery
            )
            .execute(&mut *c)
            .await?;
            outbox::accent_changed(c, bakery).await
        })
        .await;
    // Two listings were placed in (0,0): version 2 → 3; the bakery: r1 → r2.
    assert_eq!(
        q.published_map(),
        [
            ("chunk:0,0".to_owned(), 3),
            (format!("listing:{bakery}"), 2)
        ]
        .into()
    );
    assert_eq!(
        w.jobs().await,
        vec![
            ("chunk".to_owned(), "0,0".to_owned()),
            ("listing".to_owned(), bakery.to_string()),
        ]
    );
    w.publish().await;
    let tile = w
        .origin_chunk()
        .tiles
        .into_iter()
        .find(|t| t.listing == bakery);
    assert_eq!(
        tile.map(|t| (t.accent, t.rev)),
        Some(("#111111".to_owned(), 2))
    );
    assert_eq!(w.tile_detail(bakery).unwrap().accent, "#111111");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_owner_rename_republishes_every_listing_they_own(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let ana = w.ana;
    let q = w
        .change(async |c| {
            sqlx::query!(
                "UPDATE members SET display_name = 'Ana María' WHERE user_id = $1",
                ana
            )
            .execute(&mut *c)
            .await?;
            outbox::owner_profile_changed(c, ana).await
        })
        .await;
    assert_eq!(
        q.listings.keys().copied().collect::<Vec<_>>(),
        vec![w.bakery]
    );
    assert_eq!(q.chunks.keys().copied().collect::<Vec<_>>(), vec![ORIGIN]);
    w.publish().await;
    let detail = w.tile_detail(w.bakery).unwrap();
    assert_eq!(
        (detail.owner.display_name.as_str(), detail.rev),
        ("Ana María", 2)
    );
    // Ben's listing is untouched.
    assert_eq!(w.tile_detail(w.flat).unwrap().rev, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn suspending_and_reinstating_a_user(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let ana = w.ana;
    let q = w
        .change(async |c| {
            sqlx::query!(
                "UPDATE members SET suspended_at = now() WHERE user_id = $1",
                ana
            )
            .execute(&mut *c)
            .await?;
            outbox::user_suspended(c, ana).await
        })
        .await;
    assert_eq!(
        q.unpublished.iter().copied().collect::<Vec<_>>(),
        vec![w.bakery]
    );
    w.publish().await;
    assert!(w.tile_detail(w.bakery).is_none());
    assert!(w.listing_objects(w.bakery).is_empty());
    assert!(w.tile_detail(w.flat).is_some());

    w.change(async |c| {
        sqlx::query!(
            "UPDATE members SET suspended_at = NULL WHERE user_id = $1",
            ana
        )
        .execute(&mut *c)
        .await?;
        outbox::user_reinstated(c, ana).await
    })
    .await;
    w.publish().await;
    assert!(w.tile_detail(w.bakery).is_none(), "waits for its picture");
    w.rerender(w.bakery_image).await;
    // Back under a revision never used before (the picture's return bumped it once more).
    assert_eq!(w.tile_detail(w.bakery).unwrap().rev, 3);
    assert_eq!(
        w.listing_objects(w.bakery),
        vec![
            format!("l/{}/r3.bui-1.json", w.bakery),
            format!("l/{}/r3.json", w.bakery)
        ]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hiding_and_unhiding_a_listing(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let bakery = w.bakery;
    w.change(async |c| {
        sqlx::query!(
            "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
            bakery
        )
        .execute(&mut *c)
        .await?;
        outbox::listing_hidden(c, bakery).await
    })
    .await;
    assert_eq!(
        w.jobs().await,
        vec![
            ("chunk".to_owned(), "0,0".to_owned()),
            // Its picture is purged; it is rendered again from the CMS's master if it comes back.
            ("purge_image".to_owned(), w.bakery_image.to_string()),
            ("unpublish_listing".to_owned(), bakery.to_string()),
        ]
    );
    w.publish().await;
    assert!(w.tile_detail(bakery).is_none());
    assert!(w.listing_objects(bakery).is_empty());

    w.change(async |c| {
        sqlx::query!(
            "UPDATE listings SET moderation = 'visible' WHERE id = $1",
            bakery
        )
        .execute(&mut *c)
        .await?;
        outbox::listing_unhidden(c, bakery).await
    })
    .await;
    w.publish().await;
    assert!(w.tile_detail(bakery).is_none(), "waits for its picture");
    w.rerender(w.bakery_image).await;
    assert_eq!(w.tile_detail(bakery).unwrap().rev, 3);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_ready_tile_image_puts_the_listing_on_the_wall(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    // A new listing whose tile image is still processing: placed, but not on the wall.
    let image = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO images (id, owner_id) VALUES ($1, $2)",
        image,
        w.ana
    )
    .execute(&w.pool)
    .await
    .unwrap();
    let studio = placed_listing(&w.pool, w.ana, "Studio", &[image], (5, 5)).await;
    w.publish().await;
    assert!(w.tile_detail(studio).is_none());

    w.change(async |c| {
            sqlx::query!("UPDATE images SET status = 'ready', accent_color = '#22C55E', ready_at = now() WHERE id = $1", image).execute(&mut *c).await?;
            outbox::image_ready(c, image).await
        })
    .await;
    w.publish().await;
    let detail = w.tile_detail(studio).unwrap();
    assert_eq!(
        (detail.accent.as_str(), detail.images.as_slice()),
        ("#22C55E", &[image][..])
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failed_image_leaves_the_tile_detail_or_the_wall(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    // A detail image that fails: the tile detail drops it under a new revision.
    let detail_image = ready_image(&w.pool, w.ana, "#000000").await;
    w.change(async |c| {
        sqlx::query!(
            "INSERT INTO listing_images (listing_id, position, image_id)
             SELECT id, 1, $1 FROM listings WHERE title = 'Ana''s bakery'",
            detail_image
        )
        .execute(&mut *c)
        .await?;
        outbox::listing_edited(c, w.bakery).await
    })
    .await;
    w.publish().await;
    assert_eq!(w.tile_detail(w.bakery).unwrap().images.len(), 2);
    w.change(async |c| {
        sqlx::query!(
            "UPDATE images SET status = 'failed', failure_reason = 'test' WHERE id = $1",
            detail_image
        )
        .execute(&mut *c)
        .await?;
        outbox::image_failed(c, detail_image).await
    })
    .await;
    w.publish().await;
    let detail = w.tile_detail(w.bakery).unwrap();
    assert_eq!((detail.rev, detail.images.len()), (3, 1));

    // The tile image fails (a re-processing gone wrong): the tile leaves the wall and its objects go.
    let tile_image = w.bakery_image;
    let q = w
        .change(async |c| {
            sqlx::query!(
                "UPDATE images SET status = 'failed', failure_reason = 'test' WHERE id = $1",
                tile_image
            )
            .execute(&mut *c)
            .await?;
            outbox::image_failed(c, tile_image).await
        })
        .await;
    assert!(q.unpublished.contains(&w.bakery));
    w.publish().await;
    assert!(w.tile_detail(w.bakery).is_none());
    assert!(w.listing_objects(w.bakery).is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_a_user_removes_their_tiles(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let ana = w.ana;
    w.change(async |c| {
        // Queue first (the cascade removes what the helper needs), then delete. Ana rented tiles, so
        // her ledger rows keep the user row itself (accounts are ON DELETE RESTRICT); her listings
        // and rentals go, as the user cascade would remove them.
        let q = outbox::user_deleting(&mut *c, ana).await?;
        sqlx::query!("DELETE FROM rentals WHERE renter_id = $1", ana)
            .execute(&mut *c)
            .await?;
        sqlx::query!("DELETE FROM listings WHERE owner_id = $1", ana)
            .execute(&mut *c)
            .await?;
        Ok(q)
    })
    .await;
    w.publish().await;
    assert!(w.listing_objects(w.bakery).is_empty());
    assert_eq!(
        w.origin_chunk()
            .tiles
            .iter()
            .map(|t| t.listing)
            .collect::<Vec<_>>(),
        vec![w.flat]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn changes_with_nothing_on_the_wall_queue_nothing(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let w = Wall::new(pool).await;
    let nobody = user(&w.pool, "Nobody").await;
    let q = w
        .change(async |c| outbox::owner_profile_changed(c, nobody).await)
        .await;
    assert_eq!(q, Queued::default());
    assert!(w.jobs().await.is_empty());
}
