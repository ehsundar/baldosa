//! Fixtures shared by the integration tests: rows written with plain SQL, as a writer would.
#![allow(dead_code, clippy::unwrap_used)]

pub mod fake_wallet;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tiles::repo::{
    chunks,
    publish_jobs::{self, JobKind},
};
use tiles_core::grid::{ChunkCoord, chunk_of};
use tower::ServiceExt;
use uuid::Uuid;

pub const CHECK_VIOLATION: &str = "23514";
pub const UNIQUE_VIOLATION: &str = "23505";
pub const EXCLUSION_VIOLATION: &str = "23P01";
pub const FOREIGN_KEY_VIOLATION: &str = "23503";

pub fn sqlstate(err: &sqlx::Error) -> Option<String> {
    err.as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
}

/// A 16 × 16 world, `[-8, 7]²`.
pub async fn world(pool: &PgPool) {
    sqlx::query!("INSERT INTO world (id, min_x, max_x, min_y, max_y) VALUES (1, -8, 7, -8, 7)")
        .execute(pool)
        .await
        .unwrap();
}

/// The platform user id the fake gateway sends for `email` (stable, so a user created with
/// [`user`] is the one a request signed in with that email acts as).
pub fn uid(email: &str) -> Uuid {
    let digest = Sha256::digest(email.trim().to_lowercase().as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    Uuid::from_bytes(bytes)
}

/// The platform session the fake gateway reports.
pub const SESSION: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0100);

/// The permissions identity's `member` role grants in Baldosa (identity/config/default.toml): what
/// every signed-in test user has. Admin tests sign in as [`ADMIN_EMAIL`].
pub const MEMBER_PERMISSIONS: &str = "baldosa.profile.update,baldosa.session.revoke_all,\
baldosa.rental.create,baldosa.rental.renew,baldosa.rental.attach_ad,\
baldosa.listing.report";

/// The fake gateway also grants this person identity's `baldosa.admin` role (`baldosa.admin.*`): Baldosa
/// recognises admins only by that permission (ADR-0037).
pub const ADMIN_EMAIL: &str = "boss@example.com";

/// The permissions the fake gateway sends for `email`.
pub fn permissions_of(email: &str) -> String {
    if email.trim().eq_ignore_ascii_case(ADMIN_EMAIL) {
        format!("{MEMBER_PERMISSIONS},baldosa.admin.*")
    } else {
        MEMBER_PERMISSIONS.to_owned()
    }
}

/// Requests "through the gateway": the `X-Auth-*` headers the identity service adds for a signed-in
/// person. The credential the tests pass around is simply the email.
pub trait SignedInAs {
    fn signed_in_as(self, email: impl AsRef<str>) -> Self;
}

impl SignedInAs for axum::http::request::Builder {
    fn signed_in_as(self, email: impl AsRef<str>) -> Self {
        let email = email.as_ref();
        self.header("x-auth-user-id", uid(email).to_string())
            .header("x-auth-session-id", SESSION.to_string())
            .header("x-auth-email", email)
            .header("x-auth-via", "cookie")
            .header("x-auth-permissions", permissions_of(email))
    }
}

/// Signs `email` in (the first request creates the Baldosa user); returns `(credential, user id)`.
pub async fn sign_in(app: &Router, email: &str) -> (String, Uuid) {
    let resp = app
        .clone()
        .oneshot(
            Request::get("/v1/auth/session")
                .signed_in_as(email)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    (
        email.to_owned(),
        body["user"]["id"].as_str().unwrap().parse().unwrap(),
    )
}

pub async fn user(pool: &PgPool, name: &str) -> Uuid {
    let email = format!("{}@example.com", name.to_lowercase());
    let id = uid(&email);
    // A member Baldosa has seen, as their first request would leave them (no users table, ADR-0037).
    sqlx::query!(
        "INSERT INTO members (user_id, display_name) VALUES ($1, $2)",
        id,
        name
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO people (id, email, name) VALUES ($1, $2, $3)",
        id,
        email,
        name
    )
    .execute(pool)
    .await
    .unwrap();
    id
}

pub async fn ready_image(pool: &PgPool, owner: Uuid, accent: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO images (id, owner_id, status, accent_color, ready_at) VALUES ($1, $2, 'ready', $3, now())",
        id,
        owner,
        accent
    )
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A listing with `images` (position order) placed on `(x, y)`, its chunk bumped and publish jobs
/// queued — everything a writer does in one transaction.
pub async fn placed_listing(
    pool: &PgPool,
    owner: Uuid,
    title: &str,
    images: &[Uuid],
    (x, y): (i32, i32),
) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, $3)",
        id,
        owner,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (pos, image) in (0i32..).zip(images) {
        sqlx::query!(
            "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, $2, $3)",
            id,
            pos,
            image
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    rent_tile(&mut tx, owner, Some(id), (x, y), 30).await;
    let coord = chunk_of(x, y);
    chunks::bump(&mut *tx, &[coord], 1).await.unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Listing, &id.to_string())
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Chunk, &coord.key())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

