//! Rentals paid from the platform wallet (ADR-0026, `docs/05-coins-and-rentals.md` §3,
//! `docs/20-store-contract.md` "App → store"), against a fake store wallet on an ephemeral port that
//! checks every signature: hold → capture through the bus, release on a failed transaction, a crash
//! between commit and capture, a capture after expiry (attention), insufficient funds, the welcome
//! bonus and admin grants, vouchers moved to the store, the wallet screen, the ledger migration, and
//! `local` mode left as it was.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, Method, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use baldosa_api::{
    app::{AppState, router},
    coins::{self, Actor},
    config::{Config, WalletMode},
    db::MIGRATOR,
    jobs,
    ledger_migration::{self, MigrationError},
    rentals::{self, PayWith, RenewRequest, RentError, RentRequest},
    repo::{ledger as accounts, rentals as rentals_repo},
    store::client::Hold,
    store::{client::StoreClient, signature},
    wallet::Wallet,
};
use common::*;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "dev-baldosa-store-secret";

// --- the fake store wallet -----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldState {
    Held,
    Captured,
    Released,
}

#[derive(Debug, Clone)]
struct FakeHold {
    user: Uuid,
    amount: i64,
    state: HoldState,
}

#[derive(Debug, Default)]
struct Fake {
    balances: HashMap<Uuid, i64>,
    holds: HashMap<Uuid, FakeHold>,
    hold_keys: HashMap<String, Uuid>,
    grants: HashMap<String, (Uuid, Uuid, i64, String)>,
    imported: HashSet<String>,
    imported_vouchers: HashMap<String, Value>,
    /// Every path called, in order.
    calls: Vec<String>,
    /// Answer 503 to everything.
    down: bool,
    /// Answer 503 to the next release.
    release_down: bool,
    /// Answer `409 code_taken` to voucher imports.
    code_taken: bool,
    /// Answer 503 to captures only.
    capture_down: bool,
}

type Shared = Arc<Mutex<Fake>>;

struct FakeWallet {
    state: Shared,
    url: String,
}

impl FakeWallet {
    async fn start() -> Self {
        let state: Shared = Arc::default();
        let app = Router::new()
            .route("/internal/wallet/holds", post(place))
            .route("/internal/wallet/holds/{id}/capture", post(capture))
            .route("/internal/wallet/holds/{id}/release", post(release))
            .route("/internal/wallet/users/{id}", get(balance))
            .route("/internal/wallet/grants", post(grant))
            .route("/internal/wallet/import", post(import))
            .route("/internal/wallet/import-vouchers", post(import_vouchers))
            .route("/internal/wallet/check", get(check))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            state,
            url: format!("http://{addr}"),
        }
    }

    fn fund(&self, user: Uuid, coins: i64) {
        self.state.lock().unwrap().balances.insert(user, coins);
    }

    fn balance(&self, user: Uuid) -> i64 {
        *self.state.lock().unwrap().balances.get(&user).unwrap_or(&0)
    }

    fn hold(&self, id: Uuid) -> FakeHold {
        self.state.lock().unwrap().holds[&id].clone()
    }

    fn holds(&self) -> usize {
        self.state.lock().unwrap().holds.len()
    }

    fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    /// The store's expiry: releases a held hold and gives the coins back.
    fn expire(&self, id: Uuid) {
        let mut s = self.state.lock().unwrap();
        let h = s.holds.get_mut(&id).unwrap();
        assert_eq!(h.state, HoldState::Held);
        h.state = HoldState::Released;
        let (user, amount) = (h.user, h.amount);
        *s.balances.entry(user).or_default() += amount;
    }

    fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    fn set_capture_down(&self, down: bool) {
        self.state.lock().unwrap().capture_down = down;
    }
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

