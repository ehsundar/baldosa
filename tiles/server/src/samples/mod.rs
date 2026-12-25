//! `baldosa tiles admin samples put|remove`: sample tiles, so that a new wall is not empty
//! (`tiles/docs/samples.md`).
//!
//! [`scene`] is a square picture of [`SIDE`] × [`SIDE`] tiles, a sun going down over the sea: every tile
//! is one of the little posters in `motifs/`, in the colours its place in the picture asks for. They
//! belong to one sample member, "Baldosa", who is nobody's account, and hang there through real rentals
//! paid with a tile pass, so to the rest of the app they are tiles like any other.
//!
//! Unlike the seed ([`crate::seed`]) this may run in production: it adds tiles only where nobody rents
//! one, and `remove` takes away only the sample member's.

mod scene;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::Context;
use futures::{StreamExt, TryStreamExt, stream};
use sqlx::PgPool;
use tiles_core::{
    grid::{ChunkCoord, Edge, WorldBounds, chunk_of},
    passes::PassKind,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    admin,
    coins::Actor,
    config::Config,
    outbox, published,
    publisher::{Publisher, Queue},
    rentals,
    repo::{
        chunks,
        passes::{self as repo_passes, NewPassGrant},
        rentals::{self as repo_rentals, NewRental},
        world,
    },
    seed,
    storage::{self, ObjectStore},
};

use scene::{MOTIFS, Motif, PALETTES, Palette};
pub use scene::{SIDE, scene};

/// The sample member. Identity has never heard of them: nobody can sign in as them, and they get no mail.
pub const OWNER: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_7469_6c65_7300);
/// `.invalid` never resolves (RFC 2606), and the seed's `--reset` does not match it.
const OWNER_EMAIL: &str = "samples@baldosa.invalid";
const OWNER_NAME: &str = "Baldosa";
/// Ends every description: nobody should turn up for the sourdough.
const NOTE: &str = "This is a sample tile. Pick a free one and hang up your own.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Put {
    /// `false` when the samples were already there and were only published again.
    pub created: bool,
    pub tiles: usize,
    pub pictures: usize,
    /// Objects written to the public bucket after the pictures.
    pub objects: usize,
}

/// Grows the world until the picture fits (never shrinks it), hangs the sample tiles where nobody rents a
/// tile, for `days` days, and publishes the wall. Running it again only publishes: safe after a failure.
pub async fn put<S: ObjectStore>(
    pool: &PgPool,
    store: S,
    config: &Config,
    days: u32,
) -> anyhow::Result<Put> {
    world::ensure_from_config(pool, config).await?;
    let mut report = Put::default();
    if !present(pool).await? {
        let bounds = world::get(pool)
            .await?
            .context("the world does not exist")?
            .bounds;
        let growth = missing(bounds);
        if growth.iter().any(|(_, by)| *by > 0) {
            admin::grow_world(pool, config, Actor::Cli, &growth).await?;
        }
        (report.tiles, report.pictures) = create(pool, &store, config, days).await?;
        report.created = report.tiles > 0;
    }
    report.objects = Publisher::new(pool.clone(), store, config)
        .rebuild_all()
        .await?
        .objects;
    Ok(report)
}

/// Takes every sample tile off the wall and deletes the sample member with everything they have. The
/// running app publishes the change (the bus). Returns how many tiles went. The world keeps its size.
pub async fn remove(pool: &PgPool, config: &Config) -> anyhow::Result<usize> {
    let mut tx = pool.begin().await?;
    outbox::user_deleting(&Queue::new(&config.limits.bus), &mut tx, OWNER).await?;
    // Their pass uses go with the rentals, their pictures' and listings' links with those.
    let tiles = sqlx::query!("DELETE FROM rentals WHERE renter_id = $1", OWNER)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query!("DELETE FROM pass_grants WHERE user_id = $1", OWNER)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM listings WHERE owner_id = $1", OWNER)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM images WHERE owner_id = $1", OWNER)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM members WHERE user_id = $1", OWNER)
        .execute(&mut *tx)
        .await?;
    sqlx::query!("DELETE FROM people WHERE id = $1", OWNER)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(usize::try_from(tiles)?)
}

async fn present(pool: &PgPool) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM rentals WHERE renter_id = $1 AND status IN ('active', 'grace')) AS "exists!""#,
        OWNER
    )
    .fetch_one(pool)
    .await
}

