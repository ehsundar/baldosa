//! Signing in with a link by email (ADR-0069, identity/docs/identity.md §4a).
//!
//! The link and the code only finish the sign-in that asked for them: the link in the browser that holds its
//! PKCE verifier, the code on the page it is typed in. So an email that somebody else reads, or that somebody
//! else asked for, signs nobody in anywhere else. Both work once, for `limits.email_link_ttl_secs`.

use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use messaging_client::MessageRequest;
use serde::Deserialize;
use serde_json::json;
use time::{Duration, OffsetDateTime};

use crate::{
    app::{AppState, Meta, PageError, escape, page, same_origin, script_page_headers},
    config::AppConfig,
    google::ProviderIdentity,
    people,
    repo::{self, Sending, Typed},
    tokens, web,
};

pub const METHOD: &str = "email";
/// messaging/server/templates/identity.sign-in-link.toml.
pub const TEMPLATE: &str = "identity.sign-in-link";
const CODE_DIGITS: usize = 6;

fn html(status: StatusCode, title: &str, body: &str) -> Response {
    (status, script_page_headers(), page(title, body)).into_response()
}

/// The page that asks for the address. `flow` is a base64url token: safe in the markup as it is.
pub fn ask(app: &AppConfig, flow: &str, email: &str, problem: Option<&str>) -> Response {
    let problem = problem
        .map(|p| format!(r#"<p role="alert" class="problem">{}</p>"#, escape(p)))
        .unwrap_or_default();
    let status = if problem.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    let title = format!("Sign in to {}", app.name);
    html(
        status,
        &title,
        &format!(
            r#"<h1>What’s your email?</h1>
<p>We’ll send you a link to sign in. There is no password.</p>
{problem}<form method="post" action="/auth/email">
  <input type="hidden" name="flow" value="{flow}">
  <label for="email">Email</label>
  <input id="email" type="email" name="email" value="{}" placeholder="you@example.com" required autofocus autocomplete="email">
  <button type="submit">Email me a link</button>
</form>"#,
            escape(email)
        ),
    )
}

/// "Check your email", with the code as the other way on.
fn sent(state: &AppState, flow: &str, email: &str, problem: Option<&str>) -> Response {
    let email = escape(email);
    let wait = state.config.limits.email_resend_secs;
    let problem = problem
        .map(|p| format!(r#"<p role="alert" class="problem">{}</p>"#, escape(p)))
        .unwrap_or_default();
    let status = if problem.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    html(
        status,
        "Check your email",
        &format!(
            r#"<h1>Check your email</h1>
<p>We sent a link to <strong>{email}</strong>. Open it on this phone or computer to carry on.</p>
{problem}<form method="post" action="/auth/email/code">
  <input type="hidden" name="flow" value="{flow}">
  <label for="code">Or type the code from the email</label>
  <input id="code" name="code" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9 ]*" maxlength="9" required>
  <button type="submit">Sign in</button>
</form>
<form method="post" action="/auth/email">
  <input type="hidden" name="flow" value="{flow}">
  <input type="hidden" name="email" value="{email}">
  <button type="submit" class="plain" id="web-sign-in" data-step="again" data-wait="{wait}">Send it again</button>
</form>
<form method="get" action="/auth/email">
  <input type="hidden" name="flow" value="{flow}">
  <button type="submit" class="plain">Change email</button>
</form>
<script src="/auth/web.js" defer></script>"#
        ),
    )
}

#[derive(Debug, Deserialize)]
pub struct FlowQuery {
    pub flow: String,
}

async fn app_of<'a>(state: &'a AppState, flow: &str) -> Result<&'a AppConfig, PageError> {
    let flow = repo::peek_flow(&state.db, &tokens::hash(flow))
        .await?
        .ok_or(PageError::Expired)?;
    let app = state.config.app(&flow.app_id).ok_or(PageError::Expired)?;
    if !state.config.methods_for(app).contains(&METHOD) {
        return Err(PageError::Unavailable(
            "Signing in by email is not available.".into(),
        ));
    }
    Ok(app)
}

/// `GET /auth/email?flow=` (a chooser button, "Change email").
pub async fn start(
    State(state): State<AppState>,
    Query(q): Query<FlowQuery>,
) -> Result<Response, PageError> {
    let app = app_of(&state, &q.flow).await?;
    Ok(ask(app, &q.flow, "", None))
}

#[derive(Debug, Deserialize)]
pub struct SendForm {
    pub flow: String,
    pub email: String,
}

/// Six digits, each as likely as the next.
fn new_code() -> Result<String, getrandom::Error> {
    let mut code = String::with_capacity(CODE_DIGITS);
    while code.len() < CODE_DIGITS {
        let mut byte = [0_u8; 1];
        getrandom::fill(&mut byte)?;
        // 250 is the largest multiple of ten a byte holds.
        if byte[0] < 250 {
            code.push(char::from(b'0' + byte[0] % 10));
        }
    }
    Ok(code)
}

/// A code is only worth something together with its flow, and so is its hash.
fn code_hash(flow: &str, code: &str) -> [u8; 32] {
    tokens::hash(&format!("{flow}.{code}"))
}

/// `POST /auth/email {flow, email}`: sends the link and the code, again if asked again.
pub async fn send(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SendForm>,
) -> Result<Response, PageError> {
    let config = &state.config;
    let limits = &config.limits;
    if !same_origin(config, &headers) {
        return Err(PageError::Forbidden);
    }
    let app = app_of(&state, &form.flow).await?;
    let Some(email) = people::normalise_email(&form.email, limits.email_max) else {
        return Ok(ask(
            app,
            &form.flow,
            form.email.trim(),
            Some("Enter an email like name@example.com."),
        ));
    };
    // An IPv6 network counts as one place, as with every other cap.
    let place = Meta::from_headers(config, &headers)
        .ip
        .map(|ip| match ip.parse() {
            Ok(ip) => bui_server::ratelimit::ip_key(ip).to_string(),
            Err(_) => ip,
        })
        .unwrap_or_default();
    let (link, link_hash) = tokens::new_token()?;
    let code = new_code()?;
    let mut tx = state.db.begin().await?;
    let sending = repo::send_email_link(
        &mut tx,
        &repo::EmailLink {
            flow: &tokens::hash(&form.flow),
            email: &email,
            email_hash: &tokens::hash(&email.to_lowercase()),
            place: &place,
            link: &link_hash,
            code: &code_hash(&form.flow, &code),
            expires_at: OffsetDateTime::now_utc() + Duration::seconds(limits.email_link_ttl_secs),
        },
        limits,
    )
    .await?;
    match sending {
        Sending::Go => {}
        Sending::Gone => return Err(PageError::Expired),
        Sending::TooSoon => {
            return Ok(sent(
                &state,
                &form.flow,
                &email,
                Some("It is on its way. Wait a moment before you ask for another."),
            ));
        }
        Sending::TooMany => {
            tracing::info!("sign-in links: a day's cap was reached");
            return Ok(ask(
                app,
                &form.flow,
                &email,
                Some(
                    "That’s a lot of links for one day. Try again tomorrow, or sign in with Google.",
                ),
            ));
        }
    }
    let known = repo::user_by_email(&mut tx, &email)
        .await?
        .is_some_and(|u| u.first_sign_in_at.is_some());
    let minutes = limits.email_link_ttl_secs / 60;
    let params = json!({
        "app": app.name,
        "greeting": if known { "Welcome back".to_owned() } else { format!("Welcome to {}", app.name) },
        "link": format!("{}/email/open?t={link}", config.links_base()),
        "code": format!("{} {}", &code[..3], &code[3..]),
        "lasts": format!("{minutes} minutes"),
    });
    let request = MessageRequest::to_address(
        TEMPLATE,
        &email,
        params.as_object().cloned().unwrap_or_default(),
    );
    state
        .publisher
        .publish(
            &mut tx,
            messaging_client::request(crate::SCHEMA, &request).private(),
        )
        .await
        .map_err(|e| PageError::Internal(e.into()))?;
    tx.commit().await?;
    Ok(sent(&state, &form.flow, &email, None))
}

#[derive(Debug, Deserialize)]
pub struct CodeForm {
    pub flow: String,
    pub code: String,
}

fn identity(email: String) -> ProviderIdentity {
    ProviderIdentity {
        subject: email.to_lowercase(),
        email,
        name: None,
        picture: None,
    }
}

/// `POST /auth/email/code {flow, code}`: the code instead of the link.
pub async fn code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CodeForm>,
) -> Result<Response, PageError> {
    if !same_origin(&state.config, &headers) {
        return Err(PageError::Forbidden);
    }
    app_of(&state, &form.flow).await?;
    let typed: String = form.code.chars().filter(|c| !c.is_whitespace()).collect();
    let hash = tokens::hash(&form.flow);
    let tried = repo::try_email_code(
        &state.db,
        &hash,
        &code_hash(&form.flow, &typed),
        state.config.limits.email_code_tries,
    )
    .await?;
    let Some((email, typed)) = tried else {
        return Err(PageError::Expired);
    };
    let problem = match typed {
        Typed::Right => None,
        Typed::Wrong => Some("That’s not the code. Look at the newest email."),
        Typed::NoMoreTries => Some(
            "That was too many tries. Use the link in the newest email, or go back and sign in again.",
        ),
    };
    if problem.is_some() {
        return Ok(sent(&state, &form.flow, &email, problem));
    }
    let Some(flow) = repo::take_flow(&state.db, &hash).await? else {
        return Err(PageError::Expired);
    };
    let meta = Meta::from_headers(&state.config, &headers);
    web::complete(&state, &flow, METHOD, &identity(email), &meta).await
}

