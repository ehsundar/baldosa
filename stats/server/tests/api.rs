//! Stats end to end against real Postgres (`sqlx::test`, one database per test): events in, through the bus, into
//! the numbers, and out on the screens.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use bus::Bus;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use stats::{
    MIGRATOR,
    app::{AppState, router},
    config::Config,
    jobs,
    numbers::{self, Stayed, Wall, Week},
};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tower::ServiceExt;
use uuid::Uuid;

struct Stats {
    api: axum::Router,
    bus: Bus,
    db: PgPool,
}

async fn stats(db: PgPool) -> Stats {
    bus::migrate(&db).await.unwrap();
    let mut config = Config::defaults().unwrap();
    config.server.trust_cf_connecting_ip = true;
    config.limits.events.visitors.requests = 3;
    Stats {
        bus: jobs::build(db.clone(), &config).await.unwrap(),
        api: router(AppState::new(config, db.clone())),
        db,
    }
}

#[derive(Clone, Copy)]
struct Who {
    person: Option<Uuid>,
    permissions: &'static str,
}

const VISITOR: Who = Who {
    person: None,
    permissions: "",
};

fn member(person: Uuid) -> Who {
    Who {
        person: Some(person),
        permissions: "",
    }
}

impl Stats {
    async fn send(
        &self,
        who: Who,
        request: axum::http::request::Builder,
        body: Body,
    ) -> (StatusCode, Value) {
        let mut request = request
            .header("baldosa-ui", "1.6")
            .header("baldosa-client", "web/0.1.0")
            .header("cf-connecting-ip", "203.0.113.7")
            .header("content-type", "application/json");
        if let Some(p) = who.person {
            request = request
                .header("x-auth-user-id", p.to_string())
                .header("x-auth-email", "someone@example.test")
                .header("x-auth-permissions", who.permissions);
        }
        let answer = self
            .api
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = answer.status();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn events(&self, who: Who, events: Value) -> (StatusCode, Value) {
        let body = json!({ "events": events }).to_string().into();
        self.send(who, Request::post("/v1/events"), body).await
    }

    async fn get(&self, who: Who, path: &str) -> (StatusCode, Value) {
        self.send(who, Request::get(path), Body::empty()).await
    }

    /// Another app says something, and stats hears it.
    async fn said(&self, topic: &str, key: Uuid, payload: Value) {
        let (app, _) = topic.split_once('.').unwrap();
        let mut tx = self.db.begin().await.unwrap();
        bus::Publisher::new(app, Config::defaults().unwrap().limits.bus)
            .publish(
                &mut tx,
                bus::Message::new(topic, payload).key(key.to_string()),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        self.bus.drain().await.unwrap();
    }

    /// `person` had a tile from `from` days ago until `until` days ago; returns the rental and its listing.
    async fn tile(&self, person: Uuid, from: i64, until: i64) -> (Uuid, Uuid) {
        let (rental, listing) = (Uuid::now_v7(), Uuid::now_v7());
        self.said(
            "tiles.rental.started",
            person,
            json!({ "rental_id": rental, "renter_id": person, "x": 1, "y": 2, "listing_id": listing,
                    "started": ago(from), "until": ago(until) }),
        )
        .await;
        (rental, listing)
    }
}

/// Whole seconds, like Baldosa's, from one now for the whole test run.
fn ago(days: i64) -> String {
    static NOW: std::sync::OnceLock<OffsetDateTime> = std::sync::OnceLock::new();
    let now = NOW.get_or_init(|| {
        OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .expect("zero is a nanosecond")
    });
    (*now - Duration::days(days)).format(&Rfc3339).unwrap()
}

fn opened(listing: Uuid) -> Value {
    json!({ "id": Uuid::now_v7(), "type": "tiles.tile_opened", "listing_id": listing })
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn events_go_through_the_bus_a_topic_per_type(db: PgPool) {
    let s = stats(db).await;
    let ana = Uuid::now_v7();
    let (_, listing) = s.tile(ana, 1, -29).await;
    let followed =
        json!({ "id": Uuid::now_v7(), "type": "tiles.link_followed", "listing_id": listing });
    let batch = json!([
        { "id": Uuid::now_v7(), "type": "tiles.wall_opened" },
        opened(listing),
        followed,
        { "id": Uuid::now_v7(), "type": "tiles.from_the_future" },
        "nonsense",
    ]);
    let (status, body) = s.events(VISITOR, batch.clone()).await;
    assert_eq!((status, &body["taken"]), (StatusCode::ACCEPTED, &json!(3)));
    // The answer got lost and the web app sends them again
    s.events(VISITOR, batch).await;
    let topics: Vec<String> = sqlx::query_scalar(
        "SELECT topic FROM bus.messages WHERE topic LIKE 'stats.tiles.%' ORDER BY topic",
    )
    .fetch_all(&s.db)
    .await
    .unwrap();
    assert_eq!(
        topics,
        [
            "stats.tiles.link_followed",
            "stats.tiles.tile_opened",
            "stats.tiles.wall_opened"
        ]
    );
    s.bus.drain().await.unwrap();
    for metric in topics.iter().map(|t| t.trim_start_matches("stats.")) {
        let week = numbers::counted(&s.db, metric).await.unwrap();
        assert_eq!(week, Week { now: 1, before: 0 }, "{metric}");
    }

    let screen = format!("/v1/mounts/tiles/ui/screens/stats/tiles/{listing}");
    let (status, body) = s.get(member(ana), &screen).await;
    assert_eq!(status, StatusCode::OK);
    let items = &body["body"][0]["items"];
    assert_eq!(
        items[0],
        json!({ "value": "1", "label": "person opened it" })
    );
    assert_eq!(items[1]["value"], "1");
    // Nobody else's business
    assert_eq!(
        s.get(member(Uuid::now_v7()), &screen).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(s.get(VISITOR, &screen).await.0, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn looking_at_ones_own_tile_and_at_unknown_ones_counts_for_nobody(db: PgPool) {
    let s = stats(db).await;
    let ana = Uuid::now_v7();
    let (_, listing) = s.tile(ana, 1, -29).await;
    let (_, body) = s.events(member(ana), json!([opened(listing)])).await;
    assert_eq!(body["taken"], 0);
    s.events(member(ana), json!([opened(Uuid::now_v7())])).await;
    s.bus.drain().await.unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM listing_counts")
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(kept, 0);
}

/// Another picture on the tile is another listing, with numbers of its own.
#[sqlx::test(migrator = "MIGRATOR")]
async fn follows_a_tile_to_its_next_picture(db: PgPool) {
    let s = stats(db).await;
    let ana = Uuid::now_v7();
    let (rental, first) = s.tile(ana, 1, -29).await;
    let second = Uuid::now_v7();
    let changed = json!({ "rental_id": rental, "renter_id": ana, "listing_id": second });
    s.said("tiles.rental.listing_changed", ana, changed).await;
    let (_, body) = s.events(member(ana), json!([opened(second)])).await;
    assert_eq!(body["taken"], 0, "her own tile, also with the new picture");
    s.events(VISITOR, json!([opened(second)])).await;
    s.bus.drain().await.unwrap();
    let screen = |l: Uuid| format!("/v1/mounts/tiles/ui/screens/stats/tiles/{l}");
    let (status, body) = s.get(member(ana), &screen(second)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["body"][0]["items"][0]["value"], "1");
    let (status, _) = s.get(member(ana), &screen(first)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_tile_that_came_down_stays_down_until_it_is_renewed(db: PgPool) {
    let s = stats(db).await;
    let ana = Uuid::now_v7();
    let (rental, listing) = s.tile(ana, 30, 0).await;
    let said = json!({ "rental_id": rental, "renter_id": ana, "listing_id": listing,
                       "started": ago(30), "until": ago(-7) });
    let down = async || numbers::came_down(&s.db).await.unwrap().now;
    s.said("tiles.rental.ended", ana, said.clone()).await;
    s.said("tiles.rental.restated", ana, said.clone()).await;
    assert_eq!(down().await, 1);
    s.said("tiles.rental.renewed", ana, said).await;
    assert_eq!(down().await, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn too_much_is_refused(db: PgPool) {
    let s = stats(db).await;
    let many = json!(vec![opened(Uuid::now_v7()); 51]);
    assert_eq!(s.events(VISITOR, many).await.0, StatusCode::BAD_REQUEST);
    for _ in 0..3 {
        assert_eq!(s.events(VISITOR, json!([])).await.0, StatusCode::ACCEPTED);
    }
    assert_eq!(
        s.events(VISITOR, json!([])).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    // A person has a limit of their own
    let ana = member(Uuid::now_v7());
    assert_eq!(s.events(ana, json!([])).await.0, StatusCode::ACCEPTED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn knows_who_stayed_after_the_first_month(db: PgPool) {
    let s = stats(db).await;
    // Left when the month was over; the bus says so a little later
    let left = Uuid::now_v7();
    let (rental, _) = s.tile(left, 40, 10).await;
    let ended =
        json!({ "rental_id": rental, "renter_id": left, "listing_id": null, "status": "grace" });
    s.said("tiles.rental.ended", left, ended).await;
    // Extended
    let extended = Uuid::now_v7();
    let (rental, listing) = s.tile(extended, 40, 10).await;
    s.said(
        "tiles.rental.renewed",
        extended,
        json!({ "rental_id": rental, "renter_id": extended, "listing_id": listing,
                "started": ago(40), "until": ago(3) }),
    )
    .await;
    // Another tile later
    let again = Uuid::now_v7();
    s.tile(again, 50, 20).await;
    s.tile(again, 5, -25).await;
    // Still in the first month
    s.tile(Uuid::now_v7(), 2, -28).await;
    assert_eq!(
        numbers::stayed(&s.db, 30).await.unwrap(),
        Stayed {
            stayed: 2,
            people: 3
        }
    );
    assert_eq!(
        numbers::went_up(&s.db).await.unwrap(),
        Week { now: 2, before: 0 }
    );
    assert_eq!(
        numbers::came_down(&s.db).await.unwrap(),
        Week { now: 1, before: 0 }
    );
    // Who deletes their account still counts, but no row says who it was.
    s.said("identity.user.erased", again, json!({ "user_id": again }))
        .await;
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM rentals WHERE renter_id = $1")
        .bind(again)
        .fetch_one(&s.db)
        .await
        .unwrap();
    assert_eq!(kept, 0);
    assert_eq!(numbers::stayed(&s.db, 30).await.unwrap().stayed, 2);
    let days = numbers::going_up(&s.db, 14).await.unwrap();
    assert_eq!(days.len(), 14);
    assert_eq!(days[11].tiles, 1);
    assert_eq!(days.iter().map(|d| d.tiles).sum::<i64>(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn counts_people_and_the_wall_and_asks_once_for_what_is_up(db: PgPool) {
    let s = stats(db).await;
    for signed_in in [true, false, true] {
        let id = Uuid::now_v7();
        s.said(
            "identity.user.created",
            id,
            json!({ "user_id": id, "signed_in": signed_in }),
        )
        .await;
    }
    let invited = Uuid::now_v7();
    for topic in ["identity.user.first_sign_in", "identity.user.updated"] {
        s.said(topic, invited, json!({ "user_id": invited })).await;
    }
    assert_eq!(
        numbers::counted(&s.db, "people.new").await.unwrap(),
        Week { now: 3, before: 0 }
    );
    for lit in [10, 12] {
        let measured = json!({ "tiles": 100, "lit": lit });
        s.said("tiles.wall.measured", Uuid::nil(), measured).await;
    }
    assert_eq!(
        numbers::wall(&s.db).await.unwrap(),
        Some(Wall {
            tiles: 100,
            lit: 12
        })
    );
    let asked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bus.messages WHERE topic = 'stats.rentals.wanted'",
    )
    .fetch_one(&s.db)
    .await
    .unwrap();
    assert_eq!(asked, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_page_is_for_admins(db: PgPool) {
    let s = stats(db).await;
    let admin = Who {
        permissions: "stats.admin.*",
        ..member(Uuid::now_v7())
    };
    let page = "/v1/ui/screens/admin";
    let (status, body) = s.get(admin, page).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["title"], "How it's going");
    let week = "/v1/ui/screens/admin/week";
    let (status, body) = s.get(admin, week).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.to_string().contains("tiles went up"), "{body}");
    assert_eq!(
        s.get(member(Uuid::now_v7()), week).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        s.get(member(Uuid::now_v7()), page).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(s.get(VISITOR, page).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        s.get(admin, "/v1/ui/screens/other").await.0,
        StatusCode::NOT_FOUND
    );
    let (status, section) = s.get(admin, "/v1/admin").await;
    assert_eq!((status, &section["app"]), (StatusCode::OK, &json!("stats")));
    assert_eq!(s.get(VISITOR, "/healthz").await.0, StatusCode::OK);
}
