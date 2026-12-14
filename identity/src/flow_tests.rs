//! End-to-end flows against a real database (`sqlx::test`), with Google replaced by a fake.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use futures::future::BoxFuture;
use http_body_util::BodyExt;
use sqlx::PgPool;
use tower::ServiceExt;

use crate::{
    app::{AppState, internal_router, public_router},
    config::Config,
    google::{GoogleExchange, ProviderError, ProviderIdentity},
    oauth::TokenResponse,
    signing::Signer,
    tokens,
};

/// The code is the person: `ana` → ana@example.com. `refuse` → an unverified email.
struct FakeGoogle;

impl GoogleExchange for FakeGoogle {
    fn exchange<'a>(
        &'a self,
        code: &'a str,
        verifier: &'a str,
        redirect_uri: &'a str,
        nonce: &'a str,
    ) -> BoxFuture<'a, Result<ProviderIdentity, ProviderError>> {
        Box::pin(async move {
            assert!(tokens::valid_verifier(verifier));
            assert!(!nonce.is_empty());
            assert_eq!(redirect_uri, "http://localhost:8000/auth/google/callback");
            if code == "refuse" {
                return Err(ProviderError::Refused("no verified email".into()));
            }
            Ok(ProviderIdentity {
                subject: format!("g-{code}"),
                email: format!("{code}@example.com"),
                name: Some(format!("{code} Pérez")),
                picture: Some(format!("https://lh3.example/{code}.png")),
            })
        })
    }
}

pub(crate) struct Harness {
    pub(crate) public: Router,
    pub(crate) internal: Router,
    pub(crate) state: AppState,
}

pub(crate) async fn harness(db: PgPool, tweak: impl FnOnce(&mut Config)) -> Harness {
    bus::migrate(&db).await.unwrap();
    let mut config = Config::defaults().unwrap();
    config.google.client_id = "web-client".into();
    config.google.client_secret = "secret".into();
    tweak(&mut config);
    let signer = Signer::from_config(&config.signing).unwrap();
    let state = AppState::new(config, db, signer, Arc::new(FakeGoogle));
    Harness {
        public: public_router(state.clone()),
        internal: internal_router(state.clone()),
        state,
    }
}

pub(crate) struct Resp {
    pub(crate) status: StatusCode,
    headers: axum::http::HeaderMap,
    pub(crate) body: String,
}

impl Resp {
    fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }

    /// The value of a cookie this response sets (`None` if absent or cleared).
    fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next()?.split_once('='))
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.to_owned())
            .filter(|v| !v.is_empty())
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

