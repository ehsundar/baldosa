//! "Write to us" (ADR-0067, messaging/docs/messaging.md §8a): one form inside every app that mounts it, for
//! people and for visitors, and the answers a person gives in the admin ([`crate::admin::contact`]).
//!
//! | Request (as messaging gets it) | Host route | Shows / does |
//! |---|---|---|
//! | `GET /v1/mounts/{app}/ui/screens/contact[?about=<route>]` | `/contact` | The form; a visitor also leaves an address |
//! | `POST /v1/mounts/{app}/ui/actions/contact.send` | | Keeps what they wrote, tells whoever answers, and shows "Got it" |
//!
//! Someone signed in gets a copy at once. A visitor does not: anybody could type somebody else's address.
//! Whoever answers is everyone with the role `[contact] alert_role`; their message says that somebody wrote
//! and nothing of what, so a person's words are in one place and go when they do.

use std::{collections::BTreeMap, net::IpAddr};

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::Response,
};
use bui::{
    Action, ActionResult, FormValue, Icon, Keyboard, Params, Screen, TextStyle, TextTone, build::*,
    ui,
};
use bui_server::ratelimit::{client_ip, ip_key};
use messaging_client::MessageRequest;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{APP, MaybeViewer, Viewer},
    config::Config,
    error::{ActionError, ApiError, invalid},
    requests,
    ui::{Ctx, action_json, params, policy},
};

pub const ACTION: &str = "contact.send";
/// Published for every message: `contact_id` and `app`, no words.
pub const RECEIVED: &str = "messaging.contact.received";
/// To whoever answers.
pub const RECEIVED_TEMPLATE: &str = "platform.contact-received";
/// A person's copy of what they wrote.
pub const COPY_TEMPLATE: &str = "platform.contact-copy";
/// The answer.
pub const ANSWER_TEMPLATE: &str = "platform.contact-answer";
/// The address a visitor's request counts for when the gateway does not say (development).
const NOWHERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);

const FORM: &str = "contact";

