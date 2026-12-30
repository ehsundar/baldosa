//! A member's coins inside Baldosa and "Ask for coins" (ADR-0066, store/docs/store.md §7): the screens and
//! actions the gateway mounts at `/v1/mounts/tiles/…`, and the admin's answer. One database per test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use store::{
    app::{AppState, router},
    config::Config,
    migrate,
};
use tower::ServiceExt;
use uuid::Uuid;

const MEMBER: &str = "tiles.coins.redeem,tiles.coins.ask";
const ADMIN: &str = "store.admin.*";
const MOUNT: &str = "/v1/mounts/tiles/ui";

async fn call(
    pool: &PgPool,
    req: axum::http::request::Builder,
    who: Uuid,
    permissions: &str,
    body: Body,
) -> (StatusCode, Value) {
    let req = req
        .header("x-auth-user-id", who.to_string())
        .header("x-auth-email", "sam@example.com")
        .header("x-auth-name", "Sam")
        .header("x-auth-permissions", permissions)
        .header("baldosa-ui", "1.7")
        .header("baldosa-client", "web/0.1.0")
        .header("idempotency-key", Uuid::now_v7().to_string())
        .header("content-type", "application/json")
        .body(body)
        .unwrap();
    let state = AppState::new(Config::defaults().unwrap(), pool.clone());
    let res = router(state).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, v)
}

