//! Sign-in pages on the platform origin (identity/docs/identity.md §4, ADR-0042): `/auth/login` and
//! `/auth/return` (which run `web.js`), the method chooser, the Google round trip, the dev sign-in,
//! sign-out and "who am I". No cookies: the web is an OAuth client whose tokens live in localStorage, and
//! a sign-in in progress is named by its flow token in our own links and in Google's `state`.

use axum::{
    Form, Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use time::{Duration, OffsetDateTime};

use crate::{
    app::{
        AppState, Meta, PageError, bearer, escape, html_headers, page, same_origin,
        script_page_headers,
    },
    config::{AppConfig, Config},
    events, gateway,
    google::{self, ProviderError, ProviderIdentity},
    repo::{self, Event, Flow, IdentityClaim, LiveSession, NewFlow},
    tokens,
};

/// The web's client id at `/auth/authorize` and `/auth/token`, and the audience of its access tokens:
/// one client, and one session, for every app on the origin.
pub const WEB_CLIENT: &str = "web";

const SCRIPT: &str = include_str!("web.js");

/// `GET /auth/web.js`.
pub async fn script() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/javascript; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        SCRIPT,
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct LoginQuery {
    pub app: String,
    #[serde(default)]
    pub return_to: Option<String>,
    /// `login`: show the sign-in even when already signed in (switch account).
    #[serde(default)]
    pub prompt: Option<String>,
    /// Straight to one way of signing in, where the app offers it (`google`, `email`).
    #[serde(default)]
    pub method: Option<String>,
}

/// `GET /auth/login?app=tiles&return_to=/tiles/@3,4`: signs the browser in, then returns to a
/// path inside the app. Already signed in: straight back. The page's script does the work; the
/// addresses are checked here.
pub async fn login(
    State(state): State<AppState>,
    Query(q): Query<LoginQuery>,
) -> Result<Response, PageError> {
    let config = &state.config;
    let app = config
        .app(&q.app)
        .ok_or_else(|| PageError::BadRequest("Unknown app.".into()))?;
    let wanted = q.return_to.as_deref().unwrap_or(&app.path_prefix);
    let return_to =
        tokens::safe_return_to(&app.path_prefix, wanted, config.limits.return_to_max)
            .ok_or_else(|| PageError::BadRequest("That return address is not allowed.".into()))?;
    let prompt = if q.prompt.as_deref() == Some("login") {
        "login"
    } else {
        ""
    };
    Ok(script_page(
        &format!("Sign in to {}", app.name),
        &format!(
            r#"data-step="start" data-app="{}" data-return-to="{}" data-prompt="{prompt}" data-method="{}""#,
            escape(&q.app),
            escape(&return_to),
            escape(q.method.as_deref().unwrap_or_default()),
        ),
    ))
}

/// `GET /auth/return?code=…&state=…`: the web's redirect URI; the page's script exchanges the code.
pub async fn finish() -> Response {
    script_page("Signing in", r#"data-step="return""#)
}

fn script_page(title: &str, data: &str) -> Response {
    let body = format!(
        r#"<p id="web-sign-in" class="muted" role="status" {data}>Signing in…</p>
<noscript><p>Signing in needs JavaScript.</p></noscript>
<script src="/auth/web.js" defer></script>"#
    );
    (StatusCode::OK, script_page_headers(), page(title, &body)).into_response()
}

/// The web session whose access token this request carries, if any.
pub async fn current_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<LiveSession>, sqlx::Error> {
    match bearer(headers) {
        Some(token) => gateway::web_session(state, token).await,
        None => Ok(None),
    }
}

/// Opens a sign-in flow and either goes straight to the way of signing in that was asked for (or the only
/// one, or the first with `skip_chooser`) or shows the chooser.
pub async fn start_flow(
    state: &AppState,
    app: &AppConfig,
    flow: &NewFlow<'_>,
    method: Option<&str>,
) -> Result<Response, PageError> {
    let config = &state.config;
    let methods = config.methods_for(app);
    let Some(first) = methods.first().copied() else {
        return Err(PageError::Unavailable(format!(
            "No sign-in method is available for {} right now.",
            app.name
        )));
    };
    let (token, hash) = tokens::new_token()?;
    let ttl = config.limits.login_flow_ttl_secs;
    repo::create_flow(
        &state.db,
        &hash,
        flow,
        OffsetDateTime::now_utc() + Duration::seconds(ttl),
    )
    .await?;
    let asked = methods.iter().copied().find(|m| Some(*m) == method);
    let straight = asked.or((methods.len() == 1 || app.skip_chooser).then_some(first));
    match straight {
        Some("google") => google_redirect(state, &token, &hash).await,
        Some(crate::email::METHOD) => Ok(crate::email::ask(app, &token, "", None)),
        _ => Ok(chooser(app, &methods, &token)),
    }
}

/// `flow` is a base64url token: safe in the markup as it is.
fn chooser(app: &AppConfig, methods: &[&str], flow: &str) -> Response {
    let mut body = format!(
        "<h1>Sign in to {}</h1><div class=\"methods\">",
        escape(&app.name)
    );
    for m in methods {
        match *m {
            "google" => body.push_str(&format!(
                r#"<a class="button" href="/auth/google/start?flow={flow}">Continue with Google</a>"#,
            )),
            "email" => body.push_str(&format!(
                r#"<a class="button second" href="/auth/email?flow={flow}">Email me a link</a>"#,
            )),
            "dev" => body.push_str(&format!(
                r#"<form method="post" action="/auth/dev">
  <input type="hidden" name="flow" value="{flow}">
  <p class="muted">Development sign-in (no password)</p>
  <input type="email" name="email" placeholder="you@example.com" required autocomplete="email">
  <input type="text" name="name" placeholder="Name (optional)" autocomplete="name">
  <button type="submit">Sign in</button>
</form>"#,
            )),
            _ => {}
        }
    }
    body.push_str("</div>");
    (
        StatusCode::OK,
        html_headers(),
        page(&format!("Sign in to {}", app.name), &body),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct StartQuery {
    pub flow: String,
}

/// `GET /auth/google/start` (a chooser button).
pub async fn google_start(
    State(state): State<AppState>,
    Query(q): Query<StartQuery>,
) -> Result<Response, PageError> {
    let hash = tokens::hash(&q.flow);
    let flow = repo::peek_flow(&state.db, &hash)
        .await?
        .ok_or(PageError::Expired)?;
    let app = state.config.app(&flow.app_id).ok_or(PageError::Expired)?;
    if !state.config.methods_for(app).contains(&"google") {
        return Err(PageError::Unavailable(
            "Google sign-in is not available.".into(),
        ));
    }
    google_redirect(&state, &q.flow, &hash).await
}

fn google_redirect_uri(config: &Config) -> String {
    format!("{}/auth/google/callback", config.server.public_origin)
}

async fn google_redirect(
    state: &AppState,
    flow_token: &str,
    flow_hash: &[u8; 32],
) -> Result<Response, PageError> {
    let (nonce, _) = tokens::new_token()?;
    let (verifier, _) = tokens::new_token()?;
    if !repo::start_provider(&state.db, flow_hash, "google", &nonce, &verifier).await? {
        return Err(PageError::Expired);
    }
    let url = google::authorize_url(
        &state.config.google,
        &google_redirect_uri(&state.config),
        flow_token,
        &nonce,
        &tokens::pkce_challenge(&verifier),
    )
    .map_err(|e| PageError::Internal(e.into()))?;
    Ok(Redirect::to(&url).into_response())
}

#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// `GET /auth/google/callback`: Google sends the browser back here.
pub async fn google_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Result<Response, PageError> {
    let meta = Meta::from_headers(&state.config, &headers);
    // The `state` is the flow token. Whoever finishes someone else's flow only gets a code that the
    // client which started it can use: the state and the PKCE verifier stayed there.
    let st = q.state.unwrap_or_default();
    let Some(flow) = repo::take_flow(&state.db, &tokens::hash(&st)).await? else {
        return Err(PageError::Expired);
    };
    let (Some("google"), Some(nonce), Some(verifier)) = (
        flow.provider.as_deref(),
        flow.provider_nonce.clone(),
        flow.provider_verifier.clone(),
    ) else {
        return Err(PageError::Expired);
    };
    let event = |outcome: &'static str, detail: Option<String>| {
        let (db, app_id, ip, ua) = (
            state.db.clone(),
            flow.app_id.clone(),
            meta.ip.clone(),
            meta.user_agent.clone(),
        );
        async move {
            repo::record_event(
                &db,
                &Event {
                    user_id: None,
                    app_id: &app_id,
                    provider: "google",
                    outcome,
                    ip: ip.as_deref(),
                    user_agent: ua.as_deref(),
                    detail: detail.as_deref(),
                },
            )
            .await;
        }
    };
    if let Some(err) = q.error {
        // The person cancelled (access_denied) or Google refused: back to the app, signed out.
        event("refused", Some(format!("provider error: {err}"))).await;
        return Ok(back_without_signing_in(&flow));
    }
    let code = q.code.unwrap_or_default();
    if code.is_empty() {
        return Err(PageError::BadRequest(
            "Google did not send a sign-in code.".into(),
        ));
    }
    let id = match state
        .google
        .exchange(
            &code,
            &verifier,
            &google_redirect_uri(&state.config),
            &nonce,
        )
        .await
    {
        Ok(id) => id,
        Err(ProviderError::Refused(why)) => {
            tracing::info!(%why, "Google sign-in refused");
            event("refused", Some(why)).await;
            return Err(PageError::BadRequest(
                "Google sign-in did not complete (an unverified email, or an expired attempt). Please try again.".into(),
            ));
        }
        Err(ProviderError::Unavailable(why)) => {
            tracing::warn!(%why, "Google unavailable");
            event("error", Some(why)).await;
            return Err(PageError::Unavailable(
                "Google could not be reached. Please try again.".into(),
            ));
        }
    };
    complete(&state, &flow, "google", &id, &meta).await
}

/// Where a flow goes when the person backs out: the client, without a code.
fn back_without_signing_in(flow: &Flow) -> Response {
    match redirect_with(
        &flow.redirect_uri,
        &[("error", "access_denied")],
        flow.client_state.as_deref(),
    ) {
        Some(url) => Redirect::to(&url).into_response(),
        None => PageError::BadRequest("Sign-in cancelled.".into()).into_response(),
    }
}

/// `uri` with these query parameters (and the app's `state`) appended.
pub fn redirect_with(
    uri: &str,
    params: &[(&str, &str)],
    client_state: Option<&str>,
) -> Option<String> {
    let mut url = reqwest::Url::parse(uri).ok()?;
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in params {
            q.append_pair(k, v);
        }
        if let Some(s) = client_state {
            q.append_pair("state", s);
        }
    }
    Some(url.into())
}

/// Finishes a sign-in: the user, the trail, and a code for the client that started it. The session is
/// made when the client exchanges the code (`oauth::token`).
pub async fn complete(
    state: &AppState,
    flow: &Flow,
    provider: &str,
    id: &ProviderIdentity,
    meta: &Meta,
) -> Result<Response, PageError> {
    let config = &state.config;
    let limits = &config.limits;
    let name: Option<String> = id.name.as_deref().map(|n| {
        n.chars()
            .filter(|c| !c.is_control())
            .take(limits.name_max)
            .collect()
    });
    let mut tx = state.db.begin().await?;
    let signed_in = repo::upsert_user(
        &mut tx,
        &IdentityClaim {
            provider,
            subject: &id.subject,
            email: &id.email,
            name: name.as_deref(),
            picture: id.picture.as_deref(),
        },
        &config.default_roles,
    )
    .await?;
    let user = signed_in.user;
    // ADR-0031: a new person, or the first sign-in of someone created before, is news to subscribers.
    if signed_in.created {
        events::created(
            &state.publisher,
            &mut tx,
            user.id,
            events::Origin::SignIn,
            None,
        )
        .await
        .map_err(|e| PageError::Internal(e.into()))?;
    } else if signed_in.first_sign_in {
        events::first_sign_in(&state.publisher, &mut tx, user.id, &user.origin)
            .await
            .map_err(|e| PageError::Internal(e.into()))?;
    } else if signed_in.profile_changed {
        events::updated(&state.publisher, &mut tx, user.id)
            .await
            .map_err(|e| PageError::Internal(e.into()))?;
    }
    let ev = |outcome| Event {
        user_id: Some(user.id),
        app_id: &flow.app_id,
        provider,
        outcome,
        ip: meta.ip.as_deref(),
        user_agent: meta.user_agent.as_deref(),
        detail: None,
    };
    if !user.active() {
        tx.commit().await?;
        repo::record_event(&state.db, &ev("suspended")).await;
        return Err(PageError::Suspended);
    }
    let (code, code_hash) = tokens::new_token()?;
    repo::create_code(
        &mut tx,
        &code_hash,
        user.id,
        &flow.app_id,
        &flow.redirect_uri,
        &flow.code_challenge,
        OffsetDateTime::now_utc() + Duration::seconds(limits.auth_code_ttl_secs),
        provider == crate::email::METHOD,
    )
    .await?;
    let target = redirect_with(
        &flow.redirect_uri,
        &[("code", &code)],
        flow.client_state.as_deref(),
    )
    .ok_or_else(|| PageError::BadRequest("The app's redirect address is invalid.".into()))?;
    tx.commit().await?;
    repo::record_event(&state.db, &ev("success")).await;
    tracing::info!(user = %user.id, app = %flow.app_id, provider, "signed in");
    Ok(Redirect::to(&target).into_response())
}

#[derive(Debug, Deserialize)]
pub struct DevForm {
    pub flow: String,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// `POST /auth/dev` (development only): signs in as this email, no password.
pub async fn dev_sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<DevForm>,
) -> Result<Response, PageError> {
    let config = &state.config;
    if !config.dev_auth {
        return Err(PageError::Forbidden);
    }
    if !same_origin(config, &headers) {
        return Err(PageError::Forbidden);
    }
    let hash = tokens::hash(&form.flow);
    let flow = repo::peek_flow(&state.db, &hash)
        .await?
        .ok_or(PageError::Expired)?;
    let app = config.app(&flow.app_id).ok_or(PageError::Expired)?;
    if !config.methods_for(app).contains(&"dev") {
        return Err(PageError::Forbidden);
    }
    let email = form.email.trim().to_owned();
    let well_formed = email.len() <= config.limits.email_max
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    if !well_formed {
        return Err(PageError::BadRequest(
            "Enter an email like name@example.com.".into(),
        ));
    }
    let Some(flow) = repo::take_flow(&state.db, &hash).await? else {
        return Err(PageError::Expired);
    };
    let id = ProviderIdentity {
        subject: email.to_lowercase(),
        email,
        name: form
            .name
            .filter(|n| !n.trim().is_empty())
            .map(|n| n.trim().to_owned()),
        picture: None,
    };
    let meta = Meta::from_headers(config, &headers);
    complete(&state, &flow, "dev", &id, &meta).await
}

#[derive(Debug, Default, Deserialize)]
pub struct LogoutQuery {
    /// "1" / "true": end every session of the user, on every device and app.
    #[serde(default)]
    pub everywhere: Option<String>,
}

/// `POST /auth/logout[?everywhere=1]` with the web's access token: ends this browser's session (or all
/// of the user's). The page forgets its tokens itself. 204 whether or not there was a session.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<LogoutQuery>,
) -> Result<Response, PageError> {
    let everywhere = matches!(q.everywhere.as_deref(), Some("1" | "true"));
    if let Some(s) = current_session(&state, &headers).await? {
        if everywhere {
            let mut conn = state.db.acquire().await?;
            repo::revoke_all(&mut conn, s.user_id).await?;
            state.cache.evict_user(s.user_id);
        } else {
            repo::revoke_session(&state.db, s.session_id).await?;
            state.cache.evict_session(s.session_id);
        }
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
    )
        .into_response())
}

/// `GET /auth/session`: the signed-in user, or 401.
pub async fn session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, PageError> {
    let no_store = [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
    Ok(match current_session(&state, &headers).await? {
        Some(s) => (
            no_store,
            Json(serde_json::json!({
                "user": { "id": s.user_id, "email": s.email, "name": s.name, "picture": s.picture_url, "roles": s.roles },
                "session": { "id": s.session_id },
            })),
        )
            .into_response(),
        // A dead token says so, as at the gateway: the client refreshes or forgets it.
        None => {
            let error = if bearer(&headers).is_some() {
                "invalid_token"
            } else {
                "unauthenticated"
            };
            (StatusCode::UNAUTHORIZED, no_store, Json(serde_json::json!({ "error": error })))
                .into_response()
        }
    })
}
