//! The store through its HTTP APIs (public BUI and internal), against a real Postgres (one database per
//! test). One fake app, `demo`, is subscribed (it declares `demo.badge` and applies every grant); Baldosa
//! is not, so its seed products are skipped. The bus is drained by hand where a test needs fulfilment.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/demo.rs"]
mod demo;

use std::sync::{Arc, OnceLock};

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use store::{
    app::{AppState, internal_router, router},
    catalogue::apply,
    config::{Config, SubscriberConfig},
    jobs, migrate, seed, signing,
    wallet::vouchers,
};
use tower::ServiceExt;
use uuid::Uuid;

const MEMBER: &str = "store.shop.checkout,store.shop.buy_with_coins,store.wallet.voucher.redeem";
const ADMIN: &str = "store.shop.*,store.wallet.*,store.admin.*";
const SECRET: &str = "test-secret";

#[derive(Clone)]
struct Who {
    id: Option<Uuid>,
    permissions: &'static str,
}

const VISITOR: Who = Who {
    id: None,
    permissions: "",
};

fn member() -> Who {
    Who {
        id: Some(Uuid::now_v7()),
        permissions: MEMBER,
    }
}

fn admin() -> Who {
    Who {
        id: Some(Uuid::now_v7()),
        permissions: ADMIN,
    }
}

/// A fake subscribed app on its own thread, shared by every test: `GET /grant-types` declares
/// `demo.badge`, describe names the badges, `POST /events` applies everything. It does not check
/// signatures.
fn demo_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        use axum::{
            Json,
            routing::{get, post},
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                let app = Router::new()
                    .route(
                        "/internal/store/grant-types",
                        get(|| async {
                            Json(json!([{ "type": "demo.badge", "name": "Badge", "revocable": false,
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
                    ;
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(l.local_addr().unwrap()).unwrap();
                axum::serve(l, app).await.unwrap();
            });
        });
        format!("http://{}/internal/store", rx.recv().unwrap())
    })
}

/// The defaults with the fake app as the only subscriber.
fn config() -> Config {
    let mut c = Config::defaults().unwrap();
    // Tests make their own products through the admin editor.
    c.catalogue.from_repo = false;
    c.subscribers.clear();
    c.subscribers.insert(
        "demo".into(),
        SubscriberConfig {
            internal_url: demo_url().to_owned(),
            secret: "demo-secret".into(),
            app: String::new(),
        },
    );
    c
}

fn internal_config() -> Config {
    let mut c = config();
    c.subscribers.insert(
        "tiles".into(),
        SubscriberConfig {
            internal_url: "http://127.0.0.1:9/internal/store".into(),
            secret: SECRET.into(),
            app: "tiles".into(),
        },
    );
    c
}

/// The repository's catalogue may hide its plans (it does until after the demo); the shop's tests need
/// them on show.
async fn show_plans(pool: &PgPool) {
    sqlx::query("UPDATE plans SET visible = true")
        .execute(pool)
        .await
        .unwrap();
}

async fn setup(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    let state = AppState::new(config(), pool.clone());
    seed::run(&state).await.unwrap();
    show_plans(pool).await;
    // Declares the subscriptions, so what actions publish gets its deliveries.
    jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
    state
}

async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into()))
    };
    (status, body)
}

