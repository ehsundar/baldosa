//! The inbox as a host app's mount sees it: screens, `inbox.*` actions and the unread count, called
//! directly (the gateway's snippet comes with step 3). One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    migrate,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const MEMBER: &str = "tiles.inbox.*";

async fn state(pool: &PgPool) -> AppState {
    migrate(pool).await.unwrap();
    AppState::new(Config::defaults().unwrap(), pool.clone()).unwrap()
}

/// An inbox item for `user` (with its message), `before` its first sign-in or not.
async fn item(pool: &PgPool, user: Uuid, title: &str, before: bool) -> Uuid {
    let message = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO messages (id, template, user_id, app, idempotency_key, params, category, status)
         VALUES ($1, 'platform.invitation', $2, 'messaging', $1::text, '{}', 'invitation', 'planned')",
    )
    .bind(message)
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO inbox_items (id, message_id, user_id, app, title, body, link, category, before_sign_in)
         VALUES ($1, $2, $3, 'platform', $4, $5, 'https://baldosa.app/', 'invitation', $6)",
    )
    .bind(id)
    .bind(message)
    .bind(user)
    .bind(title)
    .bind(json!([{"type": "text", "text": format!("Body of {title}")}]))
    .bind(before)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn call(s: &AppState, req: Request<Body>) -> (StatusCode, Value, Option<String>) {
    let res = router(s.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let etag = res
        .headers()
        .get("etag")
        .map(|v| v.to_str().unwrap().to_owned());
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&b).unwrap_or(Value::Null),
        etag,
    )
}

fn as_user(
    b: axum::http::request::Builder,
    user: Uuid,
    perms: &str,
) -> axum::http::request::Builder {
    b.header("x-auth-user-id", user.to_string())
        .header("x-auth-permissions", perms)
}

async fn screen(s: &AppState, user: Uuid, perms: &str, route: &str) -> (StatusCode, Value) {
    let req = as_user(
        Request::get(format!("/v1/mounts/tiles/ui/screens{route}")),
        user,
        perms,
    )
    .body(Body::empty())
    .unwrap();
    let (status, v, _) = call(s, req).await;
    (status, v)
}

async fn act(s: &AppState, user: Uuid, perms: &str, action: &str, params: Value) -> Value {
    let req = as_user(
        Request::post(format!("/v1/mounts/tiles/ui/actions/{action}")),
        user,
        perms,
    )
    .header("content-type", "application/json")
    .body(Body::from(params.to_string()))
    .unwrap();
    let (status, v, _) = call(s, req).await;
    assert_eq!(status, StatusCode::OK, "{action}: {v}");
    v
}

