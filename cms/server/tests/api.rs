//! The CMS through its HTTP API, against a real Postgres (one database per test).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use cms::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
    seed,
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

fn member() -> Who {
    Who {
        id: Some(Uuid::now_v7()),
        permissions: "tiles.admin.*",
    }
}

fn editor() -> Who {
    Who {
        id: Some(Uuid::now_v7()),
        permissions: "cms.admin.*",
    }
}

fn config() -> Config {
    Config::defaults().unwrap()
}

fn app(pool: &PgPool) -> Router {
    router(AppState::new(config(), pool.clone()).unwrap())
}

async fn send(pool: &PgPool, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app(pool).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

fn with_identity(mut b: axum::http::request::Builder, who: &Who) -> axum::http::request::Builder {
    if let Some(id) = who.id {
        b = b
            .header("x-auth-user-id", id.to_string())
            .header("x-auth-email", "ana@example.com");
        if !who.permissions.is_empty() {
            b = b.header("x-auth-permissions", who.permissions);
        }
    }
    b
}

async fn get(pool: &PgPool, who: &Who, route: &str, bui: &str) -> (StatusCode, Value) {
    let b = with_identity(Request::get(format!("/v1/ui/screens{route}")), who)
        .header("baldosa-ui", bui)
        .header("baldosa-client", "web/0.1.0");
    send(pool, b.body(Body::empty()).unwrap()).await
}

async fn screen(pool: &PgPool, who: &Who, route: &str) -> Value {
    let (status, body) = get(pool, who, route, "1.2").await;
    assert_eq!(status, StatusCode::OK, "{route}: {body}");
    body
}

async fn act_raw(pool: &PgPool, who: &Who, action: &str, body: Value) -> (StatusCode, Value) {
    let b = with_identity(Request::post(format!("/v1/ui/actions/{action}")), who)
        .header("baldosa-ui", "1.2")
        .header("content-type", "application/json");
    send(pool, b.body(Body::from(body.to_string())).unwrap()).await
}

async fn act(pool: &PgPool, who: &Who, action: &str, body: Value) -> Value {
    let (status, result) = act_raw(pool, who, action, body).await;
    assert_eq!(status, StatusCode::OK, "{action}: {result}");
    assert_eq!(result["status"], "ok", "{action}: {result}");
    result
}

fn texts(v: &Value) -> String {
    v.to_string()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn seeded_content_is_public_and_mounted_with_the_hosts_route(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let report = seed::run(&pool, &config(), false).await.unwrap();
    assert_eq!(report.created, seed::SEED.len());
    // Again: nothing changes without --overwrite.
    assert_eq!(
        seed::run(&pool, &config(), false).await.unwrap().skipped,
        seed::SEED.len()
    );

    let home = screen(&pool, &VISITOR, "/").await;
    assert_eq!(home["presentation"], "root");
    assert_eq!(home["title"], "baldosa.app");
    let embed = home["body"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "embed")
        .expect("the home page embeds the blog");
    assert_eq!(embed["route"], "/blog");
    // A 1.1 client gets the embed's fallback instead.
    let (_, old) = get(&pool, &VISITOR, "/", "1.1").await;
    assert!(!texts(&old).contains(r#""type":"embed""#));
    assert!(
        old["body"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["type"] != "embed")
    );
    assert!(texts(&old).contains("Read the blog"));

    let blog = screen(&pool, &VISITOR, "/blog").await;
    let rows = blog["body"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .all(|r| r["action"]["route"].as_str().unwrap().starts_with("/blog/"))
    );
    let post = screen(&pool, &VISITOR, "/blog/hello-world").await;
    assert_eq!(post["id"], "cms_post");
    assert_eq!(post["route"], "/blog/hello-world");

    // Baldosa's /pages/listing/features, as the gateway rewrites it.
    let mounted = screen(&pool, &VISITOR, "/mounts/tiles/pages/listing/features").await;
    assert_eq!(mounted["route"], "/pages/listing/features");
    assert_eq!(mounted["title"], "What a listing gets you");
    // The fragment block was included in place.
    assert!(texts(&mounted).contains("A good tile is read from afar."));
    assert_eq!(
        mounted["toolbar"][0]["action"]["url"],
        "https://baldosa.app/tiles/pages/listing/features"
    );
    let tips = screen(&pool, &VISITOR, "/mounts/tiles/pages/blocks/listing-tips").await;
    assert_eq!(tips["id"], "cms_fragment");
    assert!(tips.get("toolbar").is_none());

    // Standalone in the CMS too; the site space is not mounted; unknown and malformed paths are 404.
    screen(&pool, &VISITOR, "/spaces/todos/help/quick-add").await;
    for missing in [
        "/mounts/site/pages/about",
        "/mounts/nope/pages/x",
        "/nope",
        "/Bad%20Path",
        "/blog/hello-world/x",
        "/blog?page=0",
    ] {
        let (status, _) = get(&pool, &VISITOR, missing, "1.2").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admin_needs_an_editor_role(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let (status, _) = get(&pool, &VISITOR, "/admin", "1.2").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = get(&pool, &member(), "/admin", "1.2").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let admin = Who {
        id: Some(Uuid::now_v7()),
        permissions: "*",
    };
    let home = screen(&pool, &admin, "/admin").await;
    assert_eq!(
        home["body"][0]["children"][0]["rows"]
            .as_array()
            .unwrap()
            .len(),
        4,
        "site, tiles, todos, messaging"
    );

    let body = json!({"space": "site", "kind": "page", "path": "x", "title": "X"});
    let (status, _) = act_raw(&pool, &VISITOR, "admin.page.create", body.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, refused) = act_raw(&pool, &member(), "admin.page.create", body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refused["status"], "error");
    assert_eq!(refused["code"], "forbidden");
    // One permission, one action: a publisher-only person cannot create pages.
    let publisher = Who {
        id: Some(Uuid::now_v7()),
        permissions: "cms.admin.view,cms.admin.page.publish",
    };
    screen(&pool, &publisher, "/admin").await;
    let (_, refused) = act_raw(&pool, &publisher, "admin.page.create", body.clone()).await;
    assert_eq!(refused["code"], "forbidden");
    let (status, _) = act_raw(&pool, &editor(), "admin.nope", body).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn editors_write_blocks_publish_and_restore(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let ed = editor();
    let created = act(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "tiles", "kind": "page", "path": "help/coins", "title": "Coins", "summary": ""}),
    )
    .await;
    let route = created["then"]["route"].as_str().unwrap().to_owned();
    let id = route.trim_start_matches("/admin/pages/").to_owned();

    // Taken and malformed paths are field errors.
    let (_, again) = act_raw(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "tiles", "kind": "page", "path": "help/coins", "title": "Again"}),
    )
    .await;
    assert_eq!(again["status"], "invalid");
    assert!(again["field_errors"]["path"].is_string());
    let (_, bad) = act_raw(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "site", "kind": "page", "path": "admin/x", "title": "X"}),
    )
    .await;
    assert_eq!(bad["status"], "invalid");

    // Not published yet: readers get 404.
    let (status, _) = get(&pool, &VISITOR, "/mounts/tiles/pages/help/coins", "1.2").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    act(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 1, "index": -1, "type": "markdown", "text": "# Coins\n\nOne a **day**."}),
    )
    .await;
    // A stale version is refused with an error banner, not saved.
    let (_, stale) = act_raw(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 1, "index": -1, "type": "markdown", "text": "late"}),
    )
    .await;
    assert_eq!(stale["status"], "error");
    assert_eq!(stale["code"], "stale");
    // BUI blocks are checked: forms and bad JSON are field errors.
    let (_, form) = act_raw(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 2, "index": -1, "type": "bui", "json": r#"{"type":"form","id":"f","children":[]}"#}),
    )
    .await;
    assert_eq!(form["status"], "invalid");
    assert!(form["field_errors"]["json"].is_string());
    act(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 2, "index": -1, "type": "bui", "json": r#"{"type":"divider"}"#}),
    )
    .await;
    act(
        &pool,
        &ed,
        "admin.block.move",
        json!({"id": id, "version": 3, "index": 1, "direction": "up"}),
    )
    .await;

    let editor_screen = screen(&pool, &ed, &route).await;
    assert_eq!(editor_screen["body"][0]["title"], "Draft");
    assert!(texts(&editor_screen).contains("1 · BUI component"));
    screen(&pool, &ed, &format!("{route}/blocks/0")).await;
    screen(&pool, &ed, &format!("{route}/blocks/new?type=fragment")).await;
    screen(&pool, &ed, &format!("{route}/details")).await;
    screen(&pool, &ed, &format!("{route}/preview")).await;

    let published = act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": id, "version": 4}),
    )
    .await;
    assert_eq!(published["toast"]["text"], "Published revision 1");
    let live = screen(&pool, &VISITOR, "/mounts/tiles/pages/help/coins").await;
    assert_eq!(live["body"][0]["type"], "divider");
    assert_eq!(live["body"][1]["text"], "Coins");

    // Edit the draft: readers still see revision 1 until it is published again.
    act(
        &pool,
        &ed,
        "admin.block.delete",
        json!({"id": id, "version": 4, "index": 0}),
    )
    .await;
    let live = screen(&pool, &VISITOR, "/mounts/tiles/pages/help/coins").await;
    assert_eq!(live["body"][0]["type"], "divider");
    act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": id, "version": 5}),
    )
    .await;

    // Restore revision 1 to the draft and publish it as revision 3.
    let revisions = screen(&pool, &ed, &format!("{route}/revisions")).await;
    let rows = revisions["body"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let first = rows[1]["action"]["route"].as_str().unwrap();
    let rev_id = first.trim_start_matches("/admin/revisions/");
    screen(&pool, &ed, first).await;
    act(
        &pool,
        &ed,
        "admin.revision.restore",
        json!({"revision": rev_id, "version": 5}),
    )
    .await;
    act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": id, "version": 6}),
    )
    .await;
    let live = screen(&pool, &VISITOR, "/mounts/tiles/pages/help/coins").await;
    assert_eq!(live["body"][0]["type"], "divider");

    act(&pool, &ed, "admin.page.unpublish", json!({"id": id})).await;
    let (status, _) = get(&pool, &VISITOR, "/mounts/tiles/pages/help/coins", "1.2").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let deleted = act(&pool, &ed, "admin.page.delete", json!({"id": id})).await;
    assert_eq!(deleted["then"]["route"], "/admin/spaces/tiles");
    let (status, _) = get(&pool, &ed, &route, "1.2").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let home = screen(&pool, &ed, "/admin").await;
    assert!(texts(&home).contains("Deleted tiles/help/coins"));
}

