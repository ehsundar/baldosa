//! The todo app through its HTTP API, against a real Postgres (one database per test).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use todos::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
};
use tower::ServiceExt;
use uuid::Uuid;

struct User {
    id: Uuid,
}

impl User {
    fn new() -> Self {
        Self { id: Uuid::now_v7() }
    }
}

fn app(pool: PgPool) -> Router {
    router(AppState::new(Config::defaults().unwrap(), pool))
}

async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

fn screen_req(user: &User, route: &str, bui: &str) -> Request<Body> {
    Request::get(format!("/v1/ui/screens{route}"))
        .header("x-auth-user-id", user.id.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", "todos.todos.*")
        .header("baldosa-ui", bui)
        .header("baldosa-client", "web/0.1.0")
        .body(Body::empty())
        .unwrap()
}

async fn screen(pool: &PgPool, user: &User, route: &str) -> Value {
    let (status, body) = send(app(pool.clone()), screen_req(user, route, "1.1")).await;
    assert_eq!(status, StatusCode::OK, "{route}: {body}");
    body
}

async fn act_with_key(
    pool: &PgPool,
    user: &User,
    action: &str,
    body: Value,
    key: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::post(format!("/v1/ui/actions/{action}"))
        .header("x-auth-user-id", user.id.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", "todos.todos.*")
        .header("baldosa-ui", "1.1")
        .header("content-type", "application/json");
    if let Some(k) = key {
        req = req.header("idempotency-key", k);
    }
    send(
        app(pool.clone()),
        req.body(Body::from(body.to_string())).unwrap(),
    )
    .await
}

/// Runs an action that must succeed; returns its result.
async fn act(pool: &PgPool, user: &User, action: &str, body: Value) -> Value {
    let (status, result) = act_with_key(pool, user, action, body, None).await;
    assert_eq!(status, StatusCode::OK, "{action}: {result}");
    assert_eq!(result["status"], "ok", "{action}: {result}");
    result
}

/// Every string anywhere in a document, joined (for "does the screen show X").
fn texts(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(texts).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => o.values().map(texts).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

async fn id_of(pool: &PgPool, sql: &'static str, name: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn screens_and_writes_need_sign_in(pool: PgPool) {
    let req = Request::get("/v1/ui/screens/todos")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(app(pool.clone()), req).await.0,
        StatusCode::UNAUTHORIZED
    );
    let req = Request::post("/v1/ui/actions/todos.quick_add")
        .body(Body::from(r#"{"text":"x"}"#))
        .unwrap();
    assert_eq!(send(app(pool), req).await.0, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn quick_add_creates_labels_sections_and_the_task(pool: PgPool) {
    let ana = User::new();
    let inbox = screen(&pool, &ana, "/").await;
    assert_eq!(inbox["title"], "Inbox");
    assert!(texts(&inbox).contains("Nothing here yet"));

    let r = act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Buy oat milk #errands p1 /Shopping list" }),
    )
    .await;
    assert_eq!(r["invalidate"], json!(["todos"]));
    assert_eq!(r["toast"]["text"], "Added");

    let inbox = screen(&pool, &ana, "/todos").await;
    let shown = texts(&inbox);
    assert!(shown.contains("Buy oat milk list"), "{shown}");
    assert!(
        shown.contains("Shopping"),
        "the new section is shown: {shown}"
    );
    assert!(
        shown.contains("errands"),
        "the new label is a badge: {shown}"
    );
    let task = sqlx::query!("SELECT priority FROM tasks WHERE content = 'Buy oat milk list'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task.priority, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_screen_renders_and_validates(pool: PgPool) {
    let ana = User::new();
    screen(&pool, &ana, "/todos").await;
    act(&pool, &ana, "todos.project.add", json!({ "name": "Home" })).await;
    let project = id_of(&pool, "SELECT id FROM projects WHERE name = $1", "Home").await;
    act(
        &pool,
        &ana,
        "todos.section.add",
        json!({ "project": project.to_string(), "name": "Kitchen" }),
    )
    .await;
    act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Fix the tap #Home /Kitchen #urgent p2" }),
    )
    .await;
    let task = id_of(
        &pool,
        "SELECT id FROM tasks WHERE content = $1",
        "Fix the tap",
    )
    .await;
    act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Buy a washer", "parent": task.to_string() }),
    )
    .await;
    let section = id_of(&pool, "SELECT id FROM sections WHERE name = $1", "Kitchen").await;
    let label = id_of(&pool, "SELECT id FROM labels WHERE name = $1", "urgent").await;
    act(
        &pool,
        &ana,
        "todos.filter.pin",
        json!({ "slug": "priority-2" }),
    )
    .await;

    for route in [
        "/".to_owned(),
        "/todos".into(),
        "/todos/add?project=1".into(),
        "/todos/browse".into(),
        "/todos/browse?q=tap".into(),
        "/todos/filters-labels".into(),
        "/todos/projects/new".into(),
        format!("/todos/projects/{project}"),
        format!("/todos/projects/{project}/completed"),
        format!("/todos/projects/{project}/rename"),
        format!("/todos/projects/{project}/colour"),
        format!("/todos/projects/{project}/sort"),
        format!("/todos/projects/{project}/move"),
        format!("/todos/projects/{project}/sections/new"),
        format!("/todos/sections/{section}/rename"),
        format!("/todos/sections/{section}/move"),
        format!("/todos/tasks/{task}"),
        format!("/todos/tasks/{task}/rename"),
        format!("/todos/tasks/{task}/description"),
        format!("/todos/tasks/{task}/priority"),
        format!("/todos/tasks/{task}/labels"),
        format!("/todos/tasks/{task}/move"),
        "/todos/labels/new".into(),
        format!("/todos/labels/{label}"),
        format!("/todos/labels/{label}/rename"),
        format!("/todos/labels/{label}/colour"),
        "/todos/filters/priority-1".into(),
        "/todos/filters/priority-2".into(),
        "/todos/filters/no-labels".into(),
        "/todos/filters/recently-completed".into(),
    ] {
        let s = screen(&pool, &ana, &route).await;
        assert_eq!(s["refresh"]["keys"], json!(["todos"]), "{route}");
    }
    let page = texts(&screen(&pool, &ana, &format!("/todos/tasks/{task}")).await);
    assert!(
        page.contains("Buy a washer"),
        "sub-tasks are listed: {page}"
    );
    let browse = texts(&screen(&pool, &ana, "/todos/browse").await);
    assert!(
        browse.contains("Priority 2"),
        "pinned filters are favourites: {browse}"
    );
    assert_eq!(
        send(app(pool.clone()), screen_req(&ana, "/todos/nope", "1.1"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn completing_a_task_completes_its_subtasks_and_reopening_reopens_the_parent(pool: PgPool) {
    let ana = User::new();
    act(&pool, &ana, "todos.quick_add", json!({ "text": "Trip" })).await;
    let trip = id_of(&pool, "SELECT id FROM tasks WHERE content = $1", "Trip").await;
    for t in ["Pack", "Book"] {
        act(
            &pool,
            &ana,
            "todos.quick_add",
            json!({ "text": t, "parent": trip.to_string() }),
        )
        .await;
    }
    act(
        &pool,
        &ana,
        "todos.task.complete",
        json!({ "id": trip.to_string() }),
    )
    .await;
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE completed_at IS NULL")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(open, 0);
    let pack = id_of(&pool, "SELECT id FROM tasks WHERE content = $1", "Pack").await;
    act(
        &pool,
        &ana,
        "todos.task.reopen",
        json!({ "id": pack.to_string() }),
    )
    .await;
    let open: Vec<String> =
        sqlx::query_scalar("SELECT content FROM tasks WHERE completed_at IS NULL ORDER BY content")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(open, ["Pack", "Trip"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn limits_and_bad_input_are_invalid_results(pool: PgPool) {
    let ana = User::new();
    let (status, r) = act_with_key(
        &pool,
        &ana,
        "todos.project.add",
        json!({ "name": " " }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r["status"], "invalid");
    assert_eq!(r["field_errors"]["name"], "This can't be empty.");

    // Projects nest at most three levels.
    let mut parent: Option<i64> = None;
    for name in ["A", "B", "C"] {
        let mut body = json!({ "name": name });
        if let Some(p) = parent {
            body["parent"] = json!(p.to_string());
        }
        act(&pool, &ana, "todos.project.add", body).await;
        parent = Some(id_of(&pool, "SELECT id FROM projects WHERE name = $1", name).await);
    }
    let (_, r) = act_with_key(
        &pool,
        &ana,
        "todos.project.add",
        json!({ "name": "D", "parent": parent.unwrap().to_string() }),
        None,
    )
    .await;
    assert_eq!(r["status"], "invalid");
    assert_eq!(
        r["field_errors"]["parent"],
        "Projects nest at most 3 levels."
    );

    let (_, r) = act_with_key(
        &pool,
        &ana,
        "todos.label.add",
        json!({ "name": "two words" }),
        None,
    )
    .await;
    assert_eq!(r["status"], "invalid");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn another_users_things_are_not_found(pool: PgPool) {
    let (ana, bo) = (User::new(), User::new());
    act(&pool, &ana, "todos.quick_add", json!({ "text": "Secret" })).await;
    let task = id_of(&pool, "SELECT id FROM tasks WHERE content = $1", "Secret").await;
    let (status, _) = act_with_key(
        &pool,
        &bo,
        "todos.task.delete",
        json!({ "id": task.to_string() }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        app(pool.clone()),
        screen_req(&bo, &format!("/todos/tasks/{task}"), "1.1"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_retried_action_runs_once(pool: PgPool) {
    let ana = User::new();
    let body = json!({ "text": "Only once" });
    for _ in 0..2 {
        let (status, r) =
            act_with_key(&pool, &ana, "todos.quick_add", body.clone(), Some("k-1")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(r["status"], "ok");
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    let (_, r) = act_with_key(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Different" }),
        Some("k-1"),
    )
    .await;
    assert_eq!(r["code"], "idempotency_key_reused");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn bui_1_0_clients_get_buttons_and_icons_instead_of_menus_and_checkboxes(pool: PgPool) {
    let ana = User::new();
    act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Water plants" }),
    )
    .await;
    let (status, old) = send(app(pool.clone()), screen_req(&ana, "/todos", "1.0")).await;
    assert_eq!(status, StatusCode::OK);
    let doc = old.to_string();
    assert!(!doc.contains(r#""type":"menu""#), "{doc}");
    assert!(!doc.contains(r#""type":"check""#), "{doc}");
    let new = screen(&pool, &ana, "/todos").await.to_string();
    assert!(new.contains(r#""type":"menu""#));
    assert!(new.contains(r#""type":"check""#));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn actions_need_their_permission(pool: PgPool) {
    let quick_add = |perms: &'static str| {
        Request::post("/v1/ui/actions/todos.quick_add")
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-email", "a@b.c")
            .header("x-auth-permissions", perms)
            .header("content-type", "application/json")
            .body(Body::from(r#"{"text":"Buy milk"}"#))
            .unwrap()
    };
    let (status, refused) = send(app(pool.clone()), quick_add("todos.todos.search")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refused["code"], "forbidden");
    let (_, done) = send(app(pool), quick_add("todos.todos.quick_add")).await;
    assert_eq!(done["status"], "ok", "{done}");
}

fn admin_req(route: &str, permissions: Option<&str>) -> Request<Body> {
    let mut b = Request::get(route)
        .header("baldosa-ui", "1.1")
        .header("baldosa-client", "web/0.1.0");
    if let Some(p) = permissions {
        b = b
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-email", "boss@example.com")
            .header("x-auth-permissions", p);
    }
    b.body(Body::empty()).unwrap()
}

/// The admin site's Tasks section (ADR-0024): admins see counts, members get 403, visitors 401.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_admin_section_shows_counts_to_admins_only(pool: PgPool) {
    let ana = User::new();
    // A write: her first task makes her someone who uses Tasks, and her headers name her.
    act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Buy milk" }),
    )
    .await;
    let admin = Some("todos.todos.*,todos.admin.*");
    let (status, section) = send(app(pool.clone()), admin_req("/v1/admin", admin)).await;
    assert_eq!(status, StatusCode::OK, "{section}");
    assert_eq!(section["app"], "todos");
    for entry in section["entries"].as_array().unwrap() {
        let route = format!("/v1/ui/screens{}", entry["route"].as_str().unwrap());
        let (status, body) = send(app(pool.clone()), admin_req(&route, admin)).await;
        assert_eq!(status, StatusCode::OK, "{route}: {body}");
    }
    let (_, people) = send(
        app(pool.clone()),
        admin_req("/v1/ui/screens/admin/people", admin),
    )
    .await;
    assert!(people.to_string().contains("ana@example.com"));
    let member = Some("todos.todos.*");
    for route in [
        "/v1/admin",
        "/v1/ui/screens/admin",
        "/v1/ui/screens/admin/people",
    ] {
        assert_eq!(
            send(app(pool.clone()), admin_req(route, member)).await.0,
            StatusCode::FORBIDDEN,
            "{route}"
        );
        assert_eq!(
            send(app(pool.clone()), admin_req(route, None)).await.0,
            StatusCode::UNAUTHORIZED,
            "{route}"
        );
    }
}

/// No users table (ADR-0037): a request with headers and nothing stored works; identity's events keep
/// the people cache the admin screens name people from.
#[sqlx::test(migrator = "MIGRATOR")]
async fn people_are_named_from_identity_events(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let config = Config::defaults().unwrap();
    let bus = todos::bodies::build_bus(pool.clone(), &config)
        .await
        .unwrap();
    let ana = User::new();
    let (status, _) = send(app(pool.clone()), screen_req(&ana, "/todos", "1.1")).await;
    assert_eq!(status, StatusCode::OK, "headers alone are enough");
    act(
        &pool,
        &ana,
        "todos.quick_add",
        json!({ "text": "Buy milk" }),
    )
    .await;

    // Identity says she changed her email.
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("identity", config.limits.bus.clone())
        .publish(
            &mut c,
            bus::Message::new(
                "identity.user.updated",
                json!({ "user_id": ana.id, "profile": {
                    "email": "ana.new@example.com", "name": "Ana", "picture": null, "status": "active"
                }}),
            )
            .key(ana.id.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    assert!(bus.drain().await.unwrap() >= 1);
    let admin = Some("todos.admin.*");
    let (_, people) = send(
        app(pool.clone()),
        admin_req("/v1/ui/screens/admin/people", admin),
    )
    .await;
    assert!(
        people.to_string().contains("ana.new@example.com"),
        "{people}"
    );

    // Erased: the cache forgets her, and the list shows her id's short form instead.
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("identity", config.limits.bus.clone())
        .publish(
            &mut c,
            bus::Message::new("identity.user.erased", json!({ "user_id": ana.id }))
                .key(ana.id.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    bus.drain().await.unwrap();
    let (_, people) = send(
        app(pool.clone()),
        admin_req("/v1/ui/screens/admin/people", admin),
    )
    .await;
    assert!(!people.to_string().contains("ana.new@example.com"));
    // Her tasks went with her, so there is nobody to list.
    assert!(!people.to_string().contains("Person "), "{people}");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE user_id = $1")
        .bind(ana.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
