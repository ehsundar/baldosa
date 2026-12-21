//! Task descriptions as CMS documents (ADR-0029) on the bus, against a fake CMS on loopback.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, Method, Request, StatusCode, Uri},
    routing::{any, post},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use todos::{
    MIGRATOR,
    app::{AppState, router},
    bodies,
    config::Config,
};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "dev-todos-cms-secret";

type Calls = Arc<Mutex<Vec<(String, String, Value)>>>;

/// The CMS's internal API: records signed calls and answers like the CMS.
async fn fake_cms(
    State(calls): State<Calls>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let path = uri.path().to_owned();
    let signed = bui_server::signing::verify(
        SECRET,
        headers.get("cms-signature").and_then(|v| v.to_str().ok()),
        method.as_str(),
        &path,
        &body,
        OffsetDateTime::now_utc().unix_timestamp(),
        300,
    );
    assert!(signed.is_ok(), "{signed:?}");
    assert_eq!(headers.get("cms-app").unwrap(), "todos");
    let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    calls
        .lock()
        .unwrap()
        .push((method.to_string(), path.clone(), json));
    match method {
        Method::POST => (
            StatusCode::CREATED,
            Json(json!({ "document_id": Uuid::now_v7(), "version": 1 })),
        ),
        Method::PUT => (StatusCode::OK, Json(json!({ "version": 2 }))),
        _ => (StatusCode::OK, Json(json!({ "deleted": true }))),
    }
}

async fn start_cms() -> (String, Calls) {
    let calls: Calls = Arc::default();
    let app = Router::new()
        .route("/internal/documents", post(fake_cms))
        .route("/internal/documents/{id}", any(fake_cms))
        .with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, calls)
}

async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn act(app: &Router, user: Uuid, action: &str, body: Value) -> Value {
    let req = Request::post(format!("/v1/ui/actions/{action}"))
        .header("x-auth-user-id", user.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", "todos.todos.*")
        .header("x-baldosa-client", "web")
        .header("baldosa-ui", "1.2")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, result) = send(app.clone(), req).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "ok", "{result}");
    result
}

async fn task_screen(app: &Router, user: Uuid, task: i64) -> Value {
    let req = Request::get(format!("/v1/ui/screens/todos/tasks/{task}"))
        .header("x-auth-user-id", user.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", "todos.todos.*")
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", "web/0.1.0")
        .body(Body::empty())
        .unwrap();
    let (status, body) = send(app.clone(), req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// An event as the CMS publishes it on the one bus (`cms.<topic>`, key = the document id).
async fn deliver(pool: &PgPool, topic: &str, payload: Value) {
    let key = payload["document_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("cms", Config::defaults().unwrap().limits.bus)
        .publish(
            &mut c,
            bus::Message::new(format!("cms.{topic}"), payload).key(key),
        )
        .await
        .unwrap();
}

/// A new project of `user` holding one task whose body is a CMS document (as after a sync).
async fn project_with_described_task(app: &Router, pool: &PgPool, user: Uuid) -> i64 {
    act(app, user, "todos.project.add", json!({ "name": "Home" })).await;
    let project: i64 =
        sqlx::query_scalar("SELECT id FROM projects WHERE user_id = $1 AND name = 'Home'")
            .bind(user)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO tasks (user_id, project_id, content, description, body_document, body_version)
         VALUES ($1, $2, 'Paint', 'White', $3, 1)",
    )
    .bind(user)
    .bind(project)
    .bind(Uuid::now_v7())
    .execute(pool)
    .await
    .unwrap();
    project
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn descriptions_go_to_the_cms_and_come_back_on_the_bus(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (url, calls) = start_cms().await;
    let mut config = Config::defaults().unwrap();
    config.cms.internal_url = url;
    let bus = bodies::build_bus(pool.clone(), &config).await.unwrap();
    let state = AppState::new(config, pool.clone());
    let app = router(state);
    let ana = Uuid::now_v7();

    act(
        &app,
        ana,
        "todos.quick_add",
        json!({ "text": "Fix the tap" }),
    )
    .await;
    let task: i64 = sqlx::query_scalar("SELECT id FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();

    // Written here: kept, marked pending, and created in the CMS by the bus.
    act(
        &app,
        ana,
        "todos.task.update",
        json!({ "id": task.to_string(), "description": "Washer **size 3**" }),
    )
    .await;
    let pending: bool = sqlx::query_scalar("SELECT body_pending FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(pending);
    let page = task_screen(&app, ana, task).await;
    assert!(
        !page.to_string().contains("\"embed\""),
        "pending: plain text"
    );
    assert!(bus.drain().await.unwrap() >= 1);
    let (doc, version, pending): (Option<Uuid>, i32, bool) =
        sqlx::query_as("SELECT body_document, body_version, body_pending FROM tasks")
            .fetch_one(&pool)
            .await
            .unwrap();
    let doc = doc.expect("created in the CMS");
    assert_eq!((version, pending), (1, false));
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "POST");
        assert_eq!(calls[0].2["template"], "todos.task-body");
        assert_eq!(calls[0].2["owner"]["id"], json!(ana));
        assert_eq!(calls[0].2["data"]["body"], "Washer **size 3**");
    }
    // In the CMS now: the task screen embeds its view, with the text as the fallback.
    let page = task_screen(&app, ana, task).await;
    let embed = format!("/content/documents/{doc}");
    assert!(page.to_string().contains(&embed), "{page}");

    // Edited in the CMS's own form: the event brings the new text; an old one changes nothing.
    let saved = |version: i32, body: &str| {
        json!({ "document_id": doc, "template": "todos.task-body", "space": "todos",
                "owner_id": ana, "version": version, "hidden": false,
                "projection": { "body": body, "text": body } })
    };
    deliver(&pool, "document.saved", saved(3, "New washer")).await;
    deliver(&pool, "document.saved", saved(1, "Old")).await;
    bus.drain().await.unwrap();
    let text: String = sqlx::query_scalar("SELECT description FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(text, "New washer");

    // Edited here again: an update of the same document.
    act(
        &app,
        ana,
        "todos.task.update",
        json!({ "id": task.to_string(), "description": "Two washers" }),
    )
    .await;
    bus.drain().await.unwrap();
    assert_eq!(calls.lock().unwrap()[1].0, "PUT");
    assert_eq!(
        calls.lock().unwrap()[1].1,
        format!("/internal/documents/{doc}")
    );

    // Deleting the task deletes its document in the CMS (todos.task-body.delete on the bus).
    act(
        &app,
        ana,
        "todos.task.delete",
        json!({ "id": task.to_string() }),
    )
    .await;
    assert_eq!(bus.drain().await.unwrap(), 1);
    let last = calls.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        (last.0.as_str(), last.1),
        ("DELETE", format!("/internal/documents/{doc}"))
    );

    // A project's deletion cascades to its tasks: their bodies go too.
    let project = project_with_described_task(&app, &pool, ana).await;
    bus.drain().await.unwrap();
    let before = calls.lock().unwrap().len();
    act(
        &app,
        ana,
        "todos.project.delete",
        json!({ "id": project.to_string() }),
    )
    .await;
    assert_eq!(bus.drain().await.unwrap(), 1);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), before + 1);
    assert_eq!(calls.last().unwrap().0, "DELETE");
}
