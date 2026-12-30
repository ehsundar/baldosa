//! Campaigns (messaging/docs/messaging.md §9): composing through the admin's actions, the fan-out on the bus a
//! page at a time (pasted ids, and audiences from a fake identity on a local port), pacing, pause, resume,
//! cancel, schedules, tests marked `[test]`, and the screens. One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{Request, StatusCode},
    routing::get,
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    copy::{self, SEEDS},
    jobs::{self, Services},
    migrate,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

type People = Arc<Mutex<HashMap<Uuid, Value>>>;

const ADMIN: &str = "messaging.admin.view,messaging.admin.campaign.*";

async fn fake_user(
    State(people): State<People>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, StatusCode> {
    people
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

/// `GET /internal/users?role=&signed_in=&origin=&after=&limit=` as identity answers it.
async fn fake_list(
    State(people): State<People>,
    Query(q): Query<BTreeMap<String, String>>,
) -> Json<Value> {
    let limit: usize = q.get("limit").map_or(1000, |l| l.parse().unwrap());
    let after: Option<Uuid> = q.get("after").map(|a| a.parse().unwrap());
    let people = people.lock().unwrap();
    let mut ids: Vec<Uuid> = people
        .iter()
        .filter(|(id, p)| {
            after.is_none_or(|a| **id > a)
                && p["status"] == "active"
                && q.get("role").is_none_or(|r| {
                    p["roles"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|x| x == r.as_str())
                })
                && q.get("signed_in")
                    .is_none_or(|s| (s == "true") == !p["first_sign_in_at"].is_null())
                && q.get("origin").is_none_or(|o| p["origin"] == o.as_str())
        })
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids.truncate(limit);
    let next = (ids.len() == limit).then(|| ids.last().copied()).flatten();
    Json(json!({ "ids": ids, "next": next }))
}

async fn fake_identity(people: People) -> String {
    let app = Router::new()
        .route("/internal/users", get(fake_list))
        .route("/internal/users/{id}", get(fake_user))
        .with_state(people);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

fn person(email: &str, signed_in: bool, roles: &[&str], origin: &str) -> (Uuid, Value) {
    let id = Uuid::now_v7();
    (
        id,
        json!({
            "id": id, "email": email, "email_verified": signed_in, "name": null, "status": "active",
            "roles": roles, "origin": origin,
            "first_sign_in_at": if signed_in { Some("2026-01-01T00:00:00Z") } else { None },
        }),
    )
}

struct World {
    state: AppState,
    bus: bus::Bus,
    people: People,
    admin: Uuid,
}

impl World {
    fn add(&self, (id, p): (Uuid, Value)) -> Uuid {
        self.people.lock().unwrap().insert(id, p);
        id
    }

    async fn act(&self, action: &str, params: Value) -> Value {
        let req = Request::post(format!("/v1/ui/actions/{action}"))
            .header("x-auth-user-id", self.admin.to_string())
            .header("x-auth-permissions", ADMIN)
            .header("content-type", "application/json")
            .body(Body::from(params.to_string()))
            .unwrap();
        let res = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let b = res.into_body().collect().await.unwrap().to_bytes();
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        assert_eq!(status, StatusCode::OK, "{action}: {v}");
        v
    }

    async fn screen(&self, path: &str) -> String {
        let req = Request::get(format!("/v1/ui/screens{path}"))
            .header("x-auth-user-id", self.admin.to_string())
            .header("x-auth-permissions", ADMIN)
            .body(Body::empty())
            .unwrap();
        let res = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let b = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&b).into_owned();
        assert_eq!(status, StatusCode::OK, "{path}: {text}");
        text
    }

    /// Creates a campaign through the admin's action; its id.
    async fn create(&self, fields: Value) -> Uuid {
        let r = self.act("admin.campaign.create", fields).await;
        assert_eq!(r["status"], "ok", "{r}");
        let then = r["then"]["route"].as_str().unwrap_or_default().to_owned();
        then.rsplit('/').next().unwrap().parse().unwrap()
    }

    /// Runs what is due now.
    async fn drain(&self) {
        self.bus.drain().await.unwrap();
    }

    /// Makes everything pending due now (the pacing's future), then runs it, until nothing is left.
    async fn run_all(&self) {
        for _ in 0..20 {
            sqlx::query(
                "UPDATE bus.deliveries SET next_attempt_at = now() WHERE status IN ('pending', 'failed')",
            )
            .execute(&self.state.db)
            .await
            .unwrap();
            if self.bus.drain().await.unwrap() == 0 {
                return;
            }
        }
        panic!("the bus never settled");
    }

    async fn campaign(&self, id: Uuid) -> (String, i32) {
        sqlx::query_as("SELECT status, requested FROM campaigns WHERE id = $1")
            .bind(id)
            .fetch_one(&self.state.db)
            .await
            .unwrap()
    }
}

async fn world(pool: &PgPool, extra: &str) -> World {
    migrate(pool).await.unwrap();
    let people: People = Arc::default();
    let url = fake_identity(people.clone()).await;
    let config = Config::with_overrides(&format!(
        "[identity]\ninternal_url = \"{url}\"\n[limits.messaging]\ncampaign_batch_size = 2\n{extra}"
    ))
    .unwrap();
    let state = AppState::new(config, pool.clone()).unwrap();
    let services = Services::new(state.config.clone(), state.templates.clone()).unwrap();
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    for template in [
        "platform.notice",
        "platform.news",
        "platform.invitation",
        "mosaic.notice",
    ] {
        let (_, file) = SEEDS.iter().find(|(id, _)| *id == template).unwrap();
        sqlx::query(
            "INSERT INTO copies (document_id, rev, template, fields, status)
             VALUES ($1, 1, $2, $3, 'valid')",
        )
        .bind(Uuid::now_v7())
        .bind(template)
        .bind(json!(copy::parse_seed(file).unwrap()))
        .execute(pool)
        .await
        .unwrap();
    }
    let admin = Uuid::now_v7();
    let w = World {
        state,
        bus,
        people,
        admin,
    };
    w.people.lock().unwrap().insert(
        admin,
        json!({
            "id": admin, "email": "admin@example.com", "email_verified": true, "name": "Admin",
            "status": "active", "roles": ["admin"], "origin": "sign_in",
            "first_sign_in_at": "2026-01-01T00:00:00Z",
        }),
    );
    w
}

fn notice(audience: Value) -> Value {
    let mut v = json!({
        "template": "platform.notice",
        "name": "Sunday maintenance",
        "p_headline": "Maintenance on Sunday",
        "p_message": "The wall is read-only for an hour.",
        "p_link_url": "",
    });
    v.as_object_mut()
        .unwrap()
        .extend(audience.as_object().unwrap().clone());
    v
}

#[sqlx::test(migrations = false)]
async fn a_campaign_to_pasted_ids_goes_out_a_page_at_a_time_paced_and_in_bulk(pool: PgPool) {
    let w = world(&pool, "").await;
    let people: Vec<Uuid> = (0..3)
        .map(|i| {
            w.add(person(
                &format!("p{i}@example.com"),
                true,
                &["member"],
                "sign_in",
            ))
        })
        .collect();
    let ids = people
        .iter()
        .map(Uuid::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let id = w
        .create(notice(json!({ "audience": "ids", "ids": ids })))
        .await;
    assert_eq!(w.campaign(id).await, ("draft".into(), 0));
    w.drain().await;
    assert_eq!(
        w.campaign(id).await,
        ("draft".into(), 0),
        "a draft sends nothing"
    );

    let r = w.act("admin.campaign.start", json!({ "id": id })).await;
    assert_eq!(r["status"], "ok", "{r}");
    // The first page (two people, batch size 2) is due now; the next one after them.
    w.drain().await;
    assert_eq!(w.campaign(id).await, ("running".into(), 2));
    assert!(
        w.screen(&format!("/admin/campaigns/{id}"))
            .await
            .contains("Refresh progress"),
        "a running campaign can be refreshed"
    );
    let due: Vec<OffsetDateTime> =
        sqlx::query_scalar("SELECT send_at FROM messages WHERE campaign_id = $1 ORDER BY send_at")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(due.len(), 2);
    assert_eq!(
        (due[1] - due[0]).whole_seconds(),
        1,
        "paced at bulk_per_second = 1"
    );

    w.run_all().await;
    assert_eq!(w.campaign(id).await, ("done".into(), 3));
    let planned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages m JOIN inbox_items i ON i.message_id = m.id
          WHERE m.campaign_id = $1 AND m.status = 'planned' AND i.title = 'Maintenance on Sunday'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(planned, 3);
    let bulk: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bus.deliveries
          WHERE subscription = 'messaging.dispatch-send.email.bulk' AND status = 'done'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(bulk, 3, "campaign emails go through their own subscription");
    let sent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE m.campaign_id = $1 AND d.status = 'sent'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sent, 3);

    // Starting again is refused; the screens show it.
    let again = w.act("admin.campaign.start", json!({ "id": id })).await;
    assert_eq!(again["status"], "error", "{again}");
    let detail = w.screen(&format!("/admin/campaigns/{id}")).await;
    assert!(detail.contains("Sunday maintenance") && detail.contains("Pasted user ids (3)"));
    assert!(
        !detail.contains("Refresh progress"),
        "nothing left to follow"
    );
    assert!(
        w.screen("/admin/campaigns")
            .await
            .contains("Sunday maintenance")
    );
    let mine = w.screen(&format!("/admin/messages?campaign={id}")).await;
    assert!(mine.contains("platform.notice"));
}

#[sqlx::test(migrations = false)]
async fn audiences_come_from_identity(pool: PgPool) {
    let w = world(&pool, "").await;
    let a = w.add(person(
        "a@example.com",
        true,
        &["member", "beta"],
        "sign_in",
    ));
    let b = w.add(person(
        "b@example.com",
        true,
        &["member", "beta"],
        "sign_in",
    ));
    let c = w.add(person("c@example.com", true, &["beta"], "sign_in"));
    let never = w.add(person("n@example.com", false, &["beta"], "imported"));
    let other = w.add(person("o@example.com", true, &["member"], "sign_in"));

    // A role: three pages of two at most; people who never signed in are left out for a notice.
    let id = w
        .create(notice(json!({ "audience": "role", "role": "beta" })))
        .await;
    w.act("admin.campaign.start", json!({ "id": id })).await;
    w.run_all().await;
    assert_eq!(w.campaign(id).await, ("done".into(), 3));
    let to: Vec<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM messages WHERE campaign_id = $1 ORDER BY user_id")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut want = vec![a, b, c];
    want.sort_unstable();
    assert_eq!(to, want);
    assert!(!to.contains(&never) && !to.contains(&other));

    // Imported people, for invitations only.
    let refused = w
        .act(
            "admin.campaign.create",
            notice(json!({ "audience": "imported" })),
        )
        .await;
    assert_eq!(refused["status"], "invalid", "{refused}");
    let inv = w
        .create(json!({
            "template": "platform.invitation", "name": "Welcome the import",
            "p_inviter": w.admin.to_string(), "p_join_url": "https://baldosa.app/",
            "audience": "imported",
        }))
        .await;
    w.act("admin.campaign.start", json!({ "id": inv })).await;
    w.run_all().await;
    let (status, skip): (String, Option<String>) =
        sqlx::query_as("SELECT status, skip_reason FROM messages WHERE campaign_id = $1")
            .bind(inv)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((status.as_str(), skip), ("planned", None));
    let email: String = sqlx::query_scalar(
        "SELECT d.status FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE m.campaign_id = $1",
    )
    .bind(inv)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(email, "sent");
}

#[sqlx::test(migrations = false)]
async fn pausing_stops_after_the_page_and_resuming_goes_on(pool: PgPool) {
    let w = world(&pool, "").await;
    let ids: Vec<String> = (0..5)
        .map(|i| {
            w.add(person(&format!("p{i}@example.com"), true, &[], "sign_in"))
                .to_string()
        })
        .collect();
    let id = w
        .create(notice(json!({ "audience": "ids", "ids": ids.join(",") })))
        .await;
    w.act("admin.campaign.start", json!({ "id": id })).await;
    w.drain().await;
    assert_eq!(w.campaign(id).await, ("running".into(), 2));

    w.act("admin.campaign.pause", json!({ "id": id })).await;
    w.run_all().await;
    assert_eq!(
        w.campaign(id).await,
        ("paused".into(), 2),
        "the page in flight was skipped"
    );
    let planned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE campaign_id = $1 AND status = 'planned'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(planned, 2, "messages already requested still go out");

    let r = w.act("admin.campaign.resume", json!({ "id": id })).await;
    assert_eq!(r["status"], "ok", "{r}");
    w.run_all().await;
    assert_eq!(w.campaign(id).await, ("done".into(), 5));
    let distinct: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT user_id) FROM messages WHERE campaign_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(distinct, 5, "nobody twice");
}

#[sqlx::test(migrations = false)]
async fn cancelling_skips_what_is_not_planned_yet(pool: PgPool) {
    let w = world(&pool, "").await;
    let ids: Vec<String> = (0..2)
        .map(|i| {
            w.add(person(&format!("p{i}@example.com"), true, &[], "sign_in"))
                .to_string()
        })
        .collect();
    let id = w
        .create(notice(json!({ "audience": "ids", "ids": ids.join(" ") })))
        .await;
    w.act("admin.campaign.start", json!({ "id": id })).await;
    // The page runs; its messages are requested but not planned yet.
    w.drain().await;
    w.act("admin.campaign.cancel", json!({ "id": id })).await;
    w.run_all().await;
    assert_eq!(w.campaign(id).await.0, "cancelled");
    let skipped: Vec<Option<String>> =
        sqlx::query_scalar("SELECT skip_reason FROM messages WHERE campaign_id = $1")
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        skipped,
        vec![Some("the campaign was cancelled".to_owned()); 2]
    );
    let resume = w.act("admin.campaign.resume", json!({ "id": id })).await;
    assert_eq!(resume["status"], "error", "{resume}");
}

