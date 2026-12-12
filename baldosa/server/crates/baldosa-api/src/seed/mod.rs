//! `baldosa seed`: a demo world for local development (`docs/10-development.md` §6).
//!
//! Creates a world (64 × 64 by default), an admin, a handful of members and a few hundred listings with
//! generated pictures (solid colour + initials). Picture variants are uploaded to the public bucket as
//! `i/{image_id}/{size}.webp`; then a full publish is queued and drained so the bucket holds `world.json`,
//! chunk and tile documents.
//!
//! Seeded listings occupy tiles through real rentals paid through the ledger: each member gets a
//! `grant` from the mint and pays one `rent` transfer per tile. Re-running is safe: an existing seed is
//! left alone (and republished); `--reset` removes the seed users' rentals, listings and images (users
//! who hold coins are kept and reused, since ledger rows are never deleted), then seeds again.

mod picture;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    num::NonZeroU32,
};

use anyhow::{Context, bail};
use baldosa_core::{
    grid::{ChunkCoord, GrowthLimits, WorldBounds, chunk_of},
    ledger::TransferKind,
    pricing::rental_price,
};
use futures::{StreamExt, TryStreamExt, stream};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    config::{Config, Environment},
    ledger::{self, MINT, REVENUE, TransferRequest},
    published,
    publisher::{self, Publisher},
    rentals,
    repo::{
        chunks, ledger as repo_ledger, publish_jobs,
        rentals::{self as repo_rentals, NewRental},
        world,
    },
    storage::{self, ObjectStore},
};

pub use picture::{hex, initials, render, webp};

/// Seed users have e-mail addresses on this reserved domain (RFC 2606), which is how `--reset` finds them.
pub const EMAIL_DOMAIN: &str = "baldosa.test";
pub const ADMIN_EMAIL: &str = "admin@baldosa.test";

const MEMBER_NAMES: &[&str] = &[
    "Ana", "Ben", "Carmen", "Diego", "Elena", "Farid", "Greta", "Hugo", "Inés", "Jonas", "Kira",
    "Leo", "Maya", "Nico", "Olga", "Pablo",
];
const PLACES: &[&str] = &[
    "Lisbon", "Madrid", "Porto", "Seville", "Bilbao", "Valencia", "Granada", "Berlin", "Oslo",
    "Tehran", "Vigo", "Cádiz",
];
const THINGS: &[&str] = &[
    "bakery",
    "studio",
    "garden",
    "bike shop",
    "bookshop",
    "café",
    "workshop",
    "gallery",
    "flat for rent",
    "choir",
    "band",
    "podcast",
    "newsletter",
    "kiosk",
    "tailor",
    "pottery",
    "yoga class",
    "chess club",
    "food truck",
    "zine",
    "repair café",
    "darkroom",
    "radio show",
    "tile shop",
];
const BLURBS: &[&str] = &[
    "Open every Saturday from ten until the bread runs out.",
    "Small, friendly and slightly chaotic. Drop by and say hello.",
    "Handmade in small batches. Ask about commissions.",
    "New episodes on the first Monday of every month.",
    "Bring your own mug and get ten per cent off.",
    "We meet on Thursdays; beginners very welcome.",
    "Sunny, quiet and five minutes from the station.",
    "",
];

/// Seed parameters (CLI flags).
#[derive(Debug, Clone, Copy)]
pub struct SeedOptions {
    pub width: u32,
    pub height: u32,
    pub members: u32,
    pub listings: u32,
    /// Remove existing seed data first.
    pub reset: bool,
    /// Seed of the deterministic generator for titles, colours and placements.
    pub rng_seed: u64,
}

#[derive(Debug, Clone, Default)]
pub struct SeedReport {
    /// `false` when an existing seed was found and only republished.
    pub created: bool,
    pub users: usize,
    pub listings: usize,
    pub images: usize,
    pub image_objects: usize,
    pub publish: publisher::Report,
}