/// One message, for the admin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    pub id: Uuid,
    pub app: String,
    pub user_id: Option<Uuid>,
    pub email: Option<String>,
    pub body: String,
    pub about: Option<String>,
    pub device: Option<String>,
    pub created_at: OffsetDateTime,
    pub answer: Option<String>,
    pub answered_at: Option<OffsetDateTime>,
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<Contact>, sqlx::Error> {
    sqlx::query_as!(
        Contact,
        "SELECT id, app, user_id, email, body, about, device, created_at, answer, answered_at
           FROM contact_messages WHERE id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Waiting ones, the oldest first, then answered ones, the newest first.
pub async fn list(db: impl PgExecutor<'_>, limit: i64) -> Result<Vec<Contact>, sqlx::Error> {
    sqlx::query_as!(
        Contact,
        "SELECT id, app, user_id, email, body, about, device, created_at, answer, answered_at
           FROM contact_messages
          ORDER BY (answered_at IS NULL) DESC,
                   CASE WHEN answered_at IS NULL THEN created_at END ASC,
                   created_at DESC
          LIMIT $1",
        limit
    )
    .fetch_all(db)
    .await
}

/// Forgets what an erased person wrote.
pub async fn forget(db: impl PgExecutor<'_>, user: Uuid) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query!("DELETE FROM contact_messages WHERE user_id = $1", user)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Deletes messages older than `days`.
pub async fn prune(db: impl PgExecutor<'_>, days: i64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query!(
        "DELETE FROM contact_messages WHERE created_at < now() - make_interval(days => $1)",
        i32::try_from(days).unwrap_or(i32::MAX)
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// The page of `app` that a link in an email opens: the form itself.
pub fn contact_url(config: &Config, app: &str) -> String {
    format!(
        "{}/{app}/contact",
        config.public_origin.trim_end_matches('/')
    )
}

/// Messaging's own request, in the caller's transaction.
pub async fn request(
    ctx: &Ctx,
    conn: &mut PgConnection,
    key: &str,
    req: &MessageRequest,
) -> Result<(), ApiError> {
    requests::accept(
        conn,
        &ctx.state.publisher,
        ctx.config(),
        &ctx.state.templates,
        APP,
        key,
        req,
    )
    .await
    .map(|_| ())
    .map_err(|r| {
        ApiError::Internal(anyhow::anyhow!(
            "{}: {:?}",
            r.refusal.message,
            r.refusal.problems
        ))
    })
}

fn chars(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn value(p: &Params, name: &str) -> String {
    match p.get(name) {
        Some(FormValue::Text(s)) => s.trim().to_owned(),
        _ => String::new(),
    }
}

/// The screen they came from, if it is a route of the app.
fn about(config: &Config, raw: &str) -> Option<String> {
    let max = config.limits.messaging.contact.about_chars;
    (raw.starts_with('/') && raw.chars().count() <= max && !raw.chars().any(char::is_control))
        .then(|| raw.to_owned())
}

fn contact_form(config: &Config, viewer: Option<&Viewer>, from: Option<String>) -> bui::Form {
    let limits = &config.limits.messaging;
    let mut fields = ui![text_area("message", "What\u{2019}s on your mind?")
        .placeholder("A question, a problem, an idea\u{2026}")
        .lines(7)
        .required()
        .max_len(chars(limits.contact.chars)),];
    if viewer.is_none() {
        fields.push(
            text_field("email", "Your email")
                .keyboard(Keyboard::Email)
                .help("Only to answer you.")
                .required()
                .max_len(chars(limits.address_chars))
                .into(),
        );
    }
    fields.push(toggle("device", "Include which phone and browser I use", true).into());
    if let Some(from) = from {
        fields.push(hidden("about", from).into());
    }
    form(FORM, fields).on_submit(Action::submit(ACTION))
}

/// `GET /v1/mounts/{app}/ui/screens/contact`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(app): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    crate::inbox::host(&app)?;
    let config = &state.config;
    let from = query.get("about").and_then(|a| about(config, a));
    let screen = Screen::push("contact", "/contact")
        .title("Write to us")
        .body(ui![
            text("One person reads these and answers by email.").tone(TextTone::Secondary),
            contact_form(config, viewer.as_ref(), from),
        ])
        .footer(ui![
            button("Send", Action::submit_form(ACTION, FORM)).primary()
        ])
        .for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(config)), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(&headers, &screen)?)
}

fn sent(to: &str, copied: bool) -> Screen {
    let words = if copied {
        format!("We\u{2019}ve sent a copy to {to} and will answer there, usually within a day.")
    } else {
        format!("We\u{2019}ll answer at {to}, usually within a day.")
    };
    Screen::push("contact_sent", "/contact")
        .body(ui![
            text("Got it, thank you").style(TextStyle::Title),
            text(words).tone(TextTone::Secondary),
        ])
        .footer(ui![button("Back to the wall", Action::navigate("/"))
            .primary()
            .icon(Icon::Grid)])
}

/// `POST /v1/mounts/{app}/ui/actions/contact.send`, also signed out.
pub async fn send(
    state: AppState,
    viewer: Option<Viewer>,
    app: &str,
    headers: &HeaderMap,
    body: &axum::body::Bytes,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(headers)?;
    if let Some(v) = &viewer
        && !v.can(&bui_server::permissions::for_action(app, ACTION))
    {
        return Ok(action_json(&ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let key = bui_server::http::idempotency_key(
        headers,
        state.config.limits.api.idempotency_key_max_bytes,
    )?;
    let ctx = Ctx { state, viewer };
    let mut result = match keep(&ctx, app, headers, &params(body)?, key.as_deref()).await {
        Ok(r) => r,
        Err(ActionError::Invalid { field, message }) => {
            ActionResult::invalid([(field, message)], "Please check the highlighted field.")
        }
        Err(ActionError::Business { code, text }) => ActionResult::error(code, text),
        Err(ActionError::Api(e)) => return Err(e),
    };
    if let ActionResult::Replace { screen, .. } = &mut result {
        **screen = screen.as_ref().clone().for_client(&caps);
    }
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(action_json(&result))
}

fn too_many() -> ActionError {
    ActionError::Business {
        code: "rate_limited",
        text: "You have written a few times today. Please wait until tomorrow.".into(),
    }
}

async fn keep(
    ctx: &Ctx,
    app: &str,
    headers: &HeaderMap,
    p: &Params,
    key: Option<&str>,
) -> Result<ActionResult, ActionError> {
    let config = ctx.config();
    let limits = &config.limits.messaging;
    let words = value(p, "message").replace("\r\n", "\n");
    let max = limits.contact.chars;
    if words.is_empty()
        || words.chars().count() > max
        || words
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(invalid(
            "message",
            format!("Write something, in up to {max} characters."),
        ));
    }
    let words = words.replace('\t', " ");
    let viewer = ctx.viewer.as_ref();
    let email = match viewer {
        Some(_) => None,
        None => {
            let e = value(p, "email");
            if e.chars().count() > limits.address_chars || !requests::plausible(&e) {
                return Err(invalid(
                    "email",
                    "That doesn\u{2019}t look like an email address.",
                ));
            }
            Some(e)
        }
    };
    let now = std::time::Instant::now();
    let allowed = match viewer {
        Some(v) => ctx.state.writers.check_at(v.user_id, now),
        None => {
            let ip = client_ip(headers, config.server.trust_cf_connecting_ip);
            ctx.state.visitors.check_at(ip.map_or(NOWHERE, ip_key), now)
        }
    };
    allowed.map_err(|_| too_many())?;
    let with_device = matches!(p.get("device"), Some(FormValue::Bool(true)));
    let device: Option<String> = headers
        .get(header::USER_AGENT)
        .filter(|_| with_device)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(limits.contact.device_chars).collect());

    let id = Uuid::now_v7();
    let mut tx = ctx.db().begin().await?;
    // The same press twice is one message.
    let request_key = key.map(|k| match viewer {
        Some(v) => format!("{}:{k}", v.user_id),
        None => format!("visitor:{k}"),
    });
    let kept = sqlx::query!(
        "INSERT INTO contact_messages (id, app, user_id, email, body, about, device, request_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (request_key) DO NOTHING",
        id,
        app,
        viewer.map(|v| v.user_id),
        email,
        words,
        about(config, &value(p, "about")),
        device,
        request_key,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !kept {
        return Ok(sent_screen(viewer, email.as_deref()));
    }
    ctx.state
        .publisher
        .publish(
            &mut tx,
            bus::Message::new(RECEIVED, json!({ "contact_id": id, "app": app }))
                .key(id.to_string())
                .correlation(id),
        )
        .await?;
    // Whoever answers: over the bus, because who has the role is identity's to say.
    let mut params = Map::new();
    let url = format!(
        "{}/admin/messaging/contact/{id}",
        config.public_origin.trim_end_matches('/')
    );
    params.insert("contact_url".into(), json!(url));
    let alert =
        MessageRequest::to_role(RECEIVED_TEMPLATE, config.contact.alert_role.clone(), params)
            .correlation(id);
    ctx.state
        .publisher
        .publish(&mut tx, messaging_client::request(APP, &alert))
        .await?;
    if let Some(v) = viewer {
        let mut params = Map::new();
        params.insert("words".into(), Value::String(words));
        params.insert("contact_url".into(), json!(contact_url(config, app)));
        let copy = MessageRequest::new(COPY_TEMPLATE, vec![v.user_id], params).correlation(id);
        request(ctx, &mut tx, &format!("contact-copy:{id}"), &copy).await?;
    }
    tx.commit().await?;
    Ok(sent_screen(viewer, email.as_deref()))
}

fn sent_screen(viewer: Option<&Viewer>, email: Option<&str>) -> ActionResult {
    let own = viewer.and_then(|v| v.email.as_deref());
    ActionResult::replace(sent(
        own.or(email).unwrap_or("your address"),
        viewer.is_some(),
    ))
}

/// Answers message `id` with `words`, or closes it without any.
pub async fn answer(
    ctx: &Ctx,
    actor: Uuid,
    id: Uuid,
    words: Option<&str>,
) -> Result<(), ActionError> {
    let config = ctx.config();
    let mut tx = ctx.db().begin().await?;
    let c = sqlx::query!(
        "SELECT app, user_id, email, answered_at FROM contact_messages WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if c.answered_at.is_some() {
        return Err(ActionError::Business {
            code: "answered",
            text: "This one has been answered.".into(),
        });
    }
    sqlx::query!(
        "UPDATE contact_messages SET answer = $2, answered_by = $3, answered_at = now() WHERE id = $1",
        id,
        words,
        actor
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO admin_log (actor, action, target) VALUES ($1, $2, $3)",
        actor,
        if words.is_some() {
            "contact.answer"
        } else {
            "contact.close"
        },
        id.to_string()
    )
    .execute(&mut *tx)
    .await?;
    if let Some(words) = words {
        let mut params = Map::new();
        params.insert("answer".into(), json!(words));
        params.insert("contact_url".into(), json!(contact_url(config, &c.app)));
        let req = match (c.user_id, c.email) {
            (Some(user), _) => MessageRequest::new(ANSWER_TEMPLATE, vec![user], params),
            (None, Some(email)) => MessageRequest::to_address(ANSWER_TEMPLATE, email, params),
            (None, None) => return Err(ApiError::NotFound.into()),
        };
        request(
            ctx,
            &mut tx,
            &format!("contact-answer:{id}"),
            &req.correlation(id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
