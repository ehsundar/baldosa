//! M4 rentals, listings, reports and the admin world, through the services and the real router
//! (`tiles/docs/coins-and-rentals.md` §5–6, `tiles/docs/api.md` §3).
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use common::{fake_wallet, *};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tiles::{
    admin,
    app::{AppState, router},
    coins::Actor,
    config::Config,
    db::MIGRATOR,
    rentals::{self, PayWith, RentError, RentRequest},
    repo::{chunks, rentals as repo_rentals, world},
    store::client::StoreClient,
};
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

/// The test's configuration, paying from its fake wallet ([`fake_wallet::start_current`]).
fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.store.internal_url = fake_wallet::current().url;
    c.dev_auth = true;
    // The amounts below assume 10 coins a day, not the default 1, so a price never equals a day count.
    c.pricing.coins_per_day = 10;
    c
}

fn app(pool: &PgPool) -> Router {
    router(AppState::new(pool.clone(), config()).unwrap()).unwrap()
}

struct Resp {
    status: StatusCode,
    body: Value,
}

async fn send(app: &Router, req: Request<Body>) -> (Resp, header::HeaderMap) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (Resp { status, body }, headers)
}

async fn screen(app: &Router, route: &str, cookie: Option<&str>) -> Resp {
    let mut b = Request::get(format!("/v1/ui/screens{route}"))
        .header("baldosa-ui", "1.0")
        .header("baldosa-client", "web/0.1.0")
        .header(
            "baldosa-islands",
            "image_upload,colour_picker,tile_preview,sign_in",
        );
    if let Some(c) = cookie {
        b = b.signed_in_as(c);
    }
    send(app, b.body(Body::empty()).unwrap()).await.0
}