/// Checks the subscriber and signature like the real store; the call is recorded.
fn guard(
    s: &Shared,
    path: &str,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<Response> {
    let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    s.lock().unwrap().calls.push(path.to_owned());
    if get(signature::SUBSCRIBER_HEADER) != Some("baldosa") {
        return Some(answer(
            StatusCode::UNAUTHORIZED,
            json!({"error": "unauthorized"}),
        ));
    }
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if signature::verify(
        SECRET,
        get(signature::HEADER),
        method.as_str(),
        target,
        body,
        now,
        300,
    )
    .is_err()
    {
        return Some(answer(
            StatusCode::UNAUTHORIZED,
            json!({"error": "unauthorized"}),
        ));
    }
    if s.lock().unwrap().down {
        return Some(answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "down"}),
        ));
    }
    None
}

async fn place(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "holds", &method, &uri, &headers, &body) {
        return r;
    }
    let b: Value = serde_json::from_slice(&body).unwrap();
    let user: Uuid = b["user_id"].as_str().unwrap().parse().unwrap();
    let amount = b["amount"].as_i64().unwrap();
    let key = b["idempotency_key"].as_str().unwrap().to_owned();
    let mut st = s.lock().unwrap();
    let expires = "2099-01-01T00:00:00Z";
    if let Some(id) = st.hold_keys.get(&key).copied() {
        let bal = st.balances.get(&user).copied().unwrap_or(0);
        return answer(
            StatusCode::OK,
            json!({"hold_id": id, "expires_at": expires, "balance_after": bal}),
        );
    }
    let bal = st.balances.get(&user).copied().unwrap_or(0);
    if bal < amount {
        return answer(
            StatusCode::PAYMENT_REQUIRED,
            json!({"error": "insufficient_funds", "balance": bal}),
        );
    }
    st.balances.insert(user, bal - amount);
    let id = Uuid::now_v7();
    st.hold_keys.insert(key, id);
    st.holds.insert(
        id,
        FakeHold {
            user,
            amount,
            state: HoldState::Held,
        },
    );
    answer(
        StatusCode::OK,
        json!({"hold_id": id, "expires_at": expires, "balance_after": bal - amount}),
    )
}

async fn capture(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "capture", &method, &uri, &headers, &body) {
        return r;
    }
    let mut st = s.lock().unwrap();
    if st.capture_down {
        return answer(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "down"}));
    }
    let Some(h) = st.holds.get_mut(&id) else {
        return answer(StatusCode::NOT_FOUND, json!({"error": "not_found"}));
    };
    match h.state {
        HoldState::Released => answer(StatusCode::CONFLICT, json!({"error": "hold_released"})),
        _ => {
            h.state = HoldState::Captured;
            answer(StatusCode::OK, json!({"status": "captured"}))
        }
    }
}

async fn release(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "release", &method, &uri, &headers, &body) {
        return r;
    }
    let mut st = s.lock().unwrap();
    if std::mem::take(&mut st.release_down) {
        return answer(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "down"}));
    }
    let Some(h) = st.holds.get_mut(&id) else {
        return answer(StatusCode::NOT_FOUND, json!({"error": "not_found"}));
    };
    match h.state {
        HoldState::Captured => answer(StatusCode::CONFLICT, json!({"error": "hold_captured"})),
        HoldState::Released => answer(StatusCode::OK, json!({"status": "released"})),
        HoldState::Held => {
            h.state = HoldState::Released;
            let (user, amount) = (h.user, h.amount);
            *st.balances.entry(user).or_default() += amount;
            answer(StatusCode::OK, json!({"status": "released"}))
        }
    }
}

async fn balance(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = guard(&s, "users", &method, &uri, &headers, b"") {
        return r;
    }
    let bal = s.lock().unwrap().balances.get(&id).copied().unwrap_or(0);
    answer(StatusCode::OK, json!({"balance": bal}))
}