/// Runs the seed. Refuses to run in production.
pub async fn run<S: ObjectStore>(
    pool: &PgPool,
    store: S,
    config: &Config,
    opts: SeedOptions,
) -> anyhow::Result<SeedReport> {
    if config.environment == Environment::Production {
        bail!("refusing to seed a production environment");
    }
    let limits = GrowthLimits {
        max_width: config.limits.world.max_width,
        max_height: config.limits.world.max_height,
        grow_per_edge_max: config.limits.world.grow_per_edge_max,
    };
    let target = WorldBounds::centred(
        NonZeroU32::new(opts.width).context("--width must be positive")?,
        NonZeroU32::new(opts.height).context("--height must be positive")?,
        &limits,
    )?;

    // A seed is "present" when seed users rent tiles. Seed users from before rentals (M1–M3) have
    // listings but no rentals: they are cleaned up and seeded again.
    let pattern = format!("%@{EMAIL_DOMAIN}");
    let already = sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM rentals r JOIN users u ON u.id = r.renter_id WHERE u.email LIKE $1
           ) AS "exists!""#,
        pattern
    )
    .fetch_one(pool)
    .await?;
    if opts.reset || !already {
        reset(pool, &store, config).await?;
    }

    let mut report = SeedReport::default();
    if opts.reset || !already {
        report = create(pool, &store, config, opts, target).await?;
        report.created = true;
    } else {
        tracing::info!("seed data already present; republishing (use --reset to recreate)");
        publisher::enqueue_full_rebuild(pool, &store).await?;
    }

    let publisher = Publisher::new(pool.clone(), store, config);
    report.publish = publisher.drain().await?;
    let status = publish_jobs::status(pool).await?;
    if status.failing > 0 {
        bail!(
            "{} publish job(s) failed: {}",
            status.failing,
            status.last_error.unwrap_or_default()
        );
    }
    Ok(report)
}

/// Deletes the seed users' rentals, listings and images, their bucket objects and pending jobs. Seed
/// users who ever held coins keep their row and account (ledger rows are never deleted, so such users
/// cannot be hard-deleted) and are reused by the next seed; the others are deleted. The world row is
/// kept (the world never shrinks; the new seed only grows it), and so are chunk rows, so chunk versions
/// keep increasing and never reuse a key a browser may have cached as immutable.
async fn reset<S: ObjectStore>(pool: &PgPool, store: &S, config: &Config) -> anyhow::Result<()> {
    let pattern = format!("%@{EMAIL_DOMAIN}");
    let images = sqlx::query_scalar!(
        "SELECT i.id FROM images i JOIN users u ON u.id = i.owner_id WHERE u.email LIKE $1",
        pattern
    )
    .fetch_all(pool)
    .await?;
    let listings = sqlx::query!(
        "SELECT l.id, l.rev FROM listings l JOIN users u ON u.id = l.owner_id WHERE u.email LIKE $1",
        pattern
    )
    .fetch_all(pool)
    .await?;

    let mut tx = pool.begin().await?;
    sqlx::query!("DELETE FROM publish_jobs")
        .execute(&mut *tx)
        .await?;
    // Wallet holds of their rentals (store mode) go first: they keep rentals and users from being
    // deleted (the coins themselves live in the store and are not touched).
    sqlx::query!(
        "DELETE FROM wallet_attention WHERE hold_id IN (
           SELECT h.hold_id FROM wallet_holds h JOIN users u ON u.id = h.user_id WHERE u.email LIKE $1)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM wallet_holds WHERE user_id IN (SELECT id FROM users WHERE email LIKE $1)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM rentals WHERE renter_id IN (SELECT id FROM users WHERE email LIKE $1)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM listings WHERE owner_id IN (SELECT id FROM users WHERE email LIKE $1)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM images WHERE owner_id IN (SELECT id FROM users WHERE email LIKE $1)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM users u WHERE u.email LIKE $1
           AND NOT EXISTS (SELECT 1 FROM accounts a WHERE a.user_id = u.id)",
        pattern
    )
    .execute(&mut *tx)
    .await?;
    // Their tiles changed, so (like any writer) bump every chunk: no key is ever rewritten.
    sqlx::query!("UPDATE chunks SET version = version + 1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let mut keys: Vec<String> = images
        .iter()
        .flat_map(|id| {
            config
                .limits
                .images
                .variant_sizes_px
                .iter()
                .map(move |s| published::image_key(*id, *s))
        })
        .collect();
    for l in &listings {
        keys.extend((1..=l.rev).map(|rev| published::listing_key(l.id, rev)));
    }
    store.delete(&keys).await?;
    tracing::info!(
        images = images.len(),
        listings = listings.len(),
        objects = keys.len(),
        "previous seed removed"
    );
    Ok(())
}

