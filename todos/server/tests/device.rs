//! Days, time spent, and what a paired device calls (todos/docs/todos.md §8), against a real Postgres.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use todos::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
};
use tower::ServiceExt;
use uuid::Uuid;

struct World {
    db: PgPool,
    user: Uuid,
}

impl World {
    fn new(db: PgPool) -> Self {
        Self {
            db,
            user: Uuid::now_v7(),
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        permissions: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-auth-user-id", self.user.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", permissions)
            .header("baldosa-ui", "1.4")
            .header("baldosa-day", day(0))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let app = router(AppState::new(Config::defaults().unwrap(), self.db.clone()));
        let r = app.oneshot(request).await.unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// On the web.
    async fn act(&self, action: &str, body: Value) -> Value {
        let path = format!("/v1/ui/actions/{action}");
        let (status, r) = self.send("POST", &path, "todos.todos.*", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }

    async fn screen(&self, route: &str) -> String {
        let path = format!("/v1/ui/screens{route}");
        let (status, r) = self.send("GET", &path, "todos.todos.*", None).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r.to_string()
    }

    /// On the device.
    async fn board(&self) -> Value {
        let path = format!("/v1/device/board?day={}", day(0));
        let (status, r) = self.send("GET", &path, "todos.device.*", None).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }

    async fn change(&self, changes: Value) -> (StatusCode, Value) {
        let body = json!({ "day": day(0), "changes": changes });
        self.send("POST", "/v1/device/changes", "todos.device.*", Some(body))
            .await
    }
}

/// So many days from now.
fn day(days: i64) -> String {
    (OffsetDateTime::now_utc().date() + Duration::days(days)).to_string()
}

fn titles(board: &Value, today: bool) -> Vec<&str> {
    board["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["today"] == today)
        .map(|t| t["title"].as_str().unwrap())
        .collect()
}

fn id(board: &Value, title: &str) -> i64 {
    let tasks = board["tasks"].as_array().unwrap();
    let task = tasks.iter().find(|t| t["title"] == title).unwrap();
    task["id"].as_i64().unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn today_is_what_is_due_or_was_worked_on(db: PgPool) {
    let w = World::new(db);
    for text in [
        "Later @tomorrow p1",
        "Someday",
        "Now @today p3",
        "Urgent @today p1 #phone",
    ] {
        w.act("todos.quick_add", json!({ "text": text })).await;
    }
    let late = json!({ "text": "Late", "due": day(-3) });
    w.act("todos.quick_add", late).await;

    let board = w.board().await;
    assert_eq!(titles(&board, true), ["Urgent", "Now", "Late"]);
    assert_eq!(titles(&board, false), ["Later", "Someday"]);
    assert_eq!(board["projects"][0]["name"], "Inbox");
    assert_eq!(board["labels"][0]["name"], "phone");

    let page = w.screen("/todos/today").await;
    assert!(page.contains("Urgent") && page.contains("Late") && !page.contains("Someday"));

    // Work brings a task to today, once however often it is sent
    let focus = json!({ "type": "focus", "id": Uuid::now_v7(), "task": id(&board, "Someday"),
        "started_at": OffsetDateTime::now_utc().unix_timestamp(), "seconds": 1500, "day": day(0) });
    w.change(json!([focus])).await;
    let (_, board) = w.change(json!([focus])).await;
    assert!(titles(&board, true).contains(&"Someday"));
    let task = board["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "Someday")
        .unwrap();
    assert_eq!(
        (&task["seconds"], &task["seconds_today"]),
        (&json!(1500), &json!(1500))
    );
    let page = w
        .screen(&format!("/todos/tasks/{}", id(&board, "Someday")))
        .await;
    assert!(page.contains("Time: 25 min"), "{page}");
    assert!(
        w.screen("/todos/today")
            .await
            .contains("25 min of focus today")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_changes_tasks(db: PgPool) {
    let w = World::new(db);
    w.act("todos.quick_add", json!({ "text": "Write @today #work" }))
        .await;
    w.act("todos.quick_add", json!({ "text": "Read" })).await;
    let board = w.board().await;
    let (write, read) = (id(&board, "Write"), id(&board, "Read"));
    let label = board["labels"][0]["id"].as_i64().unwrap();
    let (status, board) = w
        .change(json!([
            { "type": "priority", "task": write, "priority": 1 },
            { "type": "label", "task": write, "label": label, "on": false },
            { "type": "label", "task": read, "label": label, "on": true },
            { "type": "label", "task": read, "label": label, "on": true },
            { "type": "due", "task": write, "due": day(1) },
            { "type": "due", "task": read, "due": day(0) },
            { "type": "done", "task": 999_999, "done": true },
        ]))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    assert_eq!(titles(&board, true), ["Read"]);
    let tasks = board["tasks"].as_array().unwrap();
    assert_eq!(tasks[0]["labels"], json!([label]));
    assert_eq!(
        (&tasks[1]["priority"], &tasks[1]["labels"]),
        (&json!(1), &json!([]))
    );

    let (_, board) = w
        .change(json!([{ "type": "done", "task": read, "done": true }]))
        .await;
    assert_eq!(titles(&board, true), Vec::<&str>::new());
    let (_, board) = w
        .change(json!([{ "type": "done", "task": read, "done": false }, { "type": "due", "task": read, "due": "" }]))
        .await;
    assert_eq!(titles(&board, false), ["Write", "Read"]);

    for bad in [
        json!({ "type": "priority", "task": write, "priority": 9 }),
        json!({ "type": "rename", "task": write }),
    ] {
        let (status, _) = w.change(json!([bad])).await;
        assert!(status.is_client_error());
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn devices_see_only_their_owners_tasks(db: PgPool) {
    let (ana, ben) = (World::new(db.clone()), World::new(db));
    ana.act("todos.quick_add", json!({ "text": "Secret @today" }))
        .await;
    let task = id(&ana.board().await, "Secret");
    assert_eq!(ben.board().await["tasks"], json!([]));
    ben.change(json!([{ "type": "done", "task": task, "done": true }]))
        .await;
    assert_eq!(titles(&ana.board().await, true), ["Secret"]);

    // A device's permission opens nothing else, and a person's not the device's calls
    let (status, r) = ana
        .send(
            "POST",
            "/v1/ui/actions/todos.task.delete",
            "todos.device.*",
            Some(json!({ "id": task.to_string() })),
        )
        .await;
    assert_eq!((status, &r["code"]), (StatusCode::OK, &json!("forbidden")));
    let (status, _) = ana
        .send("GET", "/v1/device/board", "todos.todos.*", None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_day_is_set_by_name(db: PgPool) {
    let w = World::new(db);
    w.act("todos.quick_add", json!({ "text": "Pay" })).await;
    let task = id(&w.board().await, "Pay").to_string();
    let r = w
        .act("todos.task.due", json!({ "id": task, "due": "whenever" }))
        .await;
    assert_eq!(r["status"], "invalid");
    w.act("todos.task.due", json!({ "id": task, "due": "today" }))
        .await;
    assert_eq!(titles(&w.board().await, true), ["Pay"]);
    let sheet = w.screen(&format!("/todos/tasks/{task}/due")).await;
    assert!(sheet.contains("Next Monday") || sheet.contains("Tomorrow"));
    w.act("todos.task.due", json!({ "id": task, "due": "" }))
        .await;
    assert_eq!(titles(&w.board().await, false), ["Pay"]);
}

/// A WAV file as the device makes them, with so many samples.
fn wav(samples: usize) -> Vec<u8> {
    let mut f = b"RIFF\0\0\0\0WAVEfmt \x12\0\0\0\x07\0\x01\0".to_vec();
    f.extend(11_025_u32.to_le_bytes());
    f.extend(11_025_u32.to_le_bytes());
    f.extend([1, 0, 8, 0, 0, 0]);
    f.extend(b"data");
    f.extend(u32::try_from(samples).unwrap().to_le_bytes());
    f.resize(f.len() + samples, 0xFF);
    f
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn memos_are_kept_with_their_task(db: PgPool) {
    let (ana, ben) = (World::new(db.clone()), World::new(db));
    ana.act("todos.quick_add", json!({ "text": "Call" })).await;
    let task = id(&ana.board().await, "Call");
    let memo = Uuid::now_v7();
    let send = async |w: &World, body: Vec<u8>| {
        let request = Request::post(format!(
            "/v1/device/memos/{}?task={task}&recorded_at=1798134000&seconds=12&day={}",
            memo.simple(),
            day(0)
        ))
        .header("x-auth-user-id", w.user.to_string())
        .header("x-auth-email", "ana@example.com")
        .header("x-auth-permissions", "todos.device.*")
        .header("content-type", "audio/wav")
        .body(Body::from(body))
        .unwrap();
        let app = router(AppState::new(Config::defaults().unwrap(), w.db.clone()));
        app.oneshot(request).await.unwrap().status()
    };
    assert_eq!(send(&ana, b"RIFF".to_vec()).await, StatusCode::BAD_REQUEST);
    assert_eq!(
        send(&ana, wav(900_000)).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // Larger than any other request may be, and sent twice
    for _ in 0..2 {
        assert_eq!(send(&ana, wav(130_000)).await, StatusCode::NO_CONTENT);
    }
    // Somebody else's task: nothing is kept
    ben.act("todos.quick_add", json!({ "text": "Other" })).await;
    assert_eq!(send(&ben, wav(100)).await, StatusCode::NO_CONTENT);

    assert_eq!(ana.board().await["tasks"][0]["memos"], 1);
    let page = ana.screen(&format!("/todos/tasks/{task}")).await;
    assert!(page.contains("Today, 12 s"), "{page}");
    let path = format!("/v1/memos/{memo}");
    let get = async |w: &World| w.send("GET", &path, "todos.todos.*", None).await.0;
    assert_eq!(get(&ana).await, StatusCode::OK);
    assert_eq!(get(&ben).await, StatusCode::NOT_FOUND);
    ana.act("todos.memo.delete", json!({ "id": memo.to_string() }))
        .await;
    assert_eq!(get(&ana).await, StatusCode::NOT_FOUND);
}