async fn grant(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "grants", &method, &uri, &headers, &body) {
        return r;
    }
    let b: Value = serde_json::from_slice(&body).unwrap();
    let user: Uuid = b["user_id"].as_str().unwrap().parse().unwrap();
    let amount = b["amount"].as_i64().unwrap();
    let key = b["idempotency_key"].as_str().unwrap().to_owned();
    let kind = b["kind"].as_str().unwrap().to_owned();
    let mut st = s.lock().unwrap();
    if let Some((t, _, _, _)) = st.grants.get(&key).cloned() {
        let bal = st.balances.get(&user).copied().unwrap_or(0);
        return answer(
            StatusCode::OK,
            json!({"transfer_id": t, "balance_after": bal}),
        );
    }
    let t = Uuid::now_v7();
    let bal = st.balances.get(&user).copied().unwrap_or(0) + amount;
    st.balances.insert(user, bal);
    st.grants.insert(key, (t, user, amount, kind));
    answer(
        StatusCode::OK,
        json!({"transfer_id": t, "balance_after": bal}),
    )
}

async fn import(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "import", &method, &uri, &headers, &body) {
        return r;
    }
    let b: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(b["source"], "baldosa");
    let mut st = s.lock().unwrap();
    let (mut imported, mut already) = (0, 0);
    for t in b["transfers"].as_array().unwrap() {
        let id = t["source_id"].as_str().unwrap().to_owned();
        if !st.imported.insert(id.clone()) {
            already += 1;
            continue;
        }
        let user: Uuid = t["user_id"].as_str().unwrap().parse().unwrap();
        let amount = t["amount"].as_i64().unwrap();
        let bal = st.balances.entry(user).or_default();
        match t["direction"].as_str().unwrap() {
            "credit" => *bal += amount,
            _ => {
                if *bal < amount {
                    return answer(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        json!({"error": "negative_balance", "source_id": id}),
                    );
                }
                *bal -= amount;
            }
        }
        imported += 1;
    }
    answer(
        StatusCode::OK,
        json!({"imported": imported, "already": already, "balances": {}}),
    )
}

async fn import_vouchers(
    State(s): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(r) = guard(&s, "import-vouchers", &method, &uri, &headers, &body) {
        return r;
    }
    let b: Value = serde_json::from_slice(&body).unwrap();
    let mut st = s.lock().unwrap();
    if st.code_taken {
        return answer(
            StatusCode::CONFLICT,
            json!({"error": "code_taken", "message": "code already in use"}),
        );
    }
    let (mut imported, mut already) = (0, 0);
    for v in b["vouchers"].as_array().unwrap() {
        let id = v["source_id"].as_str().unwrap().to_owned();
        match st.imported_vouchers.entry(id) {
            std::collections::hash_map::Entry::Occupied(_) => already += 1,
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(v.clone());
                imported += 1;
            }
        }
    }
    answer(
        StatusCode::OK,
        json!({"imported": imported, "already": already}),
    )
}

async fn check(State(s): State<Shared>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if let Some(r) = guard(&s, "check", &method, &uri, &headers, b"") {
        return r;
    }
    let total: i64 = s.lock().unwrap().balances.values().sum();
    answer(
        StatusCode::OK,
        json!({"ok": true, "issued": total, "held": 0, "spent": 0, "members_total": total}),
    )
}

// --- helpers -------------------------------------------------------------------------------------