struct PlannedImage {
    id: Uuid,
    owner: Uuid,
    rgb: [u8; 3],
    text: String,
}

struct PlannedListing {
    id: Uuid,
    owner: Uuid,
    title: String,
    description: String,
    link_url: Option<String>,
    contact: Option<String>,
    images: Vec<Uuid>,
    x: i32,
    y: i32,
    /// Rental length, one of `pricing.durations_days`.
    days: u32,
    /// The rental started this many whole days ago (`< days`), so end dates vary.
    started_days_ago: u32,
}

async fn create<S: ObjectStore>(
    pool: &PgPool,
    store: &S,
    config: &Config,
    opts: SeedOptions,
    target: WorldBounds,
) -> anyhow::Result<SeedReport> {
    let mut rng = SplitMix64(opts.rng_seed);

    // Seed users kept by an earlier reset (they hold coins) are reused by email.
    let pattern = format!("%@{EMAIL_DOMAIN}");
    let existing: HashMap<String, Uuid> = sqlx::query!(
        "SELECT DISTINCT ON (email) email, id FROM users WHERE email LIKE $1 ORDER BY email, created_at",
        pattern
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| (r.email, r.id))
    .collect();
    let id_for = |email: &str| existing.get(email).copied().unwrap_or_else(Uuid::now_v7);

    // Users: one admin and `members` members.
    let admin = id_for(ADMIN_EMAIL);
    let mut user_ids = vec![admin];
    let mut emails = vec![ADMIN_EMAIL.to_owned()];
    let mut names = vec!["Admin".to_owned()];
    let mut roles = vec!["admin".to_owned()];
    let mut members: Vec<(Uuid, String)> = Vec::new();
    for i in 0..opts.members as usize {
        let base = MEMBER_NAMES[i % MEMBER_NAMES.len()];
        let name = match i / MEMBER_NAMES.len() {
            0 => base.to_owned(),
            n => format!("{base} {}", n + 1),
        };
        let email = format!(
            "{}{}@{EMAIL_DOMAIN}",
            ascii_slug(base),
            match i / MEMBER_NAMES.len() {
                0 => String::new(),
                n => (n + 1).to_string(),
            }
        );
        let id = id_for(&email);
        user_ids.push(id);
        emails.push(email);
        names.push(name.clone());
        roles.push("member".to_owned());
        members.push((id, name));
    }
    if members.is_empty() {
        members.push((admin, "Admin".to_owned()));
    }

    // Listings, their pictures and tiles.
    // Tiles held by real members are left alone.
    let taken: HashSet<(i32, i32)> = sqlx::query!(
        "SELECT x, y FROM rentals WHERE status <> 'cancelled' AND upper(blocking_period) > now()"
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| (r.x, r.y))
    .collect();
    let tiles: Vec<(i32, i32)> = place(&mut rng, target, opts.listings as usize)
        .into_iter()
        .filter(|t| !taken.contains(t))
        .collect();
    let max_images = config.limits.images.per_listing.clamp(1, 3);
    let mut images: Vec<PlannedImage> = Vec::new();
    let mut listings: Vec<PlannedListing> = Vec::new();
    for (x, y) in tiles {
        let (owner, owner_name) = members[rng.below(members.len())].clone();
        let thing = THINGS[rng.below(THINGS.len())];
        let title = if rng.below(2) == 0 {
            format!("{}'s {thing}", first_word(&owner_name))
        } else {
            format!("{} {thing}", PLACES[rng.below(PLACES.len())])
        };
        let hue = rng.below(360);
        let count = 1 + rng.below(max_images as usize);
        let mut listing_images = Vec::new();
        for pos in 0..count {
            let id = Uuid::now_v7();
            let light = 38 + 12 * pos as u32;
            images.push(PlannedImage {
                id,
                owner,
                rgb: hsl_to_rgb(
                    hue as u32,
                    55 + rng.below(25) as u32,
                    light + rng.below(10) as u32,
                ),
                text: if pos == 0 {
                    initials(&title)
                } else {
                    (pos + 1).to_string()
                },
            });
            listing_images.push(id);
        }
        let slug = ascii_slug(&title);
        let durations = &config.pricing.durations_days;
        let days = durations
            .get(rng.below(durations.len()))
            .copied()
            .unwrap_or(1);
        listings.push(PlannedListing {
            days,
            started_days_ago: rng.below(days as usize) as u32,
            id: Uuid::now_v7(),
            owner,
            description: BLURBS[rng.below(BLURBS.len())].to_owned(),
            link_url: (rng.below(2) == 0).then(|| format!("https://example.com/{slug}")),
            contact: (rng.below(2) == 0).then(|| format!("@{}", ascii_slug(&owner_name))),
            title,
            images: listing_images,
            x,
            y,
        });
    }

    // Pictures first, so every document that references them can resolve.
    let image_objects = upload_pictures(store, config, &images).await?;

    // Chunk versions continue above every chunk document already in the bucket, so a fresh database
    // never rewrites an immutable key with different content.
    let floor = bucket_chunk_version_floor(store).await?;

    let mut tx = pool.begin().await?;
    match world::get(&mut *tx).await? {
        None => {
            sqlx::query!(
                "INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (1, $1, $2, $3, $4)",
                target.min_x(),
                target.max_x(),
                target.min_y(),
                target.max_y()
            )
            .execute(&mut *tx)
            .await?;
        }
        Some(existing) => {
            let b = existing.bounds;
            let union = WorldBounds::new(
                b.min_x().min(target.min_x()),
                b.max_x().max(target.max_x()),
                b.min_y().min(target.min_y()),
                b.max_y().max(target.max_y()),
            )?;
            if union != b {
                world::set_bounds(&mut *tx, union).await?;
            }
        }
    }

    sqlx::query!(
        "INSERT INTO users (id, email, display_name, role)
         SELECT * FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[])
         ON CONFLICT (id) DO UPDATE SET display_name = EXCLUDED.display_name, role = EXCLUDED.role",
        &user_ids,
        &emails,
        &names,
        &roles
    )
    .execute(&mut *tx)
    .await?;

    let ids: Vec<Uuid> = images.iter().map(|i| i.id).collect();
    let owners: Vec<Uuid> = images.iter().map(|i| i.owner).collect();
    let accents: Vec<String> = images.iter().map(|i| hex(i.rgb)).collect();
    let side = config
        .limits
        .images
        .variant_sizes_px
        .iter()
        .copied()
        .max()
        .and_then(|s| i32::try_from(s).ok());
    sqlx::query!(
        "INSERT INTO images (id, owner_id, status, accent_color, original_width, original_height, ready_at)
         SELECT id, owner_id, 'ready', accent, $4, $4, now()
         FROM UNNEST($1::uuid[], $2::uuid[], $3::text[]) AS t (id, owner_id, accent)",
        &ids,
        &owners,
        &accents,
        side
    )
    .execute(&mut *tx)
    .await?;

    let l_ids: Vec<Uuid> = listings.iter().map(|l| l.id).collect();
    let l_owners: Vec<Uuid> = listings.iter().map(|l| l.owner).collect();
    let titles: Vec<String> = listings.iter().map(|l| l.title.clone()).collect();
    let descriptions: Vec<String> = listings.iter().map(|l| l.description.clone()).collect();
    let links: Vec<Option<String>> = listings.iter().map(|l| l.link_url.clone()).collect();
    let contacts: Vec<Option<String>> = listings.iter().map(|l| l.contact.clone()).collect();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title, description, link_url, contact)
         SELECT * FROM UNNEST($1::uuid[], $2::uuid[], $3::text[], $4::text[], $5::text[], $6::text[])",
        &l_ids,
        &l_owners,
        &titles,
        &descriptions,
        &links as &[Option<String>],
        &contacts as &[Option<String>]
    )
    .execute(&mut *tx)
    .await?;

    let (mut li_listing, mut li_pos, mut li_image) = (Vec::new(), Vec::new(), Vec::new());
    for l in &listings {
        for (pos, image) in (0i32..).zip(&l.images) {
            li_listing.push(l.id);
            li_pos.push(pos);
            li_image.push(*image);
        }
    }
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id)
         SELECT * FROM UNNEST($1::uuid[], $2::int[], $3::uuid[])",
        &li_listing,
        &li_pos,
        &li_image
    )
    .execute(&mut *tx)
    .await?;

    pay_and_rent(&mut tx, config, &listings).await?;

    let coords: Vec<ChunkCoord> = listings
        .iter()
        .map(|l| chunk_of(l.x, l.y))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    chunks::bump(&mut *tx, &coords, floor).await?;
    tx.commit().await?;

    // A full rebuild also refreshes chunks from an earlier seed that are now empty.
    publisher::enqueue_full_rebuild(pool, store).await?;

    Ok(SeedReport {
        created: true,
        users: user_ids.len(),
        listings: listings.len(),
        images: images.len(),
        image_objects,
        publish: publisher::Report::default(),
    })
}