fn with_identity(mut b: axum::http::request::Builder, who: &Who) -> axum::http::request::Builder {
    if let Some(id) = who.id {
        b = b
            .header("x-auth-user-id", id.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-name", "Ana");
        if !who.permissions.is_empty() {
            b = b.header("x-auth-permissions", who.permissions);
        }
    }
    b
}

async fn get_as(pool: &PgPool, who: &Who, route: &str, client: &str) -> (StatusCode, Value) {
    let b = with_identity(Request::get(format!("/v1/ui/screens{route}")), who)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", client);
    send(
        router(AppState::new(config(), pool.clone())),
        b.body(Body::empty()).unwrap(),
    )
    .await
}

async fn screen(pool: &PgPool, who: &Who, route: &str) -> Value {
    let (status, body) = get_as(pool, who, route, "web/0.1.0").await;
    assert_eq!(status, StatusCode::OK, "{route}: {body}");
    body
}

async fn act_raw(
    pool: &PgPool,
    who: &Who,
    action: &str,
    body: Value,
    client: &str,
) -> (StatusCode, Value) {
    let b = with_identity(Request::post(format!("/v1/ui/actions/{action}")), who)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", client)
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("content-type", "application/json");
    send(
        router(AppState::new(config(), pool.clone())),
        b.body(Body::from(body.to_string())).unwrap(),
    )
    .await
}

async fn act(pool: &PgPool, who: &Who, action: &str, body: Value) -> Value {
    let (status, result) = act_raw(pool, who, action, body, "web/0.1.0").await;
    assert_eq!(status, StatusCode::OK, "{action}: {result}");
    assert_eq!(result["status"], "ok", "{action}: {result}");
    result
}

/// The fake app applies every grant.
fn demo_answer(_: &str, _: &Value) -> Result<Value, bus::HandlerError> {
    Ok(json!({ "status": "applied", "summary": "badge added" }))
}

async fn drain(pool: &PgPool) {
    let bus = jobs::build(pool.clone(), Arc::new(config()), reqwest::Client::new())
        .await
        .unwrap();
    let demo = demo::build(pool, &config(), demo_answer, 25).await;
    // Each step publishes the next; run until nothing is due.
    for _ in 0..10 {
        if bus.drain().await.unwrap() + demo.drain().await.unwrap() == 0 {
            return;
        }
    }
    panic!("the bus did not settle");
}

async fn internal(
    pool: &PgPool,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let raw = body.map(|b| b.to_string()).unwrap_or_default();
    let t = time::OffsetDateTime::now_utc().unix_timestamp();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(signing::SUBSCRIBER_HEADER, "tiles")
        .header(
            signing::SIGNATURE_HEADER,
            signing::sign_request(SECRET, t, method, path, raw.as_bytes()),
        )
        .header("content-type", "application/json")
        .body(Body::from(raw))
        .unwrap();
    send(
        internal_router(AppState::new(internal_config(), pool.clone())),
        req,
    )
    .await
}

fn has(v: &Value, needle: &str) -> bool {
    v.to_string().contains(needle)
}

async fn grant(pool: &PgPool, to: &Who, amount: i64) {
    // The admin's account view needs the person to exist: any screen they open creates them.
    screen(pool, to, "/wallet").await;
    act(
        pool,
        &admin(),
        "admin.wallet.grant",
        json!({ "user_id": to.id.unwrap().to_string(), "amount": amount, "memo": "test" }),
    )
    .await;
}

fn order_id(result: &Value) -> Uuid {
    let route = result["then"]["route"].as_str().unwrap();
    route.rsplit('/').next().unwrap().parse().unwrap()
}

#[sqlx::test(migrations = false)]
async fn visitors_browse_and_only_web_clients_can_buy(pool: PgPool) {
    setup(&pool).await;
    let home = screen(&pool, &VISITOR, "/").await;
    assert!(has(&home, "100 coins") && has(&home, "Coins"), "{home}");

    let plan = screen(&pool, &VISITOR, "/plans/coins?return=/tiles/wallet").await;
    assert!(
        has(&plan, "/products/coins-550?return=/tiles/wallet"),
        "{plan}"
    );

    let signed_out = screen(&pool, &VISITOR, "/products/coins-100").await;
    assert!(has(&signed_out, "Sign in to buy"), "{signed_out}");

    let m = member();
    let web = screen(&pool, &m, "/products/coins-100").await;
    assert!(has(&web, "shop.checkout") && has(&web, "$20.00"), "{web}");

    let (status, ios) = get_as(&pool, &m, "/products/coins-100", "ios/1.0.0").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !has(&ios, "shop.checkout") && has(&ios, "available on the web"),
        "{ios}"
    );
    let (status, refused) = act_raw(
        &pool,
        &m,
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "usd", "consent": true }),
        "ios/1.0.0",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refused["code"], "web_only", "{refused}");

    // Baldosa's products were skipped (no subscriber); unknown things are 404.
    assert_eq!(
        get_as(&pool, &VISITOR, "/products/tile-1", "web/0.1.0")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_as(&pool, &VISITOR, "/orders", "web/0.1.0").await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = false)]