fn config(mode: WalletMode, url: &str) -> Config {
    let mut c = Config::defaults().unwrap();
    c.pricing.coins_per_day = 10;
    c.coins.welcome_bonus = 0;
    c.store.wallet = mode;
    c.store.internal_url = url.to_owned();
    c.limits.store.wallet_timeout_secs = 5;
    c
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
        .header("x-auth-via", "cookie")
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
                .header("x-baldosa-client", "web")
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
    let c = config(WalletMode::Store, &fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);

    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k1", now())
        .await
        .unwrap();
    assert!(!r.replayed);
    assert_eq!((r.price, r.balance), (70, 930));
    let row = sqlx::query!(
        "SELECT hold_id, transfer_id, price_paid FROM rentals WHERE id = $1",
        r.rental.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(row.transfer_id.is_none());
    assert_eq!(row.price_paid, 70);
    let (hold, status, amount) = hold_row(&pool, r.rental.id).await;
    assert_eq!(row.hold_id, Some(hold));
    // Captured inline right after the commit; the queued message is the fallback.
    assert_eq!((status.as_str(), amount), ("captured", 70));
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
    // Baldosa's own ledger is not touched.
    assert!(
        accounts::member_account(&pool, ana)
            .await
            .unwrap()
            .is_none()
    );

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
    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["done"]);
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
        delivery_status(&pool, "wallet-capture").await,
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
    let c = config(WalletMode::Store, &fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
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
    assert_eq!(delivery_status(&pool, "wallet-release").await, ["done"]);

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
    let c = config(WalletMode::Store, &fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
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
    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["failed"]);
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "held");
    // Back up: the retry captures.
    fake.set_down(false);
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["done"]);
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "captured");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_capture_after_expiry_needs_the_admin(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(WalletMode::Store, &fake.url);
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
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

    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["dead"]);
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
    let (status, body) = screen(&app, "/admin/wallet", "boss@example.com", "baldosa.admin.*").await;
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
        "baldosa.admin.*",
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
    let c = config(WalletMode::Store, &fake.url);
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

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_welcome_bonus_and_grants_go_to_the_wallet(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let fake = FakeWallet::start().await;
    let mut c = config(WalletMode::Store, &fake.url);
    c.coins.welcome_bonus = 100;
    // Subscriptions exist before anything is published (as in `serve`).
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let app = router(AppState::new(pool.clone(), c.clone()).unwrap()).unwrap();
    let (_, ana) = sign_in(&app, "ana@example.com").await;
    // Queued with the user, applied by the bus.
    assert_eq!(fake.balance(ana), 0);
    b.drain().await.unwrap();
    assert_eq!(fake.balance(ana), 100);
    let g = fake.state.lock().unwrap().grants[&format!("welcome:{ana}")].clone();
    assert_eq!((g.2, g.3.as_str()), (100, "welcome"));
    assert!(
        accounts::member_account(&pool, ana)
            .await
            .unwrap()
            .is_none()
    );

    // An admin grant: one wallet transfer, audited once, even when retried.
    let wallet = Wallet::from_config(&c).unwrap();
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

    // Vouchers belong to the store now.
    let r = action(
        &app,
        "voucher.redeem",
        "ana@example.com",
        MEMBER_PERMISSIONS,
        "v",
        json!({ "code": "SOL-TEJA-4821" }),
    )
    .await;
    assert_eq!(r.body["code"], "vouchers_moved", "{}", r.body);
    let err = coins::create_voucher(
        &pool,
        &c,
        Actor::Cli,
        &coins::VoucherInput {
            code: None,
            amount: 10,
            max_redemptions: 1,
            expires_on: None,
            note: None,
        },
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, coins::CoinsError::VouchersMoved), "{err:?}");
}

// --- local mode ----------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn local_mode_never_calls_the_store(pool: PgPool) {
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let c = config(WalletMode::Local, &fake.url);
    let wallet = Wallet::from_config(&c).unwrap();
    let ana = user(&pool, "Ana").await;
    coins::grant_in(&pool, &c, &wallet, Actor::Cli, ana, 100, "Hi", "g")
        .await
        .unwrap();
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(1, 1, 7), "k", now())
        .await
        .unwrap();
    assert_eq!(r.balance, 30);
    let row = sqlx::query!(
        "SELECT hold_id, transfer_id FROM rentals WHERE id = $1",
        r.rental.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(row.hold_id.is_none() && row.transfer_id.is_some());
    assert_eq!(accounts::balance_of(&pool, ana).await.unwrap(), 30);
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
}

