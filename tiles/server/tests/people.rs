//! No users table (ADR-0037, `tiles/docs/auth.md`): the caller comes from the gateway's headers, admins
//! are recognised by the platform permission alone, and identity's events keep the people cache that
//! names other people and decides whether their tiles stay on the wall.
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use common::{ADMIN_EMAIL, SignedInAs, fake_wallet, placed_listing, ready_image, sign_in, world};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tiles::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
    jobs,
};
use tower::ServiceExt;
use uuid::Uuid;

fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.store.internal_url = fake_wallet::current().url;
    // `jobs::build` must never reach the development bucket (tests/jobs.rs).
    c.storage.public_bucket = "tiles-tests-have-no-bucket".into();
    c.storage.private_bucket = c.storage.public_bucket.clone();
    c
}

fn app(pool: &PgPool) -> Router {
    router(AppState::new(pool.clone(), config()).unwrap()).unwrap()
}

async fn screen(
    app: &Router,
    route: &str,
    email: &str,
    permissions: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::get(format!("/v1/ui/screens{route}"))
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .signed_in_as(email)
        .body(Body::empty())
        .unwrap();
    if let Some(p) = permissions {
        req.headers_mut()
            .insert("x-auth-permissions", p.parse().unwrap());
    }
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Publishes one of identity's events, as identity would.
async fn identity_event(pool: &PgPool, topic: &str, user: Uuid, profile: Value) {
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("identity", config().limits.bus)
        .publish(
            &mut c,
            bus::Message::new(topic, json!({ "user_id": user, "profile": profile }))
                .key(user.to_string()),
        )
        .await
        .unwrap();
}

async fn live(pool: &PgPool, listing: Uuid) -> bool {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM public_tiles WHERE listing_id = $1) AS "e!""#,
        listing
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn headers_alone_sign_people_in_and_admins_are_a_permission(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let app = app(&pool);
    // Nothing stored about Ana: her first request makes her a member, named by the headers.
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    let name = sqlx::query_scalar!(
        r#"SELECT p.display_name AS "n!" FROM members m JOIN people p ON p.id = m.user_id
            WHERE m.user_id = $1"#,
        ana
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(name, "ana");

    // The admin screens follow the platform permission, whatever the email.
    assert_eq!(
        screen(&app, "/admin", "ana@example.com", None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        screen(&app, "/admin", "ana@example.com", Some("tiles.admin.*"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        screen(&app, "/admin", ADMIN_EMAIL, Some("tiles.rental.*"))
            .await
            .0,
        StatusCode::FORBIDDEN,
        "an email grants nothing"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn identity_events_name_people_and_move_their_tiles(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    // Without the publisher: a purged picture would wait for a render from the CMS, which this test
    // does not run (`outbox.rs` covers pictures coming back).
    let mut c = config();
    c.publisher.enabled = false;
    let bus = jobs::build(pool.clone(), &c).await.unwrap();
    let app = app(&pool);
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    let listing = placed_listing(&pool, ana, "Ana's bakery", &[image], (1, 1)).await;
    assert!(live(&pool, listing).await);
    let rev = async || {
        sqlx::query_scalar!("SELECT rev FROM listings WHERE id = $1", listing)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let before = rev().await;

    // Another person (the admin) sees Ana named from the cache; identity's update renames her.
    let (_, list) = screen(&app, "/admin/users?q=ana", ADMIN_EMAIL, None).await;
    assert!(list.to_string().contains("ana@example.com"), "{list}");
    identity_event(
        &pool,
        "identity.user.updated",
        ana,
        json!({ "email": "ana.p@example.com", "name": "Ana", "picture": "https://example.com/a.png", "status": "active" }),
    )
    .await;
    assert!(bus.drain().await.unwrap() >= 1);
    let (_, list) = screen(&app, "/admin/users?q=ana.p", ADMIN_EMAIL, None).await;
    assert!(list.to_string().contains("ana.p@example.com"), "{list}");
    // Her tiles carry her platform name and picture, and are published again.
    let owner = sqlx::query!(
        "SELECT owner_display_name, owner_avatar_url FROM public_tiles WHERE listing_id = $1",
        listing
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner.owner_display_name.as_deref(), Some("Ana"));
    assert_eq!(
        owner.owner_avatar_url.as_deref(),
        Some("https://example.com/a.png")
    );
    assert_eq!(rev().await, before + 1);
    // A new name alone does it too; the same profile again does not.
    for _ in 0..2 {
        identity_event(
            &pool,
            "identity.user.updated",
            ana,
            json!({ "email": "ana.p@example.com", "name": "Ana P.", "picture": "https://example.com/a.png", "status": "active" }),
        )
        .await;
        bus.drain().await.unwrap();
        assert_eq!(rev().await, before + 2);
    }

    // Suspended on the platform: her tile leaves the wall; restored, it comes back.
    identity_event(
        &pool,
        "identity.user.suspended",
        ana,
        json!({ "email": "ana.p@example.com", "name": "Ana", "picture": null, "status": "suspended" }),
    )
    .await;
    bus.drain().await.unwrap();
    assert!(!live(&pool, listing).await);
    identity_event(
        &pool,
        "identity.user.restored",
        ana,
        json!({ "email": "ana.p@example.com", "name": "Ana", "picture": null, "status": "active" }),
    )
    .await;
    bus.drain().await.unwrap();
    assert!(live(&pool, listing).await);

    // Suspended in Baldosa: a visitor, whatever the platform says.
    sqlx::query!(
        "UPDATE members SET suspended_at = now() WHERE user_id = $1",
        ana
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, _) = screen(&app, "/wallet", "ana@example.com", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!live(&pool, listing).await);
}

/// ADR-0070: whoever deletes their account leaves the wall at once, and leaves nothing of theirs behind.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deleted_account_takes_its_tiles_and_pictures_with_it(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let mut c = config();
    c.publisher.enabled = false;
    let bus = jobs::build(pool.clone(), &c).await.unwrap();
    let app = app(&pool);
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    let (_, ben) = sign_in(&app, "ben@example.com").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    let up = placed_listing(&pool, ana, "Ana's bakery", &[image], (1, 1)).await;
    let saved = ready_image(&pool, ana, "#3B82F6").await;
    common::draft_listing(&pool, ana, "Not up yet", &[saved]).await;
    let bens = ready_image(&pool, ben, "#3B82F6").await;
    let bens = placed_listing(&pool, ben, "Ben's", &[bens], (2, 1)).await;
    sqlx::query("INSERT INTO reports (id, listing_id, reporter_id, kind, reason) VALUES ($1, $2, $3, 'other', '')")
        .bind(Uuid::now_v7())
        .bind(bens)
        .bind(ana)
        .execute(&pool)
        .await
        .unwrap();

    // Twice, as the bus may deliver.
    for _ in 0..2 {
        identity_event(&pool, "identity.user.erased", ana, Value::Null).await;
        bus.drain().await.unwrap();
    }
    assert!(!live(&pool, up).await && live(&pool, bens).await);
    let left = |sql: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(ana)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    for sql in [
        "SELECT count(*) FROM listings WHERE owner_id = $1",
        "SELECT count(*) FROM members WHERE user_id = $1",
        "SELECT count(*) FROM people WHERE id = $1",
        "SELECT count(*) FROM reports WHERE reporter_id = $1",
        "SELECT count(*) FROM rentals WHERE renter_id = $1 AND status IN ('active', 'grace')",
        "SELECT count(*) FROM images WHERE owner_id = $1
            AND (unreferenced_since IS NULL OR unreferenced_since > now() - interval '1 year')",
    ] {
        assert_eq!(left(sql).await, 0, "{sql}");
    }
    let reports: i64 = sqlx::query_scalar("SELECT count(*) FROM reports")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(reports, 1, "what was reported is still looked at");
}

/// ADR-0071: what a link to a tile looks like in a message.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_link_to_a_tile_has_a_preview(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    placed_listing(&pool, ana, "Ana's <bakery>", &[image], (1, 1)).await;
    let get = async |at: &str| {
        let req = Request::get(format!("/v1/preview/{at}"))
            .body(Body::empty())
            .unwrap();
        let r = app.clone().oneshot(req).await.unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    };
    let (status, page) = get("@1,1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Ana's &lt;bakery&gt;") && page.contains(&image.to_string()));
    assert!(page.contains("a free tile next door"), "{page}");
    let (_, page) = get("@5,5,40z").await;
    assert!(page.contains("/icons/preview.png") && page.contains("Your first tile is free."));
    assert_eq!(get("@x").await.0, StatusCode::NOT_FOUND);
}