/// What each edge lacks for the picture, whose middle is the origin.
fn missing(b: WorldBounds) -> [(Edge, u32); 4] {
    let (min, max) = (scene::MIN, scene::MIN + SIDE - 1);
    let by = |n: i32| u32::try_from(n).unwrap_or(0);
    [
        (Edge::West, by(b.min_x() - min)),
        (Edge::East, by(max - b.max_x())),
        (Edge::North, by(b.min_y() - min)),
        (Edge::South, by(max - b.max_y())),
    ]
}

/// Draws and uploads the pictures, then hangs the tiles in one transaction. Returns (tiles, pictures).
async fn create<S: ObjectStore>(
    pool: &PgPool,
    store: &S,
    config: &Config,
    days: u32,
) -> anyhow::Result<(usize, usize)> {
    // Tiles with the same poster in the same colours share one picture.
    let tiles = scene();
    let pictures: BTreeMap<(usize, usize), Uuid> = tiles
        .iter()
        .map(|t| (t.motif, t.palette))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|key| (key, Uuid::now_v7()))
        .collect();
    upload(store, config, &pictures).await?;

    let mut tx = pool.begin().await?;
    // Nobody rents a tile between looking which are free and taking them.
    sqlx::query!("LOCK TABLE rentals IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let taken: HashSet<(i32, i32)> = sqlx::query!(
        "SELECT x, y FROM rentals WHERE status <> 'cancelled' AND upper(blocking_period) > now()"
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| (r.x, r.y))
    .collect();
    let tiles: Vec<_> = tiles
        .into_iter()
        .filter(|t| !taken.contains(&(t.x, t.y)))
        .collect();
    if tiles.is_empty() {
        return Ok((0, 0));
    }

    sqlx::query!(
        "INSERT INTO members (user_id) VALUES ($1) ON CONFLICT DO NOTHING",
        OWNER
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO people (id, email, name) VALUES ($1, $2, $3) ON CONFLICT (id) DO NOTHING",
        OWNER,
        OWNER_EMAIL,
        OWNER_NAME
    )
    .execute(&mut *tx)
    .await?;

    let side = config
        .limits
        .images
        .variant_sizes_px
        .iter()
        .max()
        .and_then(|s| i32::try_from(*s).ok());
    let ids: Vec<Uuid> = pictures.values().copied().collect();
    let accents: Vec<String> = pictures
        .keys()
        .map(|&(_, p)| PALETTES[p].bg.to_owned())
        .collect();
    sqlx::query!(
        "INSERT INTO images (id, owner_id, status, accent_color, original_width, original_height, ready_at)
         SELECT id, $3, 'ready', accent, $4, $4, now()
         FROM UNNEST($1::uuid[], $2::text[]) AS t (id, accent)",
        &ids,
        &accents,
        OWNER,
        side
    )
    .execute(&mut *tx)
    .await?;

    let listings: Vec<Uuid> = tiles.iter().map(|_| Uuid::now_v7()).collect();
    let titles: Vec<String> = tiles
        .iter()
        .map(|t| MOTIFS[t.motif].title.to_owned())
        .collect();
    let descriptions: Vec<String> = tiles
        .iter()
        .map(|t| description(&MOTIFS[t.motif]))
        .collect();
    let shown: Vec<Uuid> = tiles
        .iter()
        .map(|t| pictures[&(t.motif, t.palette)])
        .collect();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title, description)
         SELECT id, $4, title, description
         FROM UNNEST($1::uuid[], $2::text[], $3::text[]) AS t (id, title, description)",
        &listings,
        &titles,
        &descriptions,
        OWNER
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id)
         SELECT listing_id, 0, image_id FROM UNNEST($1::uuid[], $2::uuid[]) AS t (listing_id, image_id)",
        &listings,
        &shown
    )
    .execute(&mut *tx)
    .await?;

    // One lot of tile passes, as if bought in the store, and one pass for each tile.
    let run = Uuid::now_v7();
    let kind = PassKind::Tile.as_str();
    let pass_days = i32::try_from(days)?;
    repo_passes::insert_grant(
        &mut *tx,
        &NewPassGrant {
            grant_id: run,
            order_id: run,
            user_id: OWNER,
            kind,
            days: pass_days,
            quantity: i32::try_from(tiles.len())?,
            message_id: run,
        },
    )
    .await?;
    let start = rentals::truncate(OffsetDateTime::now_utc());
    let end = start + Duration::days(i64::from(days));
    let blocked_until = end + Duration::days(i64::from(config.pricing.grace_days));
    for (t, listing) in tiles.iter().zip(&listings) {
        let id = Uuid::now_v7();
        repo_rentals::insert(
            &mut *tx,
            &NewRental {
                id,
                x: t.x,
                y: t.y,
                renter_id: OWNER,
                listing_id: Some(*listing),
                start,
                end,
                blocked_until,
                price: 0,
                hold_id: None,
            },
        )
        .await?;
        let key = format!("samples:{run}:{listing}");
        repo_passes::insert_use(&mut *tx, run, OWNER, kind, pass_days, id, &key).await?;
    }

    let coords: Vec<ChunkCoord> = tiles
        .iter()
        .map(|t| chunk_of(t.x, t.y))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    chunks::bump(&mut *tx, &coords, 1).await?;
    tx.commit().await?;
    Ok((tiles.len(), pictures.len()))
}