async fn action_keyed(app: &Router, id: &str, cookie: &str, key: &str, body: Value) -> Resp {
    send(
        app,
        Request::post(format!("/v1/ui/actions/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "web/0.1.0")
            .signed_in_as(cookie)
            .header("idempotency-key", key)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
    .0
}

async fn action(app: &Router, id: &str, cookie: &str, body: Value) -> Resp {
    action_keyed(app, id, cookie, &Uuid::now_v7().to_string(), body).await
}

async fn grant(_: &PgPool, user: Uuid, amount: i64) {
    fake_wallet::current().credit(user, amount);
}

async fn balance(_: &PgPool, user: Uuid) -> i64 {
    fake_wallet::current().balance(user)
}

fn has_key(r: &Resp, key: &str) -> bool {
    r.body["invalidate"]
        .as_array()
        .is_some_and(|a| a.contains(&json!(key)))
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

async fn rent(
    pool: &PgPool,
    user: Uuid,
    x: i64,
    y: i64,
    days: u32,
) -> Result<rentals::Rented, RentError> {
    rentals::create(
        pool,
        &config(),
        user,
        RentRequest {
            x,
            y,
            days,
            listing: None,
            pay_with: PayWith::Coins,
        },
        &Uuid::now_v7().to_string(),
        now(),
    )
    .await
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn renting_charges_once_and_publishes_the_tile(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    grant(&pool, ana_id, 1_000).await;

    // A free tile, for someone without a saved picture: a new one comes first.
    let s = screen(&app, "/rent/3/-4", Some(&ana)).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.body);
    assert_eq!(
        s.body["footer"][0]["action"]["route"],
        "/content/new/tiles.ad?then=rental.choose_ad&x=3&y=-4"
    );

    // Coordinates are canonicalised (19 wraps to 3 in a 16-wide world).
    let key = Uuid::now_v7().to_string();
    let body = json!({ "x": 19, "y": -4, "days": "30" });
    let r = action_keyed(&app, "rental.create", &ana, &key, body.clone()).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(has_key(&r, "tile:3:-4") && has_key(&r, "wallet") && has_key(&r, "chunk:0:-1"));
    let route = r.body["then"]["route"].as_str().unwrap();
    assert!(
        route.starts_with("/content/new/tiles.ad?then=rental.attach_ad&rental_id="),
        "{route}"
    );
    assert_eq!(balance(&pool, ana_id).await, 700);

    // A retry with the same key replays the result; nothing is charged twice.
    let again = action_keyed(&app, "rental.create", &ana, &key, body).await;
    assert_eq!(again.body, r.body);
    assert_eq!(balance(&pool, ana_id).await, 700);

    // Attach an ad (a CMS document, projected as a listing) to the new rental: the tile goes on
    // the wall.
    let rental: Uuid = route
        .trim_start_matches("/content/new/tiles.ad?then=rental.attach_ad&rental_id=")
        .parse()
        .unwrap();
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let ad = Uuid::now_v7();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listings (id, owner_id, title) VALUES ($1, $2, 'Ana''s bakery')",
        ad,
        ana_id
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 0, $2)",
        ad,
        image
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let saved = action(
        &app,
        "rental.attach_ad",
        &ana,
        json!({ "rental_id": rental.to_string(), "document_id": ad.to_string() }),
    )
    .await;
    assert_eq!(saved.body["status"], "ok", "{}", saved.body);
    assert!(saved.body["published"]["chunk:0,-1"].as_i64().unwrap() >= 1);
    // Back on the wall, at the tile.
    assert_eq!(
        saved.body["then"],
        json!({ "type": "grid_focus", "x": 3, "y": -4, "zoom": "medium" })
    );
    let tiles = chunks::tiles_in(&pool, (0, -32, 31, -1)).await.unwrap();
    assert_eq!(tiles.len(), 1);
    assert_eq!(
        (tiles[0].x, tiles[0].y, tiles[0].title.as_str()),
        (3, -4, "Ana's bakery")
    );
    assert!(tiles[0].rented_until.is_some());

    // The owner's tile actions and "My tiles" show it.
    let mine = screen(&app, "/me/tiles", Some(&ana)).await;
    assert!(mine.body.to_string().contains("Ana's bakery"));
}

/// The defaults: 30 welcome coins, one coin a day, a first tile of 30 days.
fn launch_app(pool: &PgPool) -> Router {
    let mut c = config();
    c.coins.welcome_bonus = 30;
    c.pricing.coins_per_day = 1;
    c.pricing.first_tile_days = 30;
    router(AppState::new(pool.clone(), c).unwrap()).unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_new_person_adds_a_picture_then_pays_and_ends_on_the_wall(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = launch_app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;

    // On the wall, a free tile offers it at once.
    let s = screen(&app, "/tile/3/-4/actions", Some(&ana)).await;
    assert!(
        s.body
            .to_string()
            .contains("Your first tile is free for 30 days."),
        "{}",
        s.body
    );
    assert_eq!(
        s.body["footer"][0]["action"]["route"],
        "/content/new/tiles.ad?then=rental.choose_ad&x=3&y=-4"
    );

    // First the picture: no length, no form that pays.
    let s = screen(&app, "/rent/3/-4", Some(&ana)).await;
    assert_eq!(s.body["id"], "first_tile", "{}", s.body);
    assert_eq!(
        s.body["footer"][0]["action"]["route"],
        "/content/new/tiles.ad?then=rental.choose_ad&x=3&y=-4"
    );
    let text = s.body.to_string();
    assert!(text.contains("It costs 30 coins. You have 30."), "{text}");
    assert!(
        !text.contains("rental.create") && !text.contains("7 days"),
        "{text}"
    );

    // The saved ad leads to the screen that pays; nothing is charged yet.
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let ad = common::draft_listing(&pool, ana_id, "Ana", &[image]).await;
    let r = action(
        &app,
        "rental.choose_ad",
        &ana,
        json!({ "x": "3", "y": "-4", "document_id": ad.to_string() }),
    )
    .await;
    let route = format!("/rent/3/-4/with/{ad}");
    assert_eq!(r.body["then"]["route"], route.as_str(), "{}", r.body);
    assert_eq!(balance(&pool, ana_id).await, 30);
    let s = screen(&app, &route, Some(&ana)).await;
    let text = s.body.to_string();
    assert!(text.contains("Light it for 30 coins"), "{text}");

    // The server keeps the longest length, whatever a client sends.
    let buy = |days: &str| json!({ "x": 3, "y": -4, "days": days, "listing_id": ad.to_string() });
    let r = action(&app, "rental.create", &ana, buy("31")).await;
    assert_eq!(
        r.body["field_errors"]["days"],
        "Your first tile is for 30 days at most."
    );
    assert_eq!(balance(&pool, ana_id).await, 30);

    let r = action(&app, "rental.create", &ana, buy("30")).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(
        r.body["then"],
        json!({ "type": "navigate", "route": "/up/3/-4", "presentation": "replace" })
    );
    let me = Request::get("/v1/me").signed_in_as(&ana);
    let (me, _) = send(&app, me.body(Body::empty()).unwrap()).await;
    assert_eq!(
        me.body,
        json!({ "coins": 0, "tiles_need_you": false, "saved_pictures": false })
    );
    let s = screen(&app, "/up/3/-4", Some(&ana)).await;
    assert!(s.body.to_string().contains("on the wall"), "{}", s.body);
    // It is hers alone.
    let (eve, _) = sign_in(&app, "eve@example.com").await;
    let s = screen(&app, "/up/3/-4", Some(&eve)).await;
    assert_eq!(s.status, StatusCode::NOT_FOUND);
    assert!(r.body["published"]["chunk:0,-1"].as_i64().unwrap() >= 1);
    assert_eq!(balance(&pool, ana_id).await, 0);

    // The next tile is an ordinary one, with a length to choose.
    let s = screen(&app, "/rent/0/0", Some(&ana)).await;
    assert_eq!(s.body["id"], "rent");
    let s = screen(&app, "/tile/0/0/actions", Some(&ana)).await;
    assert_eq!(s.body["footer"][0]["label"], "Put your picture here");
    // A picture she comes with is chosen already; without coins the screen leads to some.
    let second = common::draft_listing(&pool, ana_id, "Second", &[image]).await;
    let with = format!("/rent/0/0/with/{second}");
    let s = screen(&app, &with, Some(&ana)).await;
    assert!(s.body.to_string().contains("/coins/ask"), "{}", s.body);
    let s = screen(&app, &format!("/rent/0/0?picture={second}"), Some(&ana)).await;
    assert_eq!(
        s.body["body"][0]["children"][0]["value"],
        second.to_string(),
        "{}",
        s.body
    );
    // Nine coins are nine days.
    grant(&pool, ana_id, 9).await;
    let text = screen(&app, &with, Some(&ana)).await.body.to_string();
    assert!(
        text.contains("Not quite a month") && text.contains("Light it for 9 days"),
        "{text}"
    );
    let r = action(
        &app,
        "rental.create",
        &ana,
        json!({ "x": 0, "y": 0, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_first_tile_path_picks_up_where_someone_left(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = launch_app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let (ben, ben_id) = sign_in(&app, "ben@example.com").await;
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let ad = common::draft_listing(&pool, ana_id, "Ana", &[image]).await;

    // Her picture is waiting: the wall leads to the screen that offers it, not to a new form.
    let s = screen(&app, "/tile/1/1/actions", Some(&ana)).await;
    assert_eq!(s.body["footer"][0]["action"]["route"], "/rent/1/1");
    // One tap to the paying screen.
    let s = screen(&app, "/rent/1/1", Some(&ana)).await;
    let with = format!("/rent/1/1/with/{ad}");
    assert_eq!(s.body["footer"][0]["action"]["route"], with.as_str());
    // Someone else's ad is not found.
    let s = screen(&app, &with, Some(&ben)).await;
    assert_eq!(s.status, StatusCode::NOT_FOUND);

    // Of two saved pictures, the one she taps is the one she pays for, not the newest.
    let image = ready_image(&pool, ana_id, "#2F9E44").await;
    common::draft_listing(&pool, ana_id, "Newer", &[image]).await;
    let tapped = json!({ "listing_id": ad.to_string() });
    let r = action(&app, "rental.choose_tile", &ana, tapped).await;
    let route = r.body["then"]["route"].as_str().unwrap_or_default();
    assert!(route.ends_with(&format!("/with/{ad}")), "{}", r.body);

    // Ben is faster: the tile is taken on her screen, and nothing is charged.
    let ben_image = ready_image(&pool, ben_id, "#2F9E44").await;
    let ben_ad = common::draft_listing(&pool, ben_id, "Ben", &[ben_image]).await;
    let buy = |ad: Uuid| json!({ "x": 1, "y": 1, "days": "30", "listing_id": ad.to_string() });
    let r = action(&app, "rental.create", &ben, buy(ben_ad)).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    let r = action(&app, "rental.create", &ana, buy(ad)).await;
    // Nothing is charged, and she is offered the one below; also when it had gone before she got to pay.
    let chosen = json!({ "x": "1", "y": "1", "document_id": ad.to_string() });
    let gone = action(&app, "rental.choose_ad", &ana, chosen).await;
    let without_days = format!("/rent/1/2/with/{ad}?from_x=1&from_y=1");
    assert_eq!(gone.body["then"]["route"], without_days.as_str());
    let to = format!("/rent/1/2/with/{ad}?from_x=1&from_y=1&days=30");
    assert_eq!(r.body["then"]["route"], to.as_str(), "{}", r.body);
    assert_eq!(balance(&pool, ana_id).await, 30);
    let s = screen(&app, &to, Some(&ana)).await;
    let text = s.body.to_string();
    assert!(
        text.contains("we moved you one down") && text.contains("Light this one for 30 coins"),
        "{text}"
    );
    let s = screen(&app, &with, Some(&ana)).await;
    assert!(
        s.body.to_string().contains("This tile is taken"),
        "{}",
        s.body
    );

    // Someone without the coins is told before adding a picture.
    fake_wallet::current().fund(ana_id, 0);
    let (cleo, cleo_id) = sign_in(&app, "cleo@example.com").await;
    fake_wallet::current().fund(cleo_id, 0);
    let s = screen(&app, "/tile/2/2/actions", Some(&cleo)).await;
    assert_eq!(s.body["footer"][0]["action"]["route"], "/rent/2/2");
    assert!(!s.body.to_string().contains("free for"), "{}", s.body);
    // Nor is anything promised while the store is down; the sheet still opens.
    fake_wallet::current().fund(cleo_id, 30);
    fake_wallet::current().set_down(true);
    let s = screen(&app, "/tile/2/2/actions", Some(&cleo)).await;
    assert_eq!(s.status, StatusCode::OK);
    assert_eq!(s.body["footer"][0]["action"]["route"], "/rent/2/2");
    fake_wallet::current().set_down(false);
    let s = screen(&app, "/rent/2/2", Some(&ana)).await;
    let text = s.body.to_string();
    assert!(text.contains("It costs 30 coins. You have 0."), "{text}");
    // The next screen offers no button that cannot work, but the ways to coins.
    let s = screen(&app, &format!("/rent/2/2/with/{ad}"), Some(&ana)).await;
    let text = s.body.to_string();
    assert!(
        text.contains("/coins/code") && !text.contains("rental.create"),
        "{text}"
    );
    let r = action(
        &app,
        "rental.create",
        &ana,
        json!({ "x": 2, "y": 2, "days": "30", "listing_id": ad.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid", "{}", r.body);
    // Twelve coins are twelve days, also for a first tile.
    fake_wallet::current().fund(ana_id, 12);
    let s = screen(&app, &format!("/rent/2/2/with/{ad}"), Some(&ana)).await;
    let text = s.body.to_string();
    assert!(
        text.contains("Not quite a month") && text.contains("Light it for 12 days"),
        "{text}"
    );
    let r = action(
        &app,
        "rental.create",
        &ana,
        json!({ "x": 2, "y": 2, "days": "12", "listing_id": ad.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(balance(&pool, ana_id).await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn insufficient_funds_are_a_field_error_and_charge_nothing(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ben, ben_id) = sign_in(&app, "ben@example.com").await;
    grant(&pool, ben_id, 100).await;
    let r = action(
        &app,
        "rental.create",
        &ben,
        json!({ "x": 0, "y": 0, "days": "30" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid", "{}", r.body);
    assert!(
        r.body["field_errors"]["days"]
            .as_str()
            .unwrap()
            .contains("300")
    );
    assert!(r.body.to_string().contains("You have 100."), "{}", r.body);
    assert_eq!(balance(&pool, ben_id).await, 100);
    // Any number of days within the caps, but at least one.
    let r = action(
        &app,
        "rental.create",
        &ben,
        json!({ "x": 0, "y": 0, "days": "0" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid");
    // Coin actions need an Idempotency-Key.
    let (resp, _) = send(
        &app,
        Request::post("/v1/ui/actions/rental.create")
            .header(header::CONTENT_TYPE, "application/json")
            .signed_in_as(&ben)
            .body(Body::from(
                json!({ "x": 0, "y": 0, "days": "7" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_taken_tile_cannot_be_rented_and_the_grace_window_is_the_renters(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let ben = user(&pool, "Ben").await;
    grant(&pool, ana, 1_000).await;
    grant(&pool, ben, 1_000).await;
    let first = rent(&pool, ana, 1, 1, 7).await.unwrap();
    assert!(matches!(
        rent(&pool, ben, 1, 1, 7).await,
        Err(RentError::TileTaken {
            reserved: false,
            ..
        })
    ));
    assert!(matches!(
        rent(&pool, ana, 1, 1, 7).await,
        Err(RentError::AlreadyYours { .. })
    ));
    assert_eq!(balance(&pool, ben).await, 1_000);

    // Eight days later the paid period is over: the tile is in Ana's grace window.
    age_rentals(&pool, 8).await;
    assert!(matches!(
        rent(&pool, ben, 1, 1, 7).await,
        Err(RentError::TileTaken { reserved: true, .. })
    ));
    // Ana renews from today (she does not pay for the days off the wall).
    let renewed = rentals::renew(&pool, &config(), ana, first.rental.id, 7, "renew-1", now())
        .await
        .unwrap();
    let days_left = (renewed.rental.end - now()).whole_days();
    assert!((6..=7).contains(&days_left), "{days_left}");
    assert_eq!(renewed.rental.status, "active");
    assert_eq!(renewed.rental.price_paid, 140);

    // After the grace window anyone may rent it; Ana can no longer renew.
    age_rentals(&pool, 7 + 3).await;
    assert!(matches!(
        rentals::renew(&pool, &config(), ana, first.rental.id, 7, "renew-2", now()).await,
        Err(RentError::Rule(_))
    ));
    rent(&pool, ben, 1, 1, 7).await.unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_rentals_of_one_tile_have_one_winner(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let ben = user(&pool, "Ben").await;
    grant(&pool, ana, 1_000).await;
    grant(&pool, ben, 1_000).await;
    let (a, b) = tokio::join!(rent(&pool, ana, 2, 2, 30), rent(&pool, ben, 2, 2, 30));
    let wins = [a.is_ok(), b.is_ok()];
    assert_eq!(wins.iter().filter(|w| **w).count(), 1, "{a:?} {b:?}");
    let loser_err = if a.is_ok() {
        b.unwrap_err()
    } else {
        a.unwrap_err()
    };
    assert!(
        matches!(loser_err, RentError::TileTaken { .. }),
        "{loser_err:?}"
    );
    let (wa, wb) = (balance(&pool, ana).await, balance(&pool, ben).await);
    assert_eq!(wa + wb, 1_700, "only the winner paid");
    let n = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM rentals"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn renewals_respect_the_paid_ahead_cap_and_the_active_cap(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    grant(&pool, ana, 100_000).await;
    let r = rent(&pool, ana, 0, 0, 30).await.unwrap();
    // 30 + 30 = 60 days ahead: exactly the default cap; 7 more would reset 67 days from now.
    rentals::renew(&pool, &config(), ana, r.rental.id, 30, "k0", now())
        .await
        .unwrap();
    let err = rentals::renew(&pool, &config(), ana, r.rental.id, 7, "k-over", now())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            RentError::Rule(tiles_core::rentals::RentalError::PaidAheadTooFar { max_days: 60 })
        ),
        "{err:?}"
    );
    // A new purchase is capped the same way: a period longer than the cap is refused.
    let mut capped = config();
    capped.limits.rentals.max_paid_ahead_days = 20;
    let err = rentals::create(
        &pool,
        &capped,
        ana,
        RentRequest {
            x: 2,
            y: 0,
            days: 30,
            listing: None,
            pay_with: PayWith::Coins,
        },
        "buy-over",
        now(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            RentError::Rule(tiles_core::rentals::RentalError::PaidAheadTooFar { max_days: 20 })
        ),
        "{err:?}"
    );
    let before = balance(&pool, ana).await;
    // The same key replays without charging.
    rentals::renew(&pool, &config(), ana, r.rental.id, 30, "k0", now())
        .await
        .unwrap();
    assert_eq!(balance(&pool, ana).await, before);

    // The active-rentals cap.
    let mut c = config();
    c.limits.rentals.active_per_user = 1;
    let err = rentals::create(
        &pool,
        &c,
        ana,
        RentRequest {
            x: 1,
            y: 0,
            days: 7,
            listing: None,
            pay_with: PayWith::Coins,
        },
        "cap",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        RentError::Rule(tiles_core::rentals::RentalError::TooManyActive { max: 1 })
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_sweeper_takes_ended_tiles_off_the_wall_and_archives_listings(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    let listing = placed_listing(&pool, ana, "Bakery", &[image], (3, 1)).await;
    sqlx::query!(
        "UPDATE listings SET published_rev = rev WHERE id = $1",
        listing
    )
    .execute(&pool)
    .await
    .unwrap();
    forget_publishes(&pool).await;
    let chunk = tiles_core::grid::chunk_of(3, 1);
    let v0 = chunks::state(&pool, chunk).await.unwrap().unwrap().version;

    // Nothing to do while the rental runs.
    let s = rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    assert_eq!((s.ended, s.expired), (0, 0));

    // The paid period ends: off the wall at once (reads never wait for the sweeper)…
    age_rentals(&pool, 31).await;
    assert!(
        chunks::tiles_in(&pool, (0, 0, 31, 31))
            .await
            .unwrap()
            .is_empty()
    );
    // …and the sweeper republishes the chunk and unpublishes the listing.
    let s = rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    assert_eq!((s.ended, s.expired), (1, 0));
    assert!(s.queued.chunks[&chunk] > v0);
    assert!(s.queued.unpublished.contains(&listing));
    let jobs = queued_publishes(&pool).await;
    assert!(jobs.contains(&("chunk".into(), chunk.key())));
    assert!(jobs.contains(&("unpublish_listing".into(), listing.to_string())));
    let status = sqlx::query_scalar!("SELECT status FROM rentals")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "grace");
    // Its picture is gone, but the tile is still taken.
    let all = (0, 0, 31, 31);
    assert_eq!(chunks::taken_in(&pool, all).await.unwrap(), [(3, 1)]);

    // After the grace window: expired; the listing is archived and can go on a new tile, and the chunk
    // is published again without the taken tile.
    forget_publishes(&pool).await;
    age_rentals(&pool, 3).await;
    let s = rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    assert_eq!((s.ended, s.expired), (0, 1));
    assert!(s.queued.chunks.contains_key(&chunk));
    assert!(
        queued_publishes(&pool)
            .await
            .contains(&("chunk".into(), chunk.key()))
    );
    assert!(chunks::taken_in(&pool, all).await.unwrap().is_empty());
    grant(&pool, ana, 1_000).await;
    let again = rentals::create(
        &pool,
        &config(),
        ana,
        RentRequest {
            x: 5,
            y: 5,
            days: 7,
            listing: Some(listing),
            pay_with: PayWith::Coins,
        },
        "reuse",
        now(),
    )
    .await
    .unwrap();
    assert_eq!(again.rental.listing_id, Some(listing));
    let tiles = chunks::tiles_in(&pool, (0, 0, 31, 31)).await.unwrap();
    assert_eq!((tiles[0].x, tiles[0].y), (5, 5));
    // Each step is an event on Baldosa's bus (ADR-0029).
    let ended = topics(&pool, "tiles.rental.ended").await;
    assert_eq!(ended, ["tiles.rental.ended", "tiles.rental.ended"]);
    // The first rental was written with SQL (a fixture); `rentals::create` published the second.
    assert_eq!(topics(&pool, "tiles.rental.started").await.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_member_takes_a_tile_down_and_puts_the_picture_up_again(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let (eve, _) = sign_in(&app, "eve@example.com").await;
    grant(&pool, ana_id, 1_000).await;
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let ad = common::draft_listing(&pool, ana_id, "Pots", &[image]).await;
    let r = action(
        &app,
        "rental.create",
        &ana,
        json!({ "x": 3, "y": 1, "days": "14", "listing_id": ad.to_string() }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(balance(&pool, ana_id).await, 860);

    // Her sheet says how long, and asks before it takes anything away.
    let s = screen(&app, "/tile/3/1/actions", Some(&ana)).await;
    assert_eq!(s.body["id"], "own_tile", "{}", s.body);
    let text = s.body.to_string();
    assert!(
        text.contains("14 days left") && text.contains("are not returned as coins"),
        "{text}"
    );
    let rental = sqlx::query_scalar!("SELECT id FROM rentals")
        .fetch_one(&pool)
        .await
        .unwrap();
    let body = json!({ "rental_id": rental.to_string() });

    // Nobody else can.
    let r = action(&app, "rental.take_down", &eve, body.clone()).await;
    assert_eq!(r.body["code"], "not_found", "{}", r.body);

    let chunk = tiles_core::grid::chunk_of(3, 1);
    let before = chunks::state(&pool, chunk).await.unwrap().unwrap().version;
    let r = action(&app, "rental.take_down", &ana, body.clone()).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(r.body["then"]["route"], "/me/tiles");
    let after = chunks::state(&pool, chunk).await.unwrap().unwrap().version;
    assert!(after > before, "the wall is published again");
    let all = (0, 0, 31, 31);
    assert!(chunks::tiles_in(&pool, all).await.unwrap().is_empty());
    assert!(chunks::taken_in(&pool, all).await.unwrap().is_empty());
    assert_eq!(balance(&pool, ana_id).await, 860, "no coins come back");
    assert_eq!(topics(&pool, "tiles.rental.ended").await.len(), 1);
    // Twice is once.
    let r = action(&app, "rental.take_down", &ana, body.clone()).await;
    assert_eq!(r.body["code"], "not_found", "{}", r.body);
    let r = action(
        &app,
        "rental.renew",
        &ana,
        json!({ "rental_id": rental.to_string(), "days": "7" }),
    )
    .await;
    assert_ne!(r.body["status"], "ok", "{}", r.body);

    // The picture is saved, and two taps from the wall: the tile it had is free again.
    let s = screen(&app, "/me/tiles", Some(&ana)).await;
    assert!(s.body.to_string().contains("Saved pictures"), "{}", s.body);
    let r = action(
        &app,
        "rental.choose_tile",
        &ana,
        json!({ "listing_id": ad.to_string() }),
    )
    .await;
    assert_eq!(
        r.body["then"]["route"],
        format!("/rent/3/1?picture={ad}"),
        "{}",
        r.body
    );
    let r = action(
        &app,
        "rental.create",
        &eve,
        json!({ "x": 3, "y": 1, "days": "7" }),
    )
    .await;
    assert!(r.body["field_errors"]["days"].is_string(), "{}", r.body);
}

async fn topics(pool: &PgPool, topic: &str) -> Vec<String> {
    sqlx::query_scalar::<_, String>("SELECT topic FROM bus.messages WHERE topic = $1")
        .bind(topic)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn members_cannot_touch_other_members_rentals_or_admin_actions(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let (ben, _) = sign_in(&app, "ben@example.com").await;
    grant(&pool, ana_id, 1_000).await;
    let r = rent(&pool, ana_id, 0, 0, 7).await.unwrap();

    let renew = action(
        &app,
        "rental.renew",
        &ben,
        json!({ "rental_id": r.rental.id.to_string(), "days": "7" }),
    )
    .await;
    assert_eq!(renew.body["code"], "not_found", "{}", renew.body);
    let edit = screen(
        &app,
        &format!("/listing/edit?rental={}", r.rental.id),
        Some(&ben),
    )
    .await;
    assert_eq!(edit.status, StatusCode::NOT_FOUND);
    let hide = action(
        &app,
        "admin.listing.hide",
        &ben,
        json!({ "listing_id": Uuid::now_v7().to_string() }),
    )
    .await;
    assert_eq!(hide.status, StatusCode::FORBIDDEN);
    assert_eq!(
        screen(&app, "/admin/reports", Some(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        screen(&app, "/rent/0/0", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    // Ben sees the tile as taken.
    let s = screen(&app, "/rent/0/0", Some(&ben)).await;
    assert!(
        s.body.to_string().contains("This tile is taken"),
        "{}",
        s.body
    );
    // Ana sees her own tile with the renewal form.
    let s = screen(&app, "/rent/0/0", Some(&ana)).await;
    assert!(s.body.to_string().contains("rental.renew"), "{}", s.body);
    // Ben cannot report a listing that does not exist, nor open a missing one.
    assert_eq!(
        screen(&app, &format!("/report/{}", Uuid::now_v7()), Some(&ben))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reports_and_moderation(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (_, ana_id) = sign_in(&app, "ana@example.com").await;
    let (ben, ben_id) = sign_in(&app, "ben@example.com").await;
    let (boss, _) = sign_in(&app, "boss@example.com").await;
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let listing = placed_listing(&pool, ana_id, "Bakery", &[image], (3, 1)).await;

    assert_eq!(
        screen(&app, &format!("/report/{listing}"), Some(&ben))
            .await
            .status,
        StatusCode::OK
    );
    let body = json!({ "listing_id": listing.to_string(), "kind": "scam", "reason": "" });
    for _ in 0..2 {
        // Twice is as good as once.
        let r = action(&app, "listing.report", &ben, body.clone()).await;
        assert_eq!(r.body["status"], "ok", "{}", r.body);
    }

    let queue = screen(&app, "/admin/reports", Some(&boss)).await;
    assert_eq!(queue.status, StatusCode::OK, "{}", queue.body);
    let report: Uuid = sqlx::query_scalar!("SELECT id FROM reports")
        .fetch_one(&pool)
        .await
        .unwrap();
    let detail = screen(&app, &format!("/admin/reports/{report}"), Some(&boss)).await;
    // Neither says who sent it.
    for s in [&queue, &detail] {
        let body = s.body.to_string();
        assert!(!body.contains("ben"), "{body}");
        assert!(!body.contains(&ben_id.to_string()), "{body}");
    }
    let today = screen(&app, "/admin", Some(&boss)).await;
    assert_eq!(today.status, StatusCode::OK, "{}", today.body);
    let today = today.body.to_string();
    assert!(
        today.contains(&format!("/admin/reports/{report}")),
        "{today}"
    );
    // New on the wall: the picture leads to its tile.
    assert!(today.contains("@3,1"), "{today}");
    let so_far = format!("/admin/people/{ana_id}/so-far");
    let theirs = screen(&app, &so_far, Some(&boss)).await;
    assert!(theirs.body.to_string().contains("@3,1"), "{}", theirs.body);
    // Whoever is suspended has nothing on the wall.
    let suspended = |on: bool| {
        sqlx::query(
            "UPDATE members SET suspended_at = CASE WHEN $2 THEN now() END WHERE user_id = $1",
        )
        .bind(ana_id)
        .bind(on)
        .execute(&pool)
    };
    suspended(true).await.unwrap();
    for route in ["/admin", so_far.as_str()] {
        let s = screen(&app, route, Some(&boss)).await.body.to_string();
        assert!(!s.contains("@3,1"), "{route}: {s}");
    }
    let detail = screen(&app, &format!("/admin/reports/{report}"), Some(&boss)).await;
    assert!(detail.body.to_string().contains("not on the wall now"));
    suspended(false).await.unwrap();
    // Never been here: nothing on the wall, not an error.
    let nobody = format!("/admin/people/{}/so-far", Uuid::now_v7());
    let nobody = screen(&app, &nobody, Some(&boss)).await;
    assert_eq!(nobody.status, StatusCode::OK, "{}", nobody.body);
    for route in ["/admin", so_far.as_str()] {
        let s = screen(&app, route, Some(&ben)).await;
        assert_eq!(s.status, StatusCode::FORBIDDEN, "{route}");
    }
    let why = format!("/admin/listings/{listing}/hide");
    assert!(detail.body.to_string().contains(&why));
    assert_eq!(screen(&app, &why, Some(&boss)).await.status, StatusCode::OK);
    let mute = json!({ "listing_id": listing.to_string() });
    let mute = action(&app, "admin.listing.hide", &boss, mute).await;
    assert_eq!(mute.body["status"], "invalid", "{}", mute.body);

    let hide = action(
        &app,
        "admin.listing.hide",
        &boss,
        json!({ "listing_id": listing.to_string(), "why": "scam",
                "words": "Your link asks\nfor a bank card." }),
    )
    .await;
    assert_eq!(hide.body["status"], "ok", "{}", hide.body);
    assert!(hide.body["published"]["chunk:0,0"].as_i64().is_some());
    assert!(
        chunks::tiles_in(&pool, (0, 0, 31, 31))
            .await
            .unwrap()
            .is_empty()
    );
    let open = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM reports WHERE status = 'open'"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 0);

    // The way back is on the tile itself, for admins only; others are not told a date that will move.
    let part = screen(&app, "/tile/3/1/actions", Some(&boss)).await;
    assert!(
        part.body.to_string().contains("admin.listing.unhide"),
        "{}",
        part.body
    );
    let part = screen(&app, "/tile/3/1/actions", None)
        .await
        .body
        .to_string();
    assert!(part.contains("not on the wall right now"), "{part}");
    assert!(!part.contains("unhide") && !part.contains("bank card"));

    let unhide = action(
        &app,
        "admin.listing.unhide",
        &boss,
        json!({ "listing_id": listing.to_string() }),
    )
    .await;
    assert_eq!(unhide.body["status"], "ok");
    assert_eq!(
        chunks::tiles_in(&pool, (0, 0, 31, 31)).await.unwrap().len(),
        1
    );
    let actions: Vec<String> = sqlx::query_scalar!("SELECT action FROM audit_log ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(actions, ["listing.hide", "listing.unhide"]);
    assert_eq!(topics(&pool, "tiles.listing.hidden").await.len(), 1);
    assert_eq!(topics(&pool, "tiles.listing.unhidden").await.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_grow_the_world_after_a_preview(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (boss, _) = sign_in(&app, "boss@example.com").await;
    assert_eq!(
        screen(&app, "/admin/world", Some(&boss)).await.status,
        StatusCode::OK
    );
    let body = json!({ "north": 0, "south": 4, "east": 8, "west": 0 });
    let p = action(&app, "admin.world.preview", &boss, body.clone()).await;
    assert_eq!(p.body["status"], "replace", "{}", p.body);
    assert!(p.body.to_string().contains("24 × 20"));
    let zero = action(
        &app,
        "admin.world.preview",
        &boss,
        json!({ "north": 0, "south": 0, "east": 0, "west": 0 }),
    )
    .await;
    assert_eq!(zero.body["status"], "invalid");
    let g = action(&app, "admin.world.grow", &boss, body).await;
    assert_eq!(g.body["status"], "ok", "{}", g.body);
    let w = world::get(&pool).await.unwrap().unwrap();
    assert_eq!((w.bounds.max_x(), w.bounds.max_y()), (15, 11));
    let audit: Vec<String> = sqlx::query_scalar!("SELECT action FROM audit_log")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(audit, ["world.grow"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ads_from_the_cms_are_attached_to_one_tile(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    use tiles::ads::{self, Applied, SavedDoc};
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let ben = user(&pool, "Ben").await;
    let (ad, picture) = (Uuid::now_v7(), Uuid::now_v7());
    let doc = |owner: Uuid, version: i32, status: &str, hidden: bool| -> SavedDoc {
        serde_json::from_value(json!({
            "document_id": ad, "template": "tiles.ad", "space": "tiles", "owner_id": owner,
            "version": version, "hidden": hidden,
            "projection": { "title": " Studio ", "accent": "#aabbcc",
                            "tile_image": { "id": picture, "status": status } },
        }))
        .unwrap()
    };
    let apply = |d: SavedDoc| {
        let pool = pool.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            let a = ads::apply_saved(&queue(), &mut tx, &d).await.unwrap();
            tx.commit().await.unwrap();
            a
        }
    };
    // What editors own has no owner, such as the wording of messages. It arrives here too, and is not ours.
    let wording: SavedDoc = serde_json::from_value(json!({
        "document_id": Uuid::now_v7(), "template": "messaging.copy", "space": "messaging",
        "owner_id": null, "version": 1, "hidden": false, "projection": { "inbox_title": "Hello" },
    }))
    .unwrap();
    assert_eq!(
        apply(wording).await,
        Applied::Skipped("messaging.copy is not an ad".into())
    );
    // The CMS's `document.saved`: an ad waits for its tile picture, then becomes a listing whose
    // picture Baldosa renders.
    assert!(matches!(
        apply(doc(ana_id, 1, "processing", false)).await,
        Applied::Skipped(_)
    ));
    assert_eq!(
        apply(doc(ana_id, 2, "ready", false)).await,
        Applied::Projected {
            render: Some(picture)
        }
    );
    let row = sqlx::query!(
        "SELECT title, accent_color, cms_version FROM listings WHERE id = $1",
        ad
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (
            row.title.as_str(),
            row.accent_color.as_deref(),
            row.cms_version
        ),
        ("Studio", Some("#AABBCC"), 2)
    );
    // Older versions and another owner's copy are ignored; a repeat queues nothing new.
    assert!(matches!(
        apply(doc(ana_id, 1, "ready", false)).await,
        Applied::Skipped(_)
    ));
    assert!(matches!(
        apply(doc(ben, 3, "ready", false)).await,
        Applied::Skipped(_)
    ));
    assert_eq!(
        apply(doc(ana_id, 2, "ready", false)).await,
        Applied::Projected { render: None }
    );

    // Rent two tiles; the ad can be on only one of them while it is paid.
    grant(&pool, ana_id, 1_000).await;
    let mut tiles = Vec::new();
    for (x, key) in [(0, "one"), (1, "two")] {
        let r = rentals::create(
            &pool,
            &config(),
            ana_id,
            RentRequest {
                x,
                y: 0,
                days: 7,
                listing: None,
                pay_with: PayWith::Coins,
            },
            key,
            now(),
        )
        .await
        .unwrap();
        tiles.push(r.rental.id);
    }
    let attach = |rental: Uuid, document: Uuid| json!({ "rental_id": rental.to_string(), "document_id": document.to_string() });
    let r = action(&app, "rental.attach_ad", &ana, attach(tiles[0], ad)).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(has_key(&r, "tile:0:0"), "{}", r.body);
    let r = action(&app, "rental.attach_ad", &ana, attach(tiles[1], ad)).await;
    assert_eq!(r.body["code"], "listing_in_use", "{}", r.body);
    // An ad Baldosa has not heard of is fetched from the CMS first (not running here).
    let r = action(
        &app,
        "rental.attach_ad",
        &ana,
        attach(tiles[1], Uuid::now_v7()),
    )
    .await;
    // Not found when a local CMS answers, unavailable when none runs.
    assert!(
        matches!(r.body["code"].as_str(), Some("unavailable" | "not_found")),
        "{}",
        r.body
    );

    // Hidden in the CMS: hidden here. Deleted in the CMS: off the tile, which stays rented.
    apply(doc(ana_id, 3, "ready", true)).await;
    let moderation = sqlx::query_scalar!("SELECT moderation FROM listings WHERE id = $1", ad)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(moderation, "hidden");
    let mut tx = pool.begin().await.unwrap();
    assert!(ads::apply_deleted(&queue(), &mut tx, ad).await.unwrap());
    tx.commit().await.unwrap();
    let shown = sqlx::query_scalar!("SELECT listing_id FROM rentals WHERE id = $1", tiles[0])
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(shown, None);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn renewing_from_grace_counts_against_the_active_cap(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    grant(&pool, ana, 10_000).await;
    let mut c = config();
    c.limits.rentals.active_per_user = 1;
    let first = rent(&pool, ana, 0, 0, 7).await.unwrap();
    // Its paid period ends: in the grace window it no longer counts, so a second tile is allowed…
    age_rentals(&pool, 8).await;
    rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    let second = rentals::create(
        &pool,
        &c,
        ana,
        RentRequest {
            x: 1,
            y: 0,
            days: 7,
            listing: None,
            pay_with: PayWith::Coins,
        },
        "second",
        now(),
    )
    .await
    .unwrap();
    assert_eq!(second.rental.status, "active");
    // …but renewing the first would put two tiles on the wall: refused, nothing charged.
    let before = balance(&pool, ana).await;
    let err = rentals::renew(&pool, &c, ana, first.rental.id, 7, "back", now())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            RentError::Rule(tiles_core::rentals::RentalError::TooManyActive { max: 1 })
        ),
        "{err:?}"
    );
    assert_eq!(balance(&pool, ana).await, before);
    let status = sqlx::query_scalar!("SELECT status FROM rentals WHERE id = $1", first.rental.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "grace");
    // Renewing a rental that is still paid never hits the cap (it is already counted).
    rentals::renew(&pool, &c, ana, second.rental.id, 7, "ahead", now())
        .await
        .unwrap();
}

/// Rentals without an ad show nothing, but the wall says that they are taken: their chunks are published
/// when they start, when the paid period ends and when the grace window does, each in its own chunk.
#[sqlx::test(migrator = "MIGRATOR")]
async fn rentals_without_an_ad_publish_their_chunks_at_every_step(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    grant(&pool, ana, 1_000).await;
    let chunk = |x, y| ("chunk".to_owned(), tiles_core::grid::chunk_of(x, y).key());
    let both = [chunk(3, 1), chunk(-2, -3)];
    let all_queued = async |pool: &PgPool| {
        let jobs = queued_publishes(pool).await;
        both.iter().all(|c| jobs.contains(c))
    };

    rent(&pool, ana, 3, 1, 7).await.unwrap();
    rent(&pool, ana, -2, -3, 7).await.unwrap();
    assert!(all_queued(&pool).await);
    let taken = chunks::taken_in(&pool, (-32, -32, 31, 31)).await.unwrap();
    assert_eq!(taken, [(-2, -3), (3, 1)]);

    forget_publishes(&pool).await;
    age_rentals(&pool, 8).await;
    let s = rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    assert_eq!((s.ended, s.expired), (2, 0));
    assert!(all_queued(&pool).await);

    forget_publishes(&pool).await;
    age_rentals(&pool, 3).await;
    let s = rentals::sweep(&pool, &bus_limits(), now()).await.unwrap();
    assert_eq!((s.ended, s.expired, s.queued.chunks.len()), (0, 2, 2));
    assert!(all_queued(&pool).await);
}

/// The sweeper and `rental.attach_ad` both lock listing before rental. Each round releases them at the
/// same moment from behind a held listing lock; with opposite lock orders (as before) one of them
/// could be chosen as a deadlock victim. Retries are off, so a deadlock fails the test.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_sweeper_and_attaching_an_ad_do_not_deadlock(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    let listing = placed_listing(&pool, ana, "Bakery", &[image], (3, 1)).await;
    let rental = sqlx::query_scalar!("SELECT id FROM rentals WHERE listing_id = $1", listing)
        .fetch_one(&pool)
        .await
        .unwrap();
    // The paid period has ended; in the grace window the owner may still edit the tile.
    age_rentals(&pool, 31).await;
    let mut c = config();
    c.database.deadlock_retries = 0;

    for round in 0..5 {
        sqlx::query!("UPDATE rentals SET status = 'active' WHERE id = $1", rental)
            .execute(&pool)
            .await
            .unwrap();
        let mut hold = pool.begin().await.unwrap();
        sqlx::query!("SELECT id FROM listings WHERE id = $1 FOR UPDATE", listing)
            .fetch_one(&mut *hold)
            .await
            .unwrap();
        let sweeper = tokio::spawn({
            let pool = pool.clone();
            async move { rentals::sweep(&pool, &bus_limits(), now()).await }
        });
        let save = tokio::spawn({
            let (pool, c) = (pool.clone(), c.clone());
            async move { tiles::listings::attach(&pool, &c, ana, rental, listing, now()).await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        hold.commit().await.unwrap();
        let swept = sweeper.await.unwrap().unwrap();
        let saved = save.await.unwrap().unwrap();
        assert_eq!(saved.tile, Some((3, 1)), "round {round}");
        assert_eq!(swept.ended, 1, "round {round}");
        let status = sqlx::query_scalar!("SELECT status FROM rentals WHERE id = $1", rental)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, "grace", "round {round}");
    }
}

fn bus_limits() -> bus::Limits {
    tiles::config::Config::defaults().unwrap().limits.bus
}

/// While its picture is off the wall a tile's days wait, and the owner reads why (ADR-0068).
#[sqlx::test(migrator = "MIGRATOR")]
async fn days_wait_while_a_picture_is_taken_down(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let listing = placed_listing(&pool, ana_id, "Bakery", &[image], (3, 1)).await;
    let c = config();
    let rental = async || {
        repo_rentals::blocking(&pool, 3, 1, now())
            .await
            .unwrap()
            .unwrap()
    };
    let asked = async || -> Vec<serde_json::Value> {
        sqlx::query_scalar(
            "SELECT payload FROM bus.messages WHERE topic = 'tiles.messaging.request' ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    let before = rental().await;
    let day = time::Duration::days(1);

    let hide = admin::hide_listing(&pool, &c, Actor::Cli, listing, "It asks for a bank card.")
        .await
        .unwrap();
    assert!(hide.changed);
    let hidden = rental().await;
    assert!(hidden.paused_at.is_some());
    assert_eq!(hidden.end - before.end, day * 60);
    let mail = asked().await.pop().unwrap();
    assert_eq!(mail["template"], "tiles.picture-hidden");
    assert_eq!(mail["params"]["reason"], "It asks for a bank card.");
    // Its owner reads why on the tile, and nobody else does.
    let own = screen(&app, "/tile/3/1/actions", Some(&ana)).await.body;
    assert!(
        own.to_string().contains("It asks for a bank card."),
        "{own}"
    );
    let other = screen(&app, "/tile/3/1/actions", None).await.body;
    assert!(!other.to_string().contains("bank card"), "{other}");
    let mine = screen(&app, "/me/tiles", Some(&ana)).await.body;
    assert!(mine.to_string().contains("days are paused"), "{mine}");
    // Nobody is told of the end that the pause moved on: the days left are the ones from before it.
    let left = tiles_core::rentals::days_left(before.end.unix_timestamp(), now().unix_timestamp());
    assert!(
        own.to_string()
            .contains(&format!("The {left} days left are not returned")),
        "{own}"
    );
    let longer = screen(&app, "/rent/3/1", Some(&ana)).await.body.to_string();
    assert!(
        longer.contains("Its days are paused") && longer.contains(&format!("{left} days left")),
        "{longer}"
    );

    // Five days later it is back, with the days it had.
    let pretend = "UPDATE rentals SET paused_at = paused_at - interval '5 days'";
    sqlx::query(pretend).execute(&pool).await.unwrap();
    admin::unhide_listing(&pool, &c, Actor::Cli, listing)
        .await
        .unwrap();
    let back = rental().await;
    assert!(back.paused_at.is_none());
    let moved: time::Duration = back.end - before.end - day * 5;
    assert!(moved.abs() < time::Duration::minutes(1), "{moved}");
    assert_eq!(
        back.blocked_until - back.end,
        before.blocked_until - before.end
    );
    assert_eq!(
        asked().await.pop().unwrap()["template"],
        "tiles.picture-back"
    );

    // Another picture ends the pause too.
    admin::hide_listing(&pool, &c, Actor::Cli, listing, "Again.")
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    repo_rentals::set_listing(&mut tx, back.id, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after = rental().await;
    assert!(after.paused_at.is_none());
    assert!((after.end - back.end).abs() < time::Duration::minutes(1));
}

/// Anybody may report, a few times a day from one place, and whoever looks at reports is told.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_visitor_reports_a_picture(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = app(&pool);
    let (_, ana_id) = sign_in(&app, "ana@example.com").await;
    let image = ready_image(&pool, ana_id, "#3B82F6").await;
    let listing = placed_listing(&pool, ana_id, "Bakery", &[image], (3, 1)).await;
    assert_eq!(
        screen(&app, &format!("/report/{listing}"), None)
            .await
            .status,
        StatusCode::OK
    );
    let report = async || {
        send(
            &app,
            Request::post("/v1/ui/actions/listing.report")
                .header("content-type", "application/json")
                .header("baldosa-ui", "1.8")
                .body(Body::from(
                    json!({ "listing_id": listing.to_string(), "kind": "not_theirs",
                            "reason": "That is me." })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .0
        .body
    };
    let most = config().limits.rate.reports_per_address.requests;
    for _ in 0..most {
        let r = report().await;
        assert_eq!(r["status"], "ok", "{r}");
    }
    assert_eq!(report().await["code"], "rate_limited");
    let anonymous: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM reports WHERE reporter_id IS NULL AND kind = 'not_theirs'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(anonymous, i64::from(most));
    let told: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM bus.messages WHERE topic = 'tiles.messaging.request' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (&told["template"], &told["to_role"]),
        (&json!("tiles.reported"), &json!("admin"))
    );
}

/// Somebody's first tile with a picture brings one email, later ones none.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_first_tile_is_told_by_email(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    grant(&pool, ana, 1_000).await;
    let c = config();
    for (i, x) in [3, 4].into_iter().enumerate() {
        let image = ready_image(&pool, ana, "#3B82F6").await;
        let ad = draft_listing(&pool, ana, "Bakery", &[image]).await;
        let req = RentRequest {
            x,
            y: 1,
            days: 7,
            listing: Some(ad),
            pay_with: PayWith::Coins,
        };
        rentals::create(&pool, &c, ana, req, &format!("k{i}"), now())
            .await
            .unwrap();
    }
    let templates: Vec<String> = sqlx::query_scalar(
        "SELECT payload->>'template' FROM bus.messages WHERE topic = 'tiles.messaging.request'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(templates, ["tiles.first-up"]);
}

/// `rentals-remind` (tiles/docs/coins-and-rentals.md §6): one `tiles.comes-down` per paid period
/// end, a day before it, with the tile's link and its picture's name; a renewal re-arms it.
#[sqlx::test(migrator = "MIGRATOR")]
async fn renters_are_reminded_once_a_day_before_each_paid_period_ends(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let ben = user(&pool, "Ben").await;
    grant(&pool, ben, 1_000).await;
    let image = ready_image(&pool, ana, "#3B82F6").await;
    placed_listing(&pool, ana, "Ana's bakery", &[image], (3, 1)).await; // 30 days
    let ben_rental = rent(&pool, ben, 5, 6, 7).await.unwrap().rental;
    let c = config();
    let remind = |at: OffsetDateTime| {
        let (pool, c) = (pool.clone(), c.clone());
        async move {
            let mut tx = pool.begin().await.unwrap();
            let requests = rentals::remind(&mut tx, &c, &StoreClient::new(&c), at)
                .await
                .unwrap();
            let n = i64::try_from(requests.len()).unwrap();
            for m in requests {
                tiles::events::send(&mut tx, &c.limits.bus, m)
                    .await
                    .unwrap();
            }
            // As messaging gets them.
            let out: Vec<Value> = sqlx::query_scalar(
                "SELECT payload FROM bus.messages WHERE topic = 'tiles.messaging.request'
                  ORDER BY id DESC LIMIT $1",
            )
            .bind(n)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            out
        }
    };
    let day = time::Duration::days(1);

    // Nothing ends within a day.
    assert!(remind(now()).await.is_empty());

    // A day before Ben's week ends: Ben only, once.
    let at = now() + day * 6 + time::Duration::hours(1);
    let sent = remind(at).await;
    assert_eq!(sent.len(), 1);
    let asked = &sent[0];
    assert_eq!(asked["template"], "tiles.comes-down");
    assert_eq!(asked["to"], json!([ben]));
    let p = &asked["params"];
    assert_eq!(p["name"], "Your tile", "nothing is on it");
    assert_eq!(p["coins"], "930 coins");
    assert_eq!(p["more_days"], "93 more days");
    assert_eq!(p["held_for"], "3 days");
    assert_eq!(p["tile_url"], "https://baldosa.app/tiles/@5,6");
    assert!(remind(at).await.is_empty(), "one reminder per period end");

    // Renewed: reminded again before the new end, not before.
    rentals::renew(&pool, &c, ben, ben_rental.id, 7, "renew-1", now())
        .await
        .unwrap();
    assert!(remind(at).await.is_empty());
    assert_eq!(remind(at + day * 7).await.len(), 1);

    // Ana's month: her picture's name comes along, and without coins the way on is to get some.
    let sent = remind(now() + day * 29 + time::Duration::hours(1)).await;
    assert_eq!(sent.len(), 1);
    let asked = &sent[0];
    assert_eq!(asked["template"], "tiles.comes-down-no-coins");
    assert_eq!(asked["to"], json!([ana]));
    assert_eq!(asked["params"]["name"], "Ana's bakery");
    assert_eq!(
        asked["params"]["coins_url"],
        "https://baldosa.app/tiles/coins"
    );

    // A period no longer than the lead gets none, and ended or cancelled rentals none either.
    sqlx::query!("UPDATE rentals SET reminded_until = NULL")
        .execute(&pool)
        .await
        .unwrap();
    let mut short = c.clone();
    short.limits.rentals.expiry_reminder_secs = 40 * 86_400;
    let mut tx = pool.begin().await.unwrap();
    assert!(
        rentals::remind(&mut tx, &short, &StoreClient::new(&short), now())
            .await
            .unwrap()
            .is_empty()
    );
    tx.rollback().await.unwrap();
    sqlx::query!("UPDATE rentals SET status = 'cancelled'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        remind(now() + day * 29 + time::Duration::hours(1))
            .await
            .is_empty()
    );
}