/// Rents every planned tile the way members do, through the ledger: each owner gets a `grant` from
/// the mint covering their rentals plus one longest rental to spare, then pays one `rent` transfer
/// per tile. The rentals started up to a duration ago, so their end dates vary. Caps are not applied
/// (the seed may give one member more tiles than `limits.rentals.active_per_user`).
async fn pay_and_rent(
    conn: &mut sqlx::PgConnection,
    config: &Config,
    listings: &[PlannedListing],
) -> anyhow::Result<()> {
    let run = Uuid::now_v7();
    let pricing = rentals::pricing(config);
    let now = rentals::truncate(OffsetDateTime::now_utc());
    let spare = rental_price(
        pricing.durations_days.iter().copied().max().unwrap_or(1),
        pricing.coins_per_day,
    )?;
    let mut owed: BTreeMap<Uuid, i64> = BTreeMap::new();
    for l in listings {
        *owed.entry(l.owner).or_default() += rental_price(l.days, pricing.coins_per_day)?;
    }
    let max = config.limits.coins.member_balance_max;
    let mut accounts = HashMap::new();
    for (owner, total) in &owed {
        let account = repo_ledger::ensure_member_account(&mut *conn, *owner).await?;
        accounts.insert(*owner, account);
        ledger::transfer(
            &mut *conn,
            &TransferRequest {
                kind: TransferKind::Grant,
                idempotency_key: format!("seed:{run}:grant:{owner}"),
                created_by: None,
                memo: Some("Seed coins"),
                from: MINT,
                to: account,
                amount: total + spare,
            },
            max,
        )
        .await?;
    }
    for l in listings {
        let price = rental_price(l.days, pricing.coins_per_day)?;
        let account = accounts
            .get(&l.owner)
            .copied()
            .context("seed owner without an account")?;
        let memo = format!("Tile {}, {} · {} days", l.x, l.y, l.days);
        let transfer = ledger::transfer(
            &mut *conn,
            &TransferRequest {
                kind: TransferKind::Rent,
                idempotency_key: format!("seed:{run}:rent:{}", l.id),
                created_by: Some(l.owner),
                memo: Some(&memo),
                from: account,
                to: REVENUE,
                amount: price,
            },
            max,
        )
        .await?;
        let start = now - Duration::days(i64::from(l.started_days_ago));
        let end = start + Duration::days(i64::from(l.days));
        repo_rentals::insert(
            &mut *conn,
            &NewRental {
                id: Uuid::now_v7(),
                x: l.x,
                y: l.y,
                renter_id: l.owner,
                listing_id: Some(l.id),
                start,
                end,
                blocked_until: end + Duration::days(i64::from(pricing.grace_days)),
                price,
                transfer_id: Some(transfer.transfer().id),
                hold_id: None,
            },
        )
        .await?;
    }
    Ok(())
}