// --- the ledger migration ------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_ledger_migration_is_idempotent_and_refuses_a_mismatch(pool: PgPool) {
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let local = config(WalletMode::Local, &fake.url);
    let ana = user(&pool, "Ana").await;
    let bo = user(&pool, "Bo").await;
    coins::grant(&pool, &local, Actor::Cli, ana, 500, "Hi", "a")
        .await
        .unwrap();
    coins::grant(&pool, &local, Actor::Cli, bo, 80, "Hi", "b")
        .await
        .unwrap();
    rentals::create(&pool, &local, ana, rent(1, 1, 7), "k", now())
        .await
        .unwrap();
    let (v, _) = coins::create_voucher(
        &pool,
        &local,
        Actor::Cli,
        &coins::VoucherInput {
            code: Some("SOL-TEJA-4821".into()),
            amount: 20,
            max_redemptions: 5,
            expires_on: None,
            note: None,
        },
        None,
    )
    .await
    .unwrap();
    coins::redeem(&pool, &local, bo, "sol teja 4821", "r")
        .await
        .unwrap();
    let client = StoreClient::new(&local);

    // Dry run: nothing sent.
    let dry = ledger_migration::run(&pool, &local, &client, true)
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!((dry.transfers, dry.vouchers, dry.members), (4, 1, 2));
    assert!(fake.calls().is_empty());

    // In small batches, in order.
    let mut c = local.clone();
    c.limits.store.import_batch_max = 1;
    let done = ledger_migration::run(&pool, &c, &client, false)
        .await
        .unwrap();
    assert_eq!((done.imported, done.already), (4, 0));
    assert_eq!(done.vouchers_imported, 1);
    assert!(done.wallet_check.as_ref().unwrap().ok);
    assert_eq!(fake.balance(ana), 430);
    assert_eq!(fake.balance(bo), 100);
    let voucher = fake.state.lock().unwrap().imported_vouchers[&v.id.to_string()].clone();
    assert_eq!(
        voucher["code_hash"],
        ledger_migration::code_hash("SOL-TEJA-4821")
    );
    assert_eq!(voucher["redemptions"][0]["user_id"], bo.to_string());
    assert_eq!(fake.calls().iter().filter(|c| *c == "import").count(), 4);

    // Re-running imports nothing twice.
    let again = ledger_migration::run(&pool, &local, &client, false)
        .await
        .unwrap();
    assert_eq!((again.imported, again.already), (0, 4));
    assert_eq!(again.vouchers_already, 1);
    assert_eq!(fake.balance(ana), 430);

    // A wallet balance that differs is refused.
    fake.fund(bo, 999);
    let err = ledger_migration::run(&pool, &local, &client, false)
        .await
        .unwrap_err();
    match err {
        MigrationError::Mismatch(m) => {
            assert_eq!(m.len(), 1);
            assert_eq!((m[0].user_id, m[0].baldosa, m[0].wallet), (bo, 100, 999));
        }
        other => panic!("{other:?}"),
    }
    let migrated = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM audit_log WHERE action = 'wallet.migrate'"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(migrated, 2);
}

// --- review fixes -------------------------------------------------------------------------------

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
    let mut c = config(WalletMode::Store, &fake.url);
    c.limits.store.capture_max_attempts = 2;
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
    let ana = user(&pool, "Ana").await;
    fake.fund(ana, 1_000);
    fake.set_capture_down(true);
    let r = rentals::create_in(&pool, &c, &wallet, ana, rent(3, 4, 7), "k", now())
        .await
        .unwrap();
    let (hold, ..) = hold_row(&pool, r.rental.id).await;
    b.drain().await.unwrap();
    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["failed"]);
    make_due(&pool).await;
    b.drain().await.unwrap();
    assert_eq!(delivery_status(&pool, "wallet-capture").await, ["dead"]);
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "lost");
    assert_eq!(
        attention_reason(&pool, hold).await.as_deref(),
        Some("capture_failed")
    );

    // Back up: replaying the dead delivery captures after all.
    fake.set_capture_down(false);
    let delivery = bus_deliveries(&pool, "wallet-capture").await[0].id;
    bus::ops::replay(&pool, "test", delivery, None)
        .await
        .unwrap();
    b.drain().await.unwrap();
    assert_eq!(hold_row(&pool, r.rental.id).await.1, "captured");
    assert_eq!(fake.hold(hold).state, HoldState::Captured);
}

