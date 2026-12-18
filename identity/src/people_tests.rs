//! People before sign-in (ADR-0031) against a real database: the internal API, the first sign-in
//! claiming the row, erasure, the admin site's Add and Erase, and events delivered to a subscriber.

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Request, StatusCode, header},
    routing::post,
};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::flow_tests::{
    Harness, admin_action, admin_req, browser_sign_in, harness, send, user_id,
};

const SECRET: &str = "dev-baldosa-service-secret";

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
        let b = c.apps.get_mut("baldosa").unwrap();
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
    let inviter = browser_sign_in(&h, "ben", "/baldosa").await;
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
    browser_sign_in(&h, "ana", "/baldosa").await;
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
    browser_sign_in(&h, "ana", "/baldosa").await;

    let events: Vec<(String, Value)> = topics(&db).await;
    let names: Vec<&str> = events.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        names,
        ["user.created", "user.created", "user.first_sign_in"],
        "ben signed in, ana was created, ana signed in"
    );
    assert_eq!(events[0].1["origin"], "sign_in");
    assert_eq!(events[0].1["signed_in"], true);
    assert_eq!(events[1].1["user_id"], id);
    assert_eq!(events[1].1["origin"], "invited");
    assert_eq!(events[1].1["created_by_app"], "baldosa");
    assert_eq!(events[1].1["created_by_user"], ben.to_string());
    assert_eq!(events[2].1, json!({ "user_id": id, "origin": "invited" }));
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn creating_people_is_capped_per_app_and_day(db: PgPool) {
    let h = harness(db.clone(), |c| {
        c.apps.get_mut("baldosa").unwrap().create_people = true;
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
    browser_sign_in(&h, "ben", "/baldosa").await;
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
    assert_eq!(last, ("user.erased".to_owned(), json!({ "user_id": ana })));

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
    let boss = browser_sign_in(&h, "boss", "/baldosa").await;
    let ana = browser_sign_in(&h, "ana", "/baldosa").await;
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

    // The bus's screens are in the section.
    let bus = send(&h.public, get("/auth/admin/v1/ui/screens/admin/bus", &boss)).await;
    assert_eq!(bus.status, StatusCode::OK, "{}", bus.body);
    let section = send(&h.public, get("/auth/admin/v1/admin", &boss)).await;
    assert!(section.body.contains("/admin/bus"));
}

type Received = Arc<Mutex<Vec<(HeaderMap, Bytes)>>>;

/// A subscriber on a random local port that records what it receives and answers `status`.
async fn subscriber(status: StatusCode) -> (String, Received) {
    let got: Received = Arc::default();
    let seen = got.clone();
    let app = Router::new().route(
        "/internal/identity/events",
        post(move |headers: HeaderMap, body: Bytes| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push((headers, body));
                status
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/internal/identity/events"), got)
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn subscribers_get_signed_events_and_failures_retry(db: PgPool) {
    let (url, got) = subscriber(StatusCode::OK).await;
    let (down_url, down_got) = subscriber(StatusCode::SERVICE_UNAVAILABLE).await;
    let h = harness(db.clone(), |c| {
        c.subscribers.insert(
            "messaging".into(),
            crate::config::SubscriberConfig {
                events_url: url.clone(),
                secret: "dev-messaging-identity-secret".into(),
                topics: vec!["user.created".into()],
            },
        );
        c.subscribers.insert(
            "down".into(),
            crate::config::SubscriberConfig {
                events_url: down_url.clone(),
                secret: "dev-down-secret".into(),
                topics: vec!["user.*".into()],
            },
        );
        c.subscribers.insert(
            "off".into(),
            crate::config::SubscriberConfig {
                events_url: "http://127.0.0.1:9/x".into(),
                secret: String::new(),
                topics: vec!["user.*".into()],
            },
        );
    })
    .await;
    let bus = crate::jobs::build(db.clone(), h.state.config.clone())
        .await
        .unwrap();
    browser_sign_in(&h, "ana", "/baldosa").await;
    let ana = user_id(&db, "ana@example.com").await;
    crate::repo::set_status_by_email(&db, &h.state.publisher, "ana@example.com", "suspended")
        .await
        .unwrap();
    bus.drain().await.unwrap();

    // `messaging` wants user.created only: one signed POST, keyed by the message id.
    let got = got.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    let (headers, body) = &got[0];
    let sig = headers
        .get("identity-signature")
        .and_then(|v| v.to_str().ok());
    bui_server::signing::verify(
        "dev-messaging-identity-secret",
        sig,
        "POST",
        "/internal/identity/events",
        body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        300,
    )
    .unwrap();
    let event: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(event["topic"], "user.created");
    assert_eq!(event["payload"]["user_id"], ana.to_string());
    assert_eq!(
        headers.get("idempotency-key").unwrap().to_str().unwrap(),
        event["id"].as_str().unwrap()
    );

    // `down` answered 503: user.created waits to be retried, and the same person's user.suspended
    // waits behind it (events of one person stay in order), so nothing is lost or reordered.
    assert_eq!(down_got.lock().unwrap().len(), 1);
    let mut waiting: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT d.subscription, m.topic, d.status FROM bus.deliveries d
           JOIN bus.messages m ON m.id = d.message_id
          WHERE d.subscription LIKE 'deliver.%'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    waiting.sort();
    let row = |s: &str, t: &str, st: &str| (s.to_owned(), t.to_owned(), st.to_owned());
    assert_eq!(
        waiting,
        [
            row("deliver.down", "user.created", "failed"),
            row("deliver.down", "user.suspended", "pending"),
            row("deliver.messaging", "user.created", "done"),
            row("deliver.messaging", "user.suspended", "skipped"),
        ],
        "an unconnected subscriber has no subscription at all"
    );
}