/// Renders every variant of every picture off the async runtime and uploads it as WebP.
async fn upload_pictures<S: ObjectStore>(
    store: &S,
    config: &Config,
    images: &[PlannedImage],
) -> anyhow::Result<usize> {
    let sizes = config.limits.images.variant_sizes_px.clone();
    let concurrency = usize::try_from(config.publisher.concurrency)
        .unwrap_or(1)
        .max(1);
    let uploads = stream::iter(images)
        .map(|img| {
            let sizes = sizes.clone();
            let (rgb, text, id) = (img.rgb, img.text.clone(), img.id);
            async move {
                let encoded = tokio::task::spawn_blocking(move || {
                    sizes
                        .into_iter()
                        .map(|s| Ok((s, webp(&render(s, rgb, &text))?)))
                        .collect::<Result<Vec<_>, image::ImageError>>()
                })
                .await??;
                let written = encoded.len();
                for (size, bytes) in encoded {
                    store
                        .put(
                            &published::image_key(id, size),
                            bytes,
                            storage::WEBP,
                            storage::CACHE_IMMUTABLE,
                        )
                        .await?;
                }
                anyhow::Ok(written)
            }
        })
        .buffer_unordered(concurrency);
    let counts: Vec<usize> = uploads.try_collect().await?;
    Ok(counts.into_iter().sum())
}