async fn screen(pool: &PgPool, who: Uuid, route: &str) -> String {
    let req = Request::get(format!("{MOUNT}/screens{route}"));
    let (status, v) = call(pool, req, who, MEMBER, Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{route}: {v}");
    v.to_string()
}

async fn act(pool: &PgPool, who: Uuid, action: &str, body: Value) -> Value {
    let req = Request::post(format!("{MOUNT}/actions/{action}"));
    let (status, v) = call(pool, req, who, MEMBER, Body::from(body.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{action}: {v}");
    v
}

async fn admin_act(pool: &PgPool, who: Uuid, action: &str, body: Value) -> Value {
    let req = Request::post(format!("/v1/ui/actions/{action}"));
    let (status, v) = call(pool, req, who, ADMIN, Body::from(body.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{action}: {v}");
    v
}

/// The payloads published on `topic`, oldest first.
async fn published(pool: &PgPool, topic: &str) -> Vec<Value> {
    sqlx::query_scalar("SELECT payload FROM bus.messages WHERE topic = $1 ORDER BY id")
        .bind(topic)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn voucher(pool: &PgPool, code: &str, amount: i64, uses: i64) {
    let v = admin_act(
        pool,
        Uuid::now_v7(),
        "admin.voucher.create",
        json!({ "code": code, "amount": amount.to_string(), "max_redemptions": uses.to_string() }),
    )
    .await;
    assert_eq!(v["status"], "ok", "{v}");
}

#[sqlx::test(migrations = false)]
async fn a_code_gives_coins_and_shows_in_the_history(pool: PgPool) {
    migrate(&pool).await.unwrap();
    voucher(&pool, "SPRING30", 30, 1).await;
    let sam = Uuid::now_v7();
    let empty = screen(&pool, sam, "/coins").await;
    assert!(empty.contains("Nothing yet"), "{empty}");
    // A link fills the code in; what cannot be a code is left out.
    let form = screen(&pool, sam, "/coins/code?code=spring30").await;
    assert!(form.contains("SPRING30"), "{form}");
    let form = screen(&pool, sam, "/coins/code?code=%3Cb%3E").await;
    assert!(!form.contains("<b>"), "{form}");

    let r = act(&pool, sam, "coins.redeem", json!({ "code": "spring30" })).await;
    assert_eq!(r["then"]["route"], "/coins/added?code=SPRING30", "{r}");
    let added = screen(&pool, sam, "/coins/added?code=SPRING30").await;
    assert!(
        added.contains("SPRING30 worked. You now have 30 coins."),
        "{added}"
    );
    let home = screen(&pool, sam, "/coins").await;
    assert!(
        home.contains("Code SPRING30") && home.contains("+30"),
        "{home}"
    );

    // Only whoever redeemed it sees "worked".
    let other = Uuid::now_v7();
    let req = Request::get(format!("{MOUNT}/screens/coins/added?code=SPRING30"));
    let (status, _) = call(&pool, req, other, MEMBER, Body::empty()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn a_code_that_gives_nothing_says_why(pool: PgPool) {
    migrate(&pool).await.unwrap();
    voucher(&pool, "ONCE", 5, 1).await;
    voucher(&pool, "OLD", 5, 9).await;
    voucher(&pool, "STOPPED", 5, 9).await;
    sqlx::query("UPDATE vouchers SET created_at = '2026-03-01T12:00:00Z', expires_at = '2026-03-31T12:00:00Z' WHERE code = 'OLD'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE vouchers SET disabled_at = now() WHERE code = 'STOPPED'")
        .execute(&pool)
        .await
        .unwrap();
    let sam = Uuid::now_v7();
    act(&pool, sam, "coins.redeem", json!({ "code": "ONCE" })).await;
    let other = Uuid::now_v7();
    for (who, code, words) in [
        (sam, "ONCE", "already used this code"),
        (other, "ONCE", "All of these have been used"),
        (other, "OLD", "ended on 31 March"),
        (other, "STOPPED", "This code has ended"),
        (other, "NOPE", "know this code"),
        (other, "", "know this code"),
    ] {
        let r = act(&pool, who, "coins.redeem", json!({ "code": code })).await;
        assert_eq!(r["status"], "invalid", "{code}: {r}");
        assert!(r.to_string().contains(words), "{code}: {r}");
    }
}

async fn ask(pool: &PgPool, who: Uuid, reason: &str) -> Value {
    act(pool, who, "coins.ask", json!({ "reason": reason })).await
}

async fn request_id(pool: &PgPool, who: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM coin_requests WHERE user_id = $1 AND status = 'open'")
        .bind(who)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn asking_tells_whoever_answers_and_the_answer_brings_coins(pool: PgPool) {
    migrate(&pool).await.unwrap();
    let sam = Uuid::now_v7();
    let r = ask(&pool, sam, " Photos of the kiln\r\nopening ").await;
    assert_eq!(r["then"]["route"], "/coins/asked", "{r}");
    let asked = published(&pool, "store.coins.asked").await;
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["app"], "tiles");
    let messages = published(&pool, "store.messaging.request").await;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["template"], "store.coins-asked");
    assert_eq!(messages[0]["to_role"], "admin");
    // Who and where, and not a word of what they wrote: that is erased with them.
    let params = messages[0]["params"].as_object().unwrap();
    assert_eq!(params.len(), 2, "{params:?}");
    assert_eq!(params["person"], sam.to_string());
    assert!(!messages[0].to_string().contains("kiln"), "{messages:?}");

    // One at a time.
    let again = ask(&pool, sam, "More").await;
    assert_eq!(again["code"], "already_asked", "{again}");
    let form = screen(&pool, sam, "/coins/ask").await;
    assert!(
        form.contains("You asked on") && !form.contains("coins.ask"),
        "{form}"
    );

    let id = request_id(&pool, sam).await;
    let boss = Uuid::now_v7();
    let req = Request::get(format!("/v1/ui/screens/admin/wallet/requests/{id}"));
    let (status, v) = call(&pool, req, boss, ADMIN, Body::empty()).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let v = v.to_string();
    assert!(v.contains("Photos of the kiln"), "{v}");
    assert!(
        v.contains(&format!("/admin/~tiles/people/{sam}/so-far")),
        "{v}"
    );
    // Baldosa's "Today" shows the store's own list of who waits, to whoever may see the store's admin.
    let waiting = || Request::get("/v1/ui/screens/admin/waiting");
    let (_, v) = call(&pool, waiting(), boss, ADMIN, Body::empty()).await;
    let link = format!("/admin/~store/wallet/requests/{id}");
    assert!(v.to_string().contains(&link), "{v}");
    let baldosas = "tiles.admin.*";
    let (status, _) = call(&pool, waiting(), boss, baldosas, Body::empty()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let none = admin_act(&pool, boss, "admin.request.give", json!({ "id": id })).await;
    assert_eq!(none["status"], "invalid", "{none}");
    let answer = json!({ "id": id, "amount": "30", "note": "Enjoy" });
    let given = admin_act(&pool, boss, "admin.request.give", answer.clone()).await;
    assert_eq!(given["status"], "ok", "{given}");
    // A second answer changes nothing.
    let twice = admin_act(&pool, boss, "admin.request.give", answer).await;
    assert_eq!(twice["code"], "answered", "{twice}");
    let (_, v) = call(&pool, waiting(), boss, ADMIN, Body::empty()).await;
    assert!(v.to_string().contains("Nobody is asking"), "{v}");

    let home = screen(&pool, sam, "/coins").await;
    assert!(
        home.contains("You asked for coins") && home.contains("+30"),
        "{home}"
    );
    let messages = published(&pool, "store.messaging.request").await;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["template"], "store.coins-given");
    assert_eq!(messages[1]["to"], json!([sam]));
    assert_eq!(messages[1]["params"]["amount"], 30);
    assert_eq!(messages[1]["params"]["note"], "Enjoy");
    assert_eq!(
        messages[1]["params"]["app_url"],
        "https://baldosa.app/tiles/me/tiles"
    );
}

#[sqlx::test(migrations = false)]
async fn a_no_gives_no_coins_and_they_can_ask_again_but_not_endlessly(pool: PgPool) {
    migrate(&pool).await.unwrap();
    let sam = Uuid::now_v7();
    let boss = Uuid::now_v7();
    let limit = Config::defaults()
        .unwrap()
        .limits
        .wallet
        .requests_per_window;
    for _ in 0..limit {
        let r = ask(&pool, sam, "A picture").await;
        assert_eq!(r["status"], "ok", "{r}");
        let id = request_id(&pool, sam).await;
        let no = admin_act(&pool, boss, "admin.request.decline", json!({ "id": id })).await;
        assert_eq!(no["status"], "ok", "{no}");
    }
    let r = ask(&pool, sam, "A picture").await;
    assert_eq!(r["code"], "rate_limited", "{r}");
    let messages = published(&pool, "store.messaging.request").await;
    assert_eq!(messages[1]["template"], "store.coins-declined");
    assert!(messages[1]["params"].get("note").is_none(), "{messages:?}");
    let home = screen(&pool, sam, "/coins").await;
    assert!(home.contains("Nothing yet"), "{home}");
}

#[sqlx::test(migrations = false)]
async fn what_is_asked_is_checked(pool: PgPool) {
    migrate(&pool).await.unwrap();
    let sam = Uuid::now_v7();
    for reason in ["", "  ", &"x".repeat(501), "a\u{7}b"] {
        let r = ask(&pool, sam, reason).await;
        assert_eq!(r["status"], "invalid", "{r}");
    }
    // Nobody else's action, and only with the permission.
    let body = || Body::from(json!({ "reason": "x" }).to_string());
    let req = || Request::post(format!("{MOUNT}/actions/coins.ask"));
    let (_, v) = call(&pool, req(), sam, "store.wallet.voucher.redeem", body()).await;
    assert_eq!(v["code"], "forbidden", "{v}");
    let req = Request::post(format!("{MOUNT}/actions/admin.request.give"));
    let (status, _) = call(&pool, req, sam, "tiles.*,store.admin.*", body()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let req = Request::post("/v1/ui/actions/admin.request.give");
    let (_, v) = call(&pool, req, sam, MEMBER, body()).await;
    assert_eq!(v["code"], "forbidden", "{v}");
}
