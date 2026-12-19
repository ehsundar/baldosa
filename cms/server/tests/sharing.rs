//! Restricted pages shared with named people (cms/docs/shared-pages-and-print.md §1), through the HTTP
//! API against a real Postgres, with identity's internal API faked on a loopback port.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Request, StatusCode},
    response::IntoResponse,
    routing::post,
};
use cms::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Who is calling: nobody, or a user with these permission patterns.
#[derive(Clone)]
struct Who {
    id: Option<Uuid>,
    permissions: &'static str,
}

const VISITOR: Who = Who {
    id: None,
    permissions: "",
};

fn person(id: Uuid) -> Who {
    Who {
        id: Some(id),
        permissions: "",
    }
}

fn editor() -> Who {
    Who {
        id: Some(Uuid::now_v7()),
        permissions: "cms.admin.*",
    }
}

/// People the fake identity knows, by email; anyone else is created with a new id.
#[derive(Clone, Default)]
struct FakeIdentity {
    people: Arc<Mutex<HashMap<String, Uuid>>>,
    calls: Arc<Mutex<Vec<Value>>>,
}

async fn create_person(
    State(f): State<FakeIdentity>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some("Bearer dev-cms-service-secret")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    f.calls.lock().unwrap().push(body.clone());
    let email = body["email"].as_str().unwrap_or_default().to_owned();
    if email.ends_with("@invalid.test") {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "invalid_person", "error_description": "bad"})),
        )
            .into_response();
    }
    let mut people = f.people.lock().unwrap();
    let created = !people.contains_key(&email);
    let id = *people.entry(email).or_insert_with(Uuid::now_v7);
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    (
        status,
        Json(json!({"id": id, "created": created, "signed_in": false})),
    )
        .into_response()
}

/// Starts the fake identity and returns it with a CMS configuration pointing at it.
async fn fake_identity() -> (FakeIdentity, Config) {
    let fake = FakeIdentity::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/internal/users", post(create_person))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let mut config = Config::defaults().unwrap();
    config.identity.internal_url = format!("http://{addr}");
    (fake, config)
}

struct Api {
    pool: PgPool,
    config: Config,
}

