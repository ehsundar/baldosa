//! The media pipeline end to end (`docs/08-media-pipeline.md`): presign → browser-style `PUT` to MinIO
//! → complete → worker → variants in the public bucket → image ready → listing republished; the
//! rejections, the authorisation rules, moderation purges and the cleanup.
//!
//! Each MinIO test uses its own throw-away buckets. When MinIO is not reachable those tests are
//! skipped with a note (`BALDOSA_REQUIRE_MINIO=1` makes that a failure).
#![allow(clippy::unwrap_used)]

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use baldosa_api::{
    app::{AppState, router},
    config::Config,
    db::MIGRATOR,
    media::{
        cleanup::Cleanup,
        worker::{self, Outcome, Worker},
    },
    outbox, published,
    publisher::Publisher,
    repo::{
        images,
        listing_images::{self, ListingImagesError},
    },
    storage::{CACHE_IMMUTABLE, MemoryStore, ObjectStore, S3Bucket, Storage, WEBP},
};
use http_body_util::BodyExt;
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, codecs};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;
use uuid::Uuid;

const WEB_ORIGIN: &str = "http://localhost:5173";

struct Buckets {
    storage: Storage,
    private: String,
    public: String,
}

impl Buckets {
    /// Two fresh buckets, or `None` (skip) when MinIO is unreachable.
    async fn new(config: &Config) -> Option<Self> {
        let storage = Storage::new(&config.storage);
        let private = format!("baldosa-test-p-{}", Uuid::now_v7().simple());
        let public = format!("baldosa-test-q-{}", Uuid::now_v7().simple());
        if let Err(err) = storage.create_bucket(&private).await {
            assert!(
                std::env::var("BALDOSA_REQUIRE_MINIO").as_deref() != Ok("1"),
                "MinIO is required but unreachable: {err}"
            );
            eprintln!("skipping: MinIO not reachable ({err}); run `just infra-up`");
            return None;
        }
        storage.create_bucket(&public).await.unwrap();
        Some(Self {
            storage,
            private,
            public,
        })
    }

    fn private(&self) -> S3Bucket {
        self.storage.bucket(&self.private)
    }

    fn public(&self) -> S3Bucket {
        self.storage.bucket(&self.public)
    }

    fn configure(&self, c: &mut Config) {
        c.storage.private_bucket = self.private.clone();
        c.storage.public_bucket = self.public.clone();
        c.public.cdn_base_url = format!("http://localhost:9000/{}", self.public);
    }

    async fn drop_all(self) {
        self.storage.delete_bucket(&self.private).await.unwrap();
        self.storage.delete_bucket(&self.public).await.unwrap();
    }
}

fn base_config() -> Config {
    let mut c = Config::defaults().unwrap();
    c.dev_auth = true;
    c
}

struct Resp {
    status: StatusCode,
    body: Value,
}

async fn send(app: &Router, req: Request<Body>) -> Resp {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Resp { status, body }
}