pub(crate) async fn send(router: &Router, req: Request<Body>) -> Resp {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = String::from_utf8(
        resp.into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    Resp {
        status,
        headers,
        body,
    }
}

fn get(uri: &str, cookies: &[(&str, &str)]) -> Request<Body> {
    let mut b = Request::get(uri);
    if !cookies.is_empty() {
        let c: Vec<String> = cookies.iter().map(|(n, v)| format!("{n}={v}")).collect();
        b = b.header(header::COOKIE, c.join("; "));
    }
    b.body(Body::empty()).unwrap()
}

/// A query parameter of a URL.
fn param(url: &str, name: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()?
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

/// Browser sign-in through the fake Google; returns the session cookie value.
pub(crate) async fn browser_sign_in(h: &Harness, who: &str, return_to: &str) -> String {
    let start = send(
        &h.public,
        get(
            &format!("/auth/login?app=baldosa&return_to={return_to}"),
            &[],
        ),
    )
    .await;
    assert_eq!(start.status, StatusCode::SEE_OTHER, "{}", start.body);
    assert!(
        start.location().starts_with("https://accounts.google.com/"),
        "{}",
        start.location()
    );
    let flow = start.cookie("ehsandar_flow").expect("flow cookie");
    let state = param(start.location(), "state").unwrap();
    assert_eq!(state, flow);
    let back = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code={who}&state={state}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER, "{}", back.body);
    assert_eq!(back.location(), return_to);
    back.cookie("ehsandar_session").expect("session cookie")
}

async fn verify(h: &Harness, query: &str, cookie: Option<&str>, bearer: Option<&str>) -> Resp {
    let mut b = Request::get(format!("/verify?{query}"));
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("ehsandar_session={c}"));
    }
    if let Some(t) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    send(&h.internal, b.body(Body::empty()).unwrap()).await
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn browser_sign_in_reaches_the_gateway_and_signs_out(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let session = browser_sign_in(&h, "ana", "/baldosa/@3,4").await;

    let v = verify(&h, "app=baldosa", Some(&session), None).await;
    assert_eq!(v.status, StatusCode::OK);
    assert_eq!(v.header("x-auth-email"), Some("ana@example.com"));
    assert_eq!(v.header("x-auth-name"), Some("ana P%C3%A9rez"));
    assert_eq!(v.header("x-auth-via"), Some("cookie"));
    let user_id = v.header("x-auth-user-id").unwrap().to_owned();

    // Signing in again (another browser) keeps the same platform user.
    let again = browser_sign_in(&h, "ana", "/baldosa").await;
    let v2 = verify(&h, "app=baldosa", Some(&again), None).await;
    assert_eq!(v2.header("x-auth-user-id"), Some(user_id.as_str()));

    // Already signed in: /auth/login goes straight back.
    let direct = send(
        &h.public,
        get(
            "/auth/login?app=baldosa&return_to=/baldosa/x",
            &[("ehsandar_session", &session)],
        ),
    )
    .await;
    assert_eq!(direct.status, StatusCode::SEE_OTHER);
    assert_eq!(direct.location(), "/baldosa/x");

    let who = send(
        &h.public,
        get("/auth/session", &[("ehsandar_session", &session)]),
    )
    .await;
    assert_eq!(who.status, StatusCode::OK);
    assert!(who.body.contains("ana@example.com"));

    // Sign-out needs our origin.
    let cross = send(
        &h.public,
        Request::post("/auth/logout")
            .header(header::COOKIE, format!("ehsandar_session={session}"))
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);
    let out = send(
        &h.public,
        Request::post("/auth/logout?return_to=/baldosa")
            .header(header::COOKIE, format!("ehsandar_session={session}"))
            .header("origin", "http://localhost:8000")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    assert_eq!(out.location(), "/baldosa");
    assert!(out.cookie("ehsandar_session").is_none());
    let anon = verify(&h, "app=baldosa", Some(&session), None).await;
    assert_eq!(anon.status, StatusCode::OK);
    assert!(anon.header("x-auth-user-id").is_none());
    // The other browser is still signed in.
    let still = verify(&h, "app=baldosa", Some(&again), None).await;
    assert_eq!(still.header("x-auth-user-id"), Some(user_id.as_str()));

    let events: i64 = sqlx::query_scalar!(
        "SELECT count(*) AS \"n!\" FROM sign_in_events WHERE outcome = 'success'"
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(events, 2);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn verify_requires_when_asked_and_refuses_unknown_apps(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let anon = verify(&h, "app=baldosa&require=1", None, None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let bad = verify(&h, "app=baldosa", None, Some("not-a-jwt")).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    let unknown = verify(&h, "app=nope", None, None).await;
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    let junk = verify(&h, "app=baldosa", Some("junk"), None).await;
    assert_eq!(junk.status, StatusCode::OK);
    assert!(junk.header("x-auth-user-id").is_none());
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn sign_in_refuses_foreign_return_paths_and_stolen_states(db: PgPool) {
    let h = harness(db, |_| {}).await;
    for bad in [
        "https://evil.example/baldosa",
        "//evil.example",
        "/finexito",
        "/baldosa/../auth",
    ] {
        let r = send(
            &h.public,
            get(&format!("/auth/login?app=baldosa&return_to={bad}"), &[]),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let unknown = send(&h.public, get("/auth/login?app=nope", &[])).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);

    let start = send(&h.public, get("/auth/login?app=baldosa", &[])).await;
    let state = param(start.location(), "state").unwrap();
    // A callback in another browser (no flow cookie) is refused: no login CSRF.
    let other = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code=eve&state={state}"),
            &[],
        ),
    )
    .await;
    assert_eq!(other.status, StatusCode::BAD_REQUEST);
    // An unverified email is refused, and the flow is used up.
    let flow = start.cookie("ehsandar_flow").unwrap();
    let refused = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code=refuse&state={state}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let replay = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code=ana&state={state}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn cancelling_at_google_returns_to_the_app(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let start = send(
        &h.public,
        get("/auth/login?app=baldosa&return_to=/baldosa/@1,1", &[]),
    )
    .await;
    let flow = start.cookie("ehsandar_flow").unwrap();
    let back = send(
        &h.public,
        get(
            &format!("/auth/google/callback?error=access_denied&state={flow}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert_eq!(back.location(), "/baldosa/@1,1");
    assert!(back.cookie("ehsandar_session").is_none());
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn dev_sign_in_shows_the_chooser_and_needs_our_origin(db: PgPool) {
    let h = harness(db, |c| c.dev_auth = true).await;
    let start = send(&h.public, get("/auth/login?app=baldosa", &[])).await;
    assert_eq!(start.status, StatusCode::OK);
    assert!(start.body.contains("Continue with Google"));
    assert!(start.body.contains("action=\"/auth/dev\""));
    assert!(start.header("content-security-policy").is_some());
    let flow = start.cookie("ehsandar_flow").unwrap();
    let post = |origin: &str| {
        Request::post("/auth/dev")
            .header(header::COOKIE, format!("ehsandar_flow={flow}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("origin", origin)
            .body(Body::from("email=Bo%40Example.com&name=Bo"))
            .unwrap()
    };
    let cross = send(&h.public, post("https://evil.example")).await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);
    let ok = send(&h.public, post("http://localhost:8000")).await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    assert_eq!(ok.location(), "/baldosa");
    let session = ok.cookie("ehsandar_session").unwrap();
    let v = verify(&h, "app=baldosa", Some(&session), None).await;
    assert_eq!(v.header("x-auth-email"), Some("Bo@Example.com"));

    // Without dev_auth the endpoint is refused outright.
    let off = harness(h.state.db.clone(), |_| {}).await;
    let refused = send(&off.public, post("http://localhost:8000")).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn suspended_users_cannot_sign_in_and_lose_their_sessions(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let session = browser_sign_in(&h, "mal", "/baldosa").await;
    crate::repo::set_status_by_email(
        &h.state.db,
        &h.state.publisher,
        "MAL@example.com",
        "suspended",
    )
    .await
    .unwrap();
    h.state.cache.evict_user(uuid::Uuid::nil());
    let v = verify(&h, "app=baldosa", Some(&session), None).await;
    assert!(v.header("x-auth-user-id").is_none());
    let start = send(&h.public, get("/auth/login?app=baldosa", &[])).await;
    let flow = start.cookie("ehsandar_flow").unwrap();
    let back = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code=mal&state={flow}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
}

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const REDIRECT: &str = "dev.ehsandar.baldosa:/auth/callback";

async fn token(h: &Harness, body: &str) -> Resp {
    send(
        &h.public,
        Request::post("/auth/token")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.to_owned()))
            .unwrap(),
    )
    .await
}

fn enc(s: &str) -> String {
    reqwest::Url::parse_with_params("x:", &[("v", s)])
        .unwrap()
        .query()
        .unwrap_or_default()
        .trim_start_matches("v=")
        .to_owned()
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn native_apps_get_tokens_that_the_gateway_accepts(db: PgPool) {
    let h = harness(db, |_| {}).await;
    // An unregistered redirect is refused on the page, never redirected to.
    let evil = send(
        &h.public,
        get(
            &format!(
                "/auth/authorize?client_id=baldosa&redirect_uri={}&response_type=code",
                enc("https://evil.example/cb")
            ),
            &[],
        ),
    )
    .await;
    assert_eq!(evil.status, StatusCode::BAD_REQUEST);
    // A missing challenge goes back to the app as an error.
    let no_pkce = send(
        &h.public,
        get(
            &format!(
                "/auth/authorize?client_id=baldosa&redirect_uri={}&response_type=code&state=s1",
                enc(REDIRECT)
            ),
            &[],
        ),
    )
    .await;
    assert_eq!(no_pkce.status, StatusCode::SEE_OTHER);
    assert_eq!(
        param(no_pkce.location(), "error").as_deref(),
        Some("invalid_request")
    );
    assert_eq!(param(no_pkce.location(), "state").as_deref(), Some("s1"));

    let start = send(
        &h.public,
        get(
            &format!(
                "/auth/authorize?client_id=baldosa&redirect_uri={}&response_type=code&state=s2&code_challenge={CHALLENGE}&code_challenge_method=S256",
                enc(REDIRECT)
            ),
            &[],
        ),
    )
    .await;
    assert_eq!(start.status, StatusCode::SEE_OTHER, "{}", start.body);
    let flow = start.cookie("ehsandar_flow").unwrap();
    let back = send(
        &h.public,
        get(
            &format!("/auth/google/callback?code=ana&state={flow}"),
            &[("ehsandar_flow", &flow)],
        ),
    )
    .await;
    assert!(back.location().starts_with(REDIRECT), "{}", back.location());
    assert_eq!(param(back.location(), "state").as_deref(), Some("s2"));
    let code = param(back.location(), "code").unwrap();

    let wrong = token(&h, &format!("grant_type=authorization_code&client_id=baldosa&code={code}&redirect_uri={}&code_verifier={}", enc(REDIRECT), "x".repeat(43))).await;
    assert_eq!(
        wrong.status,
        StatusCode::BAD_REQUEST,
        "a wrong verifier burns the code"
    );
    let used = token(&h, &format!("grant_type=authorization_code&client_id=baldosa&code={code}&redirect_uri={}&code_verifier={VERIFIER}", enc(REDIRECT))).await;
    assert_eq!(used.status, StatusCode::BAD_REQUEST);

    // Signed in in this browser now: authorize issues a code at once.
    let session = back.cookie("ehsandar_session").unwrap();
    let again = send(
        &h.public,
        get(
            &format!(
                "/auth/authorize?client_id=baldosa&redirect_uri={}&response_type=code&code_challenge={CHALLENGE}&code_challenge_method=S256",
                enc(REDIRECT)
            ),
            &[("ehsandar_session", &session)],
        ),
    )
    .await;
    let code = param(again.location(), "code").unwrap();
    let ok = token(&h, &format!("grant_type=authorization_code&client_id=baldosa&code={code}&redirect_uri={}&code_verifier={VERIFIER}", enc(REDIRECT))).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    let t: TokenResponse = serde_json::from_str(&ok.body).unwrap();
    assert_eq!(t.user.email, "ana@example.com");

    let v = verify(&h, "app=baldosa", None, Some(&t.access_token)).await;
    assert_eq!(v.status, StatusCode::OK);
    assert_eq!(v.header("x-auth-via"), Some("bearer"));
    assert_eq!(
        v.header("x-auth-user-id"),
        Some(t.user.id.to_string().as_str())
    );

    // Rotation: the new refresh token works once; replaying the old one revokes the session.
    let r1 = token(
        &h,
        &format!(
            "grant_type=refresh_token&client_id=baldosa&refresh_token={}",
            t.refresh_token
        ),
    )
    .await;
    assert_eq!(r1.status, StatusCode::OK, "{}", r1.body);
    let t1: TokenResponse = serde_json::from_str(&r1.body).unwrap();
    let replay = token(
        &h,
        &format!(
            "grant_type=refresh_token&client_id=baldosa&refresh_token={}",
            t.refresh_token
        ),
    )
    .await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
    let after = token(
        &h,
        &format!(
            "grant_type=refresh_token&client_id=baldosa&refresh_token={}",
            t1.refresh_token
        ),
    )
    .await;
    assert_eq!(
        after.status,
        StatusCode::BAD_REQUEST,
        "the whole session is gone"
    );
    h.state.cache.evict_user(t.user.id);
    let dead = verify(&h, "app=baldosa", None, Some(&t1.access_token)).await;
    assert_eq!(dead.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn apps_read_profiles_and_sign_users_out_with_their_secret(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let session = browser_sign_in(&h, "ana", "/baldosa").await;
    let id = verify(&h, "app=baldosa", Some(&session), None)
        .await
        .header("x-auth-user-id")
        .unwrap()
        .to_owned();
    let call = |method: &str, path: &str, secret: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {secret}"))
            .body(Body::empty())
            .unwrap()
    };
    let nope = send(
        &h.internal,
        call("GET", &format!("/internal/users/{id}"), "wrong"),
    )
    .await;
    assert_eq!(nope.status, StatusCode::UNAUTHORIZED);
    let me = send(
        &h.internal,
        call(
            "GET",
            &format!("/internal/users/{id}"),
            "dev-baldosa-service-secret",
        ),
    )
    .await;
    assert_eq!(me.status, StatusCode::OK);
    assert!(me.body.contains("ana@example.com"));
    let out = send(
        &h.internal,
        call(
            "POST",
            &format!("/internal/users/{id}/sign-out"),
            "dev-baldosa-service-secret",
        ),
    )
    .await;
    assert_eq!(out.status, StatusCode::OK);
    let anon = verify(&h, "app=baldosa", Some(&session), None).await;
    assert!(anon.header("x-auth-user-id").is_none());
    // The internal API is not on the public router at all.
    let public = send(
        &h.public,
        call(
            "GET",
            &format!("/internal/users/{id}"),
            "dev-baldosa-service-secret",
        ),
    )
    .await;
    assert_eq!(public.status, StatusCode::NOT_FOUND);
    let public_verify = send(&h.public, get("/verify?app=baldosa", &[])).await;
    assert_eq!(public_verify.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn jwks_and_metadata_are_published(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let jwks = send(&h.public, get("/auth/.well-known/jwks.json", &[])).await;
    assert!(jwks.body.contains("\"crv\":\"Ed25519\""));
    let meta = send(
        &h.public,
        get("/auth/.well-known/oauth-authorization-server", &[]),
    )
    .await;
    assert!(
        meta.body
            .contains("\"issuer\":\"http://localhost:8000/auth\"")
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn roles_grant_permissions_per_app(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    let session = browser_sign_in(&h, "ana", "/baldosa").await;
    // A new user is a member: customer-facing permissions, only this app's.
    assert_eq!(
        crate::repo::roles_by_email(&db, "ana@example.com")
            .await
            .unwrap()
            .map(|(_, r)| r),
        Some(vec!["member".to_owned()])
    );
    let v = verify(&h, "app=baldosa", Some(&session), None).await;
    let perms = v.header("x-auth-permissions").unwrap();
    assert!(perms.contains("baldosa.rental.create"), "{perms}");
    assert!(
        !perms.contains("finexito") && !perms.contains("admin"),
        "{perms}"
    );
    let v = verify(&h, "app=cms", Some(&session), None).await;
    assert!(v.header("x-auth-permissions").is_none());

    crate::repo::grant_role(&db, "ANA@example.com", "cms.editor", "test")
        .await
        .unwrap()
        .unwrap();
    // Granting twice is harmless; unknown emails are reported.
    crate::repo::grant_role(&db, "ana@example.com", "cms.editor", "test")
        .await
        .unwrap();
    assert!(
        crate::repo::grant_role(&db, "nobody@example.com", "admin", "test")
            .await
            .unwrap()
            .is_none()
    );
    // A fresh harness has an empty verify cache.
    let h = harness(db.clone(), |_| {}).await;
    let v = verify(&h, "app=cms", Some(&session), None).await;
    assert_eq!(v.header("x-auth-permissions"), Some("cms.admin.*"));
    let me = send(
        &h.public,
        get("/auth/session", &[("ehsandar_session", &session)]),
    )
    .await;
    assert!(
        me.body.contains(r#""roles":["cms.editor","member"]"#),
        "{}",
        me.body
    );

    // Revoking `member` switches the customer-facing actions off for this person.
    assert!(
        crate::repo::revoke_role(&db, "ana@example.com", "member")
            .await
            .unwrap()
    );
    assert!(
        !crate::repo::revoke_role(&db, "ana@example.com", "member")
            .await
            .unwrap()
    );
    let h = harness(db, |_| {}).await;
    let v = verify(&h, "app=baldosa", Some(&session), None).await;
    assert!(v.header("x-auth-user-id").is_some());
    assert!(v.header("x-auth-permissions").is_none());
}

/// A BUI request to the admin section as the browser sends it.
pub(crate) fn admin_req(
    method: &str,
    uri: &str,
    session: Option<&str>,
    body: Option<serde_json::Value>,
) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("baldosa-ui", "1.2")
        .header("baldosa-client", "web/0.1.0");
    if let Some(s) = session {
        b = b.header(header::COOKIE, format!("ehsandar_session={s}"));
    }
    match body {
        Some(json) => b
            .header("x-baldosa-client", "web")
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

pub(crate) async fn admin_action(
    h: &Harness,
    session: &str,
    id: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let r = send(
        &h.public,
        admin_req(
            "POST",
            &format!("/auth/admin/v1/ui/actions/{id}"),
            Some(session),
            Some(body),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{id}: {}", r.body);
    serde_json::from_str(&r.body).unwrap()
}

pub(crate) async fn user_id(db: &PgPool, email: &str) -> uuid::Uuid {
    crate::repo::roles_by_email(db, email)
        .await
        .unwrap()
        .unwrap()
        .0
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn the_admin_site_lists_apps_and_manages_people_within_its_powers(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    let ana = browser_sign_in(&h, "ana", "/baldosa").await;
    let ben = browser_sign_in(&h, "ben", "/baldosa").await;
    let boss = browser_sign_in(&h, "boss", "/baldosa").await;
    let root = browser_sign_in(&h, "root", "/baldosa").await;
    for (who, role) in [
        ("boss", "platform.admin"),
        ("ben", "cms.editor"),
        ("root", "admin"),
    ] {
        crate::repo::grant_role(&db, &format!("{who}@example.com"), role, "test")
            .await
            .unwrap()
            .unwrap();
    }
    let (ana_id, ben_id, boss_id) = (
        user_id(&db, "ana@example.com").await,
        user_id(&db, "ben@example.com").await,
        user_id(&db, "boss@example.com").await,
    );

    // The registry: anyone signed in, the admin site first, each app's API.
    let get = |uri: &str, s: Option<&str>| admin_req("GET", uri, s, None);
    assert_eq!(
        send(&h.public, get("/auth/admin/apps", None)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let apps = send(&h.public, get("/auth/admin/apps", Some(&ana))).await;
    let apps: serde_json::Value = serde_json::from_str(&apps.body).unwrap();
    assert_eq!(apps["apps"][0]["id"], "platform");
    assert_eq!(apps["apps"][0]["api"], "/auth/admin");
    let baldosa = apps["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "baldosa")
        .unwrap();
    assert_eq!(baldosa["api"], "/baldosa/api");
    assert_eq!(baldosa["path"], "/baldosa");

    // The section and its screens: Platform admins only.
    assert_eq!(
        send(&h.public, get("/auth/admin/v1/admin", None))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&h.public, get("/auth/admin/v1/admin", Some(&ana)))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let section = send(&h.public, get("/auth/admin/v1/admin", Some(&boss))).await;
    assert_eq!(section.status, StatusCode::OK, "{}", section.body);
    assert!(section.body.contains("/admin/people"));
    for route in [
        "/admin".to_owned(),
        "/admin/people".to_owned(),
        "/admin/people?q=an".to_owned(),
        format!("/admin/people/{ana_id}"),
        format!("/admin/people/{ana_id}/grant"),
        format!("/admin/people/{ben_id}"),
        format!("/admin/people/{boss_id}"),
        "/admin/roles".to_owned(),
        "/admin/sign-ins".to_owned(),
    ] {
        let uri = format!("/auth/admin/v1/ui/screens{route}");
        let r = send(&h.public, get(&uri, Some(&boss))).await;
        assert_eq!(r.status, StatusCode::OK, "{route}: {}", r.body);
        assert_eq!(
            send(&h.public, get(&uri, Some(&ana))).await.status,
            StatusCode::FORBIDDEN,
            "{route}"
        );
    }
    let r = send(
        &h.public,
        get(
            &format!("/auth/admin/v1/ui/screens/admin/people/{ben_id}/grant"),
            Some(&boss),
        ),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::FORBIDDEN,
        "ben has more access than boss: {}",
        r.body
    );
    let missing = format!(
        "/auth/admin/v1/ui/screens/admin/people/{}",
        uuid::Uuid::now_v7()
    );
    assert_eq!(
        send(&h.public, get(&missing, Some(&boss))).await.status,
        StatusCode::NOT_FOUND
    );

    // Writes need our client header (CSRF).
    let mut forged = admin_req(
        "POST",
        "/auth/admin/v1/ui/actions/admin.person.suspend",
        Some(&boss),
        Some(serde_json::json!({ "id": ana_id })),
    );
    forged.headers_mut().remove("x-baldosa-client");
    assert_eq!(send(&h.public, forged).await.status, StatusCode::FORBIDDEN);

    // Suspending ends ana's sessions at once, even with the gateway's cache warm.
    assert!(
        verify(&h, "app=baldosa", Some(&ana), None)
            .await
            .header("x-auth-user-id")
            .is_some()
    );
    let r = admin_action(
        &h,
        &boss,
        "admin.person.suspend",
        serde_json::json!({ "id": ana_id }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");
    assert_eq!(
        verify(&h, "app=baldosa&require=1", Some(&ana), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let r = admin_action(
        &h,
        &boss,
        "admin.person.restore",
        serde_json::json!({ "id": ana_id }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_audit WHERE subject_id = $1")
        .bind(ana_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(audit, 2);
    // Restoring does not bring the ended sessions back: ana signs in again.
    assert_eq!(
        verify(&h, "app=baldosa&require=1", Some(&ana), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let ana = browser_sign_in(&h, "ana", "/baldosa").await;

    // No escalation: boss cannot hand out cms.editor, touch ben (an editor) or change their own account.
    let r = admin_action(
        &h,
        &boss,
        "admin.role.grant",
        serde_json::json!({ "id": ana_id, "role": "cms.editor" }),
    )
    .await;
    assert_eq!(r["status"], "error", "{r}");
    let r = admin_action(
        &h,
        &boss,
        "admin.person.suspend",
        serde_json::json!({ "id": ben_id }),
    )
    .await;
    assert_eq!(r["status"], "error", "{r}");
    let r = admin_action(
        &h,
        &boss,
        "admin.person.sign_out",
        serde_json::json!({ "id": boss_id }),
    )
    .await;
    assert_eq!(r["status"], "error", "{r}");
    let r = admin_action(
        &h,
        &boss,
        "admin.role.grant",
        serde_json::json!({ "id": ana_id, "role": "nope" }),
    )
    .await;
    assert_eq!(r["status"], "invalid", "{r}");
    // Default roles are no power: boss may revoke and grant `member`.
    let r = admin_action(
        &h,
        &boss,
        "admin.role.revoke",
        serde_json::json!({ "id": ana_id, "role": "member" }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");
    let r = admin_action(
        &h,
        &boss,
        "admin.role.grant",
        serde_json::json!({ "id": ana_id, "role": "member" }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");

    // An `admin` may grant anything, and the app sees it at once.
    let r = admin_action(
        &h,
        &root,
        "admin.role.grant",
        serde_json::json!({ "id": ana_id, "role": "cms.editor" }),
    )
    .await;
    assert_eq!(r["status"], "ok", "{r}");
    assert_eq!(
        verify(&h, "app=cms", Some(&ana), None)
            .await
            .header("x-auth-permissions"),
        Some("cms.admin.*")
    );

    // A member cannot run actions; search opens the list.
    let r = admin_req(
        "POST",
        "/auth/admin/v1/ui/actions/admin.person.suspend",
        Some(&ana),
        Some(serde_json::json!({ "id": boss_id })),
    );
    assert_eq!(send(&h.public, r).await.status, StatusCode::FORBIDDEN);
    let r = admin_action(
        &h,
        &boss,
        "admin.people.search",
        serde_json::json!({ "q": "ana p" }),
    )
    .await;
    assert_eq!(r["then"]["route"], "/admin/people?q=ana%20p", "{r}");
    let _ = ben;
}

/// A person who keeps using the site still gets role changes within `verify_cache_secs`: the gateway's
/// cache is not refreshed by hits.
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn cached_sessions_pick_up_role_changes_while_in_use(db: PgPool) {
    let h = harness(db.clone(), |c| c.limits.verify_cache_secs = 1).await;
    let ana = browser_sign_in(&h, "ana", "/baldosa").await;
    assert!(
        verify(&h, "app=cms", Some(&ana), None)
            .await
            .header("x-auth-permissions")
            .is_none()
    );
    crate::repo::grant_role(&db, "ana@example.com", "cms.editor", "test")
        .await
        .unwrap()
        .unwrap();
    // Busy: a request every 200 ms for 1.4 s, longer than the cache lives.
    let mut seen = None;
    for _ in 0..7 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        seen = verify(&h, "app=cms", Some(&ana), None)
            .await
            .header("x-auth-permissions")
            .map(str::to_owned);
    }
    assert_eq!(seen.as_deref(), Some("cms.admin.*"));
}
