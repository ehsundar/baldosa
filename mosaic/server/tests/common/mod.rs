//! A mosaic server on a real Postgres and the local bucket, with a stand-in for identity's internal API.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{Request, StatusCode},
    routing::{delete, get, post},
};
use http_body_util::BodyExt;
use mosaic::{
    app::{AppState, router},
    config::Config,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Live sessions of the stand-in for identity.
pub type Sessions = Arc<Mutex<Vec<Uuid>>>;

async fn identity() -> (String, Sessions) {
    let sessions = Sessions::default();
    let app = Router::new()
        .route(
            "/internal/sessions",
            post(async |State(s): State<Sessions>| {
                let id = Uuid::now_v7();
                s.lock().unwrap().push(id);
                (StatusCode::CREATED, Json(json!({ "id": id })))
            }),
        )
        .route(
            "/internal/sessions/{id}/token",
            post(async |State(s): State<Sessions>, Path(id): Path<Uuid>| {
                if s.lock().unwrap().contains(&id) {
                    Ok(Json(
                        json!({ "access_token": format!("t-{id}"), "expires_in": 900 }),
                    ))
                } else {
                    Err(StatusCode::NOT_FOUND)
                }
            }),
        )
        .route(
            "/internal/sessions/{id}",
            delete(async |State(s): State<Sessions>, Path(id): Path<Uuid>| {
                s.lock().unwrap().retain(|x| *x != id);
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/internal/users/{id}",
            get(async || Json(json!({ "email": "ana@example.com", "name": "Ana" }))),
        )
        .with_state(sessions.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, sessions)
}

pub struct World {
    pub app: Router,
    pub state: AppState,
    pub db: PgPool,
    pub sessions: Sessions,
}

pub struct Mosaic {
    pub hardware_id: &'static str,
    pub secret: String,
}

pub fn mosaic(hardware_id: &'static str, secret: char) -> Mosaic {
    Mosaic {
        hardware_id,
        secret: secret.to_string().repeat(64),
    }
}

impl World {
    pub async fn new(db: PgPool) -> Self {
        let (url, sessions) = identity().await;
        let mut config = Config::defaults().unwrap();
        config.identity.internal_url = url;
        // Every test has a folder of its own in the local bucket
        config.storage.key_prefix = format!("test-{}/", Uuid::now_v7());
        bus::migrate(&db).await.unwrap();
        let state = AppState::new(config, db.clone()).unwrap();
        let app = router(state.clone());
        Self {
            app,
            state,
            db,
            sessions,
        }
    }

    pub async fn send(&self, req: Request<Body>) -> (StatusCode, Value) {
        let r = self.app.clone().oneshot(req).await.unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    pub async fn register(&self, d: &Mosaic) -> (StatusCode, Value) {
        let body = json!({ "hardware_id": d.hardware_id, "secret": d.secret, "firmware": "1.0" });
        self.send(
            Request::post("/v1/devices")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    /// The code a newly registered device shows.
    pub async fn code(&self, d: &Mosaic) -> String {
        let (status, body) = self.register(d).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["code"].as_str().unwrap().to_owned()
    }

    pub async fn device(
        &self,
        d: &Mosaic,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.send(
            Request::builder()
                .method(method)
                .uri(path)
                .header("x-mosaic-device", format!("{}:{}", d.hardware_id, d.secret))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    pub async fn enter(&self, d: &Mosaic, digits: &str) -> (StatusCode, Value) {
        self.device(d, "POST", "/v1/device/pairing", json!({ "digits": digits }))
            .await
    }

    pub async fn act(&self, user: Uuid, action: &str, body: Value) -> Value {
        let (status, result) = self
            .send(
                Request::post(format!("/v1/ui/actions/{action}"))
                    .header("x-auth-user-id", user.to_string())
                    .header("x-auth-email", "ana@example.com")
                    .header("x-auth-permissions", "mosaic.devices.*,mosaic.store.*")
                    .header("baldosa-ui", "1.3")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{action}: {result}");
        result
    }

    pub async fn screen(&self, user: Uuid, route: &str) -> (StatusCode, String) {
        let (status, body) = self
            .send(
                Request::get(format!("/v1/ui/screens{route}"))
                    .header("x-auth-user-id", user.to_string())
                    .header("x-auth-email", "ana@example.com")
                    .header("baldosa-ui", "1.3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        (status, body.to_string())
    }

    /// Types the device's code on the website; returns the route of the page with the digits, and them.
    pub async fn start(&self, user: Uuid, code: &str) -> (String, String) {
        let r = self.act(user, "devices.add", json!({ "code": code })).await;
        assert_eq!(r["status"], "ok", "{r}");
        let route = r["then"]["route"].as_str().unwrap().to_owned();
        let digits: String = sqlx::query_scalar("SELECT digits FROM pairings WHERE user_id = $1")
            .bind(user)
            .fetch_one(&self.db)
            .await
            .unwrap();
        let (_, page) = self.screen(user, &route).await;
        assert!(
            page.contains(&format!("{} {}", &digits[..3], &digits[3..])),
            "{page}"
        );
        (route, digits)
    }

    pub async fn pair(&self, user: Uuid, d: &Mosaic) -> String {
        let code = self.code(d).await;
        let (route, digits) = self.start(user, &code).await;
        let (status, body) = self.enter(d, &digits).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["owner"], "Ana");
        route
    }
}