async fn unread(s: &AppState, user: Uuid) -> (i64, String) {
    let req = as_user(Request::get("/v1/mounts/tiles/inbox/unread"), user, MEMBER)
        .body(Body::empty())
        .unwrap();
    let (status, v, etag) = call(s, req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(
        v["poll_secs"].as_u64(),
        Some(s.config.limits.messaging.inbox_poll_secs)
    );
    (v["unread"].as_i64().unwrap(), etag.unwrap())
}

#[sqlx::test(migrations = false)]
async fn the_inbox_is_the_persons_and_needs_the_hosts_permission(pool: PgPool) {
    let s = state(&pool).await;
    let (ana, ben) = (Uuid::now_v7(), Uuid::now_v7());
    let hers = item(&pool, ana, "Welcome to baldosa.app", true).await;
    item(&pool, ana, "Your rental ends tomorrow", false).await;
    let his = item(&pool, ben, "Ben's message", false).await;

    let req = Request::get("/v1/mounts/tiles/ui/screens/inbox")
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&s, req).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        screen(&s, ana, "todos.inbox.*", "/inbox").await.0,
        StatusCode::FORBIDDEN,
        "another app's permission does not open Baldosa's inbox"
    );
    assert_eq!(screen(&s, ana, MEMBER, "/inbox").await.0, StatusCode::OK);
    let (_, list) = screen(&s, ana, MEMBER, "/inbox").await;
    let text = list.to_string();
    assert_eq!(list["route"], "/inbox");
    assert!(
        text.contains("Your rental ends tomorrow") && text.contains("Before you joined"),
        "{text}"
    );
    assert!(text.contains("New") && text.contains("baldosa.app"));
    assert!(!text.contains("Ben's message"));
    assert_eq!(
        screen(&s, ana, MEMBER, &format!("/inbox/{his}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        screen(&s, ana, MEMBER, "/inbox/not-an-id").await.0,
        StatusCode::NOT_FOUND
    );

    // The bell: a count with an ETag; the same count is 304.
    let (n, etag) = unread(&s, ana).await;
    assert_eq!(n, 2);
    let req = as_user(Request::get("/v1/mounts/tiles/inbox/unread"), ana, MEMBER)
        .header("if-none-match", &etag)
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&s, req).await.0, StatusCode::NOT_MODIFIED);

    // Opening an item marks it read; it shows its body and link.
    let (status, one) = screen(&s, ana, MEMBER, &format!("/inbox/{hers}")).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    let text = one.to_string();
    assert!(
        text.contains("Body of Welcome") && text.contains("https://baldosa.app/"),
        "{text}"
    );
    assert_eq!(unread(&s, ana).await.0, 1);
    act(&s, ana, MEMBER, "inbox.unread", json!({"id": hers})).await;
    assert_eq!(unread(&s, ana).await.0, 2);
    act(&s, ana, MEMBER, "inbox.read", json!({"id": hers})).await;
    assert_eq!(unread(&s, ana).await.0, 1);

    // Someone else's item cannot be touched.
    let req = as_user(
        Request::post("/v1/mounts/tiles/ui/actions/inbox.archive"),
        ana,
        MEMBER,
    )
    .body(Body::from(json!({"id": his}).to_string()))
    .unwrap();
    assert_eq!(call(&s, req).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn archiving_hides_items(pool: PgPool) {
    let s = state(&pool).await;
    let ana = Uuid::now_v7();
    let first = item(&pool, ana, "First", false).await;
    item(&pool, ana, "Second", false).await;
    item(&pool, ana, "Third", true).await;

    // Reading is not archiving.
    let r = act(
        &s,
        ana,
        "tiles.inbox.read",
        "inbox.archive",
        json!({"id": first}),
    )
    .await;
    assert_eq!(r["status"], "error", "{r}");

    let r = act(&s, ana, MEMBER, "inbox.archive", json!({"id": first})).await;
    assert_eq!(r["toast"]["text"], "Archived.");
    let (_, list) = screen(&s, ana, MEMBER, "/inbox").await;
    assert!(!list.to_string().contains("First"));
    assert_eq!(unread(&s, ana).await.0, 2);

    let r = act(&s, ana, MEMBER, "inbox.archive_all", json!({})).await;
    assert_eq!(r["toast"]["text"], "2 messages archived.");
    let (_, list) = screen(&s, ana, MEMBER, "/inbox").await;
    assert!(list.to_string().contains("Nothing here yet"), "{list}");
    assert_eq!(unread(&s, ana).await.0, 0);
    // An archived item still opens (a link from an email, say).
    assert_eq!(
        screen(&s, ana, MEMBER, &format!("/inbox/{first}")).await.0,
        StatusCode::OK
    );
}

/// Whether the switch called `name` is on, anywhere in `v`; `None` when there is none.
fn switch(v: &Value, name: &str) -> Option<bool> {
    match v {
        Value::Object(o) if o.get("name").is_some_and(|n| n == name) => {
            o.get("value").and_then(Value::as_bool)
        }
        Value::Object(o) => o.values().find_map(|c| switch(c, name)),
        Value::Array(a) => a.iter().find_map(|c| switch(c, name)),
        _ => None,
    }
}

#[sqlx::test(migrations = false)]
async fn preferences_are_shown_and_saved(pool: PgPool) {
    let s = state(&pool).await;
    let ana = Uuid::now_v7();
    let (status, v) = screen(&s, ana, MEMBER, "/inbox/preferences").await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let text = v.to_string();
    assert!(
        text.contains("\"service.email\"") && text.contains("\"marketing.email\""),
        "{text}"
    );
    assert!(
        !text.contains("transactional."),
        "transactional messages are not a choice"
    );
    // Defaults: service on, marketing off.
    assert!(switch(&v, "service.email") == Some(true), "{text}");
    assert!(switch(&v, "marketing.email") == Some(false), "{text}");
    assert!(
        text.contains("On your mosaic devices")
            && switch(&v, "service.device") == Some(true)
            && switch(&v, "marketing.device") == Some(false),
        "{text}"
    );
    let (status, _) = screen(&s, ana, "tiles.inbox.read", "/inbox/preferences").await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "needs <app>.inbox.preferences"
    );

    let r = act(
        &s,
        ana,
        MEMBER,
        "inbox.preferences.save",
        json!({ "service.email": false, "marketing.email": true }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");
    let rows: Vec<(String, bool, String)> = sqlx::query_as(
        "SELECT category, enabled, source FROM preferences WHERE user_id = $1 ORDER BY category",
    )
    .bind(ana)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("marketing".to_owned(), true, "settings".to_owned()),
            ("service".to_owned(), false, "settings".to_owned()),
        ]
    );
    let (_, v) = screen(&s, ana, MEMBER, "/inbox/preferences").await;
    assert!(switch(&v, "marketing.email") == Some(true));
    let forbidden = act(
        &s,
        ana,
        "tiles.inbox.read",
        "inbox.preferences.save",
        json!({ "service.email": true }),
    )
    .await;
    assert_eq!(forbidden["status"], "error", "{forbidden}");
}
