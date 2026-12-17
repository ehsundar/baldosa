//! Phase 2 against a fake Stripe and a fake subscribed app (both axum on ephemeral ports, shared by the
//! tests of this file): Checkout Sessions, the webhook, the `payments` handler, the reconciler, refunds,
//! credit notes and coin reversals. One database per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Path,
    http::{HeaderMap, Request, StatusCode},
    routing::{get, post},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use store::{
    app::{AppState, router},
    config::{Config, ProviderKind, SubscriberConfig},
    jobs, migrate, seed, signing,
};
use tower::ServiceExt;
use uuid::Uuid;

const ADMIN: &str = "store.shop.*,store.wallet.*,store.admin.*";
const MEMBER: &str = "store.shop.checkout,store.shop.buy_with_coins,store.wallet.voucher.redeem";
const WEBHOOK_SECRET: &str = "whsec_test";

// --- Fakes ---------------------------------------------------------------------------------------------

/// A create form and its Idempotency-Key.
type Create = (Vec<(String, String)>, Option<String>);

/// What the fake Stripe saw and holds.
#[derive(Default)]
struct Fake {
    /// Checkout Session create forms by order id, with their Idempotency-Key.
    creates: HashMap<String, Create>,
    /// Sessions by id, as GET answers them (tests change `status` / `payment_status`).
    sessions: HashMap<String, Value>,
    expired: Vec<String>,
    /// `(payment_intent, amount, idempotency key)`.
    refunds: Vec<(String, i64, String)>,
}

fn fake() -> &'static Mutex<Fake> {
    static F: OnceLock<Mutex<Fake>> = OnceLock::new();
    F.get_or_init(Mutex::default)
}

fn parse_form(body: &[u8]) -> Vec<(String, String)> {
    let dec = |s: &str| {
        let s = s.replace('+', " ");
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' && i + 2 < b.len() {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    };
    String::from_utf8_lossy(body)
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (dec(k), dec(v))
        })
        .collect()
}

fn spawn(app: Router) -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            axum::serve(l, app).await.unwrap();
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

fn stripe_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        let app = Router::new()
            .route(
                "/v1/checkout/sessions",
                post(|headers: HeaderMap, body: Bytes| async move {
                    let form = parse_form(&body);
                    let get = |k: &str| form.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap();
                    let order = get("client_reference_id");
                    let id = format!("cs_test_{}", order.replace('-', ""));
                    let session = json!({
                        "id": id, "url": format!("https://checkout.stripe.test/{id}"),
                        "expires_at": get("expires_at").parse::<i64>().unwrap(),
                        "client_reference_id": order, "status": "open", "payment_status": "unpaid",
                        "currency": get("line_items[0][price_data][currency]"),
                        "amount_total": get("line_items[0][price_data][unit_amount]").parse::<i64>().unwrap(),
                        "payment_intent": format!("pi_{}", order.replace('-', "")),
                        "invoice": format!("in_{}", order.replace('-', "")),
                    });
                    let key = headers.get("idempotency-key").map(|v| v.to_str().unwrap().to_owned());
                    let mut f = fake().lock().unwrap();
                    f.creates.insert(order, (form, key));
                    f.sessions.insert(id, session.clone());
                    Json(session)
                }),
            )
            .route(
                "/v1/checkout/sessions/{id}",
                get(|Path(id): Path<String>| async move {
                    Json(fake().lock().unwrap().sessions.get(&id).cloned().unwrap_or(json!({})))
                }),
            )
            .route(
                "/v1/checkout/sessions/{id}/expire",
                post(|Path(id): Path<String>| async move {
                    let mut f = fake().lock().unwrap();
                    f.expired.push(id.clone());
                    if let Some(s) = f.sessions.get_mut(&id) {
                        s["status"] = json!("expired");
                    }
                    Json(json!({ "id": id, "status": "expired" }))
                }),
            )
            .route(
                "/v1/payment_intents/{id}",
                get(|Path(id): Path<String>| async move {
                    if unsettled().lock().unwrap().contains(&id) {
                        return Json(json!({ "id": id, "latest_charge": { "id": "ch_1", "balance_transaction": null } }));
                    }
                    Json(json!({ "id": id, "latest_charge": { "id": "ch_1",
                        "balance_transaction": { "amount": 1000, "fee": 59, "currency": "usd" } } }))
                }),
            )
            .route(
                "/v1/invoices/{id}",
                get(|Path(id): Path<String>| async move {
                    Json(json!({ "id": id, "hosted_invoice_url": format!("https://invoice.stripe.test/{id}") }))
                }),
            )
            .route(
                "/v1/refunds",
                get(|axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| async move {
                    let pi = q.get("payment_intent").cloned().unwrap_or_default();
                    let f = fake().lock().unwrap();
                    let data: Vec<Value> = f
                        .refunds
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.0 == pi)
                        .map(|(i, r)| json!({ "id": format!("re_{}", i + 1), "amount": r.1, "status": "succeeded" }))
                        .collect();
                    Json(json!({ "data": data, "has_more": false }))
                })
                .post(|headers: HeaderMap, body: Bytes| async move {
                    let form = parse_form(&body);
                    let get = |k: &str| form.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap();
                    let key = headers.get("idempotency-key").map(|v| v.to_str().unwrap().to_owned()).unwrap();
                    let mut f = fake().lock().unwrap();
                    f.refunds.push((get("payment_intent"), get("amount").parse().unwrap(), key));
                    Json(json!({ "id": format!("re_{}", f.refunds.len()), "status": "succeeded" }))
                }),
            );
        spawn(app)
    })
}