impl Api {
    async fn send(&self, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let app = router(AppState::new(self.config.clone(), self.pool.clone()).unwrap());
        let resp = app.oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, headers, body)
    }

    fn with_identity(b: axum::http::request::Builder, who: &Who) -> axum::http::request::Builder {
        let mut b = b;
        if let Some(id) = who.id {
            b = b
                .header("x-auth-user-id", id.to_string())
                .header("x-auth-email", format!("{id}@example.com"))
                .header("x-auth-name", "Ana");
            if !who.permissions.is_empty() {
                b = b.header("x-auth-permissions", who.permissions);
            }
        }
        b
    }

    async fn get(&self, who: &Who, route: &str) -> (StatusCode, HeaderMap, Value) {
        let b = Self::with_identity(Request::get(format!("/v1/ui/screens{route}")), who)
            .header("baldosa-ui", "1.2")
            .header("baldosa-client", "web/0.1.0");
        self.send(b.body(Body::empty()).unwrap()).await
    }

    async fn status(&self, who: &Who, route: &str) -> StatusCode {
        self.get(who, route).await.0
    }

    async fn act_raw(&self, who: &Who, action: &str, body: Value) -> Value {
        let b = Self::with_identity(Request::post(format!("/v1/ui/actions/{action}")), who)
            .header("x-baldosa-client", "web")
            .header("baldosa-ui", "1.2")
            .header("content-type", "application/json");
        let (status, _, result) = self
            .send(b.body(Body::from(body.to_string())).unwrap())
            .await;
        assert_eq!(status, StatusCode::OK, "{action}: {result}");
        result
    }

    async fn act(&self, who: &Who, action: &str, body: Value) -> Value {
        let result = self.act_raw(who, action, body).await;
        assert_eq!(result["status"], "ok", "{action}: {result}");
        result
    }

    /// A published page with one block; its id.
    async fn published(&self, ed: &Who, space: &str, kind: &str, path: &str) -> String {
        let r = self
            .act(
                ed,
                "admin.page.create",
                json!({"space": space, "kind": kind, "path": path, "title": "CV", "summary": ""}),
            )
            .await;
        let id = r["then"]["route"]
            .as_str()
            .unwrap()
            .trim_start_matches("/admin/pages/")
            .to_owned();
        self.act(
            ed,
            "admin.block.save",
            json!({"id": id, "version": 1, "index": -1, "type": "markdown", "text": "Hello"}),
        )
        .await;
        self.act(ed, "admin.page.publish", json!({"id": id, "version": 2}))
            .await;
        id
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn restricted_pages_are_read_only_by_editors_and_the_people_they_are_shared_with(
    pool: PgPool,
) {
    bus::migrate(&pool).await.unwrap();
    let (fake, config) = fake_identity().await;
    let api = Api { pool, config };
    let ed = editor();
    let page = api.published(&ed, "site", "page", "cv").await;

    // Public: anyone, cacheable as before.
    let (status, headers, _) = api.get(&VISITOR, "/cv").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "private, no-cache");

    api.act(
        &ed,
        "admin.page.settings",
        json!({"id": page, "visibility": "restricted"}),
    )
    .await;
    let stranger = person(Uuid::now_v7());
    assert_eq!(api.status(&VISITOR, "/cv").await, StatusCode::UNAUTHORIZED);
    assert_eq!(api.status(&stranger, "/cv").await, StatusCode::NOT_FOUND);
    let (status, headers, body) = api.get(&ed, "/cv").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers["cache-control"], "private, no-store");

    // Shared by email: identity gives the id, and that person reads it.
    let r = api
        .act(
            &ed,
            "admin.share.add",
            json!({"id": page, "email": " Bo@Example.com "}),
        )
        .await;
    assert_eq!(r["toast"]["text"], "Shared with bo@example.com");
    let bo = *fake.people.lock().unwrap().get("bo@example.com").unwrap();
    {
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls[0]["origin"], "invited");
        assert_eq!(calls[0]["on_behalf_of"], json!(ed.id.unwrap()));
    }
    let (status, headers, body) = api.get(&person(bo), "/cv").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers["cache-control"], "private, no-store");
    assert_eq!(body["title"], "CV");
    assert_eq!(api.status(&stranger, "/cv").await, StatusCode::NOT_FOUND);

    // Adding them again changes nothing.
    let r = api
        .act(
            &ed,
            "admin.share.add",
            json!({"id": page, "email": "bo@example.com"}),
        )
        .await;
    assert_eq!(r["toast"]["text"], "Already shared with bo@example.com");

    // The editor sees them on the people screen.
    let (_, _, people) = api.get(&ed, &format!("/admin/pages/{page}/people")).await;
    assert!(people.to_string().contains("bo@example.com"), "{people}");
    let (status, _, settings) = api.get(&ed, &format!("/admin/pages/{page}/settings")).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (_, _, editor_screen) = api.get(&ed, &format!("/admin/pages/{page}")).await;
    assert!(editor_screen.to_string().contains("Editors and 1 person"));

    // Removing them takes effect at once.
    api.act(
        &ed,
        "admin.share.remove",
        json!({"id": page, "user_id": bo.to_string()}),
    )
    .await;
    assert_eq!(api.status(&person(bo), "/cv").await, StatusCode::NOT_FOUND);

    // Public again: everyone.
    api.act(
        &ed,
        "admin.page.settings",
        json!({"id": page, "visibility": "public"}),
    )
    .await;
    assert_eq!(api.status(&VISITOR, "/cv").await, StatusCode::OK);

    // Every change is on the bus: shared carries the person and the page's address.
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT topic, payload FROM bus.messages WHERE topic LIKE 'cms.page.%'
          ORDER BY published_at, id",
    )
    .fetch_all(&api.pool)
    .await
    .unwrap();
    let topics: Vec<&str> = rows.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        topics,
        [
            "cms.page.created",
            "cms.page.updated",
            "cms.page.published",
            "cms.page.updated",
            "cms.page.shared",
            "cms.page.updated",
            "cms.page.updated",
        ]
    );
    let shared = &rows[4].1;
    assert_eq!(shared["user_id"], json!(bo));
    assert_eq!(shared["email"], "bo@example.com");
    assert_eq!(shared["url"], "https://ehsandar.dev/c/cv");
    assert_eq!(shared["published"], true);
    assert_eq!(shared["shared_by"], json!(ed.id.unwrap()));
    assert_eq!(shared["shared_by_name"], "Ana");
    assert_eq!(rows[3].1["visibility"], "restricted");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn restricted_posts_are_not_listed_and_work_in_mounted_spaces(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (_, config) = fake_identity().await;
    let api = Api { pool, config };
    let ed = editor();
    let post = api.published(&ed, "site", "post", "blog/secret").await;
    api.published(&ed, "site", "post", "blog/open").await;
    let (_, _, blog) = api.get(&VISITOR, "/blog").await;
    assert!(blog.to_string().contains("blog/secret"));
    api.act(
        &ed,
        "admin.page.settings",
        json!({"id": post, "visibility": "restricted"}),
    )
    .await;
    let (_, _, blog) = api.get(&VISITOR, "/blog").await;
    assert!(!blog.to_string().contains("blog/secret"), "{blog}");
    assert!(blog.to_string().contains("blog/open"));
    // Not even editors see it on the blog: the list is for everyone.
    let (_, _, blog) = api.get(&ed, "/blog").await;
    assert!(!blog.to_string().contains("blog/secret"));

    // A page of a mounted space follows the same rules through the app's mount.
    let page = api.published(&ed, "baldosa", "page", "help/private").await;
    api.act(
        &ed,
        "admin.page.settings",
        json!({"id": page, "visibility": "restricted"}),
    )
    .await;
    let route = "/mounts/baldosa/pages/help/private";
    assert_eq!(api.status(&VISITOR, route).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        api.status(&person(Uuid::now_v7()), route).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(api.status(&ed, route).await, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sharing_refuses_what_it_cannot_do(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (fake, config) = fake_identity().await;
    let api = Api {
        pool: pool.clone(),
        config,
    };
    let ed = editor();
    let page = api.published(&ed, "site", "page", "cv").await;

    // Emails: checked here first, then by identity.
    let r = api
        .act_raw(
            &ed,
            "admin.share.add",
            json!({"id": page, "email": "nobody"}),
        )
        .await;
    assert_eq!(r["status"], "invalid");
    assert!(r["field_errors"]["email"].is_string());
    assert!(fake.calls.lock().unwrap().is_empty());
    let r = api
        .act_raw(
            &ed,
            "admin.share.add",
            json!({"id": page, "email": "x@invalid.test"}),
        )
        .await;
    assert_eq!(r["status"], "invalid");
    assert!(r["field_errors"]["email"].is_string());

    // Fragments cannot be restricted, and a restricted page cannot become one.
    let frag = api.published(&ed, "site", "fragment", "blocks/tip").await;
    let r = api
        .act_raw(
            &ed,
            "admin.page.settings",
            json!({"id": frag, "visibility": "restricted"}),
        )
        .await;
    assert_eq!(r["status"], "invalid");
    api.act(
        &ed,
        "admin.page.settings",
        json!({"id": page, "visibility": "restricted"}),
    )
    .await;
    let r = api
        .act_raw(
            &ed,
            "admin.page.update",
            json!({"id": page, "version": 2, "kind": "fragment", "path": "cv", "title": "CV", "summary": ""}),
        )
        .await;
    assert_eq!(r["status"], "invalid");
    assert!(r["field_errors"]["kind"].is_string());

    // Without the permission: a banner, nothing changes.
    let other = Who {
        id: Some(Uuid::now_v7()),
        permissions: "cms.admin.view",
    };
    let r = api
        .act_raw(
            &other,
            "admin.share.add",
            json!({"id": page, "email": "a@example.com"}),
        )
        .await;
    assert_eq!(r["status"], "error");
    assert_eq!(r["code"], "forbidden");

    // With no identity secret, sharing is off (and says so); reading is not affected.
    let mut off = Config::defaults().unwrap();
    off.identity.service_secret = String::new();
    let api_off = Api { pool, config: off };
    let r = api_off
        .act_raw(
            &ed,
            "admin.share.add",
            json!({"id": page, "email": "a@example.com"}),
        )
        .await;
    assert_eq!(r["status"], "error");
    assert_eq!(r["code"], "sharing_off");
    assert_eq!(api_off.status(&ed, "/cv").await, StatusCode::OK);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn people_identity_erases_are_forgotten(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (fake, config) = fake_identity().await;
    let api = Api {
        pool: pool.clone(),
        config,
    };
    let ed = editor();
    let page = api.published(&ed, "site", "page", "cv").await;
    api.act(
        &ed,
        "admin.share.add",
        json!({"id": page, "email": "cy@example.com"}),
    )
    .await;
    let cy = *fake.people.lock().unwrap().get("cy@example.com").unwrap();
    let mut tx = pool.begin().await.unwrap();
    let n = cms::content::repo::erase_shares_of(&mut tx, cy)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(n, 1);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM page_shares")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