fn description(m: &Motif) -> String {
    format!("{} {NOTE}", m.blurb)
}

/// Draws every picture in every size, off the async runtime, and writes it to the public bucket.
async fn upload<S: ObjectStore>(
    store: &S,
    config: &Config,
    pictures: &BTreeMap<(usize, usize), Uuid>,
) -> anyhow::Result<()> {
    let concurrency = usize::try_from(config.publisher.concurrency)
        .unwrap_or(1)
        .max(1);
    let planned: Vec<_> = pictures.iter().map(|(k, id)| (*k, *id)).collect();
    stream::iter(planned)
        .map(|((motif, palette), id)| {
            let sizes = config.limits.images.variant_sizes_px.clone();
            async move {
                let drawn = tokio::task::spawn_blocking(move || {
                    sizes
                        .into_iter()
                        .map(|s| Ok((s, draw(&MOTIFS[motif], &PALETTES[palette], s)?)))
                        .collect::<anyhow::Result<Vec<_>>>()
                })
                .await??;
                for (size, bytes) in drawn {
                    let key = published::image_key(id, size);
                    store
                        .put(&key, bytes, storage::WEBP, storage::CACHE_IMMUTABLE)
                        .await?;
                }
                anyhow::Ok(())
            }
        })
        .buffer_unordered(concurrency)
        .try_collect()
        .await
}

/// The poster in a palette's colours, `side` pixels square, as lossless WebP (flat colours stay small).
fn draw(motif: &Motif, palette: &Palette, side: u32) -> anyhow::Result<Vec<u8>> {
    let svg = motif
        .svg
        .replace("{bg}", palette.bg)
        .replace("{light}", palette.light)
        .replace("{mid}", palette.mid)
        .replace("{dark}", palette.dark);
    let tree = resvg::usvg::Tree::from_str(
        &svg,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .with_context(|| format!("the poster \"{}\"", motif.title))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).context("an empty picture")?;
    #[allow(clippy::cast_precision_loss)] // picture sizes are far below 2^23
    let scale = side as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // The background covers everything, so every pixel is opaque and premultiplied colours are plain.
    let rgb: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let img = image::RgbImage::from_raw(side, side, rgb).context("a picture of the wrong size")?;
    Ok(seed::webp(&img)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_poster_draws_in_every_palette() {
        for m in MOTIFS {
            for p in PALETTES {
                let bytes = draw(m, p, 64).unwrap();
                let img = image::load_from_memory(&bytes).unwrap().into_rgb8();
                assert_eq!(img.dimensions(), (64, 64), "{}", m.title);
                let mut colours: Vec<_> = img.pixels().map(|p| p.0).collect();
                colours.sort_unstable();
                colours.dedup();
                // The background and at least two of the other colours.
                assert!(colours.len() > 2, "{} is blank", m.title);
            }
        }
    }

    #[test]
    fn a_small_world_grows_evenly_and_a_big_one_not_at_all() {
        let small = WorldBounds::new(-8, 7, -8, 7).unwrap();
        assert!(missing(small).iter().all(|(_, by)| *by == 24));
        let big = WorldBounds::new(-40, 90, -32, 31).unwrap();
        assert!(missing(big).iter().all(|(_, by)| *by == 0));
    }
}