/// Grants the fake app treats normally even when their quantity says otherwise.
fn allowed() -> &'static Mutex<std::collections::HashSet<String>> {
    static A: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    A.get_or_init(Mutex::default)
}

/// PaymentIntents whose balance transaction the fake Stripe does not have yet.
fn unsettled() -> &'static Mutex<std::collections::HashSet<String>> {
    static U: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    U.get_or_init(Mutex::default)
}

/// The fake app: declares `demo.badge`, applies everything, revokes 1–2 badges and refuses to take back
/// one of 3 or more (`not_revocable`, `used: 1`).
fn app_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        let app = Router::new()
            .route(
                "/internal/store/grant-types",
                get(|| async {
                    Json(json!([{ "type": "demo.badge", "name": "Badge", "revocable": true,
                                  "params_schema": { "type": "object" } }]))
                }),
            )
            .route(
                "/internal/store/grants/describe",
                post(|Json(b): Json<Value>| async move {
                    let out: Vec<Value> = b["grants"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|g| json!({ "title": format!("{} badges", g["quantity"]), "lines": [] }))
                        .collect();
                    Json(Value::Array(out))
                }),
            )
            .route(
                "/internal/store/events",
                post(|Json(e): Json<Value>| async move {
                    let q = e["payload"]["quantity"].as_i64().unwrap();
                    let grant = e["payload"]["grant_id"].as_str().unwrap().to_owned();
                    let allowed = allowed().lock().unwrap().contains(&grant);
                    if e["topic"] == "grant.issued" && !allowed {
                        // 7: not ready yet (409, retried); 9: broken (500); 5: answers the wrong thing.
                        match q {
                            7 => return (StatusCode::CONFLICT, Json(json!({}))),
                            9 => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({}))),
                            5 => return (StatusCode::OK, Json(json!({ "status": "revoked" }))),
                            _ => {}
                        }
                    }
                    let answer = if e["topic"] == "grant.revoke_requested" {
                        if e["payload"]["quantity"].as_i64().unwrap() >= 3 {
                            Json(json!({ "status": "not_revocable", "used": 1, "summary": "one badge was used" }))
                        } else {
                            Json(json!({ "status": "revoked", "summary": "badges taken back" }))
                        }
                    } else {
                        Json(json!({ "status": "applied", "summary": "badges added" }))
                    };
                    (StatusCode::OK, answer)
                }),
            );
        format!("{}/internal/store", spawn(app))
    })
}

// --- Harness -------------------------------------------------------------------------------------------

fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    // Never the real messaging: receipts are asked for, and their posting retries later.
    c.messaging.internal_url = "http://127.0.0.1:9".into();
    // Tests make their own products through the admin editor.
    c.catalogue.from_repo = false;
    c.payments.provider = ProviderKind::Stripe;
    c.stripe.secret_key = "sk_test_fake".into();
    c.stripe.webhook_secret = WEBHOOK_SECRET.into();
    c.stripe.api_base = stripe_url().to_owned();
    c.limits.stripe.reconcile_after_secs = 0;
    // Deliveries to the fake app retry fast and die after two attempts.
    c.limits.events.retry_base_ms = 10;
    c.limits.events.retry_max_ms = 20;
    c.limits.events.max_attempts = 2;
    c.subscribers.clear();
    c.subscribers.insert(
        "demo".into(),
        SubscriberConfig {
            internal_url: app_url().to_owned(),
            secret: "demo-secret".into(),
        },
    );
    c
}

#[derive(Clone)]
struct Who {
    id: Uuid,
    permissions: &'static str,
}

fn member() -> Who {
    Who {
        id: Uuid::now_v7(),
        permissions: MEMBER,
    }
}

fn admin() -> Who {
    Who {
        id: Uuid::now_v7(),
        permissions: ADMIN,
    }
}

async fn send(pool: &PgPool, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let resp = router(AppState::new(config(), pool.clone()))
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, body)
}

fn as_who(b: axum::http::request::Builder, who: &Who) -> axum::http::request::Builder {
    b.header("x-auth-user-id", who.id.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-name", "Ana")
        .header("x-auth-permissions", who.permissions)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", "web/0.1.0")
}

async fn screen(pool: &PgPool, who: &Who, route: &str) -> Value {
    let req = as_who(Request::get(format!("/v1/ui/screens{route}")), who)
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = send(pool, req).await;
    assert_eq!(status, StatusCode::OK, "{route}: {body}");
    body
}

async fn act_raw(pool: &PgPool, who: &Who, action: &str, body: Value) -> Value {
    let req = as_who(Request::post(format!("/v1/ui/actions/{action}")), who)
        .header("x-baldosa-client", "web")
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, result) = send(pool, req).await;
    assert_eq!(status, StatusCode::OK, "{action}: {result}");
    result
}

