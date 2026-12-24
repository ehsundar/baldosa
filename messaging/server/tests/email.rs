//! Step 4, email: unsubscribe links and pages, suppressions, the staging allow-list and provider webhooks
//! (`POST /hooks/{connector}` → `dispatch-status`), against a fake identity on a local port and the
//! `dev` / `scripted` connectors. One database per test (`sqlx::test`).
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
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use http_body_util::BodyExt;
use messaging::{
    app::{AppState, router},
    config::Config,
    connectors::{Address, Connectors, Sent, scripted::Scripted},
    copy::{self, SEEDS},
    jobs::{self, Services},
    migrate, requests,
    templates::Channel,
};
use messaging_client::MessageRequest;
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

type People = Arc<Mutex<HashMap<Uuid, Value>>>;

const WEBHOOK_SECRET: &str = "whsec_dGhlLXRlc3Qtd2ViaG9vay1zZWNyZXQ=";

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

async fn fake_identity(people: People) -> String {
    let app = Router::new()
        .route("/internal/users/{id}", get(fake_user))
        .with_state(people);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

fn person(email: &str, signed_in: bool) -> (Uuid, Value) {
    let id = Uuid::now_v7();
    (
        id,
        json!({
            "id": id, "email": email, "email_verified": signed_in, "name": "Someone", "picture": null,
            "status": "active", "created_at": 0, "roles": [], "origin": "invited",
            "first_sign_in_at": if signed_in { Some("2026-01-01T00:00:00Z") } else { None },
        }),
    )
}

struct World {
    state: AppState,
    bus: bus::Bus,
    people: People,
}

impl World {
    fn add(&self, (id, p): (Uuid, Value)) -> Uuid {
        self.people.lock().unwrap().insert(id, p);
        id
    }

    async fn invite(&self, key: &str, to: Uuid, inviter: Uuid) -> Uuid {
        let req = MessageRequest::new(
            "platform.invitation",
            vec![to],
            json!({"inviter": inviter.to_string(), "join_url": "https://ehsandar.dev/"})
                .as_object()
                .unwrap()
                .clone(),
        );
        let s = &self.state;
        let mut tx = s.db.begin().await.unwrap();
        let q = requests::accept(
            &mut tx,
            &s.publisher,
            &s.config,
            &s.templates,
            "messaging",
            key,
            &req,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        q[0].message_id
    }

    async fn settle(&self) {
        self.bus.drain().await.unwrap();
        self.bus.drain().await.unwrap();
    }

    async fn call(&self, req: Request<Body>) -> (StatusCode, String) {
        let res = router(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let b = res.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&b).into_owned())
    }
}

async fn world(
    pool: &PgPool,
    overrides: &str,
    connectors: impl FnOnce(Connectors) -> Connectors,
) -> World {
    migrate(pool).await.unwrap();
    let people: People = Arc::default();
    let url = fake_identity(people.clone()).await;
    let config = Config::with_overrides(&format!(
        "[identity]\ninternal_url = \"{url}\"\n\
         [connectors.resend]\nkind = \"resend\"\napi_key = \"re_test\"\nwebhook_secret = \"{WEBHOOK_SECRET}\"\n\
         {overrides}"
    ))
    .unwrap();
    let state = AppState::new(config, pool.clone()).unwrap();
    let mut services = Services::new(state.config.clone(), state.templates.clone()).unwrap();
    services.connectors = connectors(services.connectors);
    let bus = jobs::build(pool.clone(), services).await.unwrap();
    // The seeded wording of platform.invitation, as if the CMS had sent it.
    let (_, file) = SEEDS
        .iter()
        .find(|(id, _)| *id == "platform.invitation")
        .unwrap();
    sqlx::query(
        "INSERT INTO copies (document_id, rev, template, fields, status)
         VALUES ($1, 1, 'platform.invitation', $2, 'valid')",
    )
    .bind(Uuid::now_v7())
    .bind(json!(copy::parse_seed(file).unwrap()))
    .execute(pool)
    .await
    .unwrap();
    World { state, bus, people }
}

async fn email(pool: &PgPool, id: Uuid) -> (Uuid, String, Option<String>) {
    sqlx::query_as(
        "SELECT id, status, reason FROM dispatches WHERE message_id = $1 AND channel = 'email'",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn invitations_carry_an_unsubscribe_link_that_works(pool: PgPool) {
    let w = world(&pool, "", |c| c).await;
    let ana = w.add(person("ana@example.com", false));
    let ben = w.add(person("ben@example.com", true));
    let id = w.invite("k1", ana, ben).await;
    w.settle().await;
    let (d, status, _) = email(&pool, id).await;
    assert_eq!(status, "sent");
    let kept: Value = sqlx::query_scalar("SELECT content FROM dev_outbox WHERE dispatch_id = $1")
        .bind(d)
        .fetch_one(&pool)
        .await
        .unwrap();
    let header = kept["headers"]["List-Unsubscribe"].as_str().unwrap();
    assert_eq!(
        kept["headers"]["List-Unsubscribe-Post"],
        "List-Unsubscribe=One-Click"
    );
    let url = header
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_owned();
    assert!(
        url.starts_with("https://ehsandar.dev/messaging/u/"),
        "{url}"
    );
    assert!(kept["html"].as_str().unwrap().contains("Unsubscribe</a>"));
    assert!(
        kept["text"]
            .as_str()
            .unwrap()
            .contains(&format!("Unsubscribe: {url}"))
    );

    let path = url.trim_start_matches("https://ehsandar.dev/messaging");
    let (status, page) = w
        .call(Request::get(path).body(Body::empty()).unwrap())
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("invitations") && page.contains("<form method=\"post\">"));
    let enabled: Option<bool> =
        sqlx::query_scalar("SELECT enabled FROM preferences WHERE user_id = $1")
            .bind(ana)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(enabled, None, "a GET changes nothing");
    // The mail client's one-click POST: no sign-in.
    let (status, page) = w
        .call(
            Request::post(path)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("List-Unsubscribe=One-Click"))
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("unsubscribed"));
    let (enabled, source): (bool, String) = sqlx::query_as(
        "SELECT enabled, source FROM preferences WHERE user_id = $1 AND category = 'invitation'",
    )
    .bind(ana)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((enabled, source.as_str()), (false, "unsubscribe"));

    let cat = w.add(person("cat@example.com", true));
    let again = w.invite("k2", ana, cat).await;
    w.settle().await;
    let (_, status, reason) = email(&pool, again).await;
    assert_eq!(status, "skipped");
    assert!(reason.unwrap().contains("turned off by the person"));

    let (status, _) = w
        .call(
            Request::get(format!("{path}x"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a tampered token");
}

#[sqlx::test(migrations = false)]
async fn suppressed_addresses_and_the_allow_list_are_skipped(pool: PgPool) {
    let w = world(&pool, "", |c| c).await;
    let ana = w.add(person("Ana@Example.com", false));
    let ben = w.add(person("ben@example.com", true));
    sqlx::query(
        "INSERT INTO suppressions (channel, address_hash, address_masked, reason)
         VALUES ('email', $1, 'a•••@example.com', 'bounced')",
    )
    .bind(Address::Email("ana@example.com".into()).hash())
    .execute(&pool)
    .await
    .unwrap();
    let id = w.invite("k1", ana, ben).await;
    w.settle().await;
    let (_, status, reason) = email(&pool, id).await;
    assert_eq!(
        (status.as_str(), reason.as_deref()),
        ("skipped", Some("the address is suppressed"))
    );

    let only = Uuid::now_v7();
    let w = world(
        &pool,
        &format!("[channels.email]\nallow_only = [\"{only}\"]\n"),
        |c| c,
    )
    .await;
    let cat = w.add(person("cat@example.com", false));
    let id = w.invite("k2", cat, ben).await;
    w.settle().await;
    let (_, status, reason) = email(&pool, id).await;
    assert_eq!(status, "skipped");
    assert!(reason.unwrap().contains("allow_only"));
}

fn signed(id: &str, body: &str) -> Request<Body> {
    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
    let key = STANDARD
        .decode(WEBHOOK_SECRET.trim_start_matches("whsec_"))
        .unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
    mac.update(format!("{id}.{ts}.{body}").as_bytes());
    let sig = STANDARD.encode(mac.finalize().into_bytes());
    Request::post("/hooks/resend")
        .header("svix-id", id)
        .header("svix-timestamp", ts.to_string())
        .header("svix-signature", format!("v1,{sig}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn webhooks_move_dispatches_and_suppress_hard_bounces(pool: PgPool) {
    let resend = Arc::new(Scripted::new("resend", Channel::Email));
    resend.then(Ok(Sent {
        provider_id: Some("re-1".into()),
        publish: None,
    }));
    let r = resend.clone();
    let w = world(&pool, "", move |c| c.with(r)).await;
    let ana = w.add(person("ana@example.com", false));
    let ben = w.add(person("ben@example.com", true));
    let id = w.invite("k1", ana, ben).await;
    w.settle().await;
    let (d, status, _) = email(&pool, id).await;
    assert_eq!(status, "sent");
    assert_eq!(resend.calls().len(), 1);

    let delivered = r#"{"type":"email.delivered","created_at":"2026-12-17T10:00:00Z","data":{"email_id":"re-1"}}"#;
    let (status, body) = w.call(signed("msg_1", delivered)).await;
    assert_eq!(
        (status, body.contains("accepted")),
        (StatusCode::OK, true),
        "{body}"
    );
    let (status, body) = w.call(signed("msg_1", delivered)).await;
    assert_eq!(
        (status, body.contains("duplicate")),
        (StatusCode::OK, true),
        "{body}"
    );
    w.settle().await;
    assert_eq!(email(&pool, id).await.1, "delivered");

    let bounced = r#"{"type":"email.bounced","data":{"email_id":"re-1","bounce":{"type":"Permanent","subType":"General","message":"no such mailbox"}}}"#;
    let (status, _) = w.call(signed("msg_2", bounced)).await;
    assert_eq!(status, StatusCode::OK);
    w.settle().await;
    let (_, status, reason) = email(&pool, id).await;
    assert_eq!(status, "bounced");
    assert!(reason.unwrap().contains("no such mailbox"));
    let (reason, masked): (String, String) =
        sqlx::query_as("SELECT reason, address_masked FROM suppressions WHERE lifted_at IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (reason.as_str(), masked.as_str()),
        ("bounced", "a•••@example.com")
    );
    let events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM provider_events WHERE dispatch_id = $1")
            .bind(d)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(events, 2);

    // Opened events are dropped unless the channel tracks; a bad signature is refused.
    let opened = r#"{"type":"email.opened","data":{"email_id":"re-1"}}"#;
    let (status, body) = w.call(signed("msg_3", opened)).await;
    assert_eq!((status, body.contains("ignored")), (StatusCode::OK, true));
    let mut forged = signed("msg_4", delivered);
    *forged.body_mut() = Body::from(bounced);
    let (status, _) = w.call(forged).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = w
        .call(Request::post("/hooks/dev").body(Body::from("{}")).unwrap())
        .await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "dev has no webhooks"
    );
}
