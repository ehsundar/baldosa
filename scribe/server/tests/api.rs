//! Scribe end to end against real Postgres (`sqlx::test`, one database per test), with a recognition that needs no
//! models: a piece says what is in it, as text.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, mpsc::Receiver};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use scribe::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
    jobs,
    recogniser::{Engine, EngineError, Heard, Job, Said},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

/// Hears "one." as a sentence and "one" as words that may still change. "crash" ends it, as a panic would, "slow" takes
/// too long, and "until" answers up to when it was told that everything is written down.
struct Reader;

impl Engine for Reader {
    fn ready(&self) -> bool {
        true
    }

    fn run(&self, jobs: Receiver<Job>) -> Result<(), EngineError> {
        while let Ok(job) = jobs.recv() {
            let text = String::from_utf8(job.piece.sound).unwrap();
            if text == "crash" {
                return Err(EngineError("crashed".into()));
            }
            if text == "slow" {
                std::thread::sleep(std::time::Duration::from_millis(1_500));
            }
            let text = match job.piece.fresh {
                Some(until) if text == "until" => (until.max(0)).to_string(),
                _ => text,
            };
            let sentence = text.ends_with('.');
            let from = job.piece.at;
            let _ = job.answer.send(Heard {
                said: sentence
                    .then(|| Said {
                        started_at: from,
                        ended_at: from + 900,
                        lang: "en".into(),
                        text: text.clone(),
                    })
                    .into_iter()
                    .collect(),
                open: if sentence { String::new() } else { text },
                lang: "en".into(),
                kept: if sentence {
                    job.piece.seq
                } else {
                    job.piece.seq - 1
                },
            });
        }
        Ok(())
    }
}

struct World {
    api: axum::Router,
    db: PgPool,
    user: Uuid,
    now: i64,
}

const DEVICE: &str = "scribe.device.*";
const WEB: &str = "scribe.view,scribe.search,scribe.conversation.*,scribe.day.*";

impl World {
    fn new(db: PgPool) -> Self {
        let mut config = Config::defaults().unwrap();
        config.limits.listening.answer_secs = 1;
        config.limits.screens.conversations = 3;
        Self {
            api: router(AppState::with_engine(config, db.clone(), Arc::new(Reader))),
            db,
            user: Uuid::now_v7(),
            now: OffsetDateTime::now_utc().unix_timestamp() * 1_000,
        }
    }

    async fn send(
        &self,
        user: Uuid,
        method: &str,
        path: &str,
        can: &str,
        body: Body,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-auth-user-id", user.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", can)
            .header("baldosa-ui", "1.9")
            .body(body)
            .unwrap();
        let r = self.api.clone().oneshot(request).await.unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// A second of sound, `seq` seconds after the start.
    async fn hear(&self, session: Uuid, seq: i64, more: &str, words: &str) -> (StatusCode, Value) {
        let at = self.now + seq * 1_000;
        let path = format!("/v1/device/sound/{session}?seq={seq}&at={at}&day=x{more}");
        self.send(
            self.user,
            "POST",
            &path,
            DEVICE,
            Body::from(words.to_owned()),
        )
        .await
    }

    async fn screen(&self, route: &str) -> Value {
        let path = format!("/v1/ui/screens{route}");
        let (status, r) = self.send(self.user, "GET", &path, WEB, Body::empty()).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }

    async fn act(&self, user: Uuid, action: &str, body: Value) -> Value {
        let path = format!("/v1/ui/actions/{action}");
        let (status, r) = self
            .send(user, "POST", &path, WEB, Body::from(body.to_string()))
            .await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }

    async fn lines(&self) -> Vec<String> {
        sqlx::query_scalar!("SELECT text FROM lines ORDER BY id")
            .fetch_all(&self.db)
            .await
            .unwrap()
    }