async fn act(pool: &PgPool, who: &Who, action: &str, body: Value) -> Value {
    let r = act_raw(pool, who, action, body).await;
    assert_eq!(r["status"], "ok", "{action}: {r}");
    r
}

async fn setup(pool: &PgPool) {
    migrate(pool).await.unwrap();
    seed::run(&AppState::new(config(), pool.clone()))
        .await
        .unwrap();
    jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
    let a = admin();
    for (sku, prices, grants) in [
        (
            "pack",
            json!({ "usd": 1000 }),
            json!([{ "type": "demo.badge", "quantity": 3 }, { "type": "demo.badge", "quantity": 1 }]),
        ),
        (
            "badge",
            json!({ "usd": 200, "coin": "auto:usd" }),
            json!([{ "type": "demo.badge", "quantity": 1 }]),
        ),
        (
            "slow",
            json!({ "usd": 100 }),
            json!([{ "type": "demo.badge", "quantity": 7 }]),
        ),
        (
            "stuck",
            json!({ "usd": 100 }),
            json!([{ "type": "demo.badge", "quantity": 9 }]),
        ),
        (
            "odd",
            json!({ "usd": 100 }),
            json!([{ "type": "demo.badge", "quantity": 5 }]),
        ),
    ] {
        act(
            pool,
            &a,
            "admin.product.save",
            json!({ "json": json!({
            "sku": sku, "plan": "coins", "name": sku, "prices": prices, "grants": grants
        }).to_string() }),
        )
        .await;
    }
}

async fn drain(pool: &PgPool) {
    let bus = jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
    for _ in 0..12 {
        if bus.drain().await.unwrap() == 0 {
            return;
        }
    }
    panic!("the bus did not settle");
}

/// Posts a webhook signed at `t` with `secret`.
async fn webhook_at(pool: &PgPool, event: &Value, secret: &str, t: i64) -> (StatusCode, Value) {
    let body = event.to_string();
    let req = Request::post("/webhooks/stripe")
        .header(
            "stripe-signature",
            signing::sign(secret, t, body.as_bytes()),
        )
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let (s, _, b) = send(pool, req).await;
    (s, b)
}

async fn webhook(pool: &PgPool, event: &Value) -> Value {
    let (s, b) = webhook_at(
        pool,
        event,
        WEBHOOK_SECRET,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    b
}

fn event(kind: &str, object: Value) -> Value {
    json!({ "id": format!("evt_{}", Uuid::now_v7().simple()), "type": kind, "data": { "object": object } })
}

/// Starts a Stripe checkout of `sku` in `currency`; returns the order id.
async fn checkout(pool: &PgPool, who: &Who, sku: &str, currency: &str) -> Uuid {
    let r = act(
        pool,
        who,
        "shop.checkout",
        json!({ "sku": sku, "currency": currency, "consent": true }),
    )
    .await;
    let url = r["then"]["url"].as_str().unwrap();
    assert!(
        r["then"]["type"] == "open_url" && url.ends_with("/go"),
        "{r}"
    );
    url.trim_end_matches("/go")
        .rsplit('/')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// The fake's session for `order`, with `changes` merged in.
fn session(order: Uuid, changes: Value) -> Value {
    let mut f = fake().lock().unwrap();
    let s = f
        .sessions
        .values_mut()
        .find(|s| s["client_reference_id"] == order.to_string())
        .unwrap();
    for (k, v) in changes.as_object().unwrap() {
        s[k] = v.clone();
    }
    s.clone()
}

async fn pay(pool: &PgPool, order: Uuid) {
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    webhook(pool, &event("checkout.session.completed", s)).await;
    drain(pool).await;
}

async fn status(pool: &PgPool, order: Uuid) -> String {
    sqlx::query_scalar!("SELECT status FROM orders WHERE id = $1", order)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn line_states(pool: &PgPool, order: Uuid) -> Vec<(String, Option<i64>)> {
    sqlx::query!(
        "SELECT status, used FROM order_lines WHERE order_id = $1 ORDER BY n",
        order
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.status, r.used))
    .collect()
}

// --- Tests ---------------------------------------------------------------------------------------------

#[sqlx::test(migrations = false)]
async fn checkout_creates_a_session_and_go_redirects_to_it(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let order = checkout(&pool, &m, "coins-100", "eur").await;
    let (form, key) = fake()
        .lock()
        .unwrap()
        .creates
        .get(&order.to_string())
        .cloned()
        .unwrap();
    let get = |k: &str| {
        form.iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
            .to_owned()
    };
    assert_eq!(get("mode"), "payment");
    assert_eq!(get("line_items[0][price_data][currency]"), "eur");
    assert_eq!(get("line_items[0][price_data][unit_amount]"), "1900");
    assert_eq!(
        get("line_items[0][price_data][product_data][name]"),
        "100 coins"
    );
    assert_eq!(get("invoice_creation[enabled]"), "true");
    assert_eq!(get("customer_email"), "ana@example.com");
    assert_eq!(
        get("success_url"),
        format!("https://ehsandar.dev/store/orders/{order}")
    );
    assert!(
        get("expires_at").parse::<i64>().unwrap()
            > time::OffsetDateTime::now_utc().unix_timestamp() + 3_000
    );
    assert_eq!(key.as_deref(), Some(format!("checkout:{order}").as_str()));

    let req = as_who(Request::get(format!("/checkout/{order}/go")), &m)
        .body(Body::empty())
        .unwrap();
    let (s, headers, _) = send(&pool, req).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        headers["location"]
            .to_str()
            .unwrap()
            .starts_with("https://checkout.stripe.test/cs_test_")
    );
    // Not the buyer's: 404.
    let req = as_who(Request::get(format!("/checkout/{order}/go")), &member())
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&pool, req).await.0, StatusCode::NOT_FOUND);
    let page = screen(&pool, &m, &format!("/orders/{order}")).await;
    assert!(page.to_string().contains("/api/checkout/"), "{page}");
}