async fn sign_in(app: &Router, email: &str) -> (String, Uuid) {
    let resp = app
        .clone()
        .oneshot(
            Request::post("/v1/auth/dev")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-baldosa-client", "web")
                .body(Body::from(json!({ "email": email }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let cookie = resp.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    (
        cookie,
        body["user"]["id"].as_str().unwrap().parse().unwrap(),
    )
}

async fn post(app: &Router, cookie: &str, path: &str, body: Value) -> Resp {
    send(
        app,
        Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .header(header::COOKIE, cookie)
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn get(app: &Router, cookie: &str, path: &str) -> Resp {
    send(
        app,
        Request::get(path)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

/// Left half red, right half blue.
fn halves(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, _| {
        if x < w / 2 {
            Rgb([220, 20, 20])
        } else {
            Rgb([20, 20, 220])
        }
    })
}

fn jpeg(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    out
}

fn png(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    out
}

/// Asks for a slot and `PUT`s `bytes` the way a browser on the web origin does. Returns the upload id.
async fn upload(app: &Router, cookie: &str, content_type: &str, bytes: &[u8]) -> Uuid {
    let slot = post(
        app,
        cookie,
        "/v1/media/uploads",
        json!({ "content_type": content_type, "size_bytes": bytes.len() }),
    )
    .await;
    assert_eq!(slot.status, StatusCode::CREATED, "{}", slot.body);
    let status = browser_put(&slot.body, bytes).await;
    assert!(status.is_success(), "PUT answered {status}");
    slot.body["upload_id"].as_str().unwrap().parse().unwrap()
}

async fn browser_put(slot: &Value, bytes: &[u8]) -> reqwest::StatusCode {
    let client = reqwest::Client::new();
    let mut put = client
        .put(slot["put_url"].as_str().unwrap())
        .header("origin", WEB_ORIGIN)
        .body(bytes.to_vec());
    for (k, v) in slot["headers"].as_object().unwrap() {
        put = put.header(k.as_str(), v.as_str().unwrap());
    }
    put.send().await.unwrap().status()
}

fn worker(pool: &PgPool, b: &Buckets, c: &Config) -> Worker<S3Bucket, S3Bucket> {
    Worker::new(pool.clone(), b.private(), b.public(), c)
}

fn decoded_side(bytes: &[u8]) -> u32 {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).unwrap();
    assert_eq!(img.width(), img.height());
    img.width()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn upload_process_and_publish_through_minio(pool: PgPool) {
    let mut c = base_config();
    let Some(b) = Buckets::new(&c).await else {
        return;
    };
    b.configure(&mut c);
    common::world(&pool).await;
    let app = router(AppState::new(pool.clone(), c.clone())).unwrap();
    let (cookie, user) = sign_in(&app, "ana@example.com").await;
    let original = jpeg(&halves(1200, 900));

    // The slot: presigned PUT bound to type and length, short-lived.
    let slot = post(
        &app,
        &cookie,
        "/v1/media/uploads",
        json!({ "content_type": "image/jpeg", "size_bytes": original.len() }),
    )
    .await;
    assert_eq!(slot.status, StatusCode::CREATED, "{}", slot.body);
    let url = slot.body["put_url"].as_str().unwrap();
    let upload_id = slot.body["upload_id"].as_str().unwrap();
    assert!(
        url.contains(&format!("/{}/incoming/{upload_id}?", b.private)),
        "{url}"
    );
    assert!(url.contains("X-Amz-Expires=900"));
    assert_eq!(slot.body["method"], "PUT");
    assert_eq!(
        slot.body["headers"],
        json!({ "content-type": "image/jpeg" })
    );

    // CORS preflight as a browser on the web origin sends it.
    let preflight = reqwest::Client::new()
        .request(reqwest::Method::OPTIONS, url)
        .header("origin", WEB_ORIGIN)
        .header("access-control-request-method", "PUT")
        .header("access-control-request-headers", "content-type")
        .send()
        .await
        .unwrap();
    assert!(preflight.status().is_success(), "{}", preflight.status());
    let allowed = preflight
        .headers()
        .get("access-control-allow-origin")
        .map(|v| v.to_str().unwrap().to_owned());
    assert!(
        allowed.as_deref() == Some(WEB_ORIGIN) || allowed.as_deref() == Some("*"),
        "{allowed:?}"
    );

    // A body of another length does not match the signature.
    let short = browser_put(&slot.body, &original[..original.len() - 1]).await;
    assert!(short.is_client_error(), "{short}");
    // Completing before the bytes arrived.
    let early = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{upload_id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(early.status, StatusCode::CONFLICT);
    assert_eq!(early.body["error"]["code"], "upload_not_received");

    // The real PUT, with the browser's Origin: CORS headers come back.
    let resp = reqwest::Client::new()
        .put(url)
        .header("origin", WEB_ORIGIN)
        .header("content-type", "image/jpeg")
        .body(original.clone())
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());
    assert!(resp.headers().contains_key("access-control-allow-origin"));

    let done = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{upload_id}/complete"),
        json!({ "crop": { "x": 0, "y": 0, "size": 600 } }),
    )
    .await;
    assert_eq!(done.status, StatusCode::ACCEPTED, "{}", done.body);
    assert_eq!(done.body["status"], "processing");
    let image: Uuid = done.body["image_id"].as_str().unwrap().parse().unwrap();
    // Completing again answers with the same image.
    let again = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{upload_id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(again.status, StatusCode::ACCEPTED);
    assert_eq!(again.body["image_id"], image.to_string());

    // A listing on the wall already shows the processing image (as its tile).
    let listing = common::placed_listing(&pool, user, "Shop", &[image], (3, 4)).await;
    sqlx::query!("DELETE FROM publish_jobs")
        .execute(&pool)
        .await
        .unwrap();
    let view = get(&app, &cookie, &format!("/v1/media/images/{image}")).await;
    assert_eq!(view.body["status"], "processing");
    assert!(view.body.get("urls").is_none());

    let done = worker(&pool, &b, &c).drain().await.unwrap();
    assert_eq!(done, vec![(image, Outcome::Ready)]);

    // Variants: right sizes (never upscaled), WebP, immutable.
    let public = b.public();
    for (nominal, side) in [(64, 64), (256, 256), (1024, 600)] {
        let key = published::image_key(image, nominal);
        let meta = public.head(&key).await.unwrap().unwrap();
        assert_eq!(meta.content_type.as_deref(), Some(WEBP));
        assert_eq!(meta.cache_control.as_deref(), Some(CACHE_IMMUTABLE));
        assert_eq!(
            decoded_side(&public.get(&key).await.unwrap().unwrap()),
            side
        );
    }
    // The original moved to originals/.
    let private = b.private();
    assert!(
        private
            .head(&format!("originals/{upload_id}"))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        private
            .head(&format!("incoming/{upload_id}"))
            .await
            .unwrap()
            .is_none()
    );

    let view = get(&app, &cookie, &format!("/v1/media/images/{image}")).await;
    assert_eq!(view.status, StatusCode::OK);
    assert_eq!(view.body["status"], "ready");
    assert_eq!(view.body["crop"], json!({ "x": 0, "y": 0, "size": 600 }));
    assert_eq!(
        (
            view.body["original_width"].clone(),
            view.body["original_height"].clone()
        ),
        (json!(1200), json!(900))
    );
    let accent = view.body["accent_color"].as_str().unwrap();
    assert!(
        accent.starts_with("#D") || accent.starts_with("#C") || accent.starts_with("#E"),
        "{accent}"
    );
    assert_eq!(
        view.body["urls"]["256"],
        format!("http://localhost:9000/{}/i/{image}/256.webp", b.public)
    );
    let original_url = view.body["original_url"].as_str().unwrap();
    let fetched = reqwest::get(original_url)
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(fetched.as_ref(), original.as_slice());

    // image_ready republished the listing and queued its chunk in the same transaction.
    let kinds: Vec<(String, String)> =
        sqlx::query!("SELECT kind, key FROM publish_jobs ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.kind, r.key))
            .collect();
    assert!(
        kinds.contains(&("listing".to_owned(), listing.to_string())),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&("chunk".to_owned(), "0,0".to_owned())),
        "{kinds:?}"
    );

    // Re-crop: a new image from the stored original; the old one is untouched.
    let recrop = post(
        &app,
        &cookie,
        &format!("/v1/media/images/{image}/recrop"),
        json!({ "crop": { "x": 600, "y": 0, "size": 600 } }),
    )
    .await;
    assert_eq!(recrop.status, StatusCode::ACCEPTED, "{}", recrop.body);
    let second: Uuid = recrop.body["image_id"].as_str().unwrap().parse().unwrap();
    assert_ne!(second, image);
    let outside = post(
        &app,
        &cookie,
        &format!("/v1/media/images/{image}/recrop"),
        json!({ "crop": { "x": 700, "y": 0, "size": 600 } }),
    )
    .await;
    assert_eq!(outside.status, StatusCode::BAD_REQUEST, "{}", outside.body);
    assert_eq!(
        worker(&pool, &b, &c).drain().await.unwrap(),
        vec![(second, Outcome::Ready)]
    );
    let blue = get(&app, &cookie, &format!("/v1/media/images/{second}")).await;
    let accent = blue.body["accent_color"].as_str().unwrap();
    assert!(
        accent.ends_with("DC") || accent.ends_with("DB") || accent.ends_with("DD"),
        "{accent}"
    );
    assert!(
        public
            .head(&published::image_key(image, 64))
            .await
            .unwrap()
            .is_some()
    );

    b.drop_all().await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn rejects_bad_uploads(pool: PgPool) {
    let mut c = base_config();
    let Some(b) = Buckets::new(&c).await else {
        return;
    };
    b.configure(&mut c);
    c.limits.images.max_original_megapixels = 1;
    let app = router(AppState::new(pool.clone(), c.clone())).unwrap();
    let (cookie, _) = sign_in(&app, "ana@example.com").await;
    let slot = |ct: &str, size: u64| json!({ "content_type": ct, "size_bytes": size });

    // Wrong type, too big, empty.
    let r = post(&app, &cookie, "/v1/media/uploads", slot("image/gif", 10)).await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(r.body["error"]["code"], "unsupported_media_type");
    let r = post(
        &app,
        &cookie,
        "/v1/media/uploads",
        slot("image/jpeg", 26_214_401),
    )
    .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(r.body["error"]["message"], "Files can be up to 25 MB.");
    let r = post(&app, &cookie, "/v1/media/uploads", slot("image/jpeg", 0)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Bytes that are not what was declared: refused on complete, object deleted.
    let bytes = png(&halves(400, 400));
    let id = upload(&app, &cookie, "image/jpeg", &bytes).await;
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{}", r.body);
    assert!(
        b.private()
            .head(&format!("incoming/{id}"))
            .await
            .unwrap()
            .is_none()
    );
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(r.body["error"]["code"], "upload_expired");

    // Not a square crop, or too small a crop.
    let id = upload(&app, &cookie, "image/jpeg", &jpeg(&halves(600, 400))).await;
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({ "crop": { "x": 0, "y": 0, "width": 300, "height": 200 } }),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({ "crop": { "x": 0, "y": 0, "size": 100 } }),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.body["error"]["message"],
        "The crop is too small: at least 256 × 256 pixels."
    );
    // A crop outside the picture passes complete (dimensions unknown) and fails in the worker.
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({ "crop": { "x": 300, "y": 0, "size": 400 } }),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let outside: Uuid = r.body["image_id"].as_str().unwrap().parse().unwrap();

    // A decompression bomb: a tiny file of 2 MP with a 1 MP cap.
    let bomb = png(&RgbImage::from_pixel(2000, 1000, Rgb([1, 2, 3])));
    let id = upload(&app, &cookie, "image/png", &bomb).await;
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    let bomb_image: Uuid = r.body["image_id"].as_str().unwrap().parse().unwrap();

    let mut done = worker(&pool, &b, &c).drain().await.unwrap();
    done.sort_by_key(|(id, _)| *id);
    assert_eq!(
        done,
        vec![
            (
                outside,
                Outcome::Failed("The crop must lie inside the picture (600 × 400 pixels).".into())
            ),
            (
                bomb_image,
                Outcome::Failed("Pictures can have up to 1 megapixels.".into())
            ),
        ]
    );
    let view = get(&app, &cookie, &format!("/v1/media/images/{bomb_image}")).await;
    assert_eq!(view.body["status"], "failed");
    assert_eq!(
        view.body["failure_reason"],
        "Pictures can have up to 1 megapixels."
    );
    assert!(
        b.public()
            .list(&format!("i/{bomb_image}/"))
            .await
            .unwrap()
            .is_empty()
    );

    b.drop_all().await;
}

/// Sizes are re-checked: `complete` requires exactly `size_bytes`, and the worker refuses an original
/// replaced after `complete` through the still-valid slot. MinIO refuses bodies of another length
/// (the signature covers `Content-Length`); a bucket that does not (R2 may not) is simulated by
/// writing the object with the bucket's own credentials.
#[sqlx::test(migrator = "MIGRATOR")]
async fn sizes_are_rechecked_on_complete_and_in_the_worker(pool: PgPool) {
    let mut c = base_config();
    let Some(b) = Buckets::new(&c).await else {
        return;
    };
    b.configure(&mut c);
    let app = router(AppState::new(pool.clone(), c.clone())).unwrap();
    let (cookie, _) = sign_in(&app, "ana@example.com").await;
    let original = jpeg(&halves(400, 400));
    let mut longer = original.clone();
    longer.extend([0u8; 64]);
    let slot_for = |len: usize| json!({ "content_type": "image/jpeg", "size_bytes": len });

    // A body longer than size_bytes does not match the signature.
    let slot = post(&app, &cookie, "/v1/media/uploads", slot_for(original.len())).await;
    assert_eq!(slot.status, StatusCode::CREATED, "{}", slot.body);
    let status = browser_put(&slot.body, &longer).await;
    assert!(status.is_client_error(), "{status}");
    // The object is longer than announced anyway: refused on complete and deleted.
    let id = slot.body["upload_id"].as_str().unwrap().to_owned();
    b.private()
        .put(
            &format!("incoming/{id}"),
            longer.clone(),
            "image/jpeg",
            "private",
        )
        .await
        .unwrap();
    let complete = format!("/v1/media/uploads/{id}/complete");
    let r = post(&app, &cookie, &complete, json!({})).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.body);
    assert_eq!(r.body["error"]["code"], "upload_size_mismatch");
    assert!(
        b.private()
            .head(&format!("incoming/{id}"))
            .await
            .unwrap()
            .is_none()
    );
    let r = post(&app, &cookie, &complete, json!({})).await;
    assert_eq!(r.body["error"]["code"], "upload_expired");

    // Re-PUT after complete: a longer body is refused by the signature; a longer object written
    // anyway fails the image in the worker, which never reads more than the recorded size + 1.
    let slot = post(&app, &cookie, "/v1/media/uploads", slot_for(original.len())).await;
    assert!(browser_put(&slot.body, &original).await.is_success());
    let id = slot.body["upload_id"].as_str().unwrap().to_owned();
    let r = post(
        &app,
        &cookie,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.body);
    let image: Uuid = r.body["image_id"].as_str().unwrap().parse().unwrap();
    let status = browser_put(&slot.body, &longer).await;
    assert!(status.is_client_error(), "{status}");
    b.private()
        .put(&format!("incoming/{id}"), longer, "image/jpeg", "private")
        .await
        .unwrap();
    assert_eq!(
        worker(&pool, &b, &c).drain().await.unwrap(),
        vec![(image, Outcome::Failed(worker::CHANGED.to_owned()))]
    );
    assert!(
        b.public()
            .list(&format!("i/{image}/"))
            .await
            .unwrap()
            .is_empty()
    );

    b.drop_all().await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn uploads_and_images_belong_to_their_owner(pool: PgPool) {
    let mut c = base_config();
    let Some(b) = Buckets::new(&c).await else {
        return;
    };
    b.configure(&mut c);
    common::world(&pool).await;
    let app = router(AppState::new(pool.clone(), c.clone())).unwrap();
    let (ana, ana_id) = sign_in(&app, "ana@example.com").await;
    let (bo, bo_id) = sign_in(&app, "bo@example.com").await;

    let id = upload(&app, &ana, "image/jpeg", &jpeg(&halves(400, 400))).await;
    // Bo cannot complete Ana's upload.
    let r = post(
        &app,
        &bo,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = post(
        &app,
        &ana,
        &format!("/v1/media/uploads/{id}/complete"),
        json!({}),
    )
    .await;
    let image: Uuid = r.body["image_id"].as_str().unwrap().parse().unwrap();
    // Nor see or re-crop her image.
    assert_eq!(
        get(&app, &bo, &format!("/v1/media/images/{image}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let r = post(
        &app,
        &bo,
        &format!("/v1/media/images/{image}/recrop"),
        json!({ "crop": { "x": 0, "y": 0, "size": 300 } }),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // Signed out: 401.
    let r = send(
        &app,
        Request::post("/v1/media/uploads")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-baldosa-client", "web")
            .body(Body::from(
                json!({ "content_type": "image/jpeg", "size_bytes": 5 }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    // Nor attach it to his listing (nor attach his picture to hers).
    let bo_image = common::ready_image(&pool, bo_id, "#112233").await;
    let bo_listing = common::placed_listing(&pool, bo_id, "Bo", &[bo_image], (1, 1)).await;
    let mut tx = pool.begin().await.unwrap();
    let err = listing_images::replace(&mut tx, bo_id, bo_listing, &[image], 10)
        .await
        .unwrap_err();
    assert!(matches!(err, ListingImagesError::Unavailable { image: i } if i == image));
    drop(tx);
    let ana_image = common::ready_image(&pool, ana_id, "#445566").await;
    let ana_listing = common::placed_listing(&pool, ana_id, "Ana", &[ana_image], (2, 2)).await;
    let mut tx = pool.begin().await.unwrap();
    assert!(
        listing_images::replace(&mut tx, ana_id, ana_listing, &[bo_image], 10)
            .await
            .is_err()
    );
    drop(tx);

    // Ordered images: reorder (first = tile), caps, duplicates.
    let mut tx = pool.begin().await.unwrap();
    listing_images::replace(&mut tx, ana_id, ana_listing, &[image, ana_image], 10)
        .await
        .unwrap();
    assert_eq!(
        listing_images::ordered(&mut tx, ana_listing).await.unwrap(),
        vec![image, ana_image]
    );
    assert!(matches!(
        listing_images::replace(&mut tx, ana_id, ana_listing, &[image, ana_image], 1).await,
        Err(ListingImagesError::TooMany { max: 1 })
    ));
    assert!(matches!(
        listing_images::replace(&mut tx, ana_id, ana_listing, &[image, image], 10).await,
        Err(ListingImagesError::Duplicate)
    ));
    assert!(matches!(
        listing_images::replace(&mut tx, ana_id, ana_listing, &[], 10).await,
        Err(ListingImagesError::Empty)
    ));
    listing_images::replace(&mut tx, ana_id, ana_listing, &[ana_image, image], 10)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    b.drop_all().await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn per_user_caps(pool: PgPool) {
    let mut c = base_config();
    c.limits.images.pending_slots_per_user = 2;
    c.limits.images.originals_bytes_per_user = 1_000;
    let app = router(AppState::new(pool.clone(), c)).unwrap();
    let (cookie, _) = sign_in(&app, "ana@example.com").await;
    let slot = |size: u64| json!({ "content_type": "image/png", "size_bytes": size });
    // Presigning needs no network, so this test runs without MinIO.
    assert_eq!(
        post(&app, &cookie, "/v1/media/uploads", slot(10))
            .await
            .status,
        StatusCode::CREATED
    );
    let r = post(&app, &cookie, "/v1/media/uploads", slot(991)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(
        r.body["error"]["details"],
        json!({ "limit": "originals_bytes_per_user", "value": 1000 })
    );
    assert_eq!(
        post(&app, &cookie, "/v1/media/uploads", slot(10))
            .await
            .status,
        StatusCode::CREATED
    );
    let r = post(&app, &cookie, "/v1/media/uploads", slot(10)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.body["error"]["code"], "limit_reached");
    assert_eq!(
        r.body["error"]["details"]["limit"],
        "pending_slots_per_user"
    );
}

/// An uploaded, processed image (written directly, as the worker would leave it).
async fn processed_image(pool: &PgPool, owner: Uuid, public: &MemoryStore) -> (Uuid, Uuid) {
    let upload = Uuid::now_v7();
    let image = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO uploads (id, owner_id, object_key, content_type, declared_bytes, actual_bytes,
                              status, expires_at, completed_at)
         VALUES ($1, $2, $3, 'image/png', 10, 10, 'completed', now(), now())",
        upload,
        owner,
        format!("originals/{upload}")
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO images (id, owner_id, upload_id, status, accent_color, ready_at)
         VALUES ($1, $2, $3, 'ready', '#123456', now())",
        image,
        owner,
        upload
    )
    .execute(pool)
    .await
    .unwrap();
    for size in [64, 256, 1024] {
        public
            .put(
                &published::image_key(image, size),
                vec![1],
                WEBP,
                CACHE_IMMUTABLE,
            )
            .await
            .unwrap();
    }
    (upload, image)
}

/// Stores a real original for `upload` and records its size, as `complete` would.
async fn put_original(pool: &PgPool, private: &MemoryStore, upload: Uuid) {
    let bytes = png(&halves(400, 400));
    let size = i64::try_from(bytes.len()).unwrap();
    private
        .put(
            &format!("originals/{upload}"),
            bytes,
            "image/png",
            "private",
        )
        .await
        .unwrap();
    sqlx::query!(
        "UPDATE uploads SET actual_bytes = $2, declared_bytes = $2 WHERE id = $1",
        upload,
        size
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Hides `listing` (moderation) and lets the publisher purge its pictures.
async fn hide(pool: &PgPool, publisher: &Publisher<MemoryStore>, listing: Uuid) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
        listing
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_hidden(&mut tx, listing).await.unwrap();
    tx.commit().await.unwrap();
    publisher.drain().await.unwrap();
}

async fn unhide(pool: &PgPool, listing: Uuid) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'visible' WHERE id = $1",
        listing
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_unhidden(&mut tx, listing).await.unwrap();
    tx.commit().await.unwrap();
}

/// A worker that claimed a regenerated image, stalled, and lost its claim when the image was purged
/// and queued again cannot finish it: the claim fence is `claim_id`, which `restore_for` does not
/// reset (it does reset the retry budget, `attempts`).
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_stale_claim_cannot_finish_a_purged_and_requeued_image(pool: PgPool) {
    let c = base_config();
    common::world(&pool).await;
    let owner = common::user(&pool, "Ana").await;
    let (public, private) = (MemoryStore::new(), MemoryStore::new());
    let (upload, image) = processed_image(&pool, owner, &public).await;
    put_original(&pool, &private, upload).await;
    let listing = common::placed_listing(&pool, owner, "Ana", &[image], (0, 0)).await;
    let publisher = Publisher::new(pool.clone(), public.clone(), &c);
    publisher.drain().await.unwrap();

    // hide → purge → unhide: queued for regeneration; a worker claims it and stalls.
    hide(&pool, &publisher, listing).await;
    unhide(&pool, listing).await;
    let stale = images::claim(&pool, 10, 0).await.unwrap();
    assert_eq!(stale.len(), 1);
    let stale = stale[0].clone();
    assert_eq!(stale.attempts, 1);

    // Hidden and purged again while it worked, then unhidden: queued anew, claimed by another worker.
    hide(&pool, &publisher, listing).await;
    assert_eq!(
        images::get(&pool, image).await.unwrap().unwrap().variants,
        "purged"
    );
    unhide(&pool, listing).await;
    let fresh = images::claim(&pool, 10, 0).await.unwrap();
    assert_eq!(fresh.len(), 1);
    // Same retry budget as the stale claim (attempts were reset), but a different fence.
    assert_eq!(fresh[0].attempts, stale.attempts);
    assert_ne!(fresh[0].claim_id, stale.claim_id);

    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        images::lock_claim(&mut tx, image, stale.claim_id)
            .await
            .unwrap(),
        None,
        "the stale worker's result must be dropped"
    );
    assert_eq!(
        images::lock_claim(&mut tx, image, fresh[0].claim_id)
            .await
            .unwrap()
            .as_deref(),
        Some("live")
    );
    tx.rollback().await.unwrap();
    // A stale retry is ignored too; the fresh claim keeps its lease.
    images::retry_later(&pool, image, stale.claim_id, "stale", 0)
        .await
        .unwrap();
    let last_error = sqlx::query_scalar!("SELECT last_error FROM images WHERE id = $1", image)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(last_error, None);
}

/// The original in the private bucket is not the size `complete` recorded (replaced through the
/// still-valid presigned `PUT`): the worker fails the image without reading it whole.
#[sqlx::test(migrator = "MIGRATOR")]
async fn the_worker_refuses_an_original_that_changed_size(pool: PgPool) {
    let c = base_config();
    let owner = common::user(&pool, "Ana").await;
    let (public, private) = (MemoryStore::new(), MemoryStore::new());
    let (upload, _) = processed_image(&pool, owner, &public).await;
    put_original(&pool, &private, upload).await;
    let mut bigger = png(&halves(400, 400));
    bigger.extend(std::iter::repeat_n(0u8, 4096));
    private
        .put(
            &format!("originals/{upload}"),
            bigger,
            "image/png",
            "private",
        )
        .await
        .unwrap();
    let image = Uuid::now_v7();
    images::insert_processing(&pool, image, owner, upload, None)
        .await
        .unwrap();
    let done = Worker::new(pool.clone(), private.clone(), public.clone(), &c)
        .drain()
        .await
        .unwrap();
    assert_eq!(
        done,
        vec![(image, Outcome::Failed(worker::CHANGED.to_owned()))]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn hiding_purges_pictures_and_unhiding_regenerates_them(pool: PgPool) {
    let c = base_config();
    common::world(&pool).await;
    let owner = common::user(&pool, "Ana").await;
    let public = MemoryStore::new();
    let private = MemoryStore::new();
    let (upload, image) = processed_image(&pool, owner, &public).await;
    put_original(&pool, &private, upload).await;
    let listing = common::placed_listing(&pool, owner, "Ana", &[image], (0, 0)).await;
    let publisher = Publisher::new(pool.clone(), public.clone(), &c);
    publisher.drain().await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
        listing
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_hidden(&mut tx, listing).await.unwrap();
    tx.commit().await.unwrap();
    publisher.drain().await.unwrap();
    assert!(
        public
            .list(&format!("i/{image}/"))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        images::get(&pool, image).await.unwrap().unwrap().variants,
        "purged"
    );

    // Editing the hidden listing does not bring the picture back.
    let mut tx = pool.begin().await.unwrap();
    outbox::listing_edited(&mut tx, listing).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        images::get(&pool, image).await.unwrap().unwrap().status,
        "ready"
    );

    // Unhiding regenerates the variants from the original, then republishes.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'visible' WHERE id = $1",
        listing
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_unhidden(&mut tx, listing).await.unwrap();
    tx.commit().await.unwrap();
    let restored = images::get(&pool, image).await.unwrap().unwrap();
    assert_eq!(
        (restored.status.as_str(), restored.variants.as_str()),
        ("processing", "live")
    );
    let done = Worker::new(pool.clone(), private.clone(), public.clone(), &c)
        .drain()
        .await
        .unwrap();
    assert_eq!(done, vec![(image, Outcome::Ready)]);
    assert_eq!(public.list(&format!("i/{image}/")).await.unwrap().len(), 3);
    publisher.drain().await.unwrap();
    let published_rev =
        sqlx::query_scalar!("SELECT published_rev FROM listings WHERE id = $1", listing)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(published_rev.is_some());

    // A picture another listing still shows on the wall is kept.
    let other = common::placed_listing(&pool, owner, "Other", &[image], (5, 5)).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query!(
        "UPDATE listings SET moderation = 'hidden' WHERE id = $1",
        other
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    outbox::listing_hidden(&mut tx, other).await.unwrap();
    tx.commit().await.unwrap();
    publisher.drain().await.unwrap();
    assert_eq!(public.list(&format!("i/{image}/")).await.unwrap().len(), 3);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn transient_failures_retry_then_give_up(pool: PgPool) {
    let mut c = base_config();
    c.media.max_attempts = 2;
    let owner = common::user(&pool, "Ana").await;
    let (public, private) = (MemoryStore::new(), MemoryStore::new());
    let (upload, _) = processed_image(&pool, owner, &public).await;
    // An image whose original is missing (storage trouble): retried, then failed.
    let image = Uuid::now_v7();
    images::insert_processing(&pool, image, owner, upload, None)
        .await
        .unwrap();
    let w = Worker::new(pool.clone(), private.clone(), public.clone(), &c);
    let first = w.run_once().await.unwrap();
    assert!(matches!(first.as_slice(), [(id, Outcome::Retry(_))] if *id == image));
    assert!(w.run_once().await.unwrap().is_empty(), "backed off");
    sqlx::query!("UPDATE images SET run_after = now() WHERE id = $1", image)
        .execute(&pool)
        .await
        .unwrap();
    let second = w.run_once().await.unwrap();
    assert!(matches!(second.as_slice(), [(id, Outcome::Failed(_))] if *id == image));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cleanup_removes_what_nothing_needs(pool: PgPool) {
    let c = base_config();
    common::world(&pool).await;
    let owner = common::user(&pool, "Ana").await;
    let (public, private) = (MemoryStore::new(), MemoryStore::new());

    // Used image: kept. Unused image: deleted after 30 days with its original.
    let (_, used) = processed_image(&pool, owner, &public).await;
    common::placed_listing(&pool, owner, "Ana", &[used], (0, 0)).await;
    let (unused_upload, unused) = processed_image(&pool, owner, &public).await;
    private
        .put(
            &format!("originals/{unused_upload}"),
            vec![1],
            "image/png",
            "private",
        )
        .await
        .unwrap();
    // Abandoned slot.
    let abandoned = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO uploads (id, owner_id, object_key, content_type, declared_bytes, expires_at)
         VALUES ($1, $2, $3, 'image/png', 10, now())",
        abandoned,
        owner,
        format!("incoming/{abandoned}")
    )
    .execute(&pool)
    .await
    .unwrap();
    private
        .put(
            &format!("incoming/{abandoned}"),
            vec![1],
            "image/png",
            "private",
        )
        .await
        .unwrap();
    // Orphans: variants of an image that no longer exists, a stray original.
    let ghost = Uuid::now_v7();
    public
        .put(
            &published::image_key(ghost, 64),
            vec![1],
            WEBP,
            CACHE_IMMUTABLE,
        )
        .await
        .unwrap();
    private
        .put(
            &format!("originals/{ghost}"),
            vec![1],
            "image/png",
            "private",
        )
        .await
        .unwrap();
    let long_ago = OffsetDateTime::now_utc() - time::Duration::days(3);
    for k in public.keys().into_iter().chain(private.keys()) {
        public.set_modified(&k, long_ago);
        private.set_modified(&k, long_ago);
    }
    // Superseded documents: chunk 0,0 v1 (old) and v2 (world.json), listing revs 1 and 2.
    let doc = |s: &MemoryStore, k: &str, age_days: i64| {
        let s = s.clone();
        let k = k.to_owned();
        async move {
            s.put(&k, b"{}".to_vec(), "application/json", CACHE_IMMUTABLE)
                .await
                .unwrap();
            s.set_modified(
                &k,
                OffsetDateTime::now_utc() - time::Duration::days(age_days),
            );
        }
    };
    doc(&public, "c/0_0/v1.json", 3).await;
    doc(&public, "c/0_0/v2.json", 2).await;
    doc(&public, "c/1_0/v5.json", 3).await;
    // Written just before the run below (40 days ahead): its predecessor v5 is still in its grace.
    doc(&public, "c/1_0/v6.json", -40).await;
    let listing = Uuid::now_v7();
    doc(&public, &format!("l/{listing}/r1.json"), 3).await;
    let world = json!({ "schema": 1, "world_version": 1,
        "bounds": { "min_x": -8, "max_x": 7, "min_y": -8, "max_y": 7 },
        "chunks": { "0,0": 2, "1,0": 6 }, "bui_baseline": "1.0", "published_at": "2026-11-30T00:00:00Z" });
    public
        .put(
            "world.json",
            world.to_string().into_bytes(),
            "application/json",
            "x",
        )
        .await
        .unwrap();

    let in_40_days = OffsetDateTime::now_utc() + time::Duration::days(40);
    let report = Cleanup::new(pool.clone(), private.clone(), public.clone(), &c)
        .run_once(in_40_days)
        .await
        .unwrap();
    assert_eq!(report.unreferenced_images, 1);
    assert_eq!(report.originals, 1);
    assert_eq!(report.abandoned_uploads, 1);
    assert!(images::get(&pool, unused).await.unwrap().is_none());
    assert!(images::get(&pool, used).await.unwrap().is_some());
    assert!(
        public
            .list(&format!("i/{unused}/"))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(public.list(&format!("i/{used}/")).await.unwrap().len(), 3);
    assert!(
        public
            .list(&format!("i/{ghost}/"))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(private.keys().is_empty(), "{:?}", private.keys());
    let keys = public.keys();
    assert!(!keys.contains(&"c/0_0/v1.json".to_owned()));
    assert!(keys.contains(&"c/0_0/v2.json".to_owned()));
    assert!(keys.contains(&"c/1_0/v5.json".to_owned()));
    assert!(keys.contains(&"c/1_0/v6.json".to_owned()));
}

/// Waits until some session of this database is blocked on a lock.
async fn wait_for_lock_waiter(pool: &PgPool) {
    for _ in 0..500 {
        let waiting = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!" FROM pg_stat_activity
               WHERE datname = current_database() AND wait_event_type = 'Lock'"#
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if waiting > 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("nobody waited for a lock");
}

/// The cleanup picked an image unused for long, and a listing attaches it before the delete runs. The
/// delete waits for the attach's row lock and then sees `unreferenced_since` cleared: the image (and
/// the new `listing_images` row, which a delete would cascade to) stays.
#[sqlx::test(migrator = "MIGRATOR")]
async fn cleanup_keeps_an_image_attached_while_it_deletes(pool: PgPool) {
    let owner = common::user(&pool, "Ana").await;
    let public = MemoryStore::new();
    let (_, tile) = processed_image(&pool, owner, &public).await;
    let (_, old) = processed_image(&pool, owner, &public).await;
    let listing = common::draft_listing(&pool, owner, "Ana", &[tile]).await;
    sqlx::query!(
        "UPDATE images SET unreferenced_since = now() - interval '40 days' WHERE id = $1",
        old
    )
    .execute(&pool)
    .await
    .unwrap();
    let cutoff = OffsetDateTime::now_utc() - time::Duration::days(30);
    let candidates = images::unreferenced_before(&pool, cutoff).await.unwrap();
    assert_eq!(candidates, vec![old]);

    let mut attach = pool.begin().await.unwrap();
    sqlx::query!(
        "INSERT INTO listing_images (listing_id, position, image_id) VALUES ($1, 1, $2)",
        listing,
        old
    )
    .execute(&mut *attach)
    .await
    .unwrap();
    let deleting = tokio::spawn({
        let pool = pool.clone();
        async move { images::delete_unreferenced(&pool, &candidates, cutoff).await }
    });
    wait_for_lock_waiter(&pool).await;
    attach.commit().await.unwrap();
    assert_eq!(deleting.await.unwrap().unwrap(), Vec::<Uuid>::new());
    assert!(images::get(&pool, old).await.unwrap().is_some());
    let attached = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM listing_images WHERE listing_id = $1"#,
        listing
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(attached, 2);
}

/// A listing revision that is neither published nor the newest is still kept while a retained chunk
/// version (here the one `world.json` still references) points at it.
#[sqlx::test(migrator = "MIGRATOR")]
async fn cleanup_keeps_listing_revisions_that_retained_chunks_reference(pool: PgPool) {
    let c = base_config();
    let owner = common::user(&pool, "Ana").await;
    let (public, private) = (MemoryStore::new(), MemoryStore::new());
    let (_, image) = processed_image(&pool, owner, &public).await;
    let listing = common::draft_listing(&pool, owner, "Ana", &[image]).await;
    sqlx::query!(
        "UPDATE listings SET rev = 3, published_rev = 3 WHERE id = $1",
        listing
    )
    .execute(&pool)
    .await
    .unwrap();
    let put = |key: String, body: Value, age_days: i64| {
        let public = public.clone();
        async move {
            public
                .put(
                    &key,
                    body.to_string().into_bytes(),
                    "application/json",
                    CACHE_IMMUTABLE,
                )
                .await
                .unwrap();
            public.set_modified(
                &key,
                OffsetDateTime::now_utc() - time::Duration::days(age_days),
            );
        }
    };
    let chunk = |version: i64, rev: i32| {
        json!({ "schema": 1, "cx": 0, "cy": 0, "version": version, "tiles": [{
            "x": 1, "y": 1, "accent": "#123456", "image": image, "title": "Ana",
            "listing": listing, "rev": rev }] })
    };
    // world.json still points at chunk v1 (it shows r1); v2 shows r3.
    put("c/0_0/v1.json".to_owned(), chunk(1, 1), 3).await;
    put("c/0_0/v2.json".to_owned(), chunk(2, 3), 2).await;
    for (rev, age) in [(1, 3), (2, 2), (3, 2)] {
        put(format!("l/{listing}/r{rev}.json"), json!({}), age).await;
    }
    put(
        "world.json".to_owned(),
        json!({ "schema": 1, "world_version": 1,
            "bounds": { "min_x": -8, "max_x": 7, "min_y": -8, "max_y": 7 },
            "chunks": { "0,0": 1 }, "bui_baseline": "1.0",
            "published_at": "2026-11-27T00:00:00Z" }),
        3,
    )
    .await;

    let report = Cleanup::new(pool.clone(), private, public.clone(), &c)
        .run_once(OffsetDateTime::now_utc())
        .await
        .unwrap();
    let keys = public.keys();
    assert!(keys.contains(&"c/0_0/v1.json".to_owned()), "{keys:?}");
    assert!(keys.contains(&format!("l/{listing}/r1.json")), "{keys:?}");
    assert!(!keys.contains(&format!("l/{listing}/r2.json")), "{keys:?}");
    assert!(keys.contains(&format!("l/{listing}/r3.json")), "{keys:?}");
    assert_eq!(report.superseded_documents, 1);
}