#[sqlx::test(migrations = false)]
async fn a_schedule_starts_the_campaign_when_due(pool: PgPool) {
    let w = world(&pool, "").await;
    let p = w.add(person("p@example.com", true, &[], "sign_in"));
    let id = w
        .create(notice(json!({ "audience": "ids", "ids": p.to_string() })))
        .await;
    let past = w
        .act(
            "admin.campaign.schedule",
            json!({ "id": id, "at": "2020-01-01T00:00:00Z" }),
        )
        .await;
    assert_eq!(past["status"], "invalid", "{past}");
    let at = OffsetDateTime::now_utc() + time::Duration::hours(2);
    let at = at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let r = w
        .act("admin.campaign.schedule", json!({ "id": id, "at": at }))
        .await;
    assert_eq!(r["status"], "ok", "{r}");
    w.drain().await;
    assert_eq!(w.campaign(id).await.0, "scheduled", "not due yet");
    // Rescheduling makes the first schedule stale.
    w.act("admin.campaign.schedule", json!({ "id": id, "at": at }))
        .await;
    w.run_all().await;
    assert_eq!(w.campaign(id).await, ("done".into(), 1));
    let starts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bus.deliveries WHERE subscription = 'messaging.campaign-start' AND status = 'skipped'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(starts, 1, "the stale schedule did nothing");
}

