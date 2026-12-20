//! Browser sign-in on the platform origin (identity/docs/identity.md §4.1): `/auth/login`, the method
//! chooser, the Google round trip, the dev sign-in, sign-out and "who am I".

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
        AppState, FLOW_COOKIE, Meta, PageError, SESSION_COOKIE, clear_cookie, escape, html_headers,
        page, read_cookies, same_origin, set_cookie,
    },
    config::{AppConfig, Config, SECS_PER_DAY},
    events,
    google::{self, ProviderError, ProviderIdentity},
    repo::{self, Event, Flow, IdentityClaim, LiveSession, NewFlow, NewSession},
    tokens,
};

#[derive(Debug, Deserialize)]
pub struct LoginQuery {
    pub app: String,
    #[serde(default)]
    pub return_to: Option<String>,
    /// `login`: show the sign-in even when already signed in (switch account).
    #[serde(default)]
    pub prompt: Option<String>,
}

/// `GET /auth/login?app=baldosa&return_to=/baldosa/@3,4`: signs the browser in, then returns to a
/// path inside the app. Already signed in: straight back.
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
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
    if q.prompt.as_deref() != Some("login") && current_session(&state, &headers).await?.is_some() {
        return Ok(Redirect::to(&return_to).into_response());
    }
    let flow = NewFlow {
        app_id: &q.app,
        return_to: Some(&return_to),
        redirect_uri: None,
        client_state: None,
        code_challenge: None,
    };
    start_flow(&state, app, &flow).await
}