async fn a_hidden_plan_sells_nothing_not_even_by_a_direct_link(pool: PgPool) {
    setup(&pool).await;
    sqlx::query("UPDATE plans SET visible = false")
        .execute(&pool)
        .await
        .unwrap();
    let m = member();
    let home = screen(&pool, &m, "/").await;
    assert!(
        has(&home, "Nothing for sale yet") && !has(&home, "coins-100"),
        "{home}"
    );
    for route in ["/plans/coins", "/products/coins-100"] {
        assert_eq!(
            get_as(&pool, &m, route, "web/0.1.0").await.0,
            StatusCode::NOT_FOUND,
            "{route}"
        );
    }
    let (status, r) = act_raw(
        &pool,
        &m,
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "usd", "consent": true }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{r}");
    let orders: i64 = sqlx::query_scalar("SELECT count(*) FROM orders")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(orders, 0);
}

#[sqlx::test(migrations = false)]
async fn a_money_order_is_paid_invoiced_and_fulfilled(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let (_, no_consent) = act_raw(
        &pool,
        &m,
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "usd", "consent": false }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(no_consent["status"], "invalid", "{no_consent}");

    let started = act(
        &pool,
        &m,
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "eur", "consent": true, "return": "/tiles/wallet" }),
    )
    .await;
    assert!(has(&started, "/checkout/dev/"), "{started}");
    let order = order_id(&started);
    let page = screen(&pool, &m, &format!("/checkout/dev/{order}")).await;
    assert!(has(&page, "€19.00"), "{page}");

    // Someone else cannot pay or see it.
    let other = member();
    let (status, _) = act_raw(
        &pool,
        &other,
        "checkout.dev.pay",
        json!({ "order_id": order.to_string() }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        get_as(&pool, &other, &format!("/orders/{order}"), "web/0.1.0")
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    act(
        &pool,
        &m,
        "checkout.dev.pay",
        json!({ "order_id": order.to_string() }),
    )
    .await;
    drain(&pool).await;

    let o = screen(&pool, &m, &format!("/orders/{order}")).await;
    assert!(
        has(&o, "Delivered") && has(&o, "EHS-") && has(&o, "/tiles/wallet"),
        "{o}"
    );
    let wallet = screen(&pool, &m, "/wallet").await;
    assert!(has(&wallet, "\"amount\":100"), "{wallet}");

    let invoice_id: Uuid =
        sqlx::query_scalar!("SELECT id FROM invoices WHERE order_id = $1", order)
            .fetch_one(&pool)
            .await
            .unwrap();
    let inv = screen(&pool, &m, &format!("/invoices/{invoice_id}")).await;
    assert!(has(&inv, "€19.00") && has(&inv, "Ana"), "{inv}");
    assert_eq!(
        get_as(
            &pool,
            &other,
            &format!("/invoices/{invoice_id}"),
            "web/0.1.0"
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // Paying twice is refused; the admin sees the order.
    let (_, again) = act_raw(
        &pool,
        &m,
        "checkout.dev.pay",
        json!({ "order_id": order.to_string() }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(again["code"], "not_pending", "{again}");
    let a = screen(&pool, &admin(), &format!("/admin/orders/{order}")).await;
    assert!(has(&a, "wallet.coins") && has(&a, "ana@example.com"), "{a}");
    let overview = screen(&pool, &admin(), "/admin").await;
    assert!(has(&overview, "€19.00"), "{overview}");
}

#[sqlx::test(migrations = false)]
async fn coins_buy_products_with_a_coin_price(pool: PgPool) {
    setup(&pool).await;
    let a = admin();
    act(
        &pool,
        &a,
        "admin.product.save",
        json!({ "json": json!({
        "sku": "bonus-10", "plan": "coins", "name": "Bonus",
        "prices": { "usd": 200, "coin": "auto:usd" },
        "grants": [ { "type": "demo.badge", "quantity": 2 } ]
    }).to_string() }),
    )
    .await;
    // Coins cannot buy coins.
    let (_, loop_) = act_raw(
        &pool,
        &a,
        "admin.product.save",
        json!({ "json": json!({
        "sku": "coin-loop", "plan": "coins", "name": "Loop",
        "prices": { "coin": 5 }, "grants": [ { "type": "wallet.coins", "quantity": 6 } ]
    }).to_string() }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(loop_["status"], "invalid", "{loop_}");
    let (_, bad) = act_raw(
        &pool,
        &a,
        "admin.product.save",
        json!({ "json": "{\"sku\": 1}" }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(bad["status"], "invalid", "{bad}");

    let m = member();
    let (_, poor) = act_raw(
        &pool,
        &m,
        "shop.buy_with_coins",
        json!({ "sku": "bonus-10" }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(poor["code"], "insufficient_funds", "{poor}");

    grant(&pool, &m, 15).await;
    let bought = act(
        &pool,
        &m,
        "shop.buy_with_coins",
        json!({ "sku": "bonus-10" }),
    )
    .await;
    let order = order_id(&bought);
    drain(&pool).await;
    // 15 − 10 (2.00 USD × 5); the app applied the badges.
    let wallet = screen(&pool, &m, "/wallet").await;
    assert!(has(&wallet, "\"amount\":5"), "{wallet}");
    let o = screen(&pool, &m, &format!("/orders/{order}")).await;
    assert!(
        has(&o, "Delivered") && has(&o, "badge added") && has(&o, "your receipt"),
        "{o}"
    );
    // The receipt is asked of messaging once, for the buyer, linking the order.
    let receipts = sqlx::query_scalar!(
        "SELECT payload FROM bus.messages WHERE topic = 'store.messaging.request' AND correlation_id = $1",
        order
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    let r = &receipts[0];
    assert_eq!(r["template"], "store.receipt");
    assert_eq!(r["to"], json!([m.id.unwrap()]));
    assert_eq!(r["params"]["product"], "Bonus");
    assert_eq!(r["params"]["amount"], "10 coins");
    assert_eq!(
        r["params"]["order_url"],
        format!("https://baldosa.app/store/orders/{order}")
    );
    assert_eq!(r["params"]["order_number"].as_str().unwrap().len(), 8);

    act(
        &pool,
        &a,
        "admin.product.archive",
        json!({ "sku": "bonus-10", "archived": true }),
    )
    .await;
    assert_eq!(
        get_as(&pool, &m, "/products/bonus-10", "web/0.1.0").await.0,
        StatusCode::NOT_FOUND
    );
    let p = screen(&pool, &a, "/admin/products/bonus-10").await;
    assert!(has(&p, "Archived") || has(&p, "no longer sold"), "{p}");
}

#[sqlx::test(migrations = false)]
async fn vouchers_are_created_redeemed_once_and_disabled(pool: PgPool) {
    setup(&pool).await;
    let a = admin();
    act(
        &pool,
        &a,
        "admin.voucher.create",
        json!({ "code": "sol teja_4821", "amount": "25", "max_redemptions": "2", "note": "launch" }),
    )
    .await;
    let m = member();
    let redeemed = act(
        &pool,
        &m,
        "wallet.voucher.redeem",
        json!({ "code": "SOL-TEJA-4821" }),
    )
    .await;
    assert!(has(&redeemed, "25 coins"), "{redeemed}");
    let (_, twice) = act_raw(
        &pool,
        &m,
        "wallet.voucher.redeem",
        json!({ "code": "sol-teja-4821" }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(twice["status"], "invalid", "{twice}");

    let id: Uuid = sqlx::query_scalar!("SELECT id FROM vouchers WHERE code = 'SOL-TEJA-4821'")
        .fetch_one(&pool)
        .await
        .unwrap();
    act(
        &pool,
        &a,
        "admin.voucher.disable",
        json!({ "id": id.to_string() }),
    )
    .await;
    let (_, closed) = act_raw(
        &pool,
        &member(),
        "wallet.voucher.redeem",
        json!({ "code": "SOL-TEJA-4821" }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(closed["status"], "invalid", "{closed}");

    // Members cannot run admin actions.
    let (_, refused) = act_raw(
        &pool,
        &m,
        "admin.voucher.disable",
        json!({ "id": id.to_string() }),
        "web/0.1.0",
    )
    .await;
    assert_eq!(refused["code"], "forbidden");
}

/// One redemption attempt through `app` (one state, so its rate limiters persist), from `ip`.
async fn redeem_from(app: &Router, who: &Who, ip: &str, code: &str) -> Value {
    let b = with_identity(Request::post("/v1/ui/actions/wallet.voucher.redeem"), who)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", "web/0.1.0")
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("cf-connecting-ip", ip)
        .header("content-type", "application/json");
    let (status, body) = send(
        app.clone(),
        b.body(Body::from(json!({ "code": code }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[sqlx::test(migrations = false)]
async fn voucher_redemption_is_rate_limited_per_member_and_per_address(pool: PgPool) {
    setup(&pool).await;
    let mut c = config();
    c.limits.rate.voucher_redeem_per_user.requests = 2;
    c.limits.rate.voucher_redeem_per_ip.requests = 3;
    c.server.trust_cf_connecting_ip = true;
    let app = router(AppState::new(c.clone(), pool.clone()));

    // Per member: wrong guesses count; the third is refused, whatever the code.
    let ana = member();
    for code in ["GUESS-1", "GUESS-2"] {
        let r = redeem_from(&app, &ana, "198.51.100.1", code).await;
        assert_eq!(r["status"], "invalid", "{r}");
    }
    let r = redeem_from(&app, &ana, "198.51.100.2", "GUESS-3").await;
    assert_eq!(r["code"], "rate_limited", "{r}");
    assert!(has(&r, "try again in 60 minutes"), "{r}");

    // Per address: other members behind one address share its budget (3 here).
    let (bo, cy, di) = (member(), member(), member());
    for m in [&bo, &cy, &di] {
        let r = redeem_from(&app, m, "203.0.113.7", "GUESS-4").await;
        assert_eq!(r["status"], "invalid", "{r}");
    }
    let r = redeem_from(&app, &member(), "203.0.113.7", "GUESS-5").await;
    assert_eq!(r["code"], "rate_limited", "{r}");
    let r = redeem_from(&app, &member(), "198.51.100.9", "GUESS-5").await;
    assert_eq!(
        r["status"], "invalid",
        "another address has its own budget: {r}"
    );

    // Untrusted, the header is ignored: only the per-member limit applies.
    c.server.trust_cf_connecting_ip = false;
    let app = router(AppState::new(c, pool.clone()));
    for _ in 0..2 {
        let r = redeem_from(&app, &member(), "203.0.113.7", "GUESS-6").await;
        assert_eq!(r["status"], "invalid", "{r}");
    }
}

/// A small catalogue for [`the_catalogue_is_applied_from_the_repository`]: coins only, `price` cents.
fn catalogue(price: i64, with_550: bool) -> String {
    let mut products = vec![json!({
        "sku": "coins-100", "plan": "coins", "name": "100 coins",
        "prices": { "usd": price }, "grants": [ { "type": "wallet.coins", "quantity": 100 } ]
    })];
    if with_550 {
        products.push(json!({
            "sku": "coins-550", "plan": "coins", "name": "550 coins",
            "prices": { "usd": 10000 }, "grants": [ { "type": "wallet.coins", "quantity": 550 } ]
        }));
    }
    json!({
        "plans": [ { "slug": "coins", "name": "Coins", "description": "Coins for your wallet.", "position": 0 } ],
        "products": products
    })
    .to_string()
}

#[sqlx::test(migrations = false)]
async fn the_catalogue_is_applied_from_the_repository(pool: PgPool) {
    migrate(&pool).await.unwrap();
    let state = AppState::new(config(), pool.clone());
    let first = apply::apply(&state, &catalogue(2000, true), false)
        .await
        .unwrap();
    assert!(!first.failed, "{first}");
    assert!(first.to_string().contains("plan coins: created"), "{first}");
    // Applying the same file again changes nothing.
    let again = apply::apply(&state, &catalogue(2000, true), false)
        .await
        .unwrap();
    assert!(again.lines.is_empty(), "{again}");

    // A dry run says what would change and writes nothing.
    let dry = apply::apply(&state, &catalogue(2500, false), true)
        .await
        .unwrap();
    let text = dry.to_string();
    assert!(text.contains("product coins-100: new revision"), "{text}");
    assert!(text.contains("product coins-550: archived"), "{text}");
    let rev = |sku: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>(
                "SELECT r.n FROM products p JOIN product_revisions r ON r.id = p.current_revision_id WHERE p.sku = $1",
            )
            .bind(sku)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(rev("coins-100").await, 1);

    // The change: a new price, and a product dropped from the file is archived.
    let done = apply::apply(&state, &catalogue(2500, false), false)
        .await
        .unwrap();
    assert!(!done.failed, "{done}");
    assert_eq!(rev("coins-100").await, 2);
    let archived: bool =
        sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM products WHERE sku = 'coins-550'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(archived);

    // Back in the file: back on sale.
    let back = apply::apply(&state, &catalogue(2500, true), false)
        .await
        .unwrap();
    assert!(
        back.to_string().contains("product coins-550: back on sale"),
        "{back}"
    );

    // An invalid product fails the run (and is reported), the rest still applies.
    let bad = json!({ "plans": [ { "slug": "coins", "name": "Coins", "description": "Coins for your wallet.", "position": 0 } ],
                      "products": [ { "sku": "coins-100", "plan": "coins", "name": "100 coins", "prices": { "usd": 2500 },
                                      "grants": [ { "type": "wallet.coins", "quantity": 100 } ] },
                                    { "sku": "bad", "plan": "coins", "name": "", "prices": {}, "grants": [] } ] });
    let r = apply::apply(&state, &bad.to_string(), false).await.unwrap();
    assert!(r.failed && r.to_string().contains("product bad:"), "{r}");

    // From the repository, the admin editor refuses changes.
    let mut locked = config();
    locked.catalogue.from_repo = true;
    let b = with_identity(
        Request::post("/v1/ui/actions/admin.product.archive"),
        &admin(),
    )
    .header("baldosa-ui", "1.2")
    .header("baldosa-client", "web/0.1.0")
    .header("idempotency-key", Uuid::now_v7().to_string())
    .header("content-type", "application/json");
    let (_, refused) = send(
        router(AppState::new(locked, pool.clone())),
        b.body(Body::from(
            json!({ "sku": "coins-100", "archived": true }).to_string(),
        ))
        .unwrap(),
    )
    .await;
    assert_eq!(refused["code"], "catalogue_from_repo", "{refused}");
}

#[sqlx::test(migrations = false)]
async fn the_repository_catalogue_is_valid(pool: PgPool) {
    migrate(&pool).await.unwrap();
    // The compiled-in file parses and every plan and product passes the checks a dry run makes
    // (Baldosa's grant types need Baldosa, so only the store's own are checked here).
    let state = AppState::new(config(), pool.clone());
    let r = apply::apply(&state, apply::CATALOGUE, true).await.unwrap();
    for line in &r.lines {
        let ok = line.ends_with(": created") || line.contains("no app tiles");
        assert!(ok, "unexpected: {line}");
    }
    assert!(r.to_string().contains("product coins-100: created"), "{r}");
}

#[sqlx::test(migrations = false)]
async fn admin_screens_render(pool: PgPool) {
    setup(&pool).await;
    let a = admin();
    for route in [
        "/admin",
        "/admin/plans",
        "/admin/plans/new",
        "/admin/plans/coins",
        "/admin/products",
        "/admin/products/new",
        "/admin/products/coins-100",
        "/admin/orders",
        "/admin/wallet/requests",
        "/admin/orders?status=paid&q=ana",
        "/admin/invoices",
        "/admin/wallet",
        "/admin/wallet/accounts?q=ana",
        "/admin/wallet/vouchers",
        "/admin/wallet/vouchers/new",
        "/admin/wallet/holds",
    ] {
        screen(&pool, &a, route).await;
    }
    assert_eq!(
        get_as(&pool, &member(), "/admin", "web/0.1.0").await.0,
        StatusCode::FORBIDDEN
    );
    act(
        &pool,
        &a,
        "admin.plan.save",
        json!({ "slug": "extras", "name": "Extras", "description": "", "position": 3, "visible": false }),
    )
    .await;
    assert_eq!(
        get_as(&pool, &VISITOR, "/plans/extras", "web/0.1.0")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let filtered = act(
        &pool,
        &a,
        "admin.orders.filter",
        json!({ "status": "paid", "q": "ana@x" }),
    )
    .await;
    assert!(
        has(&filtered, "/admin/orders?status=paid&q=ana%40x"),
        "{filtered}"
    );
}

#[sqlx::test(migrations = false)]
async fn an_app_imports_its_ledger_and_vouchers(pool: PgPool) {
    setup(&pool).await;
    let ana = Uuid::now_v7();
    let item = |id: &str, amount: i64, direction: &str| {
        json!({ "source_id": id, "kind": "welcome", "created_at": "2026-01-02T03:04:05Z",
                "user_id": ana, "amount": amount, "direction": direction, "memo": "from Baldosa" })
    };
    let (status, body) = internal(
        &pool,
        "POST",
        "/internal/wallet/import",
        Some(json!({ "source": "tiles", "transfers": [item("t1", 100, "credit"), item("t2", 30, "debit")] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "imported": 2, "already": 0, "balances": { ana.to_string(): 70 } })
    );

    // Again: nothing new. A debit below zero fails the whole batch.
    let (_, again) = internal(
        &pool,
        "POST",
        "/internal/wallet/import",
        Some(json!({ "source": "tiles", "transfers": [item("t1", 100, "credit"), item("t3", 5, "credit"), item("t4", 500, "debit")] })),
    )
    .await;
    assert_eq!(
        again,
        json!({ "error": "negative_balance", "source_id": "t4" })
    );
    let (status, _) = internal(
        &pool,
        "POST",
        "/internal/wallet/import",
        Some(json!({ "source": "todos", "transfers": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let hash: String = vouchers::code_hash(&vouchers::normalise_code("old code_1"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let voucher = json!({ "source_id": "v1", "code_hash": hash, "amount": 40, "max_redemptions": 3,
                          "expires_at": null, "disabled": false,
                          "redemptions": [ { "user_id": ana, "redeemed_at": "2026-02-01T00:00:00Z" } ] });
    let (status, body) = internal(
        &pool,
        "POST",
        "/internal/wallet/import-vouchers",
        Some(json!({ "source": "tiles", "vouchers": [voucher.clone()] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "imported": 1, "already": 0 }));
    let (_, body) = internal(
        &pool,
        "POST",
        "/internal/wallet/import-vouchers",
        Some(json!({ "source": "tiles", "vouchers": [voucher] })),
    )
    .await;
    assert_eq!(body, json!({ "imported": 0, "already": 1 }));

    // The migrated code still works for someone who had not redeemed it.
    let m = member();
    let r = act(
        &pool,
        &m,
        "wallet.voucher.redeem",
        json!({ "code": "OLD-CODE-1" }),
    )
    .await;
    assert!(has(&r, "40 coins"), "{r}");

    let (status, check) = internal(&pool, "GET", "/internal/wallet/check", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(check["ok"], true, "{check}");
    assert_eq!(check["members_total"], 110, "{check}");
    assert_eq!(check["spent"], 30, "{check}");

    // A wrong signature is refused.
    let req = Request::get("/internal/wallet/check")
        .header(signing::SUBSCRIBER_HEADER, "tiles")
        .header(signing::SIGNATURE_HEADER, "t=1,v1=00")
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(
        internal_router(AppState::new(internal_config(), pool.clone())),
        req,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// No users table (ADR-0037): the buyer is named on the admin's order from the people cache, which the
/// checkout fills from the buyer's headers and identity's events keep up to date.
#[sqlx::test(migrations = false)]
async fn buyers_are_named_from_the_people_cache(pool: PgPool) {
    setup(&pool).await;
    let m = member();
    let started = act(
        &pool,
        &m,
        "shop.checkout",
        json!({ "sku": "coins-100", "currency": "eur", "consent": true, "return": "/tiles/wallet" }),
    )
    .await;
    let order = order_id(&started);
    let route = format!("/admin/orders/{order}");
    assert!(has(
        &screen(&pool, &admin(), &route).await,
        "ana@example.com"
    ));

    let id = m.id.unwrap();
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("identity", config().limits.bus)
        .publish(
            &mut c,
            bus::Message::new(
                "identity.user.updated",
                json!({ "user_id": id, "profile": {
                    "email": "ana.p@example.com", "name": "Ana", "picture": null, "status": "active"
                }}),
            )
            .key(id.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    drain(&pool).await;
    let a = screen(&pool, &admin(), &route).await;
    assert!(has(&a, "ana.p@example.com"), "{a}");
}
