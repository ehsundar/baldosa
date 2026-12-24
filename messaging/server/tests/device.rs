//! The device channel (messaging/docs/messaging.md §5a): what `messaging.device.notify` carries, consent and
//! caps, bad apps and routes, `send_at` and the admin's screens. One database per test (`sqlx::test`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{Request, StatusCode},
    routing::get,
};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    connectors::mosaic::NOTIFY,
    copy,
    jobs::{self, Services},
    migrate, requests,
    templates::Templates,
};
use messaging_client::MessageRequest;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;
use uuid::Uuid;

type People = Arc<Mutex<HashMap<Uuid, Value>>>;

async fn fake_user(
    State(people): State<People>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, StatusCode> {
    let person = people.lock().unwrap().get(&id).cloned();
    person.map(Json).ok_or(StatusCode::NOT_FOUND)
}

async fn fake_identity(people: People) -> String {
    let app = Router::new()
        .route("/internal/users/{id}", get(fake_user))
        .with_state(people);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

/// A template per category besides `mosaic.notice`, all with its parameters and copy.
fn templates(config: &Config) -> Templates {
    let notice = include_str!("../templates/mosaic.notice.toml");
    let of = |name: &str, category: &str| {
        notice
            .replace("id = \"mosaic.notice\"", &format!("id = \"mosaic.{name}\""))
            .replace(
                "category = \"service\"",
                &format!("category = \"{category}\""),
            )
    };
    let (offer, alarm) = (of("offer", "marketing"), of("alarm", "transactional"));
    Templates::from_files(
        &[
            ("mosaic.notice.toml", notice),
            ("mosaic.offer.toml", &offer),
            ("mosaic.alarm.toml", &alarm),
        ],
        &config.limits.messaging,
    )
    .unwrap()
}

struct World {
    state: AppState,
    bus: bus::Bus,
    people: People,
}

impl World {
    fn person(&self) -> Uuid {
        let id = Uuid::now_v7();
        self.people.lock().unwrap().insert(
            id,
            json!({
                "id": id, "email": "ana@example.com", "email_verified": true, "name": "Ana",
                "status": "active", "roles": [], "origin": "sign_in",
                "first_sign_in_at": "2026-01-01T00:00:00Z",
            }),
        );
        id
    }

    async fn ask(
        &self,
        template: &str,
        to: Uuid,
        params: Value,
        at: Option<OffsetDateTime>,
    ) -> Uuid {
        let mut req = MessageRequest::new(template, vec![to], params.as_object().unwrap().clone());
        req.send_at = at;
        let s = &self.state;
        let mut tx = s.db.begin().await.unwrap();
        let queued = requests::accept(
            &mut tx,
            &s.publisher,
            &s.config,
            &s.templates,
            "messaging",
            &Uuid::now_v7().to_string(),
            &req,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        queued[0].message_id
    }

    async fn send(&self, template: &str, to: Uuid, params: Value) -> Uuid {
        let id = self.ask(template, to, params, None).await;
        self.settle().await;
        id
    }

    async fn settle(&self) {
        self.bus.drain().await.unwrap();
        self.bus.drain().await.unwrap();
    }

    async fn dispatch(&self, message: Uuid) -> (Uuid, String, Option<String>) {
        sqlx::query_as(
            "SELECT id, status, reason FROM dispatches WHERE message_id = $1 AND channel = 'device'",
        )
        .bind(message)
        .fetch_one(&self.state.db)
        .await
        .unwrap()
    }

    /// Everything published for mosaic: key, dedup key, payload.
    async fn notified(&self) -> Vec<(Option<String>, Option<String>, Value)> {
        sqlx::query_as(
            "SELECT key, dedup_key, payload FROM bus.messages WHERE topic = $1 ORDER BY id",
        )
        .bind(NOTIFY)
        .fetch_all(&self.state.db)
        .await
        .unwrap()
    }

    async fn prefer(&self, user: Uuid, category: &str, enabled: bool) {
        sqlx::query(
            "INSERT INTO preferences (user_id, category, channel, enabled, source)
             VALUES ($1, $2, 'device', $3, 'settings')",
        )
        .bind(user)
        .bind(category)
        .bind(enabled)
        .execute(&self.state.db)
        .await
        .unwrap();
    }

    async fn screen(&self, path: &str) -> String {
        let req = Request::get(format!("/v1/ui/screens{path}"))
            .header("x-auth-user-id", Uuid::now_v7().to_string())
            .header("x-auth-permissions", "messaging.admin.view")
            .body(Body::empty())
            .unwrap();
        let res = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let b = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&b).into_owned();
        assert_eq!(status, StatusCode::OK, "{path}: {text}");
        text
    }
}

async fn world(pool: &PgPool, extra: &str) -> World {
    migrate(pool).await.unwrap();
    let people: People = Arc::default();
    let url = fake_identity(people.clone()).await;
    let config =
        Config::with_overrides(&format!("[identity]\ninternal_url = \"{url}\"\n{extra}")).unwrap();
    let all = Arc::new(templates(&config));
    let mut state = AppState::new(config, pool.clone()).unwrap();
    state.templates = all.clone();
    for t in all.all() {
        sqlx::query(
            "INSERT INTO copies (document_id, rev, template, fields, status)
             VALUES ($1, 1, $2, $3, 'valid')",
        )
        .bind(Uuid::now_v7())
        .bind(&t.id)
        .bind(json!(
            copy::parse_seed(copy::seed("mosaic.notice")).unwrap()
        ))
        .execute(pool)
        .await
        .unwrap();
    }
    let services = Services::new(state.config.clone(), all).unwrap();
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    World { state, bus, people }
}

fn timer() -> Value {
    json!({ "headline": "Time for a break?", "message": "Tap to start.", "app": "timer",
            "route": "/start/10" })
}

#[sqlx::test(migrations = false)]
async fn a_notification_is_published_for_mosaic(pool: PgPool) {
    // No unsubscribe secret: only emails need one.
    let w = world(&pool, "[unsubscribe]\nsecret = \"\"\n").await;
    let ana = w.person();
    let id = w.send("mosaic.notice", ana, timer()).await;

    let (dispatch, status, reason) = w.dispatch(id).await;
    assert_eq!((status.as_str(), reason), ("sent", None));
    let expected = json!({
        "dispatch_id": dispatch,
        "user_id": ana,
        "notification": {
            "app": "timer", "route": "/start/10", "title": "Time for a break?",
            "text": "Tap to start.", "sound": "notice",
        },
    });
    assert_eq!(
        w.notified().await,
        vec![(
            Some(ana.to_string()),
            Some(format!("messaging:device:{dispatch}")),
            expected
        )]
    );
    let (connector, masked): (String, String) =
        sqlx::query_as("SELECT connector, address_masked FROM dispatches WHERE id = $1")
            .bind(dispatch)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (connector.as_str(), masked.as_str()),
        ("mosaic", "mosaic devices")
    );

    // The admin sees what the device got, with no outbox entry to open.
    let detail = w.screen(&format!("/admin/messages/{id}")).await;
    assert!(detail.contains("timer at /start/10"), "{detail}");
    assert!(!detail.contains("/admin/outbox/"), "{detail}");
    let preview = w.screen("/admin/templates/mosaic.notice").await;
    assert!(
        preview.contains("inbox, device") && preview.contains("timer at /start/10"),
        "{preview}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_bad_app_or_route_reaches_only_the_inbox(pool: PgPool) {
    let w = world(&pool, "").await;
    let ana = w.person();
    for (field, value, why) in [
        ("app", "Timer!", "not a mosaic app id"),
        ("route", "start/10", "must start with /"),
    ] {
        let mut params = timer();
        params[field] = json!(value);
        let id = w.send("mosaic.notice", ana, params).await;
        let (_, status, reason) = w.dispatch(id).await;
        assert_eq!(status, "skipped");
        assert!(reason.unwrap().contains(why));
        let items: i64 =
            sqlx::query_scalar("SELECT count(*) FROM inbox_items WHERE message_id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(items, 1);
    }
    assert!(w.notified().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn consent_and_caps_apply_to_devices(pool: PgPool) {
    let w = world(
        &pool,
        "[limits.messaging]\nnon_transactional_per_person_per_day = 1\n",
    )
    .await;
    let reason = async |id: Uuid| {
        let (_, status, reason) = w.dispatch(id).await;
        (status, reason.unwrap_or_default())
    };
    // Service: on unless turned off; then the daily cap, which transactional messages ignore.
    let ana = w.person();
    let first = w.send("mosaic.notice", ana, timer()).await;
    assert_eq!(reason(first).await.0, "sent");
    let second = w.send("mosaic.notice", ana, timer()).await;
    assert!(reason(second).await.1.starts_with("daily cap"));
    let alarm = w.send("mosaic.alarm", ana, timer()).await;
    assert_eq!(reason(alarm).await.0, "sent");

    let ben = w.person();
    w.prefer(ben, "service", false).await;
    let off = w.send("mosaic.notice", ben, timer()).await;
    assert_eq!(
        reason(off).await,
        (
            "skipped".into(),
            "turned off by the person (service, device)".into()
        )
    );

    // Marketing: only with an opt-in.
    let cat = w.person();
    let no = w.send("mosaic.offer", cat, timer()).await;
    assert_eq!(reason(no).await.1, "no opt-in for marketing");
    w.prefer(cat, "marketing", true).await;
    let yes = w.send("mosaic.offer", cat, timer()).await;
    assert_eq!(reason(yes).await.0, "sent");
    assert_eq!(w.notified().await.len(), 3);
}

#[sqlx::test(migrations = false)]
async fn a_scheduled_notification_waits_and_a_channel_that_is_off_skips(pool: PgPool) {
    let w = world(&pool, "").await;
    let ana = w.person();
    let later = OffsetDateTime::now_utc() + Duration::hours(1);
    let id = w.ask("mosaic.notice", ana, timer(), Some(later)).await;
    w.settle().await;
    assert!(w.notified().await.is_empty(), "not before send_at");
    sqlx::query("UPDATE bus.deliveries SET next_attempt_at = now() WHERE status = 'pending'")
        .execute(&pool)
        .await
        .unwrap();
    w.settle().await;
    assert_eq!(w.dispatch(id).await.1, "sent");
    assert_eq!(w.notified().await.len(), 1);

    let w = world(&pool, "[channels.device]\nconnector = \"\"\n").await;
    let ben = w.person();
    let id = w.send("mosaic.notice", ben, timer()).await;
    let (_, status, reason) = w.dispatch(id).await;
    assert_eq!(
        (status.as_str(), reason.as_deref()),
        ("skipped", Some("channel off"))
    );
}