#[sqlx::test(migrations = false)]
async fn webhooks_are_verified_and_deduplicated_and_paid_orders_settle(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let order = checkout(&pool, &m, "coins-100", "usd").await;
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    let e = event("checkout.session.completed", s);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    assert_eq!(
        webhook_at(&pool, &e, "whsec_other", now).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        webhook_at(&pool, &e, WEBHOOK_SECRET, now - 1_000).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(webhook(&pool, &e).await["duplicate"], false);
    assert_eq!(webhook(&pool, &e).await["duplicate"], true);
    // Events the store does not handle are acknowledged.
    assert_eq!(
        webhook(&pool, &event("customer.created", json!({}))).await["handled"],
        false
    );
    drain(&pool).await;

    assert_eq!(status(&pool, order).await, "fulfilled");
    let p = sqlx::query!(
        "SELECT provider_ref, charged_currency, charged_amount, settled_currency, settled_amount, settled_fee
           FROM payments WHERE order_id = $1",
        order
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(p.provider_ref.unwrap().starts_with("pi_"));
    assert_eq!(
        (p.charged_currency.as_str(), p.charged_amount),
        ("usd", 2000)
    );
    assert_eq!(
        (
            p.settled_currency.as_deref(),
            p.settled_amount,
            p.settled_fee
        ),
        (Some("usd"), Some(1000), Some(59))
    );
    // Filled in by the settle step on the charge, shown on the invoice.
    let hosted: Option<String> = sqlx::query_scalar!(
        "SELECT hosted_invoice_url FROM payments WHERE order_id = $1",
        order
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        hosted
            .unwrap()
            .starts_with("https://invoice.stripe.test/in_")
    );
    assert_eq!(bus_messages(&pool, "stripe.event").await, 1);
}

#[sqlx::test(migrations = false)]
async fn async_payments_failures_mismatches_and_expiry(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    // Completed but not paid yet, then the async payment succeeds.
    let a = checkout(&pool, &m, "coins-100", "usd").await;
    let s = session(
        a,
        json!({ "status": "complete", "payment_status": "unpaid" }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, a).await, "pending");
    let s = session(a, json!({ "payment_status": "paid" }));
    webhook(&pool, &event("checkout.session.async_payment_succeeded", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, a).await, "fulfilled");

    let b = checkout(&pool, &m, "coins-100", "usd").await;
    let s = session(
        b,
        json!({ "status": "complete", "payment_status": "unpaid" }),
    );
    webhook(&pool, &event("checkout.session.async_payment_failed", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, b).await, "failed");

    // Charged a different amount: not payment for the order.
    let c = checkout(&pool, &m, "coins-100", "usd").await;
    let s = session(
        c,
        json!({ "status": "complete", "payment_status": "paid", "amount_total": 1500 }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, c).await, "attention");
    let lines = line_states(&pool, c).await;
    assert!(lines.iter().all(|(s, _)| s == "pending"), "{lines:?}");

    let d = checkout(&pool, &m, "coins-100", "usd").await;
    let s = session(d, json!({ "status": "expired" }));
    webhook(&pool, &event("checkout.session.expired", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, d).await, "expired");

    // A dispute puts a paid order in attention.
    webhook(
        &pool,
        &event(
            "charge.dispute.created",
            json!({ "payment_intent": format!("pi_{}", a.simple()), "reason": "fraudulent" }),
        ),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, a).await, "attention");
}

#[sqlx::test(migrations = false)]
async fn the_reconciler_settles_missed_webhooks_and_expires_abandoned_orders(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let paid = checkout(&pool, &m, "coins-100", "usd").await;
    session(
        paid,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    let abandoned = checkout(&pool, &m, "coins-100", "usd").await;
    sqlx::query!(
        "UPDATE orders SET checkout_expires_at = now() - interval '1 hour' WHERE id = $1",
        abandoned
    )
    .execute(&pool)
    .await
    .unwrap();
    let open = checkout(&pool, &m, "coins-100", "usd").await;

    let mut tx = pool.begin().await.unwrap();
    bus::Publisher::new(config().limits.bus.clone())
        .publish(
            &mut tx,
            bus::Message::new(jobs::STRIPE_RECONCILE, json!({})),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    drain(&pool).await;

    assert_eq!(status(&pool, paid).await, "fulfilled");
    assert_eq!(status(&pool, abandoned).await, "expired");
    assert_eq!(status(&pool, open).await, "pending");
    let sid = format!("cs_test_{}", abandoned.simple());
    assert!(fake().lock().unwrap().expired.contains(&sid));
    // A late webhook for the reconciled order changes nothing (same dedup key).
    let s = session(paid, json!({}));
    webhook(&pool, &event("checkout.session.completed", s)).await;
    drain(&pool).await;
    let n: i64 = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM payments WHERE order_id = $1"#,
        paid
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 1);
}

#[sqlx::test(migrations = false)]
async fn partial_and_full_refunds_issue_credit_notes_and_revoke(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let a = admin();
    let order = checkout(&pool, &m, "pack", "usd").await;
    pay(&pool, order).await;
    assert_eq!(status(&pool, order).await, "fulfilled");

    let too_much = act_raw(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": order.to_string(), "amount": "10.01" }),
    )
    .await;
    assert_eq!(too_much["status"], "invalid", "{too_much}");
    act(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": order.to_string(), "amount": "4.00", "reason": "late" }),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, order).await, "partly_refunded");
    assert_eq!(
        line_states(&pool, order).await,
        vec![("applied".into(), None), ("applied".into(), None)]
    );

    act(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": order.to_string(), "amount": "" }),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, order).await, "refunded");
    assert_eq!(
        line_states(&pool, order).await,
        vec![("not_revocable".into(), Some(1)), ("revoked".into(), None)]
    );
    let year = time::OffsetDateTime::now_utc().year();
    let notes = sqlx::query!(
        r#"SELECT c.number, c.total, i.number AS "refers!" FROM invoices c JOIN invoices i ON i.id = c.invoice_id
            WHERE c.order_id = $1 ORDER BY c.seq"#,
        order
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let got: Vec<(String, i64)> = notes.iter().map(|n| (n.number.clone(), n.total)).collect();
    assert_eq!(
        got,
        vec![
            (format!("EHS-CN-{year}-000001"), 400),
            (format!("EHS-CN-{year}-000002"), 600)
        ]
    );
    assert!(
        notes
            .iter()
            .all(|n| n.refers == format!("EHS-{year}-000001"))
    );
    let pi = format!("pi_{}", order.simple());
    let refunds: Vec<i64> = fake()
        .lock()
        .unwrap()
        .refunds
        .iter()
        .filter(|r| r.0 == pi)
        .map(|r| r.1)
        .collect();
    assert_eq!(refunds, vec![400, 600]);

    // Stripe's own report of the same refunds is a no-op; nothing is left to refund.
    webhook(
        &pool,
        &event(
            "charge.refunded",
            json!({ "id": "ch_1", "payment_intent": pi, "amount_refunded": 1000 }),
        ),
    )
    .await;
    drain(&pool).await;
    let n: i64 = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM payments WHERE order_id = $1 AND kind = 'refund'"#,
        order
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n, 2);
    let again = act_raw(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    assert_eq!(again["code"], "not_refundable", "{again}");
    let refused = act_raw(
        &pool,
        &m,
        "admin.order.refund",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    assert_eq!(refused["code"], "forbidden");
    let o = screen(&pool, &m, &format!("/orders/{order}")).await;
    assert!(o.to_string().contains("EHS-CN-"), "{o}");
}

#[sqlx::test(migrations = false)]
async fn a_refund_made_in_stripe_is_recorded(pool: PgPool) {
    setup(&pool).await;
    let order = checkout(&pool, &member(), "pack", "usd").await;
    pay(&pool, order).await;
    let pi = format!("pi_{}", order.simple());
    webhook(
        &pool,
        &event(
            "charge.refunded",
            json!({ "id": "ch_9", "payment_intent": pi, "amount_refunded": 250,
                    "refunds": { "has_more": false, "data": [
                        { "id": "re_dash_1", "amount": 250, "status": "succeeded" } ] } }),
        ),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, order).await, "partly_refunded");
    webhook(
        &pool,
        &event(
            "charge.refunded",
            json!({ "id": "ch_9", "payment_intent": pi, "amount_refunded": 1000,
                    "refunds": { "has_more": false, "data": [
                        { "id": "re_dash_2", "amount": 750, "status": "succeeded" },
                        { "id": "re_dash_1", "amount": 250, "status": "succeeded" } ] } }),
        ),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, order).await, "refunded");
    let lines = line_states(&pool, order).await;
    assert!(
        lines
            .iter()
            .all(|(s, _)| s == "not_revocable" || s == "revoked"),
        "{lines:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn coin_reversal_and_coins_taken_back_with_a_shortfall(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let a = admin();
    let coins = checkout(&pool, &m, "coins-100", "usd").await;
    pay(&pool, coins).await;
    // 10 coins (2.00 USD × 5) on a badge.
    let bought = act(&pool, &m, "shop.buy_with_coins", json!({ "sku": "badge" })).await;
    let badge: Uuid = bought["then"]["route"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    drain(&pool).await;
    let balance = |pool: PgPool, user: Uuid| async move {
        sqlx::query_scalar!(
            "SELECT balance FROM wallet_accounts WHERE user_id = $1",
            user
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(balance(pool.clone(), m.id).await, 90);

    // Refunding the coin pack takes back the 90 left; 10 were spent.
    act(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": coins.to_string() }),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, coins).await, "refunded");
    assert_eq!(
        line_states(&pool, coins).await,
        vec![("not_revocable".into(), Some(10))]
    );
    assert_eq!(balance(pool.clone(), m.id).await, 0);

    // Reversing the coin order gives the 10 coins back and revokes the badge; no credit note.
    act(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": badge.to_string(), "reason": "goodwill" }),
    )
    .await;
    drain(&pool).await;
    assert_eq!(status(&pool, badge).await, "refunded");
    assert_eq!(
        line_states(&pool, badge).await,
        vec![("revoked".into(), None)]
    );
    assert_eq!(balance(pool.clone(), m.id).await, 10);
    let notes: i64 = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM invoices WHERE order_id = $1"#,
        badge
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(notes, 0);
    let again = act_raw(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": badge.to_string() }),
    )
    .await;
    assert_eq!(again["code"], "not_refundable", "{again}");
    let check = store::wallet::check::run(&pool).await.unwrap();
    assert!(check.ok(), "{check}");
    assert_eq!(bus_messages(&pool, "order.refunded").await, 2);
}

// --- Review fixes --------------------------------------------------------------------------------------

/// Drains until nothing is due for a while (deliveries to the fake app retry within milliseconds).
async fn settle(pool: &PgPool) {
    for _ in 0..25 {
        drain(pool).await;
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
}

async fn line_ids(pool: &PgPool, order: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar!(
        "SELECT id FROM order_lines WHERE order_id = $1 ORDER BY n",
        order
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn paid_order(pool: &PgPool, who: &Who, sku: &str) -> Uuid {
    let order = checkout(pool, who, sku, "usd").await;
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    webhook(pool, &event("checkout.session.completed", s)).await;
    settle(pool).await;
    order
}

async fn recompute(pool: &PgPool, order: Uuid) -> String {
    let mut tx = pool.begin().await.unwrap();
    let s = store::shop::recompute(&mut tx, order).await.unwrap();
    tx.commit().await.unwrap();
    s
}

#[sqlx::test(migrations = false)]
async fn a_refund_revokes_lines_still_pending(pool: PgPool) {
    setup(&pool).await;
    // The app answers 409 to the issue once: the line is pending, the issue waiting for its retry.
    let order = checkout(&pool, &member(), "slow", "usd").await;
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    drain(&pool).await;
    assert_eq!(
        line_states(&pool, order).await,
        vec![("pending".into(), None)]
    );
    act(
        &pool,
        &admin(),
        "admin.order.refund",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    assert_eq!(
        line_states(&pool, order).await,
        vec![("revoking".into(), None)]
    );
    // The app becomes ready: the issue is applied first (per-user order), then revoked; the fake keeps
    // one of 7 badges (`not_revocable`, used 1).
    let grant = line_ids(&pool, order).await[0].to_string();
    allowed().lock().unwrap().insert(grant);
    settle(&pool).await;
    assert_eq!(status(&pool, order).await, "refunded");
    assert_eq!(
        line_states(&pool, order).await,
        vec![("not_revocable".into(), Some(1))]
    );
}

#[sqlx::test(migrations = false)]
async fn a_refund_unblocks_revokes_behind_a_dead_issue(pool: PgPool) {
    setup(&pool).await;
    let order = paid_order(&pool, &member(), "stuck").await;
    store::shop::flow::mark_dead_lines(&pool, 100)
        .await
        .unwrap();
    assert_eq!(line_states(&pool, order).await[0].0, "dead");
    act(
        &pool,
        &admin(),
        "admin.order.refund",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    settle(&pool).await;
    // The dead issue was skipped, so the revoke reached the app.
    assert_eq!(
        line_states(&pool, order).await,
        vec![("not_revocable".into(), Some(1))]
    );
}

#[sqlx::test(migrations = false)]
async fn dead_lines_are_marked_replayed_and_never_replayed_after_a_refund(pool: PgPool) {
    setup(&pool).await;
    let a = admin();
    // Two buyers: a dead delivery blocks later events of the same buyer for the same app.
    let stuck = paid_order(&pool, &member(), "stuck").await;
    let odd = paid_order(&pool, &member(), "odd").await;
    // Two attempts each: a 500, and an answer that does not fit `grant.issued`.
    assert!(
        store::shop::flow::mark_dead_lines(&pool, 100)
            .await
            .unwrap()
            >= 2
    );
    for o in [stuck, odd] {
        assert_eq!(line_states(&pool, o).await[0].0, "dead");
        assert_eq!(status(&pool, o).await, "attention");
    }
    let grant = line_ids(&pool, stuck).await[0];
    allowed().lock().unwrap().insert(grant.to_string());
    act(
        &pool,
        &a,
        "admin.order.replay",
        json!({ "grant_id": grant.to_string() }),
    )
    .await;
    settle(&pool).await;
    assert_eq!(
        line_states(&pool, stuck).await,
        vec![("applied".into(), None)]
    );
    assert_eq!(status(&pool, stuck).await, "fulfilled");

    // A refund revokes the dead line too; its issue is never delivered again.
    act(
        &pool,
        &a,
        "admin.order.refund",
        json!({ "order_id": odd.to_string() }),
    )
    .await;
    settle(&pool).await;
    assert_eq!(
        line_states(&pool, odd).await,
        vec![("not_revocable".into(), Some(1))]
    );
    let grant = line_ids(&pool, odd).await[0];
    let r = act_raw(
        &pool,
        &a,
        "admin.order.replay",
        json!({ "grant_id": grant.to_string() }),
    )
    .await;
    assert_eq!(r["code"], "order_refunded", "{r}");
}

#[sqlx::test(migrations = false)]
async fn payment_attention_survives_line_results(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let order = paid_order(&pool, &m, "pack").await;
    webhook(
        &pool,
        &event(
            "charge.dispute.created",
            json!({ "payment_intent": format!("pi_{}", order.simple()), "reason": "fraudulent" }),
        ),
    )
    .await;
    settle(&pool).await;
    assert_eq!(recompute(&pool, order).await, "attention");
    let mismatch = checkout(&pool, &m, "pack", "usd").await;
    let s = session(
        mismatch,
        json!({ "status": "complete", "payment_status": "paid", "currency": "eur" }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    settle(&pool).await;
    assert_eq!(recompute(&pool, mismatch).await, "attention");

    // The mismatched charge is refunded in its own currency, without a credit note (never invoiced).
    act(
        &pool,
        &admin(),
        "admin.order.refund",
        json!({ "order_id": mismatch.to_string() }),
    )
    .await;
    let r = sqlx::query!(
        "SELECT charged_currency, charged_amount FROM payments WHERE order_id = $1 AND kind = 'refund'",
        mismatch
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (r.charged_currency.as_str(), r.charged_amount),
        ("eur", 1000)
    );
    let notes: i64 = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM invoices WHERE order_id = $1"#,
        mismatch
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(notes, 0);
    assert_eq!(status(&pool, mismatch).await, "refunded");
}

#[sqlx::test(migrations = false)]
async fn a_payment_after_expiry_is_recorded_for_a_person(pool: PgPool) {
    setup(&pool).await;
    let order = checkout(&pool, &member(), "pack", "usd").await;
    let s = session(order, json!({ "status": "expired" }));
    webhook(&pool, &event("checkout.session.expired", s)).await;
    settle(&pool).await;
    assert_eq!(status(&pool, order).await, "expired");
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    settle(&pool).await;
    assert_eq!(status(&pool, order).await, "attention");
    let why: Option<String> =
        sqlx::query_scalar!("SELECT payment_attention FROM orders WHERE id = $1", order)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(why.unwrap().contains("after the order was expired"));
    let lines = line_states(&pool, order).await;
    assert!(
        lines.iter().all(|(s, _)| s == "pending"),
        "nothing granted: {lines:?}"
    );
    act(
        &pool,
        &admin(),
        "admin.order.refund",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    assert_eq!(status(&pool, order).await, "refunded");
}

#[sqlx::test(migrations = false)]
async fn fulfilment_does_not_wait_for_settlement_data(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let order = checkout(&pool, &m, "coins-100", "usd").await;
    unsettled()
        .lock()
        .unwrap()
        .insert(format!("pi_{}", order.simple()));
    let s = session(
        order,
        json!({ "status": "complete", "payment_status": "paid" }),
    );
    webhook(&pool, &event("checkout.session.completed", s)).await;
    drain(&pool).await;
    assert_eq!(status(&pool, order).await, "fulfilled");
    let settled: Option<i64> = sqlx::query_scalar!(
        "SELECT settled_amount FROM payments WHERE order_id = $1",
        order
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(settled, None);
}

#[sqlx::test(migrations = false)]
async fn refunds_need_an_idempotency_key_and_concurrent_credit_notes_get_distinct_numbers(
    pool: PgPool,
) {
    setup(&pool).await;
    let m = member();
    let a = admin();
    let one = paid_order(&pool, &m, "pack").await;
    let two = paid_order(&pool, &m, "pack").await;
    let req = as_who(Request::post("/v1/ui/actions/admin.order.refund"), &a)
        .header("x-baldosa-client", "web")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "order_id": one.to_string() }).to_string(),
        ))
        .unwrap();
    assert_eq!(send(&pool, req).await.0, StatusCode::BAD_REQUEST);
    let (r1, r2) = tokio::join!(
        act_raw(
            &pool,
            &a,
            "admin.order.refund",
            json!({ "order_id": one.to_string() })
        ),
        act_raw(
            &pool,
            &a,
            "admin.order.refund",
            json!({ "order_id": two.to_string() })
        ),
    );
    assert_eq!(
        (r1["status"].clone(), r2["status"].clone()),
        (json!("ok"), json!("ok"))
    );
    let mut numbers: Vec<String> = sqlx::query_scalar!(
        "SELECT number FROM invoices WHERE series = 'credit_note' ORDER BY number"
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    numbers.dedup();
    let year = time::OffsetDateTime::now_utc().year();
    assert_eq!(
        numbers,
        vec![
            format!("EHS-CN-{year}-000001"),
            format!("EHS-CN-{year}-000002")
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn max_per_user_holds_under_concurrency(pool: PgPool) {
    setup(&pool).await;
    let a = admin();
    act(
        &pool,
        &a,
        "admin.product.save",
        json!({ "json": json!({
        "sku": "once", "plan": "coins", "name": "Once", "prices": { "coin": 5 }, "max_per_user": 1,
        "grants": [ { "type": "demo.badge", "quantity": 1 } ]
    }).to_string() }),
    )
    .await;
    let m = member();
    screen(&pool, &m, "/wallet").await;
    act(
        &pool,
        &a,
        "admin.wallet.grant",
        json!({ "user_id": m.id.to_string(), "amount": 50, "memo": "t" }),
    )
    .await;
    let results = futures_join(&pool, &m).await;
    let ok = results.iter().filter(|r| r["status"] == "ok").count();
    assert_eq!(ok, 1, "{results:?}");
    assert!(
        results.iter().any(|r| r["code"] == "limit_reached"),
        "{results:?}"
    );
}

async fn futures_join(pool: &PgPool, m: &Who) -> Vec<Value> {
    let (a, b, c) = tokio::join!(
        act_raw(pool, m, "shop.buy_with_coins", json!({ "sku": "once" })),
        act_raw(pool, m, "shop.buy_with_coins", json!({ "sku": "once" })),
        act_raw(pool, m, "shop.buy_with_coins", json!({ "sku": "once" })),
    );
    vec![a, b, c]
}

#[sqlx::test(migrations = false)]
async fn checkout_parameters_are_stable_and_stale_checkouts_refused(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let order = checkout(&pool, &m, "coins-100", "usd").await;
    let first = fake()
        .lock()
        .unwrap()
        .creates
        .get(&order.to_string())
        .cloned()
        .unwrap();
    // The session is gone (say, never stored): the next attempt sends the same parameters.
    sqlx::query!(
        "UPDATE orders SET checkout_url = NULL, checkout_expires_at = NULL WHERE id = $1",
        order
    )
    .execute(&pool)
    .await
    .unwrap();
    let state = AppState::new(config(), pool.clone());
    let c = store::shop::provider::Checkout {
        order_id: order,
        currency: "usd".into(),
        amount: 2000,
        title: "100 coins".into(),
        email: Some("ana@example.com".into()),
    };
    state.provider.start(&pool, &c).await.unwrap();
    let second = fake()
        .lock()
        .unwrap()
        .creates
        .get(&order.to_string())
        .cloned()
        .unwrap();
    assert_eq!(first, second);
    sqlx::query!(
        "UPDATE orders SET checkout_url = NULL, created_at = now() - interval '50 minutes' WHERE id = $1",
        order
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(state.provider.start(&pool, &c).await.is_err());
}

#[sqlx::test(migrations = false)]
async fn webhooks_without_a_secret_and_special_currency_amounts(pool: PgPool) {
    setup(&pool).await;
    let mut c = config();
    c.stripe.webhook_secret = String::new();
    let body = event("checkout.session.completed", json!({})).to_string();
    let req = Request::post("/webhooks/stripe")
        .header("stripe-signature", signing::sign("", 0, body.as_bytes()))
        .body(Body::from(body))
        .unwrap();
    let resp = router(AppState::new(c, pool.clone()))
        .oneshot(req)
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let a = admin();
    for (prices, ok) in [
        (json!({ "huf": 1050 }), false),
        (json!({ "huf": 1000 }), true),
        (json!({ "kwd": 1005 }), false),
        (json!({ "ugx": 150_000 }), true),
        (json!({ "ugx": 150_001 }), false),
    ] {
        let r = act_raw(
            &pool,
            &a,
            "admin.product.save",
            json!({ "json": json!({
            "sku": format!("cur-{}", Uuid::now_v7().simple()), "plan": "coins", "name": "Currency",
            "prices": prices, "grants": [ { "type": "demo.badge", "quantity": 1 } ]
        }).to_string() }),
        )
        .await;
        assert_eq!(r["status"] == "ok", ok, "{prices}: {r}");
    }
}

#[sqlx::test(migrations = false)]
async fn concurrent_invoices_get_distinct_gapless_numbers(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let a = checkout(&pool, &m, "pack", "usd").await;
    let b = checkout(&pool, &m, "pack", "usd").await;
    let issue = |order: Uuid| {
        let pool = pool.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            store::shop::invoices::issue(&mut tx, &config(), order, None)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
    };
    tokio::join!(issue(a), issue(b));
    let numbers: Vec<String> =
        sqlx::query_scalar!("SELECT number FROM invoices WHERE series = 'invoice' ORDER BY number")
            .fetch_all(&pool)
            .await
            .unwrap();
    let year = time::OffsetDateTime::now_utc().year();
    assert_eq!(
        numbers,
        vec![format!("EHS-{year}-000001"), format!("EHS-{year}-000002")]
    );
}

/// How many bus messages have `topic`. Through the bus's own API: its schema is created by
/// `bus::migrate`, not by the store's migrations, so CI's `sqlx prepare --check` database lacks it.
async fn bus_messages(pool: &PgPool, topic: &str) -> usize {
    bus::inspect::messages(
        pool,
        &bus::inspect::MessageFilter {
            topic: Some(topic.to_owned()),
            ..Default::default()
        },
        1_000,
    )
    .await
    .unwrap()
    .len()
}
