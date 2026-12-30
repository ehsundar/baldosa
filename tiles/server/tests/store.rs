//! Baldosa as the store's first subscriber (`store/docs/store-contract.md`, `tiles/docs/coins-and-rentals.md`
//! §8): the signed internal routes, applying and revoking pass grants through a fake store that
//! publishes every grant event twice on the one bus (Baldosa's `tiles.grants` answers each), and buying
//! or extending tiles with passes through the real router.
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    Router,
    body::Body,
    extract::Path,
    http::{Request, StatusCode, header},
    routing::get,
};
use common::{fake_wallet, *};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tiles::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
    passes::{self, PassBalance},
    rentals::{self, PayWith, RenewRequest, RentError, RentRequest},
    repo::{members, rentals as rentals_repo},
    store::{self, signature},
};
use tiles_core::passes::PassKind;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "dev-tiles-store-secret";

/// The test's configuration, paying coins from its fake wallet ([`fake_wallet::start_current`]).
fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.coins.welcome_bonus = 0;
    c.pricing.first_tile_days = 0;
    c.store.internal_url = fake_wallet::current().url;
    // `jobs::build` must never reach the development bucket (tests/jobs.rs).
    c.storage.public_bucket = "tiles-tests-have-no-bucket".into();
    c.storage.private_bucket = c.storage.public_bucket.clone();
    c.pricing.coins_per_day = 10;
    // Nothing listens here: a user the store knows but Baldosa does not cannot be created yet.
    c.auth.identity_internal_url = "http://127.0.0.1:9".into();
    c.auth.identity_timeout_secs = 2;
    c
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// The store's side of the contract: signed requests to Baldosa's internal listener, and grant events
/// on the bus.
struct FakeStore {
    app: Router,
    secret: String,
    pool: PgPool,
    config: Config,
}

struct Reply {
    status: StatusCode,
    body: Value,
}

impl FakeStore {
    fn new(pool: &PgPool, config: Config) -> Self {
        Self {
            app: store::router(AppState::new(pool.clone(), config.clone()).unwrap()),
            secret: SECRET.into(),
            pool: pool.clone(),
            config,
        }
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        Reply { status, body }
    }

    fn signed(&self, method: &str, path: &str, body: &str, t: i64) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(format!("{}{path}", store::PREFIX))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                signature::HEADER,
                signature::sign(
                    &self.secret,
                    t,
                    method,
                    &format!("{}{path}", store::PREFIX),
                    body.as_bytes(),
                )
                .unwrap(),
            )
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    async fn get(&self, path: &str) -> Reply {
        self.send(self.signed("GET", path, "", now().unix_timestamp()))
            .await
    }

    async fn post(&self, path: &str, body: &Value) -> Reply {
        self.send(self.signed("POST", path, &body.to_string(), now().unix_timestamp()))
            .await
    }

    /// Publishes `store.<topic>` as the store and runs Baldosa's bus; the answer of `tiles.grants`:
    /// `200` with its `tiles.grant.result` (without the grant id), `{"status": "skipped"}` when it was
    /// not Baldosa's (or not for it at all), `409` when it is to be retried, `422` when it died.
    async fn publish(&self, topic: &str, payload: &Value) -> Reply {
        let bus = tiles::jobs::build(self.pool.clone(), &self.config)
            .await
            .unwrap();
        let mut tx = self.pool.begin().await.unwrap();
        // No key: each copy runs on its own, as separate deliveries of one event may.
        let id = bus::Publisher::new("store", self.config.limits.bus.clone())
            .publish(
                &mut tx,
                bus::Message::new(format!("store.{topic}"), payload.clone()),
            )
            .await
            .unwrap()
            .id;
        tx.commit().await.unwrap();
        bus.drain().await.unwrap();
        let row: Option<(String, Option<Value>, Option<String>)> = sqlx::query_as(
            "SELECT status, result, last_error FROM bus.deliveries
              WHERE message_id = $1 AND subscription = 'tiles.grants'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .unwrap();
        let (status, body) = match row {
            None => (StatusCode::OK, json!({ "status": "skipped" })),
            Some((s, _, _)) if s == "skipped" => (StatusCode::OK, json!({ "status": "skipped" })),
            Some((s, Some(mut result), _)) if s == "done" => {
                result.as_object_mut().unwrap().remove("grant_id");
                (StatusCode::OK, result)
            }
            Some((s, _, e)) if s == "dead" => {
                (StatusCode::UNPROCESSABLE_ENTITY, json!({ "error": e }))
            }
            Some(_) => (StatusCode::CONFLICT, json!({ "error": "retry" })),
        };
        Reply { status, body }
    }

    /// Publishes an event twice, as at-least-once delivery may; both answers must be the same.
    async fn deliver(&self, topic: &str, payload: Value) -> Reply {
        let first = self.publish(topic, &payload).await;
        let second = self.publish(topic, &payload).await;
        assert_eq!(
            first.status, second.status,
            "{} / {}",
            first.body, second.body
        );
        assert_eq!(first.body, second.body);
        first
    }

    async fn issue(
        &self,
        user: Uuid,
        grant_type: &str,
        quantity: i64,
        days: Value,
    ) -> (Uuid, Reply) {
        let grant = Uuid::now_v7();
        let r = self
            .deliver(
                "grant.issued",
                json!({
                    "grant_id": grant, "order_id": Uuid::now_v7(), "user_id": user,
                    "grant_type": grant_type, "quantity": quantity, "params": { "days": days },
                }),
            )
            .await;
        (grant, r)
    }

    async fn revoke(&self, user: Uuid, grant: Uuid, grant_type: &str) -> Reply {
        self.deliver(
            "grant.revoke_requested",
            json!({
                "grant_id": grant, "order_id": Uuid::now_v7(), "user_id": user,
                "grant_type": grant_type, "quantity": 3, "reason": "refund",
            }),
        )
        .await
    }
}