/// The admin site asks the CMS for its section (ADR-0024): editors get it, others a 403, visitors 401.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_admin_section_is_for_editors(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let get = |who: Who| {
        let b = with_identity(Request::get("/v1/admin"), &who);
        send(&pool, b.body(Body::empty()).unwrap())
    };
    let (status, body) = get(editor()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["app"], "cms");
    assert_eq!(body["entries"][0]["route"], "/admin");
    assert_eq!(get(member()).await.0, StatusCode::FORBIDDEN);
    assert_eq!(get(VISITOR).await.0, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn page_changes_are_published_on_the_bus(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let ed = editor();
    let r = act(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "site", "kind": "page", "path": "events-test", "title": "T", "summary": ""}),
    )
    .await;
    let page = r["then"]["route"]
        .as_str()
        .unwrap()
        .trim_start_matches("/admin/pages/")
        .to_owned();
    act(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": page, "version": 1, "index": -1, "type": "markdown", "text": "Hi"}),
    )
    .await;
    act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": page, "version": 2}),
    )
    .await;
    act(&pool, &ed, "admin.page.unpublish", json!({"id": page})).await;
    act(&pool, &ed, "admin.page.delete", json!({"id": page})).await;
    let topics: Vec<String> = sqlx::query_scalar(
        "SELECT topic FROM bus.messages WHERE topic LIKE 'cms.page.%' ORDER BY published_at, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        topics,
        [
            "cms.page.created",
            "cms.page.updated",
            "cms.page.published",
            "cms.page.unpublished",
            "cms.page.deleted"
        ]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn message_wording_is_seeded_and_edited_by_editors(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let state = AppState::new(config(), pool.clone()).unwrap();
    let r = seed::copies(&state, false).await.unwrap();
    assert_eq!((r.created, r.skipped), (seed::COPY.len(), 0));
    let r = seed::copies(&state, false).await.unwrap();
    assert_eq!((r.created, r.skipped), (0, seed::COPY.len()));

    // Owned by nobody, named for Messaging, and every field is in the event.
    let (id, owner): (Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT id, owner_id FROM documents WHERE external_ref = 'message:platform.invitation'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner, None);
    let saved = |version: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Value>(
                "SELECT payload FROM bus.messages
                 WHERE topic = 'cms.document.saved' AND payload->>'document_id' = $1
                   AND (payload->>'version')::int = $2",
            )
            .bind(id.to_string())
            .bind(version)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let p = saved(1).await;
    assert_eq!(p["external_ref"], "message:platform.invitation");
    assert_eq!(p["owner_id"], Value::Null);
    assert_eq!(p["template"], "messaging.copy");
    assert_eq!(p["projection"]["inbox_title"], "Welcome to baldosa.app");
    assert!(
        p["projection"]["email_body"]
            .as_str()
            .unwrap()
            .contains("{{inviter}}")
    );

    // Editors see, create and edit them in the admin screens.
    let ed = editor();
    let list = screen(&pool, &ed, "/admin/documents?template=messaging.copy").await;
    assert!(texts(&list).contains("/admin/documents/new/messaging.copy"));
    assert!(texts(&list).contains("message:platform.invitation"));
    let detail = screen(&pool, &ed, &format!("/admin/documents/{id}")).await;
    assert!(texts(&detail).contains(&format!("/admin/documents/{id}/edit")));
    let edit = screen(&pool, &ed, &format!("/admin/documents/{id}/edit")).await;
    assert!(texts(&edit).contains("admin.document.save"));
    let new = screen(&pool, &ed, "/admin/documents/new/messaging.copy").await;
    assert!(texts(&new).contains("external_ref"));
    let (status, _) = get(&pool, &ed, "/admin/documents/new/tiles.ad", "1.2").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let r = act(
        &pool,
        &ed,
        "admin.document.save",
        json!({"id": id, "version": 1, "inbox_title": "Welcome!", "inbox_body": "Hi {{inviter}}."}),
    )
    .await;
    assert_eq!(r["toast"]["text"], "Saved.");
    let p = saved(2).await;
    assert_eq!(p["projection"]["inbox_title"], "Welcome!");
    assert_eq!(p["external_ref"], "message:platform.invitation");
    let (_, stale) = act_raw(
        &pool,
        &ed,
        "admin.document.save",
        json!({"id": id, "version": 1, "inbox_title": "Again"}),
    )
    .await;
    assert_eq!(stale["code"], "stale", "{stale}");

    let (_, dup) = act_raw(
        &pool,
        &ed,
        "admin.document.create",
        json!({"template": "messaging.copy", "external_ref": "message:platform.invitation", "inbox_title": "T"}),
    )
    .await;
    assert_eq!(dup["status"], "invalid", "{dup}");
    assert!(texts(&dup).contains("external_ref"));
    let r = act(
        &pool,
        &ed,
        "admin.document.create",
        json!({"template": "messaging.copy", "external_ref": "message:test.hello", "inbox_title": "Hello"}),
    )
    .await;
    assert!(
        r["then"]["route"]
            .as_str()
            .unwrap()
            .starts_with("/admin/documents/")
    );
    let (status, _) = act_raw(
        &pool,
        &ed,
        "admin.document.create",
        json!({"template": "tiles.ad", "title": "No"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Members don't get the actions.
    let (_, refused) = act_raw(
        &pool,
        &member(),
        "admin.document.create",
        json!({"template": "messaging.copy", "inbox_title": "No"}),
    )
    .await;
    assert_ne!(refused["status"], "ok", "{refused}");

    // --overwrite brings back the file's wording as the next version.
    let r = seed::copies(&state, true).await.unwrap();
    assert_eq!(r.updated, seed::COPY.len());
    let p = saved(3).await;
    assert_eq!(p["projection"]["inbox_title"], "Welcome to baldosa.app");
}

/// A résumé-like page (cms/docs/shared-pages-and-print.md §2): `entry` and `tags` blocks, an A4
/// layout that is drafted, published and restored with the blocks, and a `document` only for BUI 1.3.
#[sqlx::test(migrator = "MIGRATOR")]
async fn pages_print_as_a4_documents(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let ed = editor();
    let created = act(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "site", "kind": "page", "path": "cv", "title": "CV", "summary": ""}),
    )
    .await;
    let route = created["then"]["route"].as_str().unwrap().to_owned();
    let id = route.trim_start_matches("/admin/pages/").to_owned();
    act(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 1, "index": -1, "type": "entry", "title": "Staff engineer",
               "org": "Acme", "place": "Lisbon", "start": "2021", "end": "now",
               "body": "- Shipped things\n- Mentored people"}),
    )
    .await;
    act(
        &pool,
        &ed,
        "admin.block.save",
        json!({"id": id, "version": 2, "index": -1, "type": "tags", "label": "Languages",
               "items": "Go, Python\nRust"}),
    )
    .await;
    // An entry needs a title; tags need items.
    for (body, field) in [
        (json!({"type": "entry", "title": " "}), "title"),
        (json!({"type": "tags", "items": " , "}), "items"),
    ] {
        let mut body = body;
        body["id"] = json!(id);
        body["version"] = json!(3);
        body["index"] = json!(-1);
        let (_, refused) = act_raw(&pool, &ed, "admin.block.save", body).await;
        assert_eq!(refused["status"], "invalid");
        assert!(refused["field_errors"][field].is_string(), "{refused}");
    }
    screen(&pool, &ed, &format!("{route}/blocks/0")).await;
    screen(&pool, &ed, &format!("{route}/blocks/new?type=tags")).await;

    // The details form sets the layout; a bad file name is a field error.
    let details = |version: i64, print: &str, file_name: &str| {
        json!({"id": id, "version": version, "kind": "page", "path": "cv", "title": "CV",
               "summary": "", "print": print, "look": "paper", "file_name": file_name})
    };
    let (_, bad) = act_raw(&pool, &ed, "admin.page.update", details(3, "a4", "a\u{7}b")).await;
    assert_eq!(bad["status"], "invalid");
    assert!(bad["field_errors"]["file_name"].is_string());
    act(
        &pool,
        &ed,
        "admin.page.update",
        details(3, "a4", "Ana – CV"),
    )
    .await;
    let form = screen(&pool, &ed, &format!("{route}/details")).await;
    assert!(texts(&form).contains("Ana – CV"));

    // The draft preview prints already; its notice moves to the title.
    let (_, preview) = get(&pool, &ed, &format!("{route}/preview"), "1.3").await;
    assert_eq!(preview["document"]["file_name"], "Ana – CV");
    assert_eq!(preview["title"], "Preview: CV");
    assert_eq!(preview["body"][0]["type"], "vstack");

    act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": id, "version": 4}),
    )
    .await;
    let (status, live) = get(&pool, &VISITOR, "/cv", "1.3").await;
    assert_eq!(status, StatusCode::OK, "{live}");
    assert_eq!(
        live["document"],
        json!({"paper": "a4", "look": "paper", "file_name": "Ana – CV"})
    );
    let toolbar = texts(&live["toolbar"]);
    assert!(toolbar.contains(r#""type":"print""#), "{toolbar}");
    // The entry: title and "Acme · Lisbon" on the left, the dates on the right, then the bullets.
    let entry = &live["body"][0];
    let head = &entry["children"][0]["children"];
    assert_eq!(head[0]["children"][0]["text"], "Staff engineer");
    assert_eq!(head[0]["children"][1]["text"], "Acme · Lisbon");
    assert_eq!(head[1]["type"], "spacer");
    assert_eq!(head[2]["text"], "2021 – now");
    assert!(texts(&entry["children"][1]).contains("Shipped things"));
    // The tags: the label, then a badge per item, wrapping.
    let tags = &live["body"][1];
    assert_eq!(tags["wrap"], true);
    assert_eq!(tags["children"][0]["text"], "Languages");
    assert_eq!(tags["children"][3]["text"], "Rust");

    // Clients below 1.3 get neither the document nor the print button.
    let (_, old) = get(&pool, &VISITOR, "/cv", "1.2").await;
    assert!(old.get("document").is_none());
    assert!(!texts(&old).contains(r#""type":"print""#));

    // Back to a web page, published; restoring revision 1 brings the layout back with the blocks.
    act(&pool, &ed, "admin.page.update", details(4, "web", "")).await;
    act(
        &pool,
        &ed,
        "admin.page.publish",
        json!({"id": id, "version": 5}),
    )
    .await;
    let (_, live) = get(&pool, &VISITOR, "/cv", "1.3").await;
    assert!(live.get("document").is_none());
    let revisions = screen(&pool, &ed, &format!("{route}/revisions")).await;
    let first = revisions["body"][0]["rows"][1]["action"]["route"]
        .as_str()
        .unwrap()
        .trim_start_matches("/admin/revisions/")
        .to_owned();
    act(
        &pool,
        &ed,
        "admin.revision.restore",
        json!({"revision": first, "version": 5}),
    )
    .await;
    let (_, preview) = get(&pool, &ed, &format!("{route}/preview"), "1.3").await;
    assert_eq!(preview["document"]["file_name"], "Ana – CV");
    // A block edit keeps the layout.
    act(
        &pool,
        &ed,
        "admin.block.move",
        json!({"id": id, "version": 6, "index": 1, "direction": "up"}),
    )
    .await;
    let (_, preview) = get(&pool, &ed, &format!("{route}/preview"), "1.3").await;
    assert_eq!(preview["document"]["look"], "paper");
}

/// No users table (ADR-0037): a request with headers alone works, and other people's names on screens
/// come from the people cache, which identity's events keep.
#[sqlx::test(migrator = "MIGRATOR")]
async fn other_peoples_names_come_from_the_people_cache(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let state = AppState::new(config(), pool.clone()).unwrap();
    let bus = cms::jobs::build(
        pool.clone(),
        state.config.clone(),
        state.templates.clone(),
        state.buckets.clone(),
    )
    .await
    .unwrap();
    // Ana edits a page (her headers name her); Ben, another editor, opens it.
    let ana = editor();
    let ben = editor();
    let created = act(
        &pool,
        &ana,
        "admin.page.create",
        json!({"space": "tiles", "kind": "page", "path": "help/names", "title": "Names", "summary": ""}),
    )
    .await;
    let route = created["then"]["route"].as_str().unwrap().to_owned();
    assert!(texts(&screen(&pool, &ben, &route).await).contains("ana@example.com"));

    // Identity says Ana changed her email: Ben sees the new one.
    let mut c = pool.acquire().await.unwrap();
    let ana_id = ana.id.unwrap();
    bus::Publisher::new("identity", config().limits.bus)
        .publish(
            &mut c,
            bus::Message::new(
                "identity.user.updated",
                json!({ "user_id": ana_id, "profile": {
                    "email": "ana.p@example.com", "name": "Ana", "picture": null, "status": "active"
                }}),
            )
            .key(ana_id.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    assert!(bus.drain().await.unwrap() >= 1);
    let page = texts(&screen(&pool, &ben, &route).await);
    assert!(page.contains("ana.p@example.com"), "{page}");
}

/// A client with the `editor` island gets the page as one text; it saves while people write, and publishing
/// takes what is on the screen.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_page_is_edited_as_one_text(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let ed = editor();
    let created = act(
        &pool,
        &ed,
        "admin.page.create",
        json!({"space": "tiles", "kind": "page", "path": "help/coins", "title": "Coins"}),
    )
    .await;
    let route = created["then"]["route"].as_str().unwrap().to_owned();
    let id = route.trim_start_matches("/admin/pages/").to_owned();
    let save = |version: i64, body: &str| json!({"id": id, "version": version, "body": body});

    let text = "# Coins\n\nOne a **day**, with `code` and ~~less~~.\n\n```tags\n{\"items\":[\"a\",\"b\"],\"label\":\"Kinds\"}\n```\n\nThe end.";
    let saved = act(&pool, &ed, "admin.page.body", save(1, text)).await;
    assert_eq!(saved["values"], json!({"version": 2}));
    assert!(saved.get("toast").is_none(), "autosave is quiet: {saved}");
    // The same text again is not a new version; another spelling comes back as it is kept.
    let same = act(&pool, &ed, "admin.page.body", save(2, text)).await;
    assert_eq!(same["values"], json!({"version": 2}));
    let spelled = act(
        &pool,
        &ed,
        "admin.page.body",
        save(2, &format!("{text}\n\n")),
    )
    .await;
    assert_eq!(spelled["values"], json!({"version": 2, "body": text}));

    // Someone else's version, and blocks that are wrong.
    let (_, stale) = act_raw(&pool, &ed, "admin.page.body", save(1, "late")).await;
    assert_eq!(stale["code"], "stale");
    let (_, bad) = act_raw(
        &pool,
        &ed,
        "admin.page.body",
        save(2, "```tags\n{\"items\":[]}\n```"),
    )
    .await;
    assert_eq!(
        bad["field_errors"]["body"], "Tags: Add at least one item.",
        "{bad}"
    );

    // The screen, for a client with the island: the text, the blocks people may add, and uploads.
    let with_island = |route: &str| {
        let b = with_identity(Request::get(format!("/v1/ui/screens{route}")), &ed)
            .header("baldosa-ui", "1.5")
            .header("baldosa-client", "web/0.1.0")
            .header("baldosa-islands", "editor");
        send(&pool, b.body(Body::empty()).unwrap())
    };
    let (_, page) = with_island(&route).await;
    let form = page["body"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "form")
        .unwrap();
    let props = &form["children"][2]["props"];
    assert_eq!(props["value"], text);
    assert_eq!(props["autosave"]["action_id"], "admin.page.body");
    assert_eq!(props["images"]["endpoint"], "/v1/media");
    let kinds: Vec<&str> = props["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["entry", "tags", "fragment", "bui"]);

    // Publishing saves first what is not saved yet, in one step.
    let published = act(
        &pool,
        &ed,
        "admin.page.publish",
        save(2, "Changed just now."),
    )
    .await;
    assert_eq!(published["values"], json!({"version": 3}));
    let live = screen(&pool, &VISITOR, "/mounts/tiles/pages/help/coins").await;
    assert_eq!(
        live["body"][0]["spans"][0]["text"], "Changed just now.",
        "{live}"
    );
    // Nothing new: no second revision.
    let again = act(
        &pool,
        &ed,
        "admin.page.publish",
        save(3, "Changed just now."),
    )
    .await;
    assert_eq!(again["toast"]["text"], "Readers already see this");
    let revisions = screen(&pool, &ed, &format!("{route}/revisions")).await;
    assert_eq!(revisions["body"][0]["rows"].as_array().unwrap().len(), 1);

    // Saves of one sitting are one entry in the recent changes.
    for (v, t) in [(3, "a"), (4, "b"), (5, "c")] {
        act(&pool, &ed, "admin.page.body", save(v, t)).await;
    }
    let edits =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log WHERE action = 'page.body'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(edits, 2, "one before publishing, one after");
    // An empty page is a page without blocks.
    act(&pool, &ed, "admin.page.body", save(6, "")).await;
    let blocks: Value = sqlx::query_scalar("SELECT blocks FROM pages WHERE path = 'help/coins'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(blocks, json!([]));
}

/// Pictures for pages: the CMS's own upload endpoints, for editors only, keeping the picture's shape.
#[sqlx::test(migrator = "MIGRATOR")]
async fn editors_upload_pictures_for_pages(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let post = |who: Who, path: String, body: Value| {
        let b = with_identity(Request::post(path), &who).header("content-type", "application/json");
        send(&pool, b.body(Body::from(body.to_string())).unwrap())
    };
    let slot = json!({"content_type": "image/png", "size_bytes": 1000});
    let uploads = "/v1/media/uploads".to_owned();
    let (status, _) = post(VISITOR, uploads.clone(), slot.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = post(member(), uploads.clone(), slot.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let ed = editor();
    let (status, up) = post(ed.clone(), uploads, slot).await;
    assert_eq!(status, StatusCode::CREATED, "{up}");
    assert!(up["put_url"].as_str().unwrap().contains("cms/incoming/"));
    // A picture in its own shape has no crop.
    let (status, _) = post(
        ed,
        format!(
            "/v1/media/uploads/{}/complete",
            up["upload_id"].as_str().unwrap()
        ),
        json!({"shape": "original", "crop": {"x": 0, "y": 0, "size": 300}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// ADR-0070: what a deleted account owned goes, its pictures at the next clean-up; other people's stays.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deleted_account_takes_its_documents_with_it(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let state = AppState::new(config(), pool.clone()).unwrap();
    let bus = cms::jobs::build(
        pool.clone(),
        state.config.clone(),
        state.templates.clone(),
        state.buckets.clone(),
    )
    .await
    .unwrap();
    let (ana, ben) = (Uuid::now_v7(), Uuid::now_v7());
    for owner in [ana, ben] {
        let upload = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO documents (id, template, space, owner_id, data) VALUES ($1, 'tiles.ad', 'tiles', $2, '{}')",
        )
        .bind(Uuid::now_v7())
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO uploads (id, owner_id, content_type, declared_bytes, expires_at) VALUES ($1, $2, 'image/png', 10, now())",
        )
        .bind(upload)
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO images (id, owner_id, upload_id) VALUES ($1, $2, $3)")
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(upload)
            .execute(&pool)
            .await
            .unwrap();
    }
    let mut c = pool.acquire().await.unwrap();
    bus::Publisher::new("identity", config().limits.bus)
        .publish(
            &mut c,
            bus::Message::new("identity.user.erased", json!({ "user_id": ana }))
                .key(ana.to_string()),
        )
        .await
        .unwrap();
    drop(c);
    bus.drain().await.unwrap();
    let owners: Vec<Uuid> = sqlx::query_scalar("SELECT owner_id FROM documents")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(owners, [ben]);
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bus.messages WHERE topic = 'cms.document.deleted'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(told, 1);
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT owner_id FROM images WHERE created_at < now() - interval '1 year'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(due, [ana]);
}