/// One more than the highest chunk version of any `c/{cx}_{cy}/v{n}.json` in the bucket (1 if none).
/// Listing every chunk key (not only those in `world.json`) also covers empty chunks and versions
/// written after the last `world.json`.
async fn bucket_chunk_version_floor<S: ObjectStore>(store: &S) -> anyhow::Result<i64> {
    let keys = store.list("c/").await?;
    Ok(keys
        .iter()
        .filter_map(|k| published::chunk_version_of_key(k))
        .max()
        .map_or(1, |v| v.saturating_add(1)))
}

/// Picks `count` distinct tiles inside `bounds`, denser towards the origin (weighted sampling without
/// replacement, Efraimidis–Spirakis), so the default view looks lived-in.
fn place(rng: &mut SplitMix64, bounds: WorldBounds, count: usize) -> Vec<(i32, i32)> {
    let sigma = f64::from(bounds.width().get().min(bounds.height().get())) / 4.0;
    let mut keyed: Vec<(f64, i32, i32)> = Vec::new();
    for y in bounds.min_y()..=bounds.max_y() {
        for x in bounds.min_x()..=bounds.max_x() {
            let d2 = f64::from(x).powi(2) + f64::from(y).powi(2);
            let weight = (-d2 / (2.0 * sigma * sigma)).exp() + 0.02;
            // u^(1/w) ordered descending ⇔ ln(u)/w descending.
            let u = rng.unit().max(f64::MIN_POSITIVE);
            keyed.push((u.ln() / weight, x, y));
        }
    }
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    keyed
        .into_iter()
        .take(count)
        .map(|(_, x, y)| (x, y))
        .collect()
}