async fn held(pool: &PgPool, user: Uuid) -> Vec<PassBalance> {
    passes::balances(pool, user).await.unwrap()
}

async fn available(pool: &PgPool, user: Uuid, kind: PassKind, days: u32) -> u32 {
    held(pool, user)
        .await
        .iter()
        .find(|b| b.kind == kind && b.days == days)
        .map_or(0, |b| b.available)
}

async fn grant_coins(_: &PgPool, user: Uuid, amount: i64) {
    fake_wallet::current().credit(user, amount);
}

fn rent_req(x: i64, y: i64, days: u32, pay_with: PayWith) -> RentRequest {
    RentRequest {
        x,
        y,
        days,
        listing: None,
        pay_with,
    }
}

// --- signatures and the read-only routes ---------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_route_needs_a_fresh_valid_signature(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let store = FakeStore::new(&pool, config());
    let t = now().unix_timestamp();

    let unsigned = Request::get(format!("{}/grant-types", store::PREFIX))
        .body(Body::empty())
        .unwrap();
    assert_eq!(store.send(unsigned).await.status, StatusCode::UNAUTHORIZED);
    let stale = store.signed("GET", "/grant-types", "", t - 301);
    assert_eq!(store.send(stale).await.status, StatusCode::UNAUTHORIZED);
    let future = store.signed("GET", "/grant-types", "", t + 301);
    assert_eq!(store.send(future).await.status, StatusCode::UNAUTHORIZED);

    let wrong = FakeStore {
        app: store.app.clone(),
        secret: "not-the-secret".into(),
        pool: pool.clone(),
        config: config(),
    };
    let r = wrong.get("/grant-types").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.body["error"], "invalid_signature");

    // A body other than the one signed.
    let mut tampered = store.signed("POST", "/grants/describe", r#"{"grants":[]}"#, t);
    *tampered.body_mut() = Body::from(r#"{"grants":[{}]}"#);
    assert_eq!(store.send(tampered).await.status, StatusCode::UNAUTHORIZED);

    assert_eq!(store.get("/grant-types").await.status, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn grant_types_are_declared_with_their_schema(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let store = FakeStore::new(&pool, config());
    let r = store.get("/grant-types").await;
    assert_eq!(r.status, StatusCode::OK);
    let schema = json!({ "type": "object", "required": ["days"], "additionalProperties": false,
        "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 60 } } });
    assert_eq!(
        r.body,
        json!([
            { "type": "tiles.tile_pass", "name": "Tile pass", "unit": "pass", "revocable": true,
              "params_schema": schema },
            { "type": "tiles.renewal_pass", "name": "Renewal pass", "unit": "pass",
              "revocable": true, "params_schema": schema },
        ])
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn grants_are_described_in_order_or_refused_by_index(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let store = FakeStore::new(&pool, config());
    let r = store
        .post(
            "/grants/describe",
            &json!({ "grants": [
                { "type": "tiles.tile_pass", "quantity": 3, "params": { "days": 30 } },
                { "type": "tiles.renewal_pass", "quantity": 1, "params": { "days": 7 } },
            ] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        r.body,
        json!([
            { "title": "3 tile passes", "lines": ["Buy any free tile for 30 days without coins"],
              "icon": "grid" },
            { "title": "1 renewal pass", "lines": ["Extend one of your tiles by 7 days without coins"],
              "icon": "refresh" },
        ])
    );

    let r = store
        .post(
            "/grants/describe",
            &json!({ "grants": [
                { "type": "tiles.tile_pass", "quantity": 3, "params": { "days": 30 } },
                { "type": "tiles.tile_pass", "quantity": 1, "params": { "days": 61 } },
                { "type": "tiles.gold", "quantity": 1, "params": { "days": 7 } },
                { "type": "tiles.renewal_pass", "quantity": 0, "params": { "days": 7 } },
                { "type": "tiles.renewal_pass", "quantity": 1, "params": {} },
            ] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let indexes: Vec<i64> = r.body["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["index"].as_i64().unwrap())
        .collect();
    assert_eq!(indexes, [1, 2, 3, 4], "{}", r.body);
}

// --- events -------------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_grant_delivered_twice_is_applied_once(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    let (grant, r) = store.issue(ana, "tiles.tile_pass", 3, json!(30)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.body,
        json!({ "status": "applied", "summary": "3 tile passes of 30 days added" })
    );
    assert_eq!(
        held(&pool, ana).await,
        [PassBalance {
            kind: PassKind::Tile,
            days: 30,
            available: 3
        }]
    );
    // A redelivery under a new bus message id (an admin replay) still finds the grant.
    let replay = store
        .publish(
            "grant.issued",
            &json!({ "grant_id": grant, "order_id": Uuid::now_v7(), "user_id": ana,
                "grant_type": "tiles.tile_pass", "quantity": 3, "params": { "days": 30 } }),
        )
        .await;
    assert_eq!(replay.body["status"], "applied");
    assert_eq!(available(&pool, ana, PassKind::Tile, 30).await, 3);

    let (_, r) = store.issue(ana, "tiles.renewal_pass", 1, json!(7)).await;
    assert_eq!(r.body["summary"], "1 renewal pass of 7 days added");
    assert_eq!(held(&pool, ana).await.len(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn invalid_grants_and_suspended_users_are_rejected(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    for (grant_type, quantity, days) in [
        ("tiles.tile_pass", 1, json!(0)),
        ("tiles.tile_pass", 1, json!(61)),
        ("tiles.tile_pass", 1, json!("30")),
        ("tiles.tile_pass", 0, json!(30)),
        ("tiles.tile_pass", 1_001, json!(30)),
        ("tiles.gold_pass", 1, json!(30)),
    ] {
        let (grant, r) = store.issue(ana, grant_type, quantity, days.clone()).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(
            r.body["status"], "rejected",
            "{grant_type} {quantity} {days}: {}",
            r.body
        );
        assert!(!r.body["reason"].as_str().unwrap().is_empty());
        // Revoking a grant Baldosa refused: nothing was used.
        let revoke = store.revoke(ana, grant, grant_type).await;
        assert_eq!(revoke.body["status"], "not_revocable");
        assert_eq!(revoke.body["used"], 0);
    }
    // Params with extra keys.
    let r = store
        .deliver(
            "grant.issued",
            json!({ "grant_id": Uuid::now_v7(), "order_id": Uuid::now_v7(), "user_id": ana,
                "grant_type": "tiles.tile_pass", "quantity": 1,
                "params": { "days": 30, "colour": "gold" } }),
        )
        .await;
    assert_eq!(r.body["status"], "rejected");
    // A malformed payload is refused for good, not retried: without a readable grant id there is
    // nothing to answer for, so the delivery dies (the store marks the line dead).
    let r = store
        .deliver(
            "grant.issued",
            json!({ "grant_id": "nope", "grant_type": "tiles.tile_pass" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.body);
    assert!(held(&pool, ana).await.is_empty());

    // A suspended member gets nothing.
    sqlx::query!(
        "UPDATE members SET suspended_at = now() WHERE user_id = $1",
        ana
    )
    .execute(&pool)
    .await
    .unwrap();
    let (_, r) = store.issue(ana, "tiles.tile_pass", 1, json!(30)).await;
    assert_eq!(
        r.body,
        json!({ "status": "rejected", "reason": "the account is suspended in Baldosa" })
    );
    assert!(held(&pool, ana).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn other_topics_are_skipped_and_unknown_revokes_retried(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    // Not a grant event: not even delivered to `tiles.grants`. Another app's grant type: skipped.
    let r = store
        .deliver("order.refunded", json!({ "order_id": Uuid::now_v7() }))
        .await;
    assert_eq!(r.body, json!({ "status": "skipped" }));
    let r = store
        .deliver(
            "grant.issued",
            json!({ "grant_id": Uuid::now_v7(), "grant_type": "wallet.coins" }),
        )
        .await;
    assert_eq!(r.body, json!({ "status": "skipped" }));

    // The issue may still be on its way: 409, so the store retries.
    let r = store.revoke(ana, Uuid::now_v7(), "tiles.tile_pass").await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_full_revoke_takes_everything_back_once(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    let (grant, _) = store.issue(ana, "tiles.renewal_pass", 3, json!(7)).await;
    let r = store.revoke(ana, grant, "tiles.renewal_pass").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.body,
        json!({ "status": "revoked", "summary": "3 renewal passes taken back" })
    );
    assert!(held(&pool, ana).await.is_empty());
    let row = sqlx::query!(
        "SELECT used, revoked, revoke_reason FROM pass_grants WHERE grant_id = $1",
        grant
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((row.used, row.revoked), (0, 3));
    assert_eq!(row.revoke_reason.as_deref(), Some("refund"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_revoke_after_partial_use_keeps_what_was_used(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    let (grant, _) = store.issue(ana, "tiles.tile_pass", 3, json!(30)).await;
    for x in [1, 2] {
        let r = rentals::create(
            &pool,
            &config(),
            ana,
            rent_req(x, 0, 30, PayWith::Pass),
            &Uuid::now_v7().to_string(),
            now(),
        )
        .await
        .unwrap();
        assert_eq!(r.paid_with, PayWith::Pass);
        assert_eq!((r.price, r.rental.price_paid), (0, 0));
    }
    assert_eq!(available(&pool, ana, PassKind::Tile, 30).await, 1);

    let r = store.revoke(ana, grant, "tiles.tile_pass").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.body,
        json!({ "status": "not_revocable", "used": 2,
                "summary": "2 of 3 already used; 1 tile pass taken back" })
    );
    assert!(held(&pool, ana).await.is_empty());
    // The tiles bought with the used passes stay.
    assert_eq!(
        rentals_repo::active_count(&pool, ana, now()).await.unwrap(),
        2
    );
    // Nothing is left to use.
    let err = rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(3, 0, 30, PayWith::Pass),
        "after-revoke",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        RentError::NoPass {
            kind: PassKind::Tile,
            days: 30
        }
    ));
}

// --- users the store knows but Baldosa does not ------------------------------------------------

/// A stand-in for the identity service's `GET /internal/users/{id}`: knows `known`.
async fn fake_identity(known: Uuid, status: &'static str) -> String {
    let app = Router::new().route(
        "/internal/users/{id}",
        get(move |Path(id): Path<Uuid>| async move {
            if id == known {
                (
                    StatusCode::OK,
                    axum::Json(
                        json!({ "id": id, "email": "new@example.com", "name": "Nuria",
                        "picture": null, "status": status, "created_at": 0, "roles": [] }),
                    ),
                )
            } else {
                (
                    StatusCode::NOT_FOUND,
                    axum::Json(json!({ "error": "not_found" })),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_grant_for_a_new_user_creates_them_or_is_retried(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let newcomer = Uuid::now_v7();
    // Identity unreachable: retried, nothing written.
    let store = FakeStore::new(&pool, config());
    let (grant, r) = store.issue(newcomer, "tiles.tile_pass", 2, json!(14)).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.body);
    assert!(members::get(&pool, newcomer).await.unwrap().is_none());

    // Identity knows them: the user is created as on first sign-in, then the grant applied.
    let mut c = config();
    c.auth.identity_internal_url = fake_identity(newcomer, "active").await;
    let store = FakeStore::new(&pool, c.clone());
    let r = store
        .deliver(
            "grant.issued",
            json!({ "grant_id": grant, "order_id": Uuid::now_v7(), "user_id": newcomer,
                "grant_type": "tiles.tile_pass", "quantity": 2, "params": { "days": 14 } }),
        )
        .await;
    assert_eq!(r.body["status"], "applied", "{}", r.body);
    let u = members::summary(&pool, newcomer).await.unwrap().unwrap();
    assert_eq!(
        (u.email.as_str(), u.display_name.as_str()),
        ("new@example.com", "Nuria")
    );
    assert_eq!(available(&pool, newcomer, PassKind::Tile, 14).await, 2);

    // Nobody identity knows: rejected for good.
    let (_, r) = store
        .issue(Uuid::now_v7(), "tiles.tile_pass", 1, json!(14))
        .await;
    assert_eq!(
        r.body,
        json!({ "status": "rejected", "reason": "no such platform user" })
    );

    // Suspended on the platform: rejected.
    let other = Uuid::now_v7();
    c.auth.identity_internal_url = fake_identity(other, "suspended").await;
    let store = FakeStore::new(&pool, c);
    let (_, r) = store.issue(other, "tiles.tile_pass", 1, json!(14)).await;
    assert_eq!(r.body["status"], "rejected");
    assert!(members::get(&pool, other).await.unwrap().is_none());
}

// --- buying and extending with passes -----------------------------------------------------------

struct Resp {
    body: Value,
}

async fn action_keyed(app: &Router, id: &str, email: &str, key: &str, body: Value) -> Resp {
    let resp = app
        .clone()
        .oneshot(
            Request::post(format!("/v1/ui/actions/{id}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0")
                .signed_in_as(email)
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

async fn screen(app: &Router, route: &str, email: &str) -> Value {
    let resp = app
        .clone()
        .oneshot(
            Request::get(format!("/v1/ui/screens{route}"))
                .header("baldosa-ui", "1.0")
                .header("baldosa-client", "web/0.1.0")
                .signed_in_as(email)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn buying_and_extending_with_passes_uses_each_exactly_once(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = router(AppState::new(pool.clone(), config()).unwrap()).unwrap();
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    grant_coins(&pool, ana_id, 500).await;
    let store = FakeStore::new(&pool, config());
    // 14 days is not an offered duration: a pass buys exactly its days.
    store.issue(ana_id, "tiles.tile_pass", 2, json!(14)).await;
    store.issue(ana_id, "tiles.renewal_pass", 1, json!(7)).await;

    let s = screen(&app, "/rent/3/-4", &ana).await.to_string();
    assert!(s.contains("Use a tile pass (2 left)"), "{s}");
    let w = screen(&app, "/wallet", &ana).await.to_string();
    assert!(
        w.contains("Your passes") && w.contains("Tile pass · 14 days"),
        "{w}"
    );

    // Buy with a tile pass; the retry with the same key uses no second pass.
    let key = Uuid::now_v7().to_string();
    let body = json!({ "x": 3, "y": -4, "days": "14", "pay_with": "pass" });
    let r = action_keyed(&app, "rental.create", &ana, &key, body.clone()).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert!(
        r.body["toast"]["text"]
            .as_str()
            .unwrap()
            .contains("The tile is yours until")
    );
    let again = action_keyed(&app, "rental.create", &ana, &key, body).await;
    assert_eq!(again.body, r.body);
    assert_eq!(available(&pool, ana_id, PassKind::Tile, 14).await, 1);
    assert_eq!(fake_wallet::current().balance(ana_id), 500);
    let rental = rentals_repo::blocking(&pool, 3, -4, now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rental.price_paid, 0);
    let days = (rental.end - rental.start).whole_days();
    assert_eq!(days, 14);

    // Extend with the renewal pass: 7 more days, coins untouched, once.
    let s = screen(&app, "/rent/3/-4", &ana).await.to_string();
    assert!(s.contains("Use a renewal pass (1 left)"), "{s}");
    let key = Uuid::now_v7().to_string();
    let body = json!({ "rental_id": rental.id.to_string(), "days": "7", "pay_with": "pass" });
    let r = action_keyed(&app, "rental.renew", &ana, &key, body.clone()).await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    action_keyed(&app, "rental.renew", &ana, &key, body).await;
    let renewed = rentals_repo::get(&pool, rental.id).await.unwrap().unwrap();
    assert_eq!((renewed.end - rental.end).whole_days(), 7);
    assert_eq!(renewed.price_paid, 0);
    assert_eq!(available(&pool, ana_id, PassKind::Renewal, 7).await, 0);
    assert_eq!(fake_wallet::current().balance(ana_id), 500);

    // No renewal pass left: refused, nothing charged.
    let r = action_keyed(
        &app,
        "rental.renew",
        &ana,
        &Uuid::now_v7().to_string(),
        json!({ "rental_id": rental.id.to_string(), "days": "7", "pay_with": "pass" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid", "{}", r.body);
    assert_eq!(
        r.body["field_errors"]["days"],
        "You have no renewal pass of 7 days left."
    );
    // No tile pass of 30 days: refused.
    let r = action_keyed(
        &app,
        "rental.create",
        &ana,
        &Uuid::now_v7().to_string(),
        json!({ "x": 4, "y": -4, "days": "30", "pay_with": "pass" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid", "{}", r.body);
    assert_eq!(
        r.body["field_errors"]["days"],
        "You have no tile pass of 30 days left."
    );
    // An unknown payment.
    let r = action_keyed(
        &app,
        "rental.create",
        &ana,
        &Uuid::now_v7().to_string(),
        json!({ "x": 4, "y": -4, "days": "30", "pay_with": "gold" }),
    )
    .await;
    assert_eq!(r.body["status"], "invalid");
    assert_eq!(fake_wallet::current().balance(ana_id), 500);
    assert_eq!(available(&pool, ana_id, PassKind::Tile, 14).await, 1);

    // Paying with coins still works and leaves the passes alone.
    let r = action_keyed(
        &app,
        "rental.create",
        &ana,
        &Uuid::now_v7().to_string(),
        json!({ "x": 5, "y": -4, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
    assert_eq!(fake_wallet::current().balance(ana_id), 430);
    assert_eq!(available(&pool, ana_id, PassKind::Tile, 14).await, 1);
}

/// Someone with a tile pass who never had a tile gets the ordinary screen, and the server agrees with it.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_pass_holder_chooses_the_length_of_a_first_tile(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let mut c = config();
    c.pricing.first_tile_days = 30;
    let app = router(AppState::new(pool.clone(), c).unwrap()).unwrap();
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    grant_coins(&pool, ana_id, 500).await;
    let store = FakeStore::new(&pool, config());
    store.issue(ana_id, "tiles.tile_pass", 1, json!(14)).await;
    let s = screen(&app, "/rent/3/-4", &ana).await;
    assert_eq!(s["id"], "rent", "{s}");
    let r = action_keyed(
        &app,
        "rental.create",
        &ana,
        &Uuid::now_v7().to_string(),
        json!({ "x": 3, "y": -4, "days": "7" }),
    )
    .await;
    assert_eq!(r.body["status"], "ok", "{}", r.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_failed_purchase_uses_no_pass(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let bo = user(&pool, "Bo").await;
    let store = FakeStore::new(&pool, config());
    store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    store.issue(ana, "tiles.renewal_pass", 1, json!(60)).await;
    grant_coins(&pool, bo, 1_000).await;
    rentals::create(
        &pool,
        &config(),
        bo,
        rent_req(1, 1, 7, PayWith::Coins),
        "bo",
        now(),
    )
    .await
    .unwrap();
    // Taken tile: the pass stays.
    let err = rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(1, 1, 14, PayWith::Pass),
        "k",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, RentError::TileTaken { .. }), "{err:?}");
    assert_eq!(available(&pool, ana, PassKind::Tile, 14).await, 1);

    // A renewal beyond the paid-ahead cap: refused, the pass stays.
    let r = rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(2, 2, 14, PayWith::Pass),
        "k2",
        now(),
    )
    .await
    .unwrap();
    let err = rentals::renew_with(
        &pool,
        &config(),
        ana,
        RenewRequest {
            rental: r.rental.id,
            days: 60,
            pay_with: PayWith::Pass,
        },
        "k3",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, RentError::Rule(_)), "{err:?}");
    assert_eq!(available(&pool, ana, PassKind::Renewal, 60).await, 1);

    // A key that paid with a pass cannot be replayed as a coin payment, nor the other way round.
    grant_coins(&pool, ana, 1_000).await;
    let err = rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(2, 2, 7, PayWith::Coins),
        "k2",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, RentError::IdempotencyConflict), "{err:?}");
    rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(3, 3, 7, PayWith::Coins),
        "k4",
        now(),
    )
    .await
    .unwrap();
    store.issue(ana, "tiles.tile_pass", 1, json!(7)).await;
    let err = rentals::create(
        &pool,
        &config(),
        ana,
        rent_req(3, 3, 7, PayWith::Pass),
        "k4",
        now(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, RentError::IdempotencyConflict), "{err:?}");
    assert_eq!(available(&pool, ana, PassKind::Tile, 7).await, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_database_refuses_an_unpaid_rental_and_overused_passes(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    let (grant, _) = store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    let mut tx = pool.begin().await.unwrap();
    let rental = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO rentals (id, x, y, renter_id, period, blocking_period, price_paid)
         VALUES ($1, 0, 0, $2, tstzrange(now(), now() + interval '1 day'),
                 tstzrange(now(), now() + interval '2 days'), 0)",
        rental,
        ana
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // Deferred: refused at commit, since no tile pass paid for it.
    let err = tx.commit().await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION), "{err}");

    // A rental paid with a wallet hold must have cost coins.
    let err = sqlx::query!(
        "INSERT INTO rentals (id, x, y, renter_id, period, blocking_period, price_paid, hold_id)
         VALUES ($1, 0, 0, $2, tstzrange(now(), now() + interval '1 day'),
                 tstzrange(now(), now() + interval '2 days'), 0, $3)",
        Uuid::now_v7(),
        ana,
        Uuid::now_v7()
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION), "{err}");

    // Two uses of a one-pass lot: the second is refused.
    let mut tx = pool.begin().await.unwrap();
    let mut rentals_made = Vec::new();
    for x in [1, 2] {
        let id = Uuid::now_v7();
        sqlx::query!(
            "INSERT INTO rentals (id, x, y, renter_id, period, blocking_period, price_paid)
             VALUES ($1, $2, 0, $3, tstzrange(now(), now() + interval '1 day'),
                     tstzrange(now(), now() + interval '2 days'), 0)",
            id,
            x,
            ana
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        rentals_made.push(id);
    }
    let insert_use = |rental: Uuid, key: &'static str| {
        sqlx::query!(
            "INSERT INTO pass_uses (id, grant_id, user_id, kind, days, rental_id, idempotency_key)
             VALUES ($1, $2, $3, 'tile', 14, $4, $5)",
            Uuid::now_v7(),
            grant,
            ana,
            rental,
            key
        )
    };
    insert_use(rentals_made[0], "a")
        .execute(&mut *tx)
        .await
        .unwrap();
    let err = insert_use(rentals_made[1], "b")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION), "{err}");
    drop(tx);

    // A use must match its lot's kind and length (here: a renewal of a real coin rental).
    let mut tx = pool.begin().await.unwrap();
    let paid = rent_tile(&mut tx, ana, None, (5, 5), 7).await;
    tx.commit().await.unwrap();
    let err = sqlx::query!(
        "INSERT INTO pass_uses (id, grant_id, user_id, kind, days, rental_id, idempotency_key)
         VALUES ($1, $2, $3, 'renewal', 14, $4, 'c')",
        Uuid::now_v7(),
        grant,
        ana,
        paid
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        sqlstate(&err).as_deref(),
        Some(FOREIGN_KEY_VIOLATION),
        "{err}"
    );
    assert_eq!(
        err.as_database_error().and_then(|e| e.constraint()),
        Some("pass_uses_of_lot")
    );
}

// --- review fixes -------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_rejected_grant_stays_rejected_and_malformed_ones_are_recorded(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    sqlx::query!(
        "UPDATE members SET suspended_at = now() WHERE user_id = $1",
        ana
    )
    .execute(&pool)
    .await
    .unwrap();
    let grant = Uuid::now_v7();
    let issue = json!({
        "grant_id": grant, "order_id": Uuid::now_v7(), "user_id": ana,
        "grant_type": "tiles.tile_pass", "quantity": 1, "params": { "days": 14 },
    });
    let r = store.deliver("grant.issued", issue.clone()).await;
    assert_eq!(r.body["status"], "rejected");
    // Reactivated later: a redelivery of the same grant is still rejected, with the same reason.
    sqlx::query!(
        "UPDATE members SET suspended_at = NULL WHERE user_id = $1",
        ana
    )
    .execute(&pool)
    .await
    .unwrap();
    let again = store.deliver("grant.issued", issue).await;
    assert_eq!(again.body, r.body);
    assert_eq!(available(&pool, ana, PassKind::Tile, 14).await, 0);
    // The database refuses to apply it anyway.
    let err = sqlx::query!(
        "INSERT INTO pass_grants (grant_id, order_id, user_id, kind, days, quantity, message_id)
         VALUES ($1, $2, $3, 'tile', 14, 1, $4)",
        grant,
        Uuid::now_v7(),
        ana,
        Uuid::now_v7()
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        err.as_database_error().and_then(|e| e.constraint()),
        Some("pass_grant_applied_or_rejected")
    );

    // A malformed issue whose ids can be read is recorded: its revoke is not retried for ever.
    let bad = Uuid::now_v7();
    let r = store
        .deliver(
            "grant.issued",
            json!({ "grant_id": bad, "order_id": Uuid::now_v7(), "user_id": ana,
                    "grant_type": "tiles.tile_pass", "quantity": "lots" }),
        )
        .await;
    assert_eq!(r.body["status"], "rejected", "{}", r.body);
    let revoke = store.revoke(ana, bad, "tiles.tile_pass").await;
    assert_eq!(revoke.status, StatusCode::OK);
    assert_eq!(revoke.body["status"], "not_revocable");
    assert_eq!(revoke.body["used"], 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_retry_after_the_last_pass_replays_instead_of_no_pass_left(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let app = router(AppState::new(pool.clone(), config()).unwrap()).unwrap();
    let (email, ana) = sign_in(&app, "ana@example.com").await;
    let store = FakeStore::new(&pool, config());
    store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    let body = json!({ "x": 2, "y": 2, "days": "14", "pay_with": "pass" });
    let first = action_keyed(&app, "rental.create", &email, "once", body.clone()).await;
    assert_eq!(first.body["status"], "ok", "{}", first.body);
    assert_eq!(available(&pool, ana, PassKind::Tile, 14).await, 0);
    // The action layer's stored result aside, the rental itself replays (a new action key would
    // not): drop the stored result to reach it.
    sqlx::query("DELETE FROM action_idempotency")
        .execute(&pool)
        .await
        .unwrap();
    let again = action_keyed(&app, "rental.create", &email, "once", body).await;
    assert_eq!(again.body["status"], "ok", "{}", again.body);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_a_pass_rental_gives_the_pass_back_and_passes_belong_to_the_renter(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let bo = user(&pool, "Bo").await;
    let store = FakeStore::new(&pool, config());
    let (grant, _) = store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    let req = RentRequest {
        x: 1,
        y: 1,
        days: 14,
        listing: None,
        pay_with: PayWith::Pass,
    };
    let r = rentals::create(&pool, &config(), ana, req, "k", now())
        .await
        .unwrap();
    assert_eq!(available(&pool, ana, PassKind::Tile, 14).await, 0);
    sqlx::query!("DELETE FROM rentals WHERE id = $1", r.rental.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(available(&pool, ana, PassKind::Tile, 14).await, 1);

    // A rental of Bo's "paid" with Ana's pass is refused at commit.
    let mut tx = pool.begin().await.unwrap();
    let rental = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO rentals (id, x, y, renter_id, period, blocking_period, price_paid)
         VALUES ($1, 3, 3, $2, tstzrange(now(), now() + interval '1 day'),
                 tstzrange(now(), now() + interval '2 days'), 0)",
        rental,
        bo
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO pass_uses (id, grant_id, user_id, kind, days, rental_id, idempotency_key)
         VALUES ($1, $2, $3, 'tile', 14, $4, 'stolen')",
        Uuid::now_v7(),
        grant,
        ana,
        rental
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let err = tx.commit().await.unwrap_err();
    assert_eq!(
        err.as_database_error().and_then(|e| e.constraint()),
        Some("rentals_paid")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_pass_use_racing_a_revoke_of_the_oldest_lot_takes_the_next(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    fake_wallet::start_current(&pool).await;
    world(&pool).await;
    let ana = user(&pool, "Ana").await;
    let store = FakeStore::new(&pool, config());
    let (old, _) = store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    let (young, _) = store.issue(ana, "tiles.tile_pass", 1, json!(14)).await;
    // A revoke of the oldest lot holds its lock …
    let mut revoke = pool.begin().await.unwrap();
    sqlx::query!(
        "SELECT grant_id FROM pass_grants WHERE grant_id = $1 FOR UPDATE",
        old
    )
    .fetch_one(&mut *revoke)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE pass_grants SET revoked = quantity - used, revoked_at = now() WHERE grant_id = $1",
        old
    )
    .execute(&mut *revoke)
    .await
    .unwrap();
    // … while a rental with a pass waits for it.
    let (p, c) = (pool.clone(), config());
    let req = RentRequest {
        x: 1,
        y: 1,
        days: 14,
        listing: None,
        pay_with: PayWith::Pass,
    };
    let rent = tokio::spawn(async move { rentals::create(&p, &c, ana, req, "k", now()).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    revoke.commit().await.unwrap();
    let r = rent.await.unwrap().unwrap();
    let lot = sqlx::query_scalar!(
        "SELECT grant_id FROM pass_uses WHERE rental_id = $1",
        r.rental.id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(lot, young);
}