/// The live browser session on this request, if any.
pub async fn current_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<LiveSession>, PageError> {
    for token in read_cookies(&state.config, headers, SESSION_COOKIE) {
        if let Some(s) =
            repo::live_session_by_token(&state.db, "browser", &tokens::hash(&token)).await?
        {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

/// Opens a sign-in flow and either goes straight to the provider (a single method, or
/// `skip_chooser`) or shows the chooser.
pub async fn start_flow(
    state: &AppState,
    app: &AppConfig,
    flow: &NewFlow<'_>,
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
    let flow_cookie = set_cookie(config, FLOW_COOKIE, &token, ttl);
    let straight = first == "google" && (methods.len() == 1 || app.skip_chooser);
    let mut resp = if straight {
        google_redirect(state, &token, &hash).await?
    } else {
        chooser(app, &methods)
    };
    resp.headers_mut().append(header::SET_COOKIE, flow_cookie);
    Ok(resp)
}

fn chooser(app: &AppConfig, methods: &[&str]) -> Response {
    let mut body = format!(
        "<h1>Sign in to {}</h1><div class=\"methods\">",
        escape(&app.name)
    );
    for m in methods {
        match *m {
            "google" => body.push_str(
                r#"<a class="button" href="/auth/google/start">Continue with Google</a>"#,
            ),
            "dev" => body.push_str(
                r#"<form method="post" action="/auth/dev">
  <p class="muted">Development sign-in (no password)</p>
  <input type="email" name="email" placeholder="you@example.com" required autocomplete="email">
  <input type="text" name="name" placeholder="Name (optional)" autocomplete="name">
  <button type="submit">Sign in</button>
</form>"#,
            ),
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

/// The flow named by this browser's flow cookie, without consuming it.
async fn flow_from_cookie(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(String, [u8; 32], Flow), PageError> {
    for token in read_cookies(&state.config, headers, FLOW_COOKIE) {
        let hash = tokens::hash(&token);
        if let Some(flow) = repo::peek_flow(&state.db, &hash).await? {
            return Ok((token, hash, flow));
        }
    }
    Err(PageError::Expired)
}

/// `GET /auth/google/start` (a chooser button).
pub async fn google_start(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, PageError> {
    let (token, hash, flow) = flow_from_cookie(&state, &headers).await?;
    let app = state.config.app(&flow.app_id).ok_or(PageError::Expired)?;
    if !state.config.methods_for(app).contains(&"google") {
        return Err(PageError::Unavailable(
            "Google sign-in is not available.".into(),
        ));
    }
    google_redirect(&state, &token, &hash).await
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
    // The `state` must be this browser's own flow (it is the flow token, also in the flow cookie).
    let st = q.state.unwrap_or_default();
    let cookies = read_cookies(&state.config, &headers, FLOW_COOKIE);
    if st.is_empty() || !cookies.iter().any(|c| tokens::hash(c) == tokens::hash(&st)) {
        return Err(PageError::Expired);
    }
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
        return Ok(back_without_signing_in(&state.config, &flow));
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

/// Where a flow goes when the person backs out: the app, without a session.
fn back_without_signing_in(config: &Config, flow: &Flow) -> Response {
    let mut resp = match (&flow.return_to, &flow.redirect_uri) {
        (Some(path), _) => Redirect::to(path).into_response(),
        (None, Some(uri)) => match redirect_with(
            uri,
            &[("error", "access_denied")],
            flow.client_state.as_deref(),
        ) {
            Some(url) => Redirect::to(&url).into_response(),
            None => PageError::BadRequest("Sign-in cancelled.".into()).into_response(),
        },
        (None, None) => PageError::Expired.into_response(),
    };
    resp.headers_mut()
        .append(header::SET_COOKIE, clear_cookie(config, FLOW_COOKIE));
    resp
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

/// Finishes a sign-in: the user, a browser session (cookie), the trail, and the way back (the app's
/// path, or a code for a native app).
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
    let (session_token, session_hash) = tokens::new_token()?;
    let now = OffsetDateTime::now_utc();
    repo::create_session(
        &mut tx,
        &NewSession {
            user_id: user.id,
            kind: "browser",
            app_id: &flow.app_id,
            token_hash: &session_hash,
            user_agent: meta.user_agent.as_deref(),
            ip: meta.ip.as_deref(),
            expires_at: now + Duration::days(limits.session_lifetime_days),
        },
        limits.sessions_per_user,
    )
    .await?;
    let target = match (&flow.return_to, &flow.redirect_uri, &flow.code_challenge) {
        (Some(path), _, _) => path.clone(),
        (None, Some(uri), Some(challenge)) => {
            let (code, code_hash) = tokens::new_token()?;
            repo::create_code(
                &mut tx,
                &code_hash,
                user.id,
                &flow.app_id,
                uri,
                challenge,
                now + Duration::seconds(limits.auth_code_ttl_secs),
            )
            .await?;
            redirect_with(uri, &[("code", &code)], flow.client_state.as_deref()).ok_or_else(
                || PageError::BadRequest("The app's redirect address is invalid.".into()),
            )?
        }
        _ => return Err(PageError::Expired),
    };
    tx.commit().await?;
    repo::record_event(&state.db, &ev("success")).await;
    tracing::info!(user = %user.id, app = %flow.app_id, provider, "signed in");
    let mut resp = Redirect::to(&target).into_response();
    let h = resp.headers_mut();
    h.append(
        header::SET_COOKIE,
        set_cookie(
            config,
            SESSION_COOKIE,
            &session_token,
            limits.cookie_max_age_days * SECS_PER_DAY,
        ),
    );
    h.append(header::SET_COOKIE, clear_cookie(config, FLOW_COOKIE));
    Ok(resp)
}

#[derive(Debug, Deserialize)]
pub struct DevForm {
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
    let (token, _, flow) = flow_from_cookie(&state, &headers).await?;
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
    let Some(flow) = repo::take_flow(&state.db, &tokens::hash(&token)).await? else {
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
pub struct LogoutForm {
    #[serde(default)]
    pub return_to: Option<String>,
    /// "1" / "true": end every session of the user, on every device and app.
    #[serde(default)]
    pub everywhere: Option<String>,
}

/// `POST /auth/logout[?return_to=…&everywhere=1]` (parameters in the query, so a body-less `fetch`
/// works too): ends this browser's session (or all of the user's), clears the cookie.
/// `fetch` with `Accept: application/json` gets 204; a form post is redirected to `return_to` (a path
/// inside a registered app) or `/`.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(form): Query<LogoutForm>,
) -> Result<Response, PageError> {
    let config = &state.config;
    if !same_origin(config, &headers) {
        return Err(PageError::Forbidden);
    }
    let everywhere = matches!(form.everywhere.as_deref(), Some("1" | "true"));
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
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("application/json"));
    let mut resp = if wants_json {
        StatusCode::NO_CONTENT.into_response()
    } else {
        let target = form
            .return_to
            .as_deref()
            .and_then(|r| {
                config.apps.values().find_map(|a| {
                    tokens::safe_return_to(&a.path_prefix, r, config.limits.return_to_max)
                })
            })
            .unwrap_or_else(|| "/".to_owned());
        Redirect::to(&target).into_response()
    };
    resp.headers_mut()
        .append(header::SET_COOKIE, clear_cookie(config, SESSION_COOKIE));
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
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
        None => (StatusCode::UNAUTHORIZED, no_store, Json(serde_json::json!({ "error": "unauthenticated" })))
            .into_response(),
    })
}