async fn reconcile_now(pool: &PgPool, c: &Config, b: &bus::Bus) {
    let mut tx = pool.begin().await.unwrap();
    bus::Publisher::new(c.limits.bus.clone())
        .publish(
            &mut tx,
            bus::Message::new(baldosa_api::wallet::RECONCILE, json!({})),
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
    let c = config(WalletMode::Store, &fake.url);
    let b = jobs::build(pool.clone(), &c).await.unwrap();
    let wallet = Wallet::from_config(&c).unwrap();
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
    sqlx::query("DELETE FROM bus.deliveries WHERE subscription = 'wallet-capture'")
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
    let done = bus_deliveries(&pool, "wallet-reconcile")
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
    let c = config(WalletMode::Store, &fake.url);
    let wallet = Wallet::from_config(&c).unwrap();
    let client = wallet.store().unwrap().clone();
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
    let c = config(WalletMode::Store, &fake.url);
    let wallet = Wallet::from_config(&c).unwrap();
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
    let c = config(WalletMode::Store, &fake.url);
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    sign_in(&app, "ana@example.com").await;
    fake.set_down(true);
    let (status, body) = screen(&app, "/rent/1/1", "ana@example.com", MEMBER_PERMISSIONS).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.to_string().contains("Unavailable right now"), "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_migration_rerun_with_another_batch_size_imports_nothing_twice(pool: PgPool) {
    world(&pool).await;
    let fake = FakeWallet::start().await;
    let local = config(WalletMode::Local, &fake.url);
    let ana = user(&pool, "Ana").await;
    for (i, amount) in [100, 50, 25].into_iter().enumerate() {
        coins::grant(
            &pool,
            &local,
            Actor::Cli,
            ana,
            amount,
            "Hi",
            &format!("g{i}"),
        )
        .await
        .unwrap();
    }
    rentals::create(&pool, &local, ana, rent(1, 1, 7), "k", now())
        .await
        .unwrap();
    let client = StoreClient::new(&local);
    let mut c = local.clone();
    c.limits.store.import_batch_max = 1;
    let first = ledger_migration::run(&pool, &c, &client, false)
        .await
        .unwrap();
    assert_eq!((first.imported, first.already), (4, 0));
    c.limits.store.import_batch_max = 3;
    let second = ledger_migration::run(&pool, &c, &client, false)
        .await
        .unwrap();
    assert_eq!((second.imported, second.already), (0, 4));
    assert_eq!(fake.balance(ana), 105);
    assert_eq!(
        fake.calls().iter().filter(|c| *c == "import").count(),
        4 + 2
    );

    // A voucher code the store already uses: refused for good, not retried.
    coins::create_voucher(
        &pool,
        &local,
        Actor::Cli,
        &coins::VoucherInput {
            code: Some("TAKEN-1".into()),
            amount: 5,
            max_redemptions: 1,
            expires_on: None,
            note: None,
        },
        None,
    )
    .await
    .unwrap();
    fake.state.lock().unwrap().code_taken = true;
    let err = ledger_migration::run(&pool, &local, &client, false)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            MigrationError::Wallet(baldosa_api::store::client::WalletError::Refused(_))
        ),
        "{err:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_misconfigured_wallet_fails_only_where_it_is_used(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    world(&pool).await;
    let fake = FakeWallet::start().await;
    // `store` mode with no secret: the server still builds and serves; coin payments fail when called.
    let mut c = config(WalletMode::Store, &fake.url);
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
    let (status, body) = screen(
        &app,
        "/admin/wallet",
        "ana@example.com",
        "baldosa.admin.view",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.to_string().contains("Configuration problems"),
        "{body}"
    );
}