#[sqlx::test(migrations = false)]
async fn a_test_reaches_the_admin_marked_whatever_their_preferences(pool: PgPool) {
    let w = world(&pool, "").await;
    let p = w.add(person("p@example.com", true, &[], "sign_in"));
    let id = w
        .create(json!({
            "template": "platform.news", "name": "Shared lists",
            "p_headline": "Shared lists", "p_message": "Tick things off together.",
            "p_link_url": "https://baldosa.app/todos/",
            "audience": "ids", "ids": p.to_string(),
        }))
        .await;
    let r = w.act("admin.campaign.test", json!({ "id": id })).await;
    assert_eq!(r["status"], "ok", "{r}");
    w.run_all().await;
    let title: String = sqlx::query_scalar("SELECT title FROM inbox_items WHERE user_id = $1")
        .bind(w.admin)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(title, "[test] Shared lists");
    // Marketing without an opt-in: a test is emailed anyway.
    let (status, d): (String, Uuid) = sqlx::query_as(
        "SELECT d.status, d.id FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE m.user_id = $1",
    )
    .bind(w.admin)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "sent");
    let kept: Value = sqlx::query_scalar("SELECT content FROM dev_outbox WHERE dispatch_id = $1")
        .bind(d)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept["subject"], "[test] Shared lists");
    assert_eq!(
        w.campaign(id).await,
        ("draft".into(), 0),
        "a test is no start"
    );

    // The real thing: the inbox item, but no email without an opt-in.
    w.act("admin.campaign.start", json!({ "id": id })).await;
    w.run_all().await;
    let reason: Option<String> = sqlx::query_scalar(
        "SELECT d.reason FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE m.campaign_id = $1 AND NOT m.test",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reason.as_deref(), Some("no opt-in for marketing"));
}

