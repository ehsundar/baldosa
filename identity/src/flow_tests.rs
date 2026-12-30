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
    // The tests of email.rs switch it on.
    config.email_sign_in = false;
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

    pub(crate) fn header(&self, name: &str) -> Option<&str> {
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

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

/// A query parameter of a URL.
fn param(url: &str, name: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()?
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const WEB_REDIRECT: &str = "http://localhost:8000/auth/return";
const NATIVE_REDIRECT: &str = "app.baldosa.tiles:/auth/callback";

/// `/auth/authorize` as `/auth/login`'s script opens it.
fn web_authorize(app: &str, state: &str) -> Request<Body> {
    get(&format!(
        "/auth/authorize?client_id=web&app={app}&redirect_uri={}&response_type=code&state={state}&code_challenge={CHALLENGE}&code_challenge_method=S256",
        enc(WEB_REDIRECT)
    ))
}

fn native_authorize() -> Request<Body> {
    get(&format!(
        "/auth/authorize?client_id=tiles&redirect_uri={}&response_type=code&state=s2&code_challenge={CHALLENGE}&code_challenge_method=S256",
        enc(NATIVE_REDIRECT)
    ))
}

/// Starts with `authorize`, signs `who` in through the fake Google; the redirect back to the client.
async fn through_google(h: &Harness, authorize: Request<Body>, who: &str) -> Resp {
    let start = send(&h.public, authorize).await;
    assert_eq!(start.status, StatusCode::SEE_OTHER, "{}", start.body);
    assert!(
        start.location().starts_with("https://accounts.google.com/"),
        "{}",
        start.location()
    );
    let state = param(start.location(), "state").unwrap();
    send(
        &h.public,
        get(&format!("/auth/google/callback?code={who}&state={state}")),
    )
    .await
}

async fn exchange(h: &Harness, client: &str, redirect: &str, code: &str, verifier: &str) -> Resp {
    token(h, &format!("grant_type=authorization_code&client_id={client}&code={code}&redirect_uri={}&code_verifier={verifier}", enc(redirect))).await
}

async fn refresh(h: &Harness, client: &str, refresh_token: &str) -> Resp {
    token(
        h,
        &format!("grant_type=refresh_token&client_id={client}&refresh_token={refresh_token}"),
    )
    .await
}

fn tokens_of(r: &Resp) -> TokenResponse {
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    serde_json::from_str(&r.body).unwrap()
}

async fn web_tokens(h: &Harness, who: &str) -> TokenResponse {
    let back = through_google(h, web_authorize("tiles", "st"), who).await;
    assert_eq!(back.status, StatusCode::SEE_OTHER, "{}", back.body);
    assert!(back.location().starts_with(WEB_REDIRECT));
    assert_eq!(param(back.location(), "state").as_deref(), Some("st"));
    let code = param(back.location(), "code").unwrap();
    tokens_of(&exchange(h, "web", WEB_REDIRECT, &code, VERIFIER).await)
}

/// Web sign-in through the fake Google; returns the access token.
pub(crate) async fn browser_sign_in(h: &Harness, who: &str) -> String {
    web_tokens(h, who).await.access_token
}

async fn verify(h: &Harness, query: &str, bearer: Option<&str>) -> Resp {
    let mut b = Request::get(format!("/verify?{query}"));
    if let Some(t) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    send(&h.internal, b.body(Body::empty()).unwrap()).await
}

fn with_token(method: &str, uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn web_sign_in_reaches_every_app_and_signs_out(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let ana = web_tokens(&h, "ana").await;

    // One session for every app on the origin.
    for app in ["tiles", "todos", "cms"] {
        let v = verify(&h, &format!("app={app}"), Some(&ana.access_token)).await;
        assert_eq!(v.status, StatusCode::OK, "{app}");
        assert_eq!(v.header("x-auth-email"), Some("ana@example.com"));
        assert_eq!(v.header("x-auth-name"), Some("ana P%C3%A9rez"));
    }

    // Signing in again (another browser) keeps the same platform user.
    let again = web_tokens(&h, "ana").await;
    assert_eq!(again.user.id, ana.user.id);

    let who = send(
        &h.public,
        with_token("GET", "/auth/session", &ana.access_token),
    )
    .await;
    assert_eq!(who.status, StatusCode::OK);
    assert!(who.body.contains("ana@example.com"));
    let nobody = send(&h.public, get("/auth/session")).await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);

    let out = send(
        &h.public,
        with_token("POST", "/auth/logout", &ana.access_token),
    )
    .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    let dead = verify(&h, "app=tiles", Some(&ana.access_token)).await;
    assert_eq!(dead.status, StatusCode::UNAUTHORIZED);
    let gone = refresh(&h, "web", &ana.refresh_token).await;
    assert_eq!(gone.status, StatusCode::BAD_REQUEST);
    // The other browser is still signed in, until it signs out everywhere.
    let still = verify(&h, "app=tiles", Some(&again.access_token)).await;
    assert_eq!(still.status, StatusCode::OK);
    let third = web_tokens(&h, "ana").await;
    send(
        &h.public,
        with_token("POST", "/auth/logout?everywhere=1", &third.access_token),
    )
    .await;
    let ended = verify(&h, "app=tiles", Some(&again.access_token)).await;
    assert_eq!(ended.status, StatusCode::UNAUTHORIZED);

    let events: i64 = sqlx::query_scalar!(
        "SELECT count(*) AS \"n!\" FROM sign_in_events WHERE outcome = 'success'"
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap();
    assert_eq!(events, 3);
}

/// ADR-0042: nothing here sets a cookie, and one that arrives means nothing.
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn there_are_no_cookies(db: PgPool) {
    let h = harness(db, |c| c.dev_auth = true).await;
    for req in [
        get("/auth/login?app=tiles"),
        get("/auth/return?code=x&state=y"),
        web_authorize("tiles", "st"),
    ] {
        let r = send(&h.public, req).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.headers.get(header::SET_COOKIE).is_none());
    }
    let ana = web_tokens_by_dev(&h, "ana@example.com").await;
    let req = Request::get("/verify?app=tiles&require=1")
        .header(
            header::COOKIE,
            format!("ehsandar_session={}", ana.refresh_token),
        )
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(&h.internal, req).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn verify_requires_when_asked_and_refuses_unknown_apps(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let anon = verify(&h, "app=tiles", None).await;
    assert_eq!(anon.status, StatusCode::OK);
    assert!(anon.header("x-auth-user-id").is_none());
    let anon = verify(&h, "app=tiles&require=1", None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    let bad = verify(&h, "app=tiles", Some("not-a-jwt")).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    let unknown = verify(&h, "app=nope", None).await;
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn sign_in_refuses_foreign_addresses_and_used_flows(db: PgPool) {
    let h = harness(db, |_| {}).await;
    for bad in [
        "https://evil.example/tiles",
        "//evil.example",
        "/todos",
        "/tiles/../auth",
    ] {
        let r = send(
            &h.public,
            get(&format!("/auth/login?app=tiles&return_to={bad}")),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let unknown = send(&h.public, get("/auth/login?app=nope")).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    let unknown = send(&h.public, web_authorize("nope", "st")).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    let page = send(
        &h.public,
        get("/auth/login?app=tiles&return_to=/tiles/%22%3E%3Cscript%3E"),
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains(r#"data-return-to="/tiles/&quot;&gt;&lt;script&gt;""#),
        "{}",
        page.body
    );
    // The web's codes go to the web's page only.
    let elsewhere = send(
        &h.public,
        get(&format!(
            "/auth/authorize?client_id=web&app=tiles&redirect_uri={}&response_type=code",
            enc(NATIVE_REDIRECT)
        )),
    )
    .await;
    assert_eq!(elsewhere.status, StatusCode::BAD_REQUEST);

    // An unverified email is refused, and the flow is used up.
    let start = send(&h.public, web_authorize("tiles", "st")).await;
    let state = param(start.location(), "state").unwrap();
    for code in ["refuse", "ana"] {
        let r = send(
            &h.public,
            get(&format!("/auth/google/callback?code={code}&state={state}")),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{code}");
    }
}

/// Without a cookie, what stops login CSRF and stolen codes is that a code is worth nothing without the
/// verifier that stayed in the browser which started the sign-in, and only to the client it was for.
#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn codes_are_bound_to_the_client_that_started(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let code = |r: &Resp| param(r.location(), "code").unwrap();
    let web = through_google(&h, web_authorize("tiles", "st"), "ana").await;
    let other_browser = exchange(&h, "web", WEB_REDIRECT, &code(&web), &"x".repeat(43)).await;
    assert_eq!(other_browser.status, StatusCode::BAD_REQUEST);
    let web = through_google(&h, web_authorize("tiles", "st"), "ana").await;
    let as_native = exchange(&h, "tiles", WEB_REDIRECT, &code(&web), VERIFIER).await;
    assert_eq!(as_native.status, StatusCode::BAD_REQUEST);
    let native = through_google(&h, native_authorize(), "ana").await;
    let as_web = exchange(&h, "web", NATIVE_REDIRECT, &code(&native), VERIFIER).await;
    assert_eq!(as_web.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn cancelling_at_google_returns_to_the_client(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let start = send(&h.public, web_authorize("tiles", "st")).await;
    let flow = param(start.location(), "state").unwrap();
    let back = send(
        &h.public,
        get(&format!(
            "/auth/google/callback?error=access_denied&state={flow}"
        )),
    )
    .await;
    assert_eq!(back.status, StatusCode::SEE_OTHER);
    assert!(back.location().starts_with(WEB_REDIRECT));
    assert_eq!(
        param(back.location(), "error").as_deref(),
        Some("access_denied")
    );
    assert_eq!(param(back.location(), "state").as_deref(), Some("st"));
}

fn dev_post(flow: &str, email: &str, origin: &str) -> Request<Body> {
    Request::post("/auth/dev")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("origin", origin)
        .body(Body::from(format!(
            "flow={flow}&email={}&name=Bo",
            enc(email)
        )))
        .unwrap()
}

/// The flow token in the chooser's dev form.
fn chooser_flow(page: &Resp) -> String {
    page.body
        .split_once(r#"name="flow" value=""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(flow, _)| flow.to_owned())
        .unwrap()
}

async fn web_tokens_by_dev(h: &Harness, email: &str) -> TokenResponse {
    let chooser = send(&h.public, web_authorize("tiles", "st")).await;
    let ok = send(
        &h.public,
        dev_post(&chooser_flow(&chooser), email, "http://localhost:8000"),
    )
    .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    let code = param(ok.location(), "code").unwrap();
    tokens_of(&exchange(h, "web", WEB_REDIRECT, &code, VERIFIER).await)
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn dev_sign_in_shows_the_chooser_and_needs_our_origin(db: PgPool) {
    let h = harness(db, |c| c.dev_auth = true).await;
    let chooser = send(&h.public, web_authorize("tiles", "st")).await;
    assert_eq!(chooser.status, StatusCode::OK);
    assert!(chooser.header("content-security-policy").is_some());
    let flow = chooser_flow(&chooser);
    assert!(
        chooser
            .body
            .contains(&format!("/auth/google/start?flow={flow}"))
    );
    let google = send(&h.public, get(&format!("/auth/google/start?flow={flow}"))).await;
    assert!(
        google
            .location()
            .starts_with("https://accounts.google.com/"),
        "{}",
        google.body
    );
    let cross = send(
        &h.public,
        dev_post(&flow, "bo@example.com", "https://evil.example"),
    )
    .await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);
    let bo = web_tokens_by_dev(&h, "Bo@Example.com").await;
    let v = verify(&h, "app=tiles", Some(&bo.access_token)).await;
    assert_eq!(v.header("x-auth-email"), Some("Bo@Example.com"));

    // Without dev_auth the endpoint is refused outright.
    let off = harness(h.state.db.clone(), |_| {}).await;
    let refused = send(
        &off.public,
        dev_post(&flow, "bo@example.com", "http://localhost:8000"),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn suspended_users_cannot_sign_in_and_lose_their_sessions(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let session = browser_sign_in(&h, "mal").await;
    crate::repo::set_status_by_email(
        &h.state.db,
        &h.state.publisher,
        "MAL@example.com",
        "suspended",
    )
    .await
    .unwrap();
    let v = verify(&h, "app=tiles", Some(&session)).await;
    assert_eq!(v.status, StatusCode::UNAUTHORIZED);
    let back = through_google(&h, web_authorize("tiles", "st"), "mal").await;
    assert_eq!(back.status, StatusCode::FORBIDDEN);
}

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
        get(&format!(
            "/auth/authorize?client_id=tiles&redirect_uri={}&response_type=code",
            enc("https://evil.example/cb")
        )),
    )
    .await;
    assert_eq!(evil.status, StatusCode::BAD_REQUEST);
    // A missing challenge goes back to the app as an error.
    let no_pkce = send(
        &h.public,
        get(&format!(
            "/auth/authorize?client_id=tiles&redirect_uri={}&response_type=code&state=s1",
            enc(NATIVE_REDIRECT)
        )),
    )
    .await;
    assert_eq!(no_pkce.status, StatusCode::SEE_OTHER);
    assert_eq!(
        param(no_pkce.location(), "error").as_deref(),
        Some("invalid_request")
    );
    assert_eq!(param(no_pkce.location(), "state").as_deref(), Some("s1"));

    let back = through_google(&h, native_authorize(), "ana").await;
    assert!(
        back.location().starts_with(NATIVE_REDIRECT),
        "{}",
        back.location()
    );
    assert_eq!(param(back.location(), "state").as_deref(), Some("s2"));
    let code = param(back.location(), "code").unwrap();
    let wrong = exchange(&h, "tiles", NATIVE_REDIRECT, &code, &"x".repeat(43)).await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    let used = exchange(&h, "tiles", NATIVE_REDIRECT, &code, VERIFIER).await;
    assert_eq!(
        used.status,
        StatusCode::BAD_REQUEST,
        "a wrong verifier burns the code"
    );

    let back = through_google(&h, native_authorize(), "ana").await;
    let code = param(back.location(), "code").unwrap();
    let t = tokens_of(&exchange(&h, "tiles", NATIVE_REDIRECT, &code, VERIFIER).await);
    assert_eq!(t.user.email, "ana@example.com");
    let v = verify(&h, "app=tiles", Some(&t.access_token)).await;
    assert_eq!(v.status, StatusCode::OK);
    assert_eq!(
        v.header("x-auth-user-id"),
        Some(t.user.id.to_string().as_str())
    );
    // A native app's token opens that app only, and is not the web's.
    let other = verify(&h, "app=todos", Some(&t.access_token)).await;
    assert_eq!(other.status, StatusCode::UNAUTHORIZED);
    let session = send(
        &h.public,
        with_token("GET", "/auth/session", &t.access_token),
    )
    .await;
    assert_eq!(session.status, StatusCode::UNAUTHORIZED);
    let as_web = refresh(&h, "web", &t.refresh_token).await;
    assert_eq!(as_web.status, StatusCode::BAD_REQUEST);
    tokens_of(&refresh(&h, "tiles", &t.refresh_token).await);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn refresh_tokens_rotate_and_a_late_replay_ends_the_session(db: PgPool) {
    let h = harness(db.clone(), |_| {}).await;
    let t = web_tokens(&h, "ana").await;
    // The answer to the first refresh is lost: the same token works again for a moment.
    let lost = tokens_of(&refresh(&h, "web", &t.refresh_token).await);
    let t1 = tokens_of(&refresh(&h, "web", &t.refresh_token).await);
    assert_ne!(lost.refresh_token, t1.refresh_token);
    let v = verify(&h, "app=tiles", Some(&t1.access_token)).await;
    assert_eq!(v.status, StatusCode::OK);
    let t2 = tokens_of(&refresh(&h, "web", &t1.refresh_token).await);

    // Later the replay looks like theft: the whole session goes.
    sqlx::query("UPDATE sessions SET last_seen_at = now() - interval '2 minutes'")
        .execute(&db)
        .await
        .unwrap();
    let replay = refresh(&h, "web", &t1.refresh_token).await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);
    let after = refresh(&h, "web", &t2.refresh_token).await;
    assert_eq!(after.status, StatusCode::BAD_REQUEST);
    h.state.cache.evict_user(t.user.id);
    let dead = verify(&h, "app=tiles", Some(&t2.access_token)).await;
    assert_eq!(dead.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn apps_read_profiles_and_sign_users_out_with_their_secret(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let session = browser_sign_in(&h, "ana").await;
    let id = verify(&h, "app=tiles", Some(&session))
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
            "dev-tiles-service-secret",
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
            "dev-tiles-service-secret",
        ),
    )
    .await;
    assert_eq!(out.status, StatusCode::OK);
    let ended = verify(&h, "app=tiles", Some(&session)).await;
    assert_eq!(ended.status, StatusCode::UNAUTHORIZED);
    // The internal API is not on the public router at all.
    let public = send(
        &h.public,
        call(
            "GET",
            &format!("/internal/users/{id}"),
            "dev-tiles-service-secret",
        ),
    )
    .await;
    assert_eq!(public.status, StatusCode::NOT_FOUND);
    let public_verify = send(&h.public, get("/verify?app=tiles")).await;
    assert_eq!(public_verify.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn jwks_and_metadata_are_published(db: PgPool) {
    let h = harness(db, |_| {}).await;
    let jwks = send(&h.public, get("/auth/.well-known/jwks.json")).await;
    assert!(jwks.body.contains("\"crv\":\"Ed25519\""));
    let meta = send(
        &h.public,
        get("/auth/.well-known/oauth-authorization-server"),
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
    let session = browser_sign_in(&h, "ana").await;
    // A new user is a member: customer-facing permissions, only this app's.
    assert_eq!(
        crate::repo::roles_by_email(&db, "ana@example.com")
            .await
            .unwrap()
            .map(|(_, r)| r),
        Some(vec!["member".to_owned()])
    );
    let v = verify(&h, "app=tiles", Some(&session)).await;
    let perms = v.header("x-auth-permissions").unwrap();
    assert!(perms.contains("tiles.rental.create"), "{perms}");
    assert!(
        !perms.contains("todos") && !perms.contains("admin"),
        "{perms}"
    );
    let v = verify(&h, "app=cms", Some(&session)).await;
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
    let ana = user_id(&db, "ana@example.com").await;
    h.state.cache.evict_user(ana);
    let v = verify(&h, "app=cms", Some(&session)).await;
    assert_eq!(v.header("x-auth-permissions"), Some("cms.admin.*"));
    let me = send(&h.public, with_token("GET", "/auth/session", &session)).await;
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
    h.state.cache.evict_user(ana);
    let v = verify(&h, "app=tiles", Some(&session)).await;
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
        b = b.header(header::AUTHORIZATION, format!("Bearer {s}"));
    }
    match body {
        Some(json) => b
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
    let ana = browser_sign_in(&h, "ana").await;
    let ben = browser_sign_in(&h, "ben").await;
    let boss = browser_sign_in(&h, "boss").await;
    let root = browser_sign_in(&h, "root").await;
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
    let tiles = apps["apps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "tiles")
        .unwrap();
    assert_eq!(tiles["api"], "/tiles/api");
    assert_eq!(tiles["path"], "/tiles");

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

    // Suspending ends ana's sessions at once, even with the gateway's cache warm.
    assert!(
        verify(&h, "app=tiles", Some(&ana))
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
        verify(&h, "app=tiles&require=1", Some(&ana)).await.status,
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
        verify(&h, "app=tiles&require=1", Some(&ana)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let ana = browser_sign_in(&h, "ana").await;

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
        verify(&h, "app=cms", Some(&ana))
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
    let ana = browser_sign_in(&h, "ana").await;
    assert!(
        verify(&h, "app=cms", Some(&ana))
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
        seen = verify(&h, "app=cms", Some(&ana))
            .await
            .header("x-auth-permissions")
            .map(str::to_owned);
    }
    assert_eq!(seen.as_deref(), Some("cms.admin.*"));
}

// --- Links by email (ADR-0069) ---

fn form(uri: &str, body: String) -> Request<Body> {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .header("x-forwarded-for", "192.0.2.7")
        .body(Body::from(body))
        .unwrap()
}

/// The flow of a page of ours.
fn flow_on(page: &str) -> String {
    let at = page.find("name=\"flow\" value=\"").unwrap() + 19;
    page[at..].split('"').next().unwrap().to_owned()
}

/// The params of the newest email asked for, and how many there were.
async fn emails(h: &Harness) -> (i64, serde_json::Value) {
    sqlx::query_as(
        "SELECT count(*) OVER (), payload FROM bus.messages
          WHERE topic = 'identity.messaging.request' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&h.state.db)
    .await
    .unwrap()
}

async fn email_flow(h: &Harness, state: &str) -> String {
    let uri = format!(
        "/auth/authorize?client_id=web&app=tiles&method=email&redirect_uri={}&response_type=code&state={state}&code_challenge={CHALLENGE}&code_challenge_method=S256",
        enc(WEB_REDIRECT)
    );
    let page = send(&h.public, get(&uri)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("What’s your email?"));
    flow_on(&page.body)
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn a_link_by_email_signs_in_once(db: PgPool) {
    let h = harness(db, |c| c.email_sign_in = true).await;
    let ana = web_tokens_by_google_with_chooser(&h, "ana").await;

    let flow = email_flow(&h, "st9").await;
    let sent = send(
        &h.public,
        form(
            "/auth/email",
            format!("flow={flow}&email=Ana%40example.com"),
        ),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.body);
    assert!(sent.body.contains("Check your email") && sent.body.contains("Ana@example.com"));
    let (_, mail) = emails(&h).await;
    assert_eq!(mail["template"], "identity.sign-in-link");
    assert_eq!(mail["to_address"], "Ana@example.com");
    assert_eq!(mail["params"]["greeting"], "Welcome back");
    let link = mail["params"]["link"].as_str().unwrap();
    let path = link.strip_prefix("https://baldosa.app").unwrap();

    // Looking at it (as mail programs do) uses nothing up, and signs nobody in.
    for _ in 0..2 {
        let page = send(&h.public, get(path)).await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(page.body.contains("data-state=\"st9\""), "{}", page.body);
    }
    let t = param(link, "t").unwrap();
    let foreign = Request::post("/auth/email/open")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "cross-site")
        .body(Body::from(format!("t={t}")))
        .unwrap();
    assert_eq!(send(&h.public, foreign).await.status, StatusCode::FORBIDDEN);
    let back = send(&h.public, form("/auth/email/open", format!("t={t}"))).await;
    assert_eq!(back.status, StatusCode::SEE_OTHER, "{}", back.body);
    let code = param(back.location(), "code").unwrap();
    // Only whoever started has the verifier.
    let wrong = "x".repeat(43);
    let stolen = exchange(&h, "web", WEB_REDIRECT, &code, &wrong).await;
    assert_eq!(stolen.status, StatusCode::BAD_REQUEST);

    let again = send(&h.public, form("/auth/email/open", format!("t={t}"))).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        send(&h.public, get(path)).await.status,
        StatusCode::BAD_REQUEST
    );

    // The same person as with Google.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&h.state.db)
        .await
        .unwrap();
    assert_eq!(n, 1, "{}", ana.user.id);
}

/// With more than one way to sign in there is a chooser before Google.
async fn web_tokens_by_google_with_chooser(h: &Harness, who: &str) -> TokenResponse {
    let page = send(&h.public, web_authorize("tiles", "st")).await;
    assert!(page.body.contains("/auth/email?flow="), "{}", page.body);
    let at = page.body.find("/auth/google/start?flow=").unwrap();
    let href = page.body[at..].split('"').next().unwrap().to_owned();
    let start = send(&h.public, get(&href)).await;
    let state = param(start.location(), "state").unwrap();
    let back = send(
        &h.public,
        get(&format!("/auth/google/callback?code={who}&state={state}")),
    )
    .await;
    let code = param(back.location(), "code").unwrap();
    tokens_of(&exchange(h, "web", WEB_REDIRECT, &code, VERIFIER).await)
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn a_code_works_where_it_was_asked_for_and_has_few_tries(db: PgPool) {
    let h = harness(db, |c| {
        c.email_sign_in = true;
        c.limits.email_resend_secs = 0;
        c.limits.emails_per_address_per_day = 3;
    })
    .await;
    let flow = email_flow(&h, "a").await;
    let ask = |flow: &str| {
        form(
            "/auth/email",
            format!("flow={flow}&email=sam%40example.com"),
        )
    };
    let bad = send(
        &h.public,
        form("/auth/email", format!("flow={flow}&email=sam")),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(bad.body.contains("name@example.com"));
    send(&h.public, ask(&flow)).await;
    let (_, first) = emails(&h).await;
    assert_eq!(first["params"]["greeting"], "Welcome to Baldosa");
    send(&h.public, ask(&flow)).await;
    let (n, second) = emails(&h).await;
    assert_eq!(n, 2);

    let digits = |m: &serde_json::Value| m["params"]["code"].as_str().unwrap().replace(' ', "+");
    let type_in =
        |flow: &str, code: String| form("/auth/email/code", format!("flow={flow}&code={code}"));
    // In another sign-in the code is worth nothing, and an older one is worth nothing either.
    let other = email_flow(&h, "b").await;
    let r = send(&h.public, type_in(&other, digits(&second))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    if digits(&first) != digits(&second) {
        let r = send(&h.public, type_in(&flow, digits(&first))).await;
        assert!(r.body.contains("That’s not the code"), "{}", r.body);
    }
    let r = send(&h.public, type_in(&flow, digits(&second))).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let code = param(r.location(), "code").unwrap();
    let sam = tokens_of(&exchange(&h, "web", WEB_REDIRECT, &code, VERIFIER).await);
    assert_eq!(sam.user.email, "sam@example.com");

    // Five tries, right or wrong.
    send(&h.public, ask(&other)).await;
    let (_, third) = emails(&h).await;
    let right = digits(&third);
    let wrong = if right == "000+000" {
        "111111"
    } else {
        "000000"
    };
    for _ in 0..h.state.config.limits.email_code_tries {
        send(&h.public, type_in(&other, wrong.into())).await;
    }
    let r = send(&h.public, type_in(&other, right)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body.contains("too many tries"), "{}", r.body);

    // And no more emails to this address today.
    let last = email_flow(&h, "c").await;
    let r = send(&h.public, ask(&last)).await;
    assert!(r.body.contains("a lot of links"), "{}", r.body);
    assert_eq!(emails(&h).await.0, 3);
}

/// Signs in by email with the code, as whoever reads `email` can.
async fn web_tokens_by_code(h: &Harness, email: &str) -> TokenResponse {
    let flow = email_flow(h, "code").await;
    let body = format!("flow={flow}&email={}", enc(email));
    send(&h.public, form("/auth/email", body)).await;
    let (_, mail) = emails(h).await;
    let digits = mail["params"]["code"].as_str().unwrap().replace(' ', "");
    let body = format!("flow={flow}&code={digits}");
    let r = send(&h.public, form("/auth/email/code", body)).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let code = param(r.location(), "code").unwrap();
    tokens_of(&exchange(h, "web", WEB_REDIRECT, &code, VERIFIER).await)
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn whoever_reads_an_admins_email_is_not_an_admin(db: PgPool) {
    let h = harness(db.clone(), |c| c.email_sign_in = true).await;
    let google = web_tokens_by_google_with_chooser(&h, "ana").await;
    crate::repo::grant_role(&db, "ana@example.com", "admin", "test")
        .await
        .unwrap();
    let mail = web_tokens_by_code(&h, "ana@example.com").await;
    assert_eq!(mail.user.id, google.user.id);

    let v = verify(&h, "app=cms", Some(&google.access_token)).await;
    assert_eq!(v.header("x-auth-permissions"), Some("*"));
    let v = verify(&h, "app=cms", Some(&mail.access_token)).await;
    assert_eq!(v.status, StatusCode::OK);
    assert!(v.header("x-auth-permissions").is_none());
    // What everybody may do, they may.
    let v = verify(&h, "app=tiles", Some(&mail.access_token)).await;
    let may = v.header("x-auth-permissions").unwrap();
    assert!(may.contains("tiles.rental.create"), "{may}");
    assert!(!may.split(',').any(|p| p == "*"), "{may}");
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn a_corrected_address_gets_its_email_at_once_and_a_network_is_one_place(db: PgPool) {
    let h = harness(db, |c| {
        c.email_sign_in = true;
        c.limits.emails_per_place_per_day = 3;
    })
    .await;
    let from = |flow: &str, email: &str, ip: &str| {
        let mut r = form("/auth/email", format!("flow={flow}&email={}", enc(email)));
        r.headers_mut()
            .insert("x-forwarded-for", ip.parse().unwrap());
        r
    };
    let flow = email_flow(&h, "a").await;
    send(&h.public, from(&flow, "ana@gmial.com", "2001:db8::1")).await;
    // The same one again is too soon, another one is not.
    let again = send(&h.public, from(&flow, "ana@gmial.com", "2001:db8::1")).await;
    assert!(again.body.contains("on its way"), "{}", again.body);
    assert_eq!(emails(&h).await.0, 1);
    let right = send(&h.public, from(&flow, "ana@gmail.com", "2001:db8::2")).await;
    assert_eq!(right.status, StatusCode::OK, "{}", right.body);
    let (n, mail) = emails(&h).await;
    assert_eq!((n, mail["to_address"].as_str()), (2, Some("ana@gmail.com")));

    let other = email_flow(&h, "b").await;
    send(&h.public, from(&other, "bo@example.com", "2001:db8::3")).await;
    let last = email_flow(&h, "c").await;
    let r = send(&h.public, from(&last, "cy@example.com", "2001:db8::4")).await;
    assert!(r.body.contains("a lot of links"), "{}", r.body);
    assert_eq!(emails(&h).await.0, 3);
}
