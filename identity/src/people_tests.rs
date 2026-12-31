//! People before sign-in (ADR-0031) against a real database: the internal API, the first sign-in
//! claiming the row, erasure, the admin site's Add and Erase, and people's events on the bus.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::flow_tests::{
    Harness, admin_action, admin_req, browser_sign_in, harness, send, user_id,
};

const SECRET: &str = "dev-tiles-service-secret";

fn internal(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    let b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {SECRET}"));
    match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

/// Baldosa may create and list people in these tests.
async fn people_harness(db: PgPool) -> Harness {
    harness(db, |c| {
        let b = c.apps.get_mut("tiles").unwrap();
        b.create_people = true;
        b.list_people = true;
    })
    .await
}

/// Topics published so far, oldest first (the bus's tables are read at run time, not compile-checked:
/// they are not in identity's offline cache).
async fn topics(db: &PgPool) -> Vec<(String, Value)> {
    sqlx::query_as::<_, (String, Value)>(
        "SELECT topic, payload FROM bus.messages ORDER BY published_at, id",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

async fn create(h: &Harness, body: Value) -> (StatusCode, Value) {
    let r = send(&h.internal, internal("POST", "/internal/users", Some(body))).await;
    (
        r.status,
        serde_json::from_str(&r.body).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn apps_create_people_who_later_claim_their_account(db: PgPool) {
    // Without create_people, nothing.
    let plain = harness(db.clone(), |_| {}).await;
    let (status, _) = create(
        &plain,
        json!({ "email": "ana@example.com", "origin": "invited" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let h = people_harness(db.clone()).await;
    let inviter = browser_sign_in(&h, "ben").await;
    assert!(!inviter.is_empty());
    let ben = user_id(&db, "ben@example.com").await;

    // Bad input is refused with a reason.
    for (body, want) in [
        (
            json!({ "email": "not an email", "origin": "invited" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "email": "ana@example.com", "origin": "sign_in" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "email": "ana@example.com", "origin": "invited", "on_behalf_of": uuid::Uuid::now_v7() }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "email": "ana@example.com", "origin": "invited", "phone": "+44" }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        assert_eq!(create(&h, body.clone()).await.0, want, "{body}");
    }

    // Created once; the same email in another case is the same person.
    let (status, first) = create(
        &h,
        json!({ "email": " Ana@Example.com ", "name": "Ana", "origin": "invited", "on_behalf_of": ben }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(first["created"], true);
    assert_eq!(first["signed_in"], false);
    let id = first["id"].as_str().unwrap().to_owned();
    let (status, again) = create(
        &h,
        json!({ "email": "ana@example.com", "origin": "invited" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["id"], first["id"]);
    assert_eq!(again["created"], false);

    // Someone who signed in is found, not created.
    let (status, existing) = create(
        &h,
        json!({ "email": "ben@example.com", "origin": "invited" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(existing["id"], ben.to_string());
    assert_eq!(existing["signed_in"], true);

    // The profile says they never signed in; they have the default roles.
    let me = send(
        &h.internal,
        internal("GET", &format!("/internal/users/{id}"), None),
    )
    .await;
    let me: Value = serde_json::from_str(&me.body).unwrap();
    assert_eq!(me["origin"], "invited");
    assert_eq!(me["first_sign_in_at"], Value::Null);
    assert_eq!(me["email_verified"], false);
    assert_eq!(me["roles"], json!(["member"]));

    // Listing: ids only, filtered, paged.
    let page = send(
        &h.internal,
        internal("GET", "/internal/users?signed_in=false", None),
    )
    .await;
    let page: Value = serde_json::from_str(&page.body).unwrap();
    assert_eq!(page["ids"], json!([id]));
    assert_eq!(page["next"], Value::Null);
    let one = send(
        &h.internal,
        internal("GET", "/internal/users?limit=1", None),
    )
    .await;
    let one: Value = serde_json::from_str(&one.body).unwrap();
    assert_eq!(one["ids"].as_array().unwrap().len(), 1);
    assert_eq!(one["next"], one["ids"][0]);
    assert!(!one.to_string().contains('@'), "never emails");
    let invited = send(
        &h.internal,
        internal("GET", "/internal/users?origin=invited", None),
    )
    .await;
    let invited: Value = serde_json::from_str(&invited.body).unwrap();
    assert_eq!(invited["ids"], json!([id]));
    let imported = send(
        &h.internal,
        internal("GET", "/internal/users?origin=imported", None),
    )
    .await;
    let imported: Value = serde_json::from_str(&imported.body).unwrap();
    assert_eq!(imported["ids"], json!([]));
    let after = one["next"].as_str().unwrap();
    let rest = send(
        &h.internal,
        internal(
            "GET",
            &format!("/internal/users?limit=1&after={after}"),
            None,
        ),
    )
    .await;
    let rest: Value = serde_json::from_str(&rest.body).unwrap();
    assert_ne!(rest["ids"][0], one["ids"][0]);
    let refused = send(&plain.internal, internal("GET", "/internal/users", None)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    // Ana signs in with Google: the same id, now verified, with a first sign-in.
    browser_sign_in(&h, "ana").await;
    assert_eq!(user_id(&db, "ana@example.com").await.to_string(), id);
    let me = send(
        &h.internal,
        internal("GET", &format!("/internal/users/{id}"), None),
    )
    .await;
    let me: Value = serde_json::from_str(&me.body).unwrap();
    assert_eq!(me["email_verified"], true);
    assert_ne!(me["first_sign_in_at"], Value::Null);
    assert_eq!(me["origin"], "invited", "the origin is kept for reporting");
    assert_eq!(me["name"], "ana Pérez", "the provider's name wins");

    // Signing in again is not a first sign-in.
    browser_sign_in(&h, "ana").await;

    let events: Vec<(String, Value)> = topics(&db).await;
    let names: Vec<&str> = events.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        names,
        [
            "identity.user.created",
            "identity.user.created",
            "identity.user.first_sign_in"
        ],
        "ben signed in, ana was created, ana signed in"
    );
    assert_eq!(events[0].1["origin"], "sign_in");
    assert_eq!(events[0].1["signed_in"], true);
    assert_eq!(events[1].1["user_id"], id);
    assert_eq!(events[1].1["origin"], "invited");
    assert_eq!(events[1].1["created_by_app"], "tiles");
    assert_eq!(events[1].1["created_by_user"], ben.to_string());
    assert_eq!(events[2].1["user_id"], id);
    assert_eq!(events[2].1["origin"], "invited");
    // Every event carries the person as they are after it (ADR-0037).
    assert_eq!(events[1].1["profile"]["email"], "Ana@Example.com");
    assert_eq!(events[2].1["profile"]["name"], "ana Pérez");
    assert_eq!(events[2].1["profile"]["status"], "active");
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn creating_people_is_capped_per_app_and_day(db: PgPool) {
    let h = harness(db.clone(), |c| {
        c.apps.get_mut("tiles").unwrap().create_people = true;
        c.limits.people_created_per_app_per_day = 2;
    })
    .await;
    for n in 0..2 {
        let (status, _) = create(
            &h,
            json!({ "email": format!("p{n}@example.com"), "origin": "imported" }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let (status, body) = create(
        &h,
        json!({ "email": "p2@example.com", "origin": "imported" }),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    // Finding someone who exists is not creating.
    let (status, _) = create(
        &h,
        json!({ "email": "p0@example.com", "origin": "imported" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn only_people_who_never_signed_in_are_erased(db: PgPool) {
    let h = people_harness(db.clone()).await;
    browser_sign_in(&h, "ben").await;
    let ben = user_id(&db, "ben@example.com").await;
    let (_, ana) = create(
        &h,
        json!({ "email": "ana@example.com", "origin": "invited" }),
    )
    .await;
    let ana: uuid::Uuid = ana["id"].as_str().unwrap().parse().unwrap();
    let publisher = &h.state.publisher;
    assert!(!crate::people::erase(&db, publisher, ben).await.unwrap());
    assert!(crate::people::erase(&db, publisher, ana).await.unwrap());
    assert!(crate::repo::user_by_id(&db, ana).await.unwrap().is_none());
    assert!(!crate::people::erase(&db, publisher, ana).await.unwrap());
    let last = topics(&db).await.pop().unwrap();
    assert_eq!(
        last,
        ("identity.user.erased".to_owned(), json!({ "user_id": ana }))
    );

    // The schedule erases people created longer ago than the configured days.
    let (_, old) = create(
        &h,
        json!({ "email": "old@example.com", "origin": "imported" }),
    )
    .await;
    let (_, new) = create(
        &h,
        json!({ "email": "new@example.com", "origin": "imported" }),
    )
    .await;
    sqlx::query("UPDATE users SET created_at = now() - interval '400 days' WHERE lower(email) = 'old@example.com'")
        .execute(&db)
        .await
        .unwrap();
    let bus = crate::jobs::build(db.clone(), h.state.config.clone())
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    publisher
        .publish(&mut tx, bus::Message::new(crate::jobs::ERASE, json!({})))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    bus.drain().await.unwrap();
    let gone = |v: &Value| v["id"].as_str().unwrap().parse::<uuid::Uuid>().unwrap();
    assert!(
        crate::repo::user_by_id(&db, gone(&old))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        crate::repo::user_by_id(&db, gone(&new))
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn admins_add_and_erase_people_who_never_signed_in(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    let boss = browser_sign_in(&h, "boss").await;
    let ana = browser_sign_in(&h, "ana").await;
    crate::repo::grant_role(&db, "boss@example.com", "platform.admin", "test")
        .await
        .unwrap()
        .unwrap();
    let get = |uri: &str, s: &str| admin_req("GET", uri, Some(s), None);

    // The sheet and the action need platform.admin.
    let sheet = send(
        &h.public,
        get("/auth/admin/v1/ui/screens/admin/people/invite", &boss),
    )
    .await;
    assert_eq!(sheet.status, StatusCode::OK, "{}", sheet.body);
    assert!(sheet.body.contains("admin.person.invite"));
    assert_eq!(
        send(
            &h.public,
            get("/auth/admin/v1/ui/screens/admin/people/invite", &ana)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    let bad = admin_action(&h, &boss, "admin.person.invite", json!({ "email": "nope" })).await;
    assert_eq!(bad["status"], "invalid", "{bad}");
    let ok = admin_action(
        &h,
        &boss,
        "admin.person.invite",
        json!({ "email": "cat@example.com", "name": "Cat" }),
    )
    .await;
    assert_eq!(ok["status"], "ok", "{ok}");
    let cat = user_id(&db, "cat@example.com").await;
    let boss_id = user_id(&db, "boss@example.com").await;
    let row = crate::repo::user_by_id(&db, cat).await.unwrap().unwrap();
    assert_eq!(row.origin, "invited");
    assert!(row.first_sign_in_at.is_none());
    let by: Option<uuid::Uuid> =
        sqlx::query_scalar("SELECT created_by_user FROM users WHERE id = $1")
            .bind(cat)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(by, Some(boss_id));

    // Shown as not signed in yet, with Erase; someone who signed in has no Erase.
    let people = send(
        &h.public,
        get("/auth/admin/v1/ui/screens/admin/people", &boss),
    )
    .await;
    assert!(people.body.contains("Not signed in yet"));
    let page = send(
        &h.public,
        get(
            &format!("/auth/admin/v1/ui/screens/admin/people/{cat}"),
            &boss,
        ),
    )
    .await;
    assert!(page.body.contains("admin.person.erase"), "{}", page.body);
    let ana_id = user_id(&db, "ana@example.com").await;
    let ana_page = send(
        &h.public,
        get(
            &format!("/auth/admin/v1/ui/screens/admin/people/{ana_id}"),
            &boss,
        ),
    )
    .await;
    assert!(!ana_page.body.contains("admin.person.erase"));
    let refused = admin_action(
        &h,
        &boss,
        "admin.person.erase",
        json!({ "id": ana_id.to_string() }),
    )
    .await;
    assert_eq!(refused["status"], "error");

    let erased = admin_action(
        &h,
        &boss,
        "admin.person.erase",
        json!({ "id": cat.to_string() }),
    )
    .await;
    assert_eq!(erased["status"], "ok", "{erased}");
    assert!(crate::repo::user_by_id(&db, cat).await.unwrap().is_none());
    let audit: Vec<String> = sqlx::query_scalar("SELECT action FROM admin_audit ORDER BY id")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(audit, ["person.invite", "person.erase"]);

    // The bus's screens are the bus app's (ADR-0034), not this section's.
    let bus = send(&h.public, get("/auth/admin/v1/ui/screens/admin/bus", &boss)).await;
    assert_eq!(bus.status, StatusCode::NOT_FOUND, "{}", bus.body);
    let section = send(&h.public, get("/auth/admin/v1/admin", &boss)).await;
    assert!(!section.body.contains("/admin/bus"));
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn people_events_go_on_the_one_bus_in_order(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    browser_sign_in(&h, "ana").await;
    let ana = user_id(&db, "ana@example.com").await;
    crate::repo::set_status_by_email(&db, &h.state.publisher, "ana@example.com", "suspended")
        .await
        .unwrap();

    // Identity's own topics, keyed by the person, so a subscriber in any app sees them in order.
    let events: Vec<(String, Option<String>, Value)> = sqlx::query_as(
        "SELECT topic, key, payload FROM bus.messages WHERE app = 'identity' ORDER BY published_at",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let topics: Vec<_> = events.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(topics, ["identity.user.created", "identity.user.suspended"]);
    assert!(
        events
            .iter()
            .all(|e| e.1.as_deref() == Some(ana.to_string().as_str()))
    );
    assert_eq!(events[0].2["user_id"], ana.to_string());
    assert_eq!(events[1].2["profile"]["status"], "suspended");
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn a_sign_in_that_changes_the_profile_is_published(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    browser_sign_in(&h, "ana").await;
    let ana = user_id(&db, "ana@example.com").await;
    // The same sign-in again changes nothing.
    browser_sign_in(&h, "ana").await;
    // The provider's name differs from the stored one: the next sign-in brings it back and says so.
    sqlx::query("UPDATE users SET name = 'Old name' WHERE id = $1")
        .bind(ana)
        .execute(&db)
        .await
        .unwrap();
    browser_sign_in(&h, "ana").await;
    let events = topics(&db).await;
    let names: Vec<&str> = events.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(names, ["identity.user.created", "identity.user.updated"]);
    assert_eq!(events[1].1["user_id"], ana.to_string());
    assert_eq!(events[1].1["profile"]["name"], "ana Pérez");
    assert_eq!(events[1].1["profile"]["email"], "ana@example.com");
}

/// Sessions an app opens for its devices (ADR-0049): only with `device_sessions`, only its own, good for
/// its own API, and gone at once when ended.
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn apps_open_sessions_on_their_devices(db: PgPool) {
    let plain = harness(db.clone(), |_| {}).await;
    browser_sign_in(&plain, "ana").await;
    let ana = user_id(&db, "ana@example.com").await;
    let ask = json!({ "user_id": ana, "label": "mosaic 9d98" });
    let r = send(
        &plain.internal,
        internal("POST", "/internal/sessions", Some(ask.clone())),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    let h = harness(db.clone(), |c| {
        c.apps.get_mut("tiles").unwrap().device_sessions = true;
        let todos = c.apps.get_mut("todos").unwrap();
        todos.device_sessions = true;
        todos.service_secret = "another-secret".into();
        todos.device_permissions = Vec::new();
    })
    .await;
    let nobody = json!({ "user_id": uuid::Uuid::now_v7(), "label": "x" });
    let r = send(
        &h.internal,
        internal("POST", "/internal/sessions", Some(nobody)),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let r = send(
        &h.internal,
        internal("POST", "/internal/sessions", Some(ask)),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let session: Value = serde_json::from_str(&r.body).unwrap();
    let path = format!("/internal/sessions/{}", session["id"].as_str().unwrap());
    let token_path = format!("{path}/token");

    // Another app cannot touch it, whatever it may do with its own.
    for (method, path) in [("POST", &token_path), ("DELETE", &path)] {
        let other = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, "Bearer another-secret")
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&h.internal, other).await.status, StatusCode::NOT_FOUND);
    }

    let r = send(&h.internal, internal("POST", &token_path, None)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let token: Value = serde_json::from_str(&r.body).unwrap();
    let verify = |app: &str| {
        Request::builder()
            .uri(format!("/verify?app={app}"))
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", token["access_token"].as_str().unwrap()),
            )
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send(&h.internal, verify("tiles")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&h.internal, verify("todos")).await.status,
        StatusCode::UNAUTHORIZED
    );

    let r = send(&h.internal, internal("DELETE", &path, None)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        send(&h.internal, verify("tiles")).await.status,
        StatusCode::UNAUTHORIZED
    );
    let r = send(&h.internal, internal("POST", &token_path, None)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// A device's token opens another app only where that app says so, and only for what it says (ADR-0059).
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn devices_may_do_little_in_other_apps(db: PgPool) {
    let h = harness(db.clone(), |c| {
        c.apps.get_mut("tiles").unwrap().device_sessions = true;
    })
    .await;
    browser_sign_in(&h, "ana").await;
    let ana = user_id(&db, "ana@example.com").await;
    let ask = json!({ "user_id": ana, "label": "mosaic 9d98" });
    let r = send(
        &h.internal,
        internal("POST", "/internal/sessions", Some(ask)),
    )
    .await;
    let session: Value = serde_json::from_str(&r.body).unwrap();
    let path = format!(
        "/internal/sessions/{}/token",
        session["id"].as_str().unwrap()
    );
    let r = send(&h.internal, internal("POST", &path, None)).await;
    let token: Value = serde_json::from_str(&r.body).unwrap();
    let verify = async |app: &str, uri: &str| {
        let request = Request::builder()
            .uri(format!("/verify?app={app}"))
            .header("x-forwarded-uri", uri)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", token["access_token"].as_str().unwrap()),
            )
            .body(Body::empty())
            .unwrap();
        let r = send(&h.internal, request).await;
        let permissions = r.header("x-auth-permissions").map(str::to_owned);
        (r.status, permissions)
    };
    assert_eq!(
        verify("todos", "/v1/device/board?day=2026-12-24").await,
        (StatusCode::OK, Some("todos.device.*".to_owned()))
    );
    // Nothing else there, and nothing at all in the store, which does not let devices in.
    for (app, uri) in [
        ("todos", "/v1/ui/screens/todos"),
        ("todos", "/v1/ui/screens/mounts/todos/content/x"),
        ("todos", "/v1/device/../ui/screens/todos"),
        ("todos", "/v1/device/%2e%2e/ui/screens/todos"),
        ("todos", "/elsewhere?/v1/device/board"),
        ("todos", ""),
        ("store", "/v1/device/board"),
    ] {
        assert_eq!(verify(app, uri).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    // An app that not everybody has: closed to the device until the person has it, and then open for the device's calls
    // only. The session itself stays an everyday one.
    let listen = "/v1/device/sound/x?seq=1";
    let nothing = (StatusCode::OK, None);
    let heard = verify("scribe", listen).await;
    assert_eq!((heard.0, heard.1.filter(|p| !p.is_empty())), nothing);
    sqlx::query!(
        "INSERT INTO user_roles (user_id, role, granted_by) VALUES ($1, 'scribe', 'test')",
        ana
    )
    .execute(&db)
    .await
    .unwrap();
    h.state.cache.evict_user(ana);
    assert_eq!(
        verify("scribe", listen).await,
        (StatusCode::OK, Some("scribe.device.*".to_owned()))
    );
    assert_eq!(
        verify("scribe", "/v1/ui/screens/scribe").await.0,
        StatusCode::UNAUTHORIZED
    );
    // Only what the person may do as well.
    let may = |role: &str| {
        let roles = [role.to_owned()];
        h.state.config.device_permissions_for(&roles, "todos")
    };
    assert!(may("cms.editor").is_empty());
    assert_eq!(may("admin"), ["todos.device.*"]);
}

/// ADR-0070: people change their name, and delete their account, through an app that may ask for it.
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn people_change_their_name_and_leave(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    let token = browser_sign_in(&h, "ana").await;
    let ana = user_id(&db, "ana@example.com").await;
    let path = format!("/internal/users/{ana}");
    for (name, want) in [
        (" ", StatusCode::UNPROCESSABLE_ENTITY),
        ("Leila", StatusCode::NO_CONTENT),
    ] {
        let r = send(
            &h.internal,
            internal("PATCH", &path, Some(json!({ "name": name }))),
        )
        .await;
        assert_eq!(r.status, want, "{}", r.body);
    }
    // Signing in with Google again does not put the old one back.
    browser_sign_in(&h, "ana").await;
    let name: String = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
        .bind(ana)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(name, "Leila");
    let (topic, updated) = topics(&db).await.pop().unwrap();
    assert_eq!(topic, "identity.user.updated");
    assert_eq!(updated["profile"]["name"], "Leila");

    // Whoever has a role that not everybody has stays until it is taken back.
    sqlx::query(
        "INSERT INTO user_roles (user_id, role, granted_by) VALUES ($1, 'cms.editor', 'x')",
    )
    .bind(ana)
    .execute(&db)
    .await
    .unwrap();
    let r = send(&h.internal, internal("DELETE", &path, None)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    sqlx::query("DELETE FROM user_roles WHERE role = 'cms.editor'")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO admin_audit (actor_id, actor_email, action, subject_id, subject_email)
         VALUES ($1, 'ana@example.com', 'role.revoke', $1, 'ana@example.com')",
    )
    .bind(ana)
    .execute(&db)
    .await
    .unwrap();
    for _ in 0..2 {
        let r = send(&h.internal, internal("DELETE", &path, None)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.body);
    }
    let (topic, erased) = topics(&db).await.pop().unwrap();
    assert_eq!(
        (topic.as_str(), &erased["user_id"]),
        ("identity.user.erased", &json!(ana))
    );
    let traces: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM users) + (SELECT count(*) FROM sessions)
              + (SELECT count(*) FROM sign_in_events WHERE user_agent IS NOT NULL OR ip IS NOT NULL)
              + (SELECT count(*) FROM admin_audit
                  WHERE actor_email LIKE '%@%' OR subject_email LIKE '%@%')",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(traces, 0);
    let who = Request::get("/verify?app=tiles")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(&h.internal, who).await.status,
        StatusCode::UNAUTHORIZED
    );

    // An app that may not.
    let h = harness(db, |c| {
        c.apps.get_mut("tiles").unwrap().manage_people = false
    })
    .await;
    let r = send(&h.internal, internal("DELETE", &path, None)).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}