#[sqlx::test(migrations = false)]
async fn a_campaign_reaches_mosaic_devices(pool: PgPool) {
    let w = world(&pool, "").await;
    let p = w.add(person("p@example.com", true, &[], "sign_in"));
    let id = w
        .create(json!({
            "template": "mosaic.notice", "name": "Break",
            "p_headline": "Time for a break?", "p_message": "Tap to start.",
            "p_app": "timer", "p_route": "", "audience": "ids", "ids": p.to_string(),
        }))
        .await;
    let detail = w.screen(&format!("/admin/campaigns/{id}")).await;
    assert!(detail.contains("timer at /"), "the preview: {detail}");
    let r = w.act("admin.campaign.test", json!({ "id": id })).await;
    assert_eq!(
        r["toast"]["text"],
        "A test is on its way to your inbox and devices."
    );
    w.run_all().await;
    w.act("admin.campaign.start", json!({ "id": id })).await;
    w.run_all().await;
    let sent: Vec<(String, Value)> = sqlx::query_as(
        "SELECT key, payload->'notification' FROM bus.messages
          WHERE topic = 'messaging.device.notify' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let notification = |title: &str| {
        json!({ "app": "timer", "route": "/", "title": title, "text": "Tap to start.",
                "sound": "notice" })
    };
    assert_eq!(
        sent,
        vec![
            (
                w.admin.to_string(),
                notification("[test] Time for a break?")
            ),
            (p.to_string(), notification("Time for a break?")),
        ]
    );
    let bulk: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bus.deliveries
          WHERE subscription = 'messaging.dispatch-send.device.bulk' AND status = 'done'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(bulk, 2);
}

#[sqlx::test(migrations = false)]
async fn composing_checks_what_it_is_given(pool: PgPool) {
    let w = world(&pool, "").await;
    let list = w.screen("/admin/campaigns/new").await;
    assert!(list.contains("platform.notice") && list.contains("platform.news"));
    assert!(
        !list.contains("store.receipt"),
        "transactional templates are not campaigns"
    );
    let form = w
        .screen("/admin/campaigns/new?template=platform.notice")
        .await;
    assert!(form.contains("p_headline") && form.contains("p_link_url"));
    // The form marks every other field as optional, so the needed ones must say that they are.
    let screen: serde_json::Value = serde_json::from_str(&form).unwrap();
    let mut required = Vec::new();
    let mut open = vec![&screen];
    while let Some(v) = open.pop() {
        if v["required"] == true {
            required.extend(v["name"].as_str());
        }
        match v {
            serde_json::Value::Array(items) => open.extend(items),
            serde_json::Value::Object(fields) => open.extend(fields.values()),
            _ => {}
        }
    }
    assert!(required.contains(&"name") && required.contains(&"p_headline"));
    assert!(!required.contains(&"p_link_url"));
    let req = Request::get("/v1/ui/screens/admin/campaigns/new?template=store.receipt")
        .header("x-auth-user-id", w.admin.to_string())
        .header("x-auth-permissions", ADMIN)
        .body(Body::empty())
        .unwrap();
    let res = router(w.state.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    for (fields, field) in [
        (notice(json!({ "audience": "ids", "ids": "nope" })), "ids"),
        (notice(json!({ "audience": "role", "role": "a&b" })), "role"),
        (notice(json!({ "audience": "" })), "audience"),
        (
            json!({ "template": "platform.notice", "name": "x", "p_headline": "",
                    "p_message": "m", "audience": "everyone" }),
            "p_headline",
        ),
        (
            json!({ "template": "platform.notice", "name": "x", "p_headline": "h", "p_message": "m",
                    "p_link_url": "https://evil.test/", "audience": "everyone" }),
            "p_link_url",
        ),
    ] {
        let r = w.act("admin.campaign.create", fields).await;
        assert_eq!(r["status"], "invalid", "{r}");
        assert!(r["field_errors"].get(field).is_some(), "{field}: {r}");
    }
    // Without the permission, nothing.
    let req = Request::post("/v1/ui/actions/admin.campaign.create")
        .header("x-auth-user-id", w.admin.to_string())
        .header("x-auth-permissions", "messaging.admin.view")
        .header("content-type", "application/json")
        .body(Body::from(
            notice(json!({ "audience": "everyone" })).to_string(),
        ))
        .unwrap();
    let res = router(w.state.clone()).oneshot(req).await.unwrap();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["code"], "forbidden", "{v}");
}

/// `to_role` (ADR-0066): an app asks for "whoever has this role", and messaging finds them.
#[sqlx::test(migrations = false)]
async fn a_request_to_a_role_reaches_everyone_who_has_it(pool: PgPool) {
    let w = world(&pool, "").await;
    let second = w.add(person(
        "b@example.com",
        true,
        &["member", "admin"],
        "sign_in",
    ));
    w.add(person("c@example.com", true, &["member"], "sign_in"));
    let publisher = bus::Publisher::new("store", w.state.config.limits.bus.clone());
    let ask = async |role: &str| {
        let params = json!({
            "person": Uuid::now_v7(),
            "request_url": "https://baldosa.app/admin/store/wallet/requests/1",
        });
        let req = messaging_client::MessageRequest::to_role(
            "store.coins-asked",
            role,
            params.as_object().unwrap().clone(),
        );
        let mut conn = pool.acquire().await.unwrap();
        publisher
            .publish(&mut conn, messaging_client::request("store", &req))
            .await
            .unwrap();
        w.drain().await;
    };
    ask("admin").await;
    let mut to: Vec<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM messages WHERE template = 'store.coins-asked'")
            .fetch_all(&pool)
            .await
            .unwrap();
    to.sort_unstable();
    let mut want = vec![w.admin, second];
    want.sort_unstable();
    assert_eq!(to, want);
    // Nobody has it: skipped, not an error.
    ask("keeper").await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 2);
}