/// HSL (degrees, percent, percent) to RGB.
fn hsl_to_rgb(h: u32, s: u32, l: u32) -> [u8; 3] {
    let (h, s, l) = (
        f64::from(h % 360),
        f64::from(s.min(100)) / 100.0,
        f64::from(l.min(100)) / 100.0,
    );
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn first_word(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Lower-case ASCII letters and digits, other runs collapsed to `-`.
fn ascii_slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = match c {
            'á' | 'à' | 'Á' => 'a',
            'é' | 'É' => 'e',
            'í' | 'Í' => 'i',
            'ó' | 'Ó' => 'o',
            'ú' | 'Ú' => 'u',
            'ñ' => 'n',
            other => other,
        };
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Small deterministic PRNG (SplitMix64): stable across platforms and crate versions.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in `0..n` (`n > 0`; returns 0 for `n == 0`).
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        (self.next() % n as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: GrowthLimits = GrowthLimits {
        max_width: 4096,
        max_height: 4096,
        grow_per_edge_max: 256,
    };

    fn world(w: u32, h: u32) -> WorldBounds {
        WorldBounds::centred(
            NonZeroU32::new(w).unwrap(),
            NonZeroU32::new(h).unwrap(),
            &LIMITS,
        )
        .unwrap()
    }

    #[test]
    fn placements_are_distinct_inside_and_deterministic() {
        let bounds = world(64, 64);
        let a = place(&mut SplitMix64(7), bounds, 300);
        let b = place(&mut SplitMix64(7), bounds, 300);
        assert_eq!(a, b);
        assert_eq!(a.len(), 300);
        assert_eq!(a.iter().collect::<HashSet<_>>().len(), 300);
        assert!(a.iter().all(|&(x, y)| bounds.contains(x.into(), y.into())));
        // Denser near the origin than in the outer ring.
        let near = a
            .iter()
            .filter(|(x, y)| x.abs() < 16 && y.abs() < 16)
            .count();
        assert!(near > a.len() / 2, "{near}");
    }

    #[tokio::test]
    async fn the_version_floor_covers_every_chunk_key_in_the_bucket() {
        let store = crate::storage::MemoryStore::new();
        assert_eq!(bucket_chunk_version_floor(&store).await.unwrap(), 1);
        for key in ["c/0_0/v3.json", "c/-1_0/v17.json", "l/x/r40.json"] {
            store
                .put(key, b"{}".to_vec(), storage::JSON, storage::CACHE_IMMUTABLE)
                .await
                .unwrap();
        }
        // world.json (absent here) would not list an empty chunk or a version newer than itself.
        assert_eq!(bucket_chunk_version_floor(&store).await.unwrap(), 18);
    }

    #[test]
    fn placements_cap_at_the_world_area() {
        assert_eq!(place(&mut SplitMix64(1), world(4, 4), 100).len(), 16);
    }

    #[test]
    fn hsl_primaries() {
        assert_eq!(hsl_to_rgb(0, 100, 50), [255, 0, 0]);
        assert_eq!(hsl_to_rgb(120, 100, 50), [0, 255, 0]);
        assert_eq!(hsl_to_rgb(240, 100, 50), [0, 0, 255]);
        assert_eq!(hsl_to_rgb(0, 0, 100), [255, 255, 255]);
    }

    #[test]
    fn slugs_are_ascii() {
        assert_eq!(ascii_slug("Ana's bakery"), "ana-s-bakery");
        assert_eq!(ascii_slug("Cádiz café"), "cadiz-cafe");
        assert_eq!(ascii_slug("Inés"), "ines");
    }

    #[test]
    fn rng_is_uniformish() {
        let mut r = SplitMix64(42);
        let mut counts = [0usize; 4];
        for _ in 0..4000 {
            counts[r.below(4)] += 1;
        }
        assert!(
            counts.iter().all(|&c| (800..1200).contains(&c)),
            "{counts:?}"
        );
        assert!((0..1000).all(|_| (0.0..1.0).contains(&r.unit())));
    }
}
