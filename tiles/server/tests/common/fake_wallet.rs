//! A fake store wallet on an ephemeral port (`store/docs/store-contract.md` "App → store"): holds,
//! captures, releases, balances and app grants, checking every signature like the real store.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use tiles::{config::Config, store::signature};
use time::OffsetDateTime;
use uuid::Uuid;

pub const SECRET: &str = "dev-tiles-store-secret";

// --- the fake store wallet -----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldState {
    Held,
    Captured,
    Released,
}

#[derive(Debug, Clone)]
pub struct FakeHold {
    pub user: Uuid,
    pub amount: i64,
    pub state: HoldState,
}

#[derive(Debug, Default)]
pub struct Fake {
    pub balances: HashMap<Uuid, i64>,
    pub holds: HashMap<Uuid, FakeHold>,
    pub hold_keys: HashMap<String, Uuid>,
    pub grants: HashMap<String, (Uuid, Uuid, i64, String)>,
    /// Every path called, in order.
    pub calls: Vec<String>,
    /// Answer 503 to everything.
    pub down: bool,
    /// Answer 503 to the next release.
    pub release_down: bool,
    /// Answer 503 to captures only.
    pub capture_down: bool,
    /// Grants are applied at once, but answered this much later.
    pub grant_delay_ms: u64,
}

pub type Shared = Arc<Mutex<Fake>>;

#[derive(Clone)]
pub struct FakeWallet {
    pub state: Shared,
    pub url: String,
}

impl FakeWallet {
    pub async fn start() -> Self {
        let state: Shared = Arc::default();
        let app = Router::new()
            .route("/internal/wallet/holds", post(place))
            .route("/internal/wallet/holds/{id}/capture", post(capture))
            .route("/internal/wallet/holds/{id}/release", post(release))
            .route("/internal/wallet/users/{id}", get(balance))
            .route("/internal/wallet/grants", post(grant))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            state,
            url: format!("http://{addr}"),
        }
    }

    pub fn fund(&self, user: Uuid, coins: i64) {
        self.state.lock().unwrap().balances.insert(user, coins);
    }

    /// Adds `coins` to the member's balance (a grant, without the bookkeeping).
    pub fn credit(&self, user: Uuid, coins: i64) {
        *self.state.lock().unwrap().balances.entry(user).or_default() += coins;
    }

    pub fn balance(&self, user: Uuid) -> i64 {
        *self.state.lock().unwrap().balances.get(&user).unwrap_or(&0)
    }

    pub fn hold(&self, id: Uuid) -> FakeHold {
        self.state.lock().unwrap().holds[&id].clone()
    }

    pub fn holds(&self) -> usize {
        self.state.lock().unwrap().holds.len()
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    /// The store's expiry: releases a held hold and gives the coins back.
    pub fn expire(&self, id: Uuid) {
        let mut s = self.state.lock().unwrap();
        let h = s.holds.get_mut(&id).unwrap();
        assert_eq!(h.state, HoldState::Held);
        h.state = HoldState::Released;
        let (user, amount) = (h.user, h.amount);
        *s.balances.entry(user).or_default() += amount;
    }

    pub fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    pub fn set_grant_delay_ms(&self, ms: u64) {
        self.state.lock().unwrap().grant_delay_ms = ms;
    }

    pub fn set_capture_down(&self, down: bool) {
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
    if get(signature::SUBSCRIBER_HEADER) != Some("tiles") {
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
    let (status, body, delay) = apply_grant(&s, user, amount, key, kind);
    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    answer(status, body)
}

fn apply_grant(
    s: &Shared,
    user: Uuid,
    amount: i64,
    key: String,
    kind: String,
) -> (StatusCode, Value, u64) {
    let mut st = s.lock().unwrap();
    let delay = st.grant_delay_ms;
    if let Some((t, _, _, _)) = st.grants.get(&key).cloned() {
        let bal = st.balances.get(&user).copied().unwrap_or(0);
        return (
            StatusCode::OK,
            json!({"transfer_id": t, "balance_after": bal}),
            delay,
        );
    }
    let t = Uuid::now_v7();
    let bal = st.balances.get(&user).copied().unwrap_or(0) + amount;
    st.balances.insert(user, bal);
    st.grants.insert(key, (t, user, amount, kind));
    (
        StatusCode::OK,
        json!({"transfer_id": t, "balance_after": bal}),
        delay,
    )
}

/// Default configuration pointed at `url`, with simple prices (10 coins a day) no welcome bonus
/// and no first-tile path.
pub fn config_with(url: &str) -> Config {
    let mut c = Config::defaults().unwrap();
    c.pricing.coins_per_day = 10;
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.store.internal_url = url.to_owned();
    // `jobs::build` must never reach the development bucket (tests/jobs.rs).
    c.storage.public_bucket = "tiles-tests-have-no-bucket".into();
    c.storage.private_bucket = c.storage.public_bucket.clone();
    c.limits.store.wallet_timeout_secs = 5;
    c
}

thread_local! {
    static CURRENT: RefCell<Option<FakeWallet>> = const { RefCell::new(None) };
}

/// Starts a fake wallet for this test and makes it the [`current`] one, and creates the bus's schema
/// (coin payments queue their capture on the bus). `#[sqlx::test]` runs each test on its own
/// single-threaded runtime, so the thread's fake is the test's.
pub async fn start_current(pool: &sqlx::PgPool) -> FakeWallet {
    bus::migrate(pool).await.unwrap();
    let w = FakeWallet::start().await;
    CURRENT.with(|c| *c.borrow_mut() = Some(w.clone()));
    w
}

/// The fake wallet [`start_current`] started for this test.
pub fn current() -> FakeWallet {
    CURRENT.with(|c| {
        c.borrow()
            .clone()
            .expect("call fake_wallet::start_current(&pool) first")
    })
}
