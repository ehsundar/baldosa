//! Rentals paid from the platform wallet (ADR-0026, `tiles/docs/coins-and-rentals.md` §3,
//! `store/docs/store-contract.md` "App → store"), against the fake store wallet (`common::fake_wallet`):
//! hold → capture through the bus, release on a failed transaction, a crash between commit and
//! capture, a capture after expiry (attention), insufficient funds, the welcome bonus and admin grants,
//! and the wallet screen.
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use common::{
    fake_wallet::{FakeWallet, HoldState, config_with},
    *,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tiles::{
    app::{AppState, router},
    coins::{self, Actor},
    config::Config,
    db::MIGRATOR,
    jobs,
    rentals::{self, PayWith, RenewRequest, RentError, RentRequest},
    repo::rentals as rentals_repo,
    store::client::{Hold, StoreClient},
};
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

// --- helpers -------------------------------------------------------------------------------------

fn config(url: &str) -> Config {
    config_with(url)
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn rent(x: i64, y: i64, days: u32) -> RentRequest {
    RentRequest {
        x,
        y,
        days,
        listing: None,
        pay_with: PayWith::Coins,
    }
}

async fn hold_row(pool: &PgPool, rental: Uuid) -> (Uuid, String, i64) {
    let r = sqlx::query!(
        "SELECT hold_id, status, amount FROM wallet_holds WHERE rental_id = $1 ORDER BY created_at DESC LIMIT 1",
        rental
    )
    .fetch_one(pool)
    .await
    .unwrap();
    (r.hold_id, r.status, r.amount)
}

/// The gateway's headers for `email` with `perms`.
fn as_user(
    b: axum::http::request::Builder,
    email: &str,
    perms: &str,
) -> axum::http::request::Builder {
    b.header("x-auth-user-id", uid(email).to_string())
        .header("x-auth-session-id", SESSION.to_string())
        .header("x-auth-email", email)
        .header("x-auth-permissions", perms)
}

/// Makes failed deliveries due now (skips the back-off).
async fn make_due(pool: &PgPool) {
    sqlx::query(
        "UPDATE bus.deliveries SET next_attempt_at = now() WHERE status IN ('pending', 'failed')",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// The statuses of a subscription's deliveries, oldest first. Through the bus's own API: its schema is
/// not in Baldosa's migrations (nor in CI's `sqlx prepare --check` database).
async fn bus_deliveries(pool: &PgPool, subscription: &str) -> Vec<bus::inspect::DeliveryRow> {
    let mut rows = bus::inspect::deliveries(
        pool,
        &bus::inspect::DeliveryFilter {
            subscription: Some(subscription.to_owned()),
            ..Default::default()
        },
        1_000,
    )
    .await
    .unwrap();
    rows.reverse();
    rows
}

async fn delivery_status(pool: &PgPool, subscription: &str) -> Vec<String> {
    bus_deliveries(pool, subscription)
        .await
        .into_iter()
        .map(|d| d.status)
        .collect()
}

struct Resp {
    body: Value,
}

async fn action(app: &Router, id: &str, email: &str, perms: &str, key: &str, body: Value) -> Resp {
    let resp = app
        .clone()
        .oneshot(
            as_user(Request::post(format!("/v1/ui/actions/{id}")), email, perms)
                .header(header::CONTENT_TYPE, "application/json")
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0")
                .header("idempotency-key", key)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Resp {
        body: serde_json::from_slice(&bytes).unwrap(),
    }
}

async fn screen(app: &Router, route: &str, email: &str, perms: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            as_user(Request::get(format!("/v1/ui/screens{route}")), email, perms)
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

// --- rentals through holds -----------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_rental_holds_then_captures_on_the_bus(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);

    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k1", now())
        .await
        .unwrap();
    assert!(!r.replayed);
    assert_eq!((r.price, r.balance), (70, 930));
    let row = sqlx::query!(
        "SELECT hold_id, price_paid FROM rentals WHERE id = $1",
        r.rental.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.price_paid, 70);
    let (hold, status, amount) = hold_row(&pool, r.rental.id).await;
    assert_eq!(row.hold_id, Some(hold));
    // Captured inline right after the commit; the queued message is the fallback.
    assert_eq!((status.as_str(), amount), ("captured", 70));
    assert_eq!(fake.hold(hold).state, HoldState::Captured);

    // A retry answers the same rental and holds nothing more.
    let again = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k1", now())
        .await
        .unwrap();
    assert!(again.replayed);
    assert_eq!(again.rental.id, r.rental.id);
    assert_eq!(fake.holds(), 1);
    // The same key for another tile is a conflict.
    let err = rentals::create_in(&pool, &c, &wallet, ana, rent(5, 5, 7), "k1", now())
        .await
        .unwrap_err();
    assert!(matches!(err, RentError::IdempotencyConflict), "{err:?}");

    // The bus's fallback finds it captured.
    b.drain().await.unwrap();
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "captured");
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["done"]
    );
    assert_eq!(fake.balance(ana), 930);

    // Renewing holds and captures the same way.
    let req = RenewRequest {
        rental: r.rental.id,
        days: 7,
        pay_with: PayWith::Coins,
    };
    let renewed = rentals::renew_in(&pool, &c, &wallet, ana, req, "r1", now())
        .await
        .unwrap();
    assert_eq!(renewed.balance, 860);
    assert_eq!(renewed.rental.end, r.rental.end + time::Duration::days(7));
    let again = rentals::renew_in(&pool, &c, &wallet, ana, req, "r1", now())
        .await
        .unwrap();
    assert!(again.replayed);
    assert_eq!(fake.holds(), 2);
    b.drain().await.unwrap();
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["done", "done"]
    );
    let price_paid = rentals_repo::get(&pool, r.rental.id)
        .await
        .unwrap()
        .unwrap()
        .price_paid;
    assert_eq!(price_paid, 140);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failed_rental_transaction_releases_its_hold(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);

    // Not her listing: refused inside the transaction, after the hold.
    let mut req = rent(1, 1, 7);
    req.listing = Some(Uuid::now_v7());
    let err = rentals::create_in(&pool, &c, &wallet, ana, req, "k", now())
        .await
        .unwrap_err();
    assert!(matches!(err, RentError::NoSuchListing), "{err:?}");
    assert_eq!(fake.holds(), 1);
    let hold = *fake.state.lock().unwrap().holds.keys().next().unwrap();
    assert_eq!(fake.hold(hold).state, HoldState::Released);
    assert_eq!(fake.balance(ana), 1_000);
    let rows = sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM rentals"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);

    // The store unreachable at release time: the release goes through the bus.
    fake.state.lock().unwrap().release_down = true;
    rentals::create_in(&pool, &c, &wallet, ana, req, "k2", now())
        .await
        .unwrap_err();
    let second = fake
        .state
        .lock()
        .unwrap()
        .holds
        .iter()
        .find(|(_, h)| h.state == HoldState::Held)
        .map(|(id, _)| *id)
        .unwrap();
    assert_eq!(fake.balance(ana), 930);
    b.drain().await.unwrap();
    assert_eq!(fake.hold(second).state, HoldState::Released);
    assert_eq!(fake.balance(ana), 1_000);
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-release").await,
        ["done"]
    );

    // A taken tile is refused before any hold.
    let bo = user(&pool, "Bo").await;
    fake.fund(bo, 1_000);
    rentals::create_in(&pool, &c, &wallet, bo, rent(2, 2, 7), "b", now())
        .await
        .unwrap();
    let holds = fake.holds();
    let err = rentals::create_in(&pool, &c, &wallet, ana, rent(2, 2, 7), "k3", now())
        .await
        .unwrap_err();
    assert!(matches!(err, RentError::TileTaken { .. }), "{err:?}");
    assert_eq!(fake.holds(), holds);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_crash_between_commit_and_capture_only_delays_it(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    // The inline capture fails (as if the process died right after the commit).
    fake.set_capture_down(true);
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k", now())
        .await
        .unwrap();
    fake.set_capture_down(false);
    let (hold, ..) = hold_row(&pool, r.rental.id).await;
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "held");
    // The process dies here: nothing captured. Later a new process starts its bus; the store is
    // unreachable at first.
    fake.set_down(true);
    b.drain().await.unwrap();
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["failed"]
    );
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "held");
    // Back up: the retry captures.
    fake.set_down(false);
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["done"]
    );
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "captured");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_capture_after_expiry_needs_the_admin(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    fake.set_capture_down(true);
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k", now())
        .await
        .unwrap();
    fake.set_capture_down(false);
    let (hold, ..) = hold_row(&pool, r.rental.id).await;
    // The store released the hold (expiry) before Baldosa captured it.
    fake.expire(hold);
    b.drain().await.unwrap();

    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["dead"]
    );
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "lost");
    let a = sqlx::query!(
        "SELECT id, reason, resolved_at FROM wallet_attention WHERE hold_id = $1",
        hold
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(a.reason, "hold_released");
    assert!(a.resolved_at.is_none());
    let audited = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM audit_log WHERE action = 'wallet.capture_failed'"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);
    // The rental stays: the member did nothing wrong.
    assert!(
        rentals_repo::get(&pool, r.rental.id)
            .await
            .unwrap()
            .is_some()
    );

    // Admins see it on /admin/wallet and resolve it.
    let app = router(AppState::new(pool.clone(), c.clone()).unwrap()).unwrap();
    let (status, body) = screen(&app, "/admin/wallet", "boss@example.com", "tiles.admin.*").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.to_string().contains("70 coins not collected"),
        "{body}"
    );
    let (status, _) = screen(&app, "/admin/wallet", "ana@example.com", MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let res = action(
        &app,
        "admin.wallet.resolve",
        "boss@example.com",
        "tiles.admin.*",
        "res",
        json!({ "attention_id": a.id.to_string() }),
    )
    .await;
    assert_eq!(res.body["status"], "ok", "{}", res.body);
    let open = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM wallet_attention WHERE resolved_at IS NULL"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(open, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn too_few_coins_in_the_wallet_is_a_friendly_field_error(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    fake.fund(ana, 50);
    let r = action(
        &app,
        "rental.create",
        "ana@example.com",
        MEMBER_PERMISSIONS,
        "k",
        json!({ "x": 1, "y": 1, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid", "{}", r.body);
    assert!(
        r.body["field_errors"]["days"]
            .as_str()
            .unwrap()
            .contains("your balance is 50"),
        "{}",
        r.body
    );
    assert_eq!(fake.holds(), 0);

    // The wallet unreachable: an error, nothing written.
    fake.set_down(true);
    let r = action(
        &app,
        "rental.create",
        "ana@example.com",
        MEMBER_PERMISSIONS,
        "k2",
        json!({ "x": 1, "y": 1, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["code"], "wallet_unavailable", "{}", r.body);
}

// --- grants, vouchers and the wallet screen ------------------------------------------------------

/// The balance on the buy screen, as `email` sees it.
async fn buy_screen_balance(app: &Router, email: &str) -> i64 {
    let (status, body) = screen(app, "/rent/0/0", email, MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    find_coins(&body).unwrap_or_else(|| panic!("no balance in {body}"))
}

/// The first coin amount in a screen document.
fn find_coins(v: &Value) -> Option<i64> {
    match v {
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("coins") => {
            o.get("value").and_then(Value::as_i64)
        }
        Value::Object(o) => o.values().find_map(find_coins),
        Value::Array(a) => a.iter().find_map(find_coins),
        _ => None,
    }
}

async fn welcoming(pool: &PgPool) -> (FakeWallet, Config, bus::Bus, Router) {
    bus::migrate(pool).await.unwrap();
    let fake = FakeWallet::start().await;
    let mut c = config(&fake.url);
    c.coins.welcome_bonus = 30;
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let app = router(AppState::new(pool.clone(), c.clone()).unwrap()).unwrap();
    world(pool).await;
    (fake, c, b, app)
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_first_screen_of_a_new_person_shows_their_welcome_coins(pool: PgPool) {
    let (fake, _, b, app) = welcoming(&pool).await;
    // No drain: nothing has run on the bus yet.
    assert_eq!(buy_screen_balance(&app, "ana@example.com").await, 30);
    // Later requests and the bus add nothing.
    assert_eq!(buy_screen_balance(&app, "ana@example.com").await, 30);
    b.drain().await.unwrap();
    assert_eq!(fake.balance(uid("ana@example.com")), 30);
    assert!(bus_deliveries(&pool, "tiles.wallet-grant").await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn requests_racing_to_create_a_member_all_see_the_coins(pool: PgPool) {
    let (fake, _, _, app) = welcoming(&pool).await;
    // A page load: the store takes its time, and the other requests are already there.
    fake.set_grant_delay_ms(200);
    let seen =
        futures::future::join_all((0..4).map(|_| buy_screen_balance(&app, "ana@example.com")))
            .await;
    assert_eq!(seen, [30, 30, 30, 30]);
    assert_eq!(fake.balance(uid("ana@example.com")), 30);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn welcome_coins_come_over_the_bus_when_the_store_is_down_and_only_once(pool: PgPool) {
    let (fake, _, b, app) = welcoming(&pool).await;
    let ana = uid("ana@example.com");
    // The sign-in works without the store.
    fake.set_down(true);
    sign_in(&app, "ana@example.com").await;
    assert_eq!(fake.balance(ana), 0);
    assert_eq!(bus_deliveries(&pool, "tiles.wallet-grant").await.len(), 1);
    fake.set_down(false);
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(buy_screen_balance(&app, "ana@example.com").await, 30);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_grant_that_answered_too_late_is_not_paid_twice(pool: PgPool) {
    let (fake, mut c, b, _) = welcoming(&pool).await;
    c.limits.store.welcome_timeout_secs = 1;
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    // The store grants the coins, but its answer comes after the wait.
    fake.set_grant_delay_ms(1_500);
    sign_in(&app, "ana@example.com").await;
    fake.set_grant_delay_ms(0);
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(bus_deliveries(&pool, "tiles.wallet-grant").await.len(), 1);
    assert_eq!(fake.balance(uid("ana@example.com")), 30);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn grants_go_to_the_wallet(pool: PgPool) {
    let (fake, mut c, _, _) = welcoming(&pool).await;
    c.coins.welcome_bonus = 100;
    let app = router(AppState::new(pool.clone(), c.clone()).unwrap()).unwrap();
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    assert_eq!(fake.balance(ana), 100);
    let g = fake.state.lock().unwrap().grants[&format!("welcome:{ana}")].clone();
    assert_eq!((g.2, g.3.as_str()), (100, "welcome"));

    // An admin grant: one wallet transfer, audited once, even when retried.
    let wallet = StoreClient::new(&c);
    let first = coins::grant_in(&pool, &c, &wallet, Actor::Cli, ana, 25, "Thanks", "g1")
        .await
        .unwrap();
    let again = coins::grant_in(&pool, &c, &wallet, Actor::Cli, ana, 25, "Thanks", "g1")
        .await
        .unwrap();
    assert!(!first.replayed && again.replayed);
    assert_eq!(first.transfer_id, again.transfer_id);
    assert_eq!(fake.balance(ana), 125);
    let audited =
        sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM audit_log WHERE action = 'grant'"#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);

    // The wallet screen shows the wallet's balance and links to the store's wallet.
    let (status, body) = screen(&app, "/wallet", "ana@example.com", MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::OK);
    let text = body.to_string();
    assert!(text.contains("\"amount\":125"), "{text}");
    assert!(text.contains("History and vouchers"), "{text}");
    assert!(!text.contains("voucher.redeem"), "{text}");
}

async fn attention_reason(pool: &PgPool, hold: Uuid) -> Option<String> {
    sqlx::query_scalar!(
        "SELECT reason FROM wallet_attention WHERE hold_id = $1",
        hold
    )
    .fetch_optional(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_last_capture_attempt_marks_the_hold_lost(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let mut c = config(&fake.url);
    c.limits.store.capture_max_attempts = 2;
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    fake.set_capture_down(true);
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k", now())
        .await
        .unwrap();
    let (hold, ..) = hold_row(&pool, r.rental.id).await;
    b.drain().await.unwrap();
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["failed"]
    );
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(
        delivery_status(&pool, "tiles.wallet-capture").await,
        ["dead"]
    );
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "lost");
    assert_eq!(
        attention_reason(&pool, hold).await.as_deref(),
        Some("capture_failed")
    );

    // Back up: replaying the dead delivery captures after all.
    fake.set_capture_down(false);
    let delivery = bus_deliveries(&pool, "tiles.wallet-capture").await[0].id;
    bus::ops::replay(&pool, "test", delivery, None)
        .await
        .unwrap();
    b.drain().await.unwrap();
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "captured");
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
}

async fn reconcile_now(pool: &PgPool, c: &Config, b: &bus::Bus) {
    let mut tx = pool.begin().await.unwrap();
    bus::Publisher::new("tiles", c.limits.bus.clone())
        .publish(
            &mut tx,
            bus::Message::new(tiles::wallet::RECONCILE, json!({})),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    b.drain().await.unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reconcile_settles_holds_whose_capture_died_silently(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    fake.set_capture_down(true);
    let first = rentals::create_in(&pool, &c, &wallet, ana, rent(1, 1, 7), "a", now())
        .await
        .unwrap();
    let second = rentals::create_in(&pool, &c, &wallet, ana, rent(2, 2, 7), "b", now())
        .await
        .unwrap();
    fake.set_capture_down(false);
    let (h1, ..) = hold_row(&pool, first.rental.id).await;
    let (h2, ..) = hold_row(&pool, second.rental.id).await;
    // Their capture deliveries vanished without settling them (a lost lease, a handler timeout).
    sqlx::query("DELETE FROM bus.deliveries WHERE subscription = 'tiles.wallet-capture'")
        .execute(&pool)
        .await
        .unwrap();
    // Young holds are left alone.
    reconcile_now(&pool, &c, &b).await;
    assert_eq!(hold_row(&pool, first.rental.id).await.1, "held");
    // Past the hold TTL: one still capturable, the other released by the store.
    sqlx::query("UPDATE wallet_holds SET created_at = now() - interval '1 hour'")
        .execute(&pool)
        .await
        .unwrap();
    fake.expire(h2);
    reconcile_now(&pool, &c, &b).await;
    assert_eq!(hold_row(&pool, first.rental.id).await.1, "captured");
    assert_eq!(fake.hold(h1).state, HoldState::Captured);
    assert_eq!(hold_row(&pool, second.rental.id).await.1, "lost");
    assert_eq!(
        attention_reason(&pool, h2).await.as_deref(),
        Some("hold_released")
    );
    let done = bus_deliveries(&pool, "tiles.wallet-reconcile")
        .await
        .pop()
        .and_then(|d| d.result)
        .unwrap();
    assert_eq!(done, json!({ "captured": 1, "flagged": 1 }));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_hold_whose_rental_committed_is_never_released(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    let wallet = StoreClient::new(&c);
    let client = wallet.clone();
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    fake.set_capture_down(true);
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(1, 1, 7), "a", now())
        .await
        .unwrap();
    fake.set_capture_down(false);
    let (recorded, ..) = hold_row(&pool, r.rental.id).await;
    // The commit answered an error although it went through: the hold is captured, not released.
    let hold = |id| Hold {
        hold_id: id,
        expires_at: now(),
        balance_after: 0,
    };
    let failed: Result<rentals::Rented, RentError> =
        Err(RentError::WalletUnavailable("commit lost".into()));
    rentals::finish_hold(&pool, &c, &client, &hold(recorded), &failed).await;
    assert_eq!(fake.hold(recorded).state, HoldState::Captured);
    // A hold with no row is released.
    let spare = client.place_hold(ana, 10, "spare", "x").await.unwrap();
    rentals::finish_hold(&pool, &c, &client, &hold(spare.hold_id), &failed).await;
    assert_eq!(fake.hold(spare.hold_id).state, HoldState::Released);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_requests_under_one_key_pay_once(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    let wallet = StoreClient::new(&c);
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    let (a, b) = tokio::join!(
        rentals::create_in(&pool, &c, &wallet, ana, rent(4, 4, 7), "same", now()),
        rentals::create_in(&pool, &c, &wallet, ana, rent(4, 4, 7), "same", now()),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.rental.id, b.rental.id);
    assert!(a.replayed != b.replayed);
    assert_eq!(fake.balance(ana), 930);

    let req = RenewRequest {
        rental: a.rental.id,
        days: 7,
        pay_with: PayWith::Coins,
    };
    let (x, y) = tokio::join!(
        rentals::renew_in(&pool, &c, &wallet, ana, req, "ext", now()),
        rentals::renew_in(&pool, &c, &wallet, ana, req, "ext", now()),
    );
    let (x, y) = (x.unwrap(), y.unwrap());
    assert!(x.replayed != y.replayed);
    assert_eq!(fake.balance(ana), 860);
    let end = rentals_repo::get(&pool, a.rental.id)
        .await
        .unwrap()
        .unwrap()
        .end;
    assert_eq!(end, a.rental.end + time::Duration::days(7));

    // A key that paid with a hold cannot pay with a pass.
    let mut pass = rent(4, 4, 7);
    pass.pay_with = PayWith::Pass;
    let err = rentals::create_in(&pool, &c, &wallet, ana, pass, "same", now())
        .await
        .unwrap_err();
    assert!(matches!(err, RentError::IdempotencyConflict), "{err:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_rent_screen_works_while_the_wallet_is_down(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(&fake.url);
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    sign_in(&app, "ana@example.com").await;
    fake.set_down(true);
    let (status, body) = screen(&app, "/rent/1/1", "ana@example.com", MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("Unavailable right now"), "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_misconfigured_wallet_fails_only_where_it_is_used(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    // `store` mode with no secret: the server still builds and serves; coin payments fail when called.
    let mut c = config(&fake.url);
    c.store.secret = String::new();
    assert!(c.validate().is_ok());
    assert!(!c.wallet_problems().is_empty());
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    fake.fund(ana, 500);

    let (status, body) = screen(&app, "/rent/1/1", "ana@example.com", MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("Unavailable right now"), "{body}");

    let r = action(
        &app,
        "rental.create",
        "ana@example.com",
        MEMBER_PERMISSIONS,
        "k",
        json!({ "x": 1, "y": 1, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["code"], "wallet_unavailable", "{}", r.body);
    // Nothing reached the store, nothing was written.
    assert_eq!(fake.holds(), 0);
    let rentals = sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM rentals"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rentals, 0);

    // The admin sees why.
    let (status, body) = screen(&app, "/admin/wallet", "ana@example.com", "tiles.admin.view").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.to_string().contains("Configuration problems"),
        "{body}"
    );
}