/// A paid rental of `(x, y)` for `days` days from now: the renter gets a one-pass tile lot of `days`
/// and uses it, and the rental row shows `listing`. No outbox work (callers decide). Returns the rental
/// id.
pub async fn rent_tile(
    conn: &mut sqlx::PgConnection,
    renter: Uuid,
    listing: Option<Uuid>,
    tile: (i32, i32),
    days: i64,
) -> Uuid {
    try_rent_tile(conn, renter, listing, tile, days)
        .await
        .unwrap()
}

/// [`rent_tile`], returning the database's refusal of the rental row (overlap, listing in use).
pub async fn try_rent_tile(
    conn: &mut sqlx::PgConnection,
    renter: Uuid,
    listing: Option<Uuid>,
    (x, y): (i32, i32),
    days: i64,
) -> Result<Uuid, sqlx::Error> {
    use tiles::repo::{
        passes::{self, NewPassGrant},
        rentals::{self, NewRental},
    };
    use time::{Duration, OffsetDateTime};

    let d = i32::try_from(days).unwrap();
    let grant = Uuid::now_v7();
    passes::insert_grant(
        &mut *conn,
        &NewPassGrant {
            grant_id: grant,
            order_id: grant,
            user_id: renter,
            kind: "tile",
            days: d,
            quantity: 1,
            message_id: grant,
        },
    )
    .await
    .unwrap();
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let end = now + Duration::days(days);
    let id = Uuid::now_v7();
    rentals::insert(
        &mut *conn,
        &NewRental {
            id,
            x,
            y,
            renter_id: renter,
            listing_id: listing,
            start: now,
            end,
            blocked_until: end + Duration::days(3),
            price: 0,
            hold_id: None,
        },
    )
    .await?;
    passes::insert_use(
        &mut *conn,
        grant,
        renter,
        "tile",
        d,
        id,
        &format!("test:rent:{id}"),
    )
    .await?;
    Ok(id)
}

/// A listing with `images` that is on no tile (a draft or archived listing).
pub async fn draft_listing(pool: &PgPool, owner: Uuid, title: &str, images: &[Uuid]) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, $3)",
        id,
        owner,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    for (pos, image) in (0i32..).zip(images) {
        sqlx::query!(
            "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, $2, $3)",
            id,
            pos,
            image
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    id
}

/// Moves every rental `days` into the past (the clock cannot be changed, so time travels this way).
pub async fn age_rentals(pool: &PgPool, days: i32) {
    sqlx::query!(
        "UPDATE rentals SET period = tstzrange(lower(period) - make_interval(days => $1),
                                             upper(period) - make_interval(days => $1)),
                            blocking_period = tstzrange(lower(blocking_period) - make_interval(days => $1),
                                                        upper(blocking_period) - make_interval(days => $1))",
        days
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Edits a listing's title the way a writer would: bump `rev` and the chunk, queue jobs.
pub async fn retitle(pool: &PgPool, listing: Uuid, title: &str, coord: ChunkCoord) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET title = $2, rev = rev + 1, updated_at = now() WHERE id = $1",
        listing,
        title
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    chunks::bump(&mut *tx, &[coord], 1).await.unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Listing, &listing.to_string())
        .await
        .unwrap();
    publish_jobs::enqueue(&mut *tx, JobKind::Chunk, &coord.key())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

pub async fn pending_jobs(pool: &PgPool) -> i64 {
    sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM publish_jobs"#)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Makes every backed-off job due now.
pub async fn make_jobs_due(pool: &PgPool) {
    sqlx::query!("UPDATE publish_jobs SET run_after = now()")
        .execute(pool)
        .await
        .unwrap();
}