#[derive(Debug, Deserialize)]
pub struct Opened {
    pub t: String,
}

/// `GET /auth/email/open?t=`: the link. It uses nothing up (mail programs open links by themselves); the
/// page's script goes on when this is the browser that asked, and says what to do when it is not.
pub async fn open(
    State(state): State<AppState>,
    Query(q): Query<Opened>,
) -> Result<Response, PageError> {
    let Some(client_state) = repo::state_of_link(&state.db, &tokens::hash(&q.t)).await? else {
        return Err(PageError::LinkUsed);
    };
    Ok(html(
        StatusCode::OK,
        "Signing in",
        &format!(
            r#"<p id="web-sign-in" role="status" data-step="open" data-state="{}">Signing in…</p>
<form method="post" action="/auth/email/open" hidden>
  <input type="hidden" name="t" value="{}">
  <button type="submit">Sign in</button>
</form>
<noscript><p>Signing in needs JavaScript.</p></noscript>
<script src="/auth/web.js" defer></script>"#,
            escape(&client_state.unwrap_or_default()),
            escape(&q.t),
        ),
    ))
}

/// `POST /auth/email/open {t}`: from the browser that asked for the link.
pub async fn finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<Opened>,
) -> Result<Response, PageError> {
    if !same_origin(&state.config, &headers) {
        return Err(PageError::Forbidden);
    }
    let Some((flow, email)) = repo::take_flow_of_link(&state.db, &tokens::hash(&form.t)).await?
    else {
        return Err(PageError::LinkUsed);
    };
    let meta = Meta::from_headers(&state.config, &headers);
    web::complete(&state, &flow, METHOD, &identity(email), &meta).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_six_digits_and_belong_to_their_flow() {
        for _ in 0..50 {
            let c = new_code().unwrap();
            assert!(c.len() == CODE_DIGITS && c.bytes().all(|b| b.is_ascii_digit()));
        }
        assert_ne!(code_hash("a", "123456"), code_hash("b", "123456"));
    }
}