    async fn conversation(&self) -> i64 {
        sqlx::query_scalar!("SELECT id FROM conversations ORDER BY id LIMIT 1")
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn words_come_back_and_only_text_is_kept(db: PgPool) {
    let w = World::new(db);
    let s = Uuid::now_v7();
    let (status, r) = w.hear(s, 1, "&fresh=true", "good").await;
    assert_eq!(status, StatusCode::OK, "{r}");
    assert_eq!((&r["open"], &r["kept"]), (&json!("good"), &json!(0)));
    let (_, r) = w.hear(s, 2, "", "Good morning.").await;
    assert_eq!(r["lines"][0]["text"], "Good morning.");
    assert_eq!((&r["open"], &r["kept"]), (&json!(""), &json!(2)));
    // The answer was lost, and the device asks again: the same answer, and nothing twice
    let (_, again) = w.hear(s, 2, "", "Good morning.").await;
    assert_eq!(again, r);
    assert_eq!(w.lines().await, ["Good morning."]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn after_a_crash_the_device_starts_again(db: PgPool) {
    let w = World::new(db);
    let s = Uuid::now_v7();
    // Nothing is known about this session
    let (status, r) = w.hear(s, 5, "", "One.").await;
    assert_eq!(
        (status, &r["error"]["code"]),
        (StatusCode::PRECONDITION_FAILED, &json!("start_again"))
    );
    w.hear(s, 5, "&fresh=true", "One.").await;
    let (status, _) = w.hear(s, 6, "", "crash").await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED);
    let (status, _) = w.hear(s, 6, "&fresh=true", "Two.").await;
    assert_eq!(status, StatusCode::OK);
    // A piece is missing
    assert_eq!(
        w.hear(s, 9, "", "Three.").await.0,
        StatusCode::PRECONDITION_FAILED
    );
    assert_eq!(w.lines().await, ["One.", "Two."]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn what_is_sent_again_is_not_written_again(db: PgPool) {
    let w = World::new(db.clone());
    let s = Uuid::now_v7();
    w.hear(s, 1, "&fresh=true", "One.").await;
    // A deploy: another process knows nothing, and the device sends what it still has, from its first piece
    let mut next = World::new(db);
    (next.user, next.now) = (w.user, w.now);
    let (_, r) = next.hear(s, 1, "&fresh=true", "until").await;
    assert_eq!(r["open"], (w.now + 1_000 + 900).to_string());
    // Long after, nothing is in the way
    let (_, r) = next.hear(s, 700, "&fresh=true", "until").await;
    assert_eq!(r["open"], "0");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_piece_that_always_fails_is_not_asked_for_at_once(db: PgPool) {
    let w = World::new(db);
    let s = Uuid::now_v7();
    let (status, r) = w.hear(s, 1, "&fresh=true", "crash").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    // The device leaves it out in the end
    assert_eq!(w.hear(s, 2, "&fresh=true", "Two.").await.0, StatusCode::OK);
    // Too slow: refused, and the thread is given up
    let (status, r) = w.hear(s, 3, "", "slow").await;
    assert_eq!(
        (status, &r["error"]["code"]),
        (StatusCode::SERVICE_UNAVAILABLE, &json!("cannot_listen"))
    );
    assert_eq!(
        w.hear(s, 3, "", "Three.").await.0,
        StatusCode::PRECONDITION_FAILED
    );
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(
        w.hear(s, 3, "&fresh=true", "Three.").await.0,
        StatusCode::OK
    );
    assert_eq!(w.lines().await, ["Two.", "Three."]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_without_the_time_keeps_its_own_order(db: PgPool) {
    let mut w = World::new(db);
    let real = std::mem::replace(&mut w.now, 5_000_000);
    let s = Uuid::now_v7();
    w.hear(s, 1, "&fresh=true", "One.").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    w.hear(s, 4, "&fresh=true", "Two.").await;
    let at: Vec<OffsetDateTime> = sqlx::query_scalar!("SELECT started_at FROM lines ORDER BY id")
        .fetch_all(&w.db)
        .await
        .unwrap();
    // 3 seconds apart as the device says, however long the way was
    assert_eq!((at[1] - at[0]).whole_milliseconds(), 3_000);
    assert!((at[0].unix_timestamp() * 1_000 - real).abs() < 60_000);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_page_has_whole_days(db: PgPool) {
    let w = World::new(db);
    for (day, hour) in [(1, 9), (1, 12), (2, 9), (2, 12)] {
        sqlx::query!(
            "INSERT INTO conversations (user_id, day, started_at, ended_at)
             SELECT $1, d, t, t FROM (SELECT make_date(2026, 12, $2) AS d,
                                             make_timestamptz(2026, 12, $2, $3, 0, 0, 'UTC') AS t) x",
            w.user,
            day,
            hour
        )
        .execute(&w.db)
        .await
        .unwrap();
    }
    let page = w.screen("/scribe").await.to_string();
    assert_eq!(page.matches("/scribe/conversations/").count(), 2);
    assert!(page.contains("/scribe/before/2026-12-02"), "{page}");
    let earlier = w.screen("/scribe/before/2026-12-02").await.to_string();
    assert_eq!(earlier.matches("/scribe/conversations/").count(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn one_at_a_time_and_only_with_permission(db: PgPool) {
    let mut w = World::new(db);
    let first = w.user;
    assert_eq!(
        w.hear(Uuid::now_v7(), 1, "&fresh=true", "a").await.0,
        StatusCode::OK
    );
    // The same person's next session takes over; another person has to wait
    assert_eq!(
        w.hear(Uuid::now_v7(), 1, "&fresh=true", "a").await.0,
        StatusCode::OK
    );
    // ...and the first one does not take it back
    let (status, _) = w.hear(Uuid::now_v7(), 7, "&fresh=true", "a").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    w.user = Uuid::now_v7();
    let (status, r) = w.hear(Uuid::now_v7(), 1, "&fresh=true", "a").await;
    assert_eq!(
        (status, &r["error"]["code"]),
        (StatusCode::SERVICE_UNAVAILABLE, &json!("cannot_listen"))
    );
    let path = format!(
        "/v1/device/sound/{}?seq=1&at=1&day=x&fresh=true",
        Uuid::now_v7()
    );
    assert_eq!(
        w.send(first, "POST", &path, WEB, Body::empty()).await.0,
        StatusCode::FORBIDDEN
    );
    // A device's token opens no screen
    assert_eq!(
        w.send(first, "GET", "/v1/ui/screens/scribe", DEVICE, Body::empty())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_long_silence_starts_another_conversation(db: PgPool) {
    let w = World::new(db);
    let s = Uuid::now_v7();
    w.hear(s, 1, "&fresh=true", "One.").await;
    w.hear(s, 100, "&fresh=true", "Two.").await;
    w.hear(s, 1_000, "&fresh=true", "Three.").await;
    let n =
        sqlx::query_scalar!("SELECT array_agg(conversation_id ORDER BY id) AS \"ids!\" FROM lines")
            .fetch_one(&w.db)
            .await
            .unwrap();
    assert!(n[0] == n[1] && n[1] != n[2], "{n:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn it_is_read_found_and_deleted_on_the_web(db: PgPool) {
    let w = World::new(db);
    assert!(
        w.screen("/")
            .await
            .to_string()
            .contains("Nothing was said yet")
    );
    let s = Uuid::now_v7();
    w.hear(s, 1, "&fresh=true", "The deploy was fine.").await;
    w.hear(s, 2, "", "این کتاب را می‌خواهم.").await;
    let home = w.screen("/scribe").await.to_string();
    assert!(
        home.contains("The deploy was fine.") && home.contains("Today"),
        "{home}"
    );
    let id = w.conversation().await;
    let page = w
        .screen(&format!("/scribe/conversations/{id}"))
        .await
        .to_string();
    assert!(
        page.contains(r#""type":"transcript""#) && page.contains("این کتاب"),
        "{page}"
    );

    let found = async |q: &str| {
        let r = w.act(w.user, "search", json!({ "q": q })).await;
        let route = r["then"]["route"].as_str().unwrap().to_owned();
        w.screen(&route).await.to_string()
    };
    assert!(found("deploy FINE").await.contains("The deploy was fine."));
    assert!(found("deploy cake").await.contains("Nothing found"));
    assert!(found("100%").await.contains("Nothing found"));
    // Typed with Arabic letters and without the half-space
    assert!(found("كتاب میخواهم").await.contains("این کتاب"));

    // Not somebody else's to read or delete
    let other = Uuid::now_v7();
    let path = format!("/v1/ui/screens/scribe/conversations/{id}");
    assert_eq!(
        w.send(other, "GET", &path, WEB, Body::empty()).await.0,
        StatusCode::NOT_FOUND
    );
    w.act(
        other,
        "conversation.delete",
        json!({ "id": id.to_string() }),
    )
    .await;
    assert_eq!(w.lines().await.len(), 2);
    w.act(
        w.user,
        "conversation.delete",
        json!({ "id": id.to_string() }),
    )
    .await;
    assert!(w.lines().await.is_empty());

    w.hear(s, 3, "", "Again.").await;
    let day = OffsetDateTime::now_utc().date().to_string();
    w.act(w.user, "day.delete", json!({ "day": day })).await;
    assert!(w.lines().await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_erased_person_leaves_nothing(db: PgPool) {
    bus::migrate(&db).await.unwrap();
    let config = Config::defaults().unwrap();
    let bus = jobs::build(db.clone(), &config).await.unwrap();
    let w = World::new(db.clone());
    w.hear(Uuid::now_v7(), 1, "&fresh=true", "One.").await;
    let publisher = bus::Publisher::new("identity", config.limits.bus.clone());
    let mut c = db.acquire().await.unwrap();
    let m = bus::Message::new(kit::people::ERASED, json!({ "user_id": w.user }));
    publisher.publish(&mut c, m).await.unwrap();
    bus.drain().await.unwrap();
    assert!(w.lines().await.is_empty());
}
