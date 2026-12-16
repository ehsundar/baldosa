//! Copy from the CMS: signed events on the internal listener, `copy-check` on the bus, and the admin's
//! Templates screens. One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, internal_router, router},
    cms,
    config::Config,
    copy::{self, SEEDS},
    jobs, migrate,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

const PATH: &str = "/internal/cms/events";

async fn setup(pool: &PgPool) -> (AppState, bus::Bus) {
    migrate(pool).await.unwrap();
    let s = AppState::new(Config::defaults().unwrap(), pool.clone()).unwrap();
    let b = jobs::build(
        pool.clone(),
        jobs::Services::new(s.config.clone(), s.templates.clone()).unwrap(),
    )
    .await
    .unwrap();
    (s, b)
}

async fn call(app: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The CMS's delivery of one event, signed with `secret`.
async fn deliver(
    s: &AppState,
    secret: &str,
    id: Uuid,
    topic: &str,
    payload: Value,
) -> (StatusCode, Value) {
    let body =
        serde_json::to_vec(&json!({ "id": id, "topic": topic, "payload": payload })).unwrap();
    let sig = bui_server::signing::sign(
        secret,
        OffsetDateTime::now_utc().unix_timestamp(),
        "POST",
        PATH,
        &body,
    )
    .unwrap();
    let req = Request::post(PATH)
        .header(cms::SIGNATURE_HEADER, sig)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    call(internal_router(s.clone()), req).await
}

fn seeded_fields() -> Value {
    let (_, file) = SEEDS
        .iter()
        .find(|(id, _)| *id == "platform.invitation")
        .unwrap();
    json!(copy::parse_seed(file).unwrap())
}

fn saved(doc: Uuid, version: i32, external_ref: &str, projection: Value, hidden: bool) -> Value {
    json!({
        "document_id": doc, "template": "messaging.copy", "space": "messaging", "owner_id": null,
        "external_ref": external_ref, "version": version, "hidden": hidden, "projection": projection,
    })
}

async fn screen(s: &AppState, path: &str) -> Value {
    let req = Request::get(format!("/v1/ui/screens{path}"))
        .header("x-auth-user-id", Uuid::now_v7().to_string())
        .header("x-auth-permissions", "messaging.admin.view")
        .body(Body::empty())
        .unwrap();
    let (status, v) = call(router(s.clone()), req).await;
    assert_eq!(status, StatusCode::OK, "{path}: {v}");
    v
}

async fn statuses(pool: &PgPool) -> Vec<(i32, String, bool)> {
    sqlx::query_as(
        "SELECT rev, status, withdrawn_at IS NOT NULL FROM copies
          WHERE template = 'platform.invitation' ORDER BY rev",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn cms_events_are_signed_and_accepted_once(pool: PgPool) {
    let (s, _bus) = setup(&pool).await;
    let secret = s.config.cms.secret.clone();
    let doc = Uuid::now_v7();
    let id = Uuid::now_v7();
    let p = saved(
        doc,
        1,
        "message:platform.invitation",
        seeded_fields(),
        false,
    );
    let (status, v) = deliver(&s, &secret, id, "document.saved", p.clone()).await;
    assert_eq!(
        (status, v["status"].as_str()),
        (StatusCode::OK, Some("accepted"))
    );
    let (_, v) = deliver(&s, &secret, id, "document.saved", p.clone()).await;
    assert_eq!(v["status"], "duplicate");
    let (_, v) = deliver(&s, &secret, Uuid::now_v7(), "page.published", json!({})).await;
    assert_eq!(v["status"], "ignored");
    let (status, _) = deliver(
        &s,
        "not-the-secret",
        Uuid::now_v7(),
        "document.saved",
        p.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM bus.messages WHERE topic = 'cms.document.saved'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(n, 1);

    // Switched off by the configuration: 503, so the CMS retries later.
    let mut config = Config::defaults().unwrap();
    config.add_problem(messaging::config::Part::CmsEvents, "test");
    let off = AppState::new(config, pool.clone()).unwrap();
    let (status, _) = deliver(&off, &secret, Uuid::now_v7(), "document.saved", p).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrations = false)]
async fn copy_check_keeps_every_revision_and_uses_the_newest_valid(pool: PgPool) {
    let (s, bus) = setup(&pool).await;
    let secret = s.config.cms.secret.clone();
    let doc = Uuid::now_v7();
    let send = |version: i32, projection: Value, hidden: bool| {
        let s = s.clone();
        let secret = secret.clone();
        async move {
            let p = saved(
                doc,
                version,
                "message:platform.invitation",
                projection,
                hidden,
            );
            let (status, _) = deliver(&s, &secret, Uuid::now_v7(), "document.saved", p).await;
            assert_eq!(status, StatusCode::OK);
        }
    };
    // Nothing yet: the overview says so.
    assert!(
        screen(&s, "/admin")
            .await
            .to_string()
            .contains("No valid copy")
    );

    send(1, seeded_fields(), false).await;
    bus.drain().await.unwrap();
    assert_eq!(statuses(&pool).await, [(1, "valid".to_owned(), false)]);
    let used = cms::in_use(&pool, "platform.invitation")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(used.rev, 1);

    // An unknown parameter is refused and never replaces the valid revision.
    let mut bad = seeded_fields();
    bad["inbox_title"] = json!("Hello {{nobody}}");
    send(2, bad, false).await;
    bus.drain().await.unwrap();
    let st = statuses(&pool).await;
    assert_eq!(st[1], (2, "refused".to_owned(), false));
    let problems: Value = sqlx::query_scalar("SELECT problems FROM copies WHERE rev = 2")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(problems.to_string().contains("{{nobody}}"), "{problems}");
    assert_eq!(
        cms::in_use(&pool, "platform.invitation")
            .await
            .unwrap()
            .unwrap()
            .rev,
        1
    );

    // The admin shows both, with the problem and the preview of the copy in use.
    let list = screen(&s, "/admin/templates").await.to_string();
    assert!(list.contains("Newest copy refused"), "{list}");
    let detail = screen(&s, "/admin/templates/platform.invitation")
        .await
        .to_string();
    assert!(
        detail.contains("nobody") && detail.contains("In use"),
        "{detail}"
    );
    assert!(
        detail.contains("Ana López invited you to ehsandar.dev"),
        "{detail}"
    );
    let one = screen(
        &s,
        &format!("/admin/templates/platform.invitation/copies/{doc}/2"),
    )
    .await;
    assert!(one.to_string().contains("Refused"));

    // A third, valid revision is used; hiding the document withdraws them all; showing it again
    // brings them back; deleting it withdraws them for good.
    let mut v3 = seeded_fields();
    v3["inbox_title"] = json!("Welcome, again");
    send(3, v3.clone(), false).await;
    bus.drain().await.unwrap();
    assert_eq!(
        cms::in_use(&pool, "platform.invitation")
            .await
            .unwrap()
            .unwrap()
            .rev,
        3
    );
    send(3, v3.clone(), true).await;
    bus.drain().await.unwrap();
    assert!(
        cms::in_use(&pool, "platform.invitation")
            .await
            .unwrap()
            .is_none()
    );
    send(3, v3, false).await;
    bus.drain().await.unwrap();
    assert_eq!(
        cms::in_use(&pool, "platform.invitation")
            .await
            .unwrap()
            .unwrap()
            .rev,
        3
    );
    let (status, _) = deliver(
        &s,
        &secret,
        Uuid::now_v7(),
        "document.deleted",
        json!({"document_id": doc, "template": "messaging.copy", "space": "messaging",
               "owner_id": null, "external_ref": "message:platform.invitation"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    bus.drain().await.unwrap();
    assert!(
        cms::in_use(&pool, "platform.invitation")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        statuses(&pool)
            .await
            .iter()
            .all(|(_, _, withdrawn)| *withdrawn)
    );
}

#[sqlx::test(migrations = false)]
async fn copy_for_no_template_is_shown_and_other_documents_are_skipped(pool: PgPool) {
    let (s, bus) = setup(&pool).await;
    let secret = s.config.cms.secret.clone();
    let p = saved(
        Uuid::now_v7(),
        1,
        "message:platform.nope",
        seeded_fields(),
        false,
    );
    deliver(&s, &secret, Uuid::now_v7(), "document.saved", p).await;
    let mut other = saved(
        Uuid::now_v7(),
        1,
        "message:platform.invitation",
        json!({}),
        false,
    );
    other["template"] = json!("baldosa.ad");
    deliver(&s, &secret, Uuid::now_v7(), "document.saved", other).await;
    bus.drain().await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT template, status FROM copies")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(rows, [("platform.nope".to_owned(), "refused".to_owned())]);
    let list = screen(&s, "/admin/templates").await.to_string();
    assert!(list.contains("message:platform.nope"), "{list}");
}
