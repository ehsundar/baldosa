//! Requests for messages (messaging/docs/messaging.md §7.1, ADR-0034): an app publishes
//! `<app>.messaging.request` on the one bus (`messaging_client`), and the subscription
//! `messaging.requests` ([`on_request`]) takes it. The topic's prefix is the asking app, which must be
//! listed in `[apps.<app>]` and named by the template's senders; the bus message id is the idempotency key.
//!
//! [`accept`] checks the template and the parameters, writes one `messages` row per recipient and
//! publishes `messaging.message.requested` for each (key = the user id, so one person's messages are
//! planned in order; not before `send_at`). Nothing is checked against the person here: that is plan
//! time, so a request never needs identity. The same `(app, key, user)` again answers the same message
//! id and does nothing; messaging's own messages (invitations) use [`accept`] directly with app
//! `messaging`.
//!
//! `to_role` instead of `to` names a role: whoever has it in identity when the request is taken (the one case
//! that asks identity here, retried while it is away).
//!
//! `to_address` names an email address instead (ADR-0067), for templates that allow it: there is no person, so no
//! inbox, no preferences and no question to identity. The address is kept until the message is final.
//!
//! A refused request (`unknown_template`, `template_not_allowed`, `invalid_params`, `params_too_large`,
//! `bad_recipients`, `send_at_too_late`, an unknown app) is a dead delivery, with the reason; a database
//! error is retried.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use messaging_client::{Accepted, MessageRequest, Queued, Refusal};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    config::Config,
    identity::{IdentityError, PeopleFilter},
    jobs::{Services, services},
    templates::{ParamType, Templates},
};

/// Published for every new message; `message-plan` takes it from there.
pub const MESSAGE_REQUESTED: &str = "messaging.message.requested";
/// The subscription taking every app's requests (`messaging.requests`).
pub const SUBSCRIPTION: &str = "requests";

/// Why a request was refused.
#[derive(Debug)]
pub struct Refused {
    pub status: StatusCode,
    pub refusal: Refusal,
}

fn refused(status: StatusCode, error: &str, message: impl Into<String>) -> Refused {
    Refused {
        status,
        refusal: Refusal {
            error: error.to_owned(),
            message: message.into(),
            problems: Vec::new(),
        },
    }
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "could not store a message request");
        refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "Try again shortly.",
        )
    }
}

impl From<bus::Error> for Refused {
    fn from(e: bus::Error) -> Self {
        tracing::error!(error = %e, "could not publish a message request");
        refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "Try again shortly.",
        )
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.status, Json(self.refusal)).into_response()
    }
}

/// Checks `req` from `app` and records it in `conn`'s transaction (see the module docs).
pub async fn accept(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    config: &Config,
    templates: &Templates,
    app: &str,
    key: &str,
    req: &MessageRequest,
) -> Result<Vec<Queued>, Refused> {
    let limits = &config.limits.messaging;
    let t = templates.get(&req.template).ok_or_else(|| {
        refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_template",
            format!("There is no message template {}.", req.template),
        )
    })?;
    let allowed = t.sent_by(app)
        && (app == crate::auth::APP || config.app(app).is_some_and(|a| a.may_request(&t.id)));
    if !allowed {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "template_not_allowed",
            format!("{app} may not send {}.", t.id),
        ));
    }
    let address = match &req.to_address {
        None => None,
        Some(_) if !t.to_address || !req.to.is_empty() => {
            return Err(refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                "bad_recipients",
                format!("{} goes to people, not to an address.", t.id),
            ));
        }
        Some(a) => Some(a.trim()),
    };
    if address.is_some_and(|a| a.chars().count() > limits.address_chars || !plausible(a)) {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "bad_recipients",
            "That is not an email address.",
        ));
    }
    let mut to = req.to.clone();
    to.extend(address.map(nobody));
    to.sort_unstable();
    to.dedup();
    if to.is_empty() || to.len() > limits.recipients_per_request {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "bad_recipients",
            format!(
                "Send to 1 to {} people at a time.",
                limits.recipients_per_request
            ),
        ));
    }
    if serde_json::to_vec(&req.params).map_or(usize::MAX, |b| b.len()) > limits.params_bytes {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "params_too_large",
            format!("Parameters take at most {} bytes.", limits.params_bytes),
        ));
    }
    if let Err(problems) = t.check_params(&req.params, config.public_host()) {
        return Err(Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            refusal: Refusal {
                error: "invalid_params".into(),
                message: format!("The parameters do not suit {}.", t.id),
                problems,
            },
        });
    }
    let now = OffsetDateTime::now_utc();
    let send_at = req.send_at.filter(|at| *at > now);
    if send_at.is_some_and(|at| at > now + Duration::days(limits.max_delay_days)) {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "send_at_too_late",
            format!("send_at is at most {} days ahead.", limits.max_delay_days),
        ));
    }
    // Who invited, for the per-inviter cap on invitations: the template's first `user` parameter.
    let inviter = t
        .params
        .iter()
        .find(|p| p.kind == ParamType::User)
        .and_then(|p| req.params.get(&p.name))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let params = Value::Object(req.params.clone());
    let mut out = Vec::with_capacity(to.len());
    for user in to {
        let id = Uuid::now_v7();
        let inserted = sqlx::query_scalar!(
            "INSERT INTO messages (id, template, user_id, app, idempotency_key, params, category,
                                   inviter, correlation_id, send_at, address)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (app, idempotency_key, user_id) DO NOTHING
             RETURNING id",
            id,
            t.id,
            user,
            app,
            key,
            params,
            t.category.as_str(),
            inviter,
            req.correlation_id,
            send_at,
            address,
        )
        .fetch_optional(&mut *conn)
        .await?;
        let message_id = match inserted {
            Some(id) => {
                let mut m = bus::Message::new(MESSAGE_REQUESTED, json!({ "message_id": id }))
                    .key(user.to_string())
                    .dedup(format!("requested:{id}"));
                if let Some(c) = req.correlation_id {
                    m = m.correlation(c);
                }
                if let Some(at) = send_at {
                    m = m.at(at);
                }
                publisher.publish(&mut *conn, m).await?;
                id
            }
            None => {
                let existing = sqlx::query!(
                    "SELECT id, template FROM messages
                      WHERE app = $1 AND idempotency_key = $2 AND user_id = $3",
                    app,
                    key,
                    user
                )
                .fetch_one(&mut *conn)
                .await?;
                let (id, template) = (existing.id, existing.template);
                if template != t.id {
                    return Err(refused(
                        StatusCode::CONFLICT,
                        "idempotency_key_reused",
                        "This Idempotency-Key was used for another template.",
                    ));
                }
                id
            }
        };
        out.push(Queued {
            user_id: user,
            message_id,
        });
    }
    Ok(out)
}

/// One `@` with something on each side and a dot after it, and nothing that would break a header. Whether it
/// receives email is only known when one bounces.
pub fn plausible(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && address
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !"<>,;:\"()[]\\".contains(c))
}

/// The id that stands for whoever reads `address`, so that everything keyed by a person works: always the same
/// one for the same address, and nobody's in identity.
pub fn nobody(address: &str) -> Uuid {
    let hash = crate::connectors::Address::Email(address.to_owned()).hash();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// The people who have `role`, as many as one request may reach.
async fn people_with(s: &Services, role: &str) -> Result<Vec<Uuid>, HandlerError> {
    let named = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    if role.is_empty() || !role.chars().all(named) {
        return Err(HandlerError::fatal(format!("{role:?} is not a role")));
    }
    let filter = PeopleFilter {
        role: Some(role.to_owned()),
        ..PeopleFilter::default()
    };
    let most = s.config.limits.messaging.recipients_per_request;
    let limit = i64::try_from(most).unwrap_or(i64::MAX);
    match s.identity.people(&filter, None, limit).await {
        Ok(page) => Ok(page.ids),
        Err(e @ IdentityError::Off) => Err(HandlerError::fatal(e.to_string())),
        Err(e) => Err(HandlerError::retry(e.to_string())),
    }
}

/// `*.messaging.request` → `messaging.requests`: accepts the request in the delivery's transaction.
pub async fn on_request(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let Some(app) = messaging_client::app_of(&msg.topic) else {
        return Err(HandlerError::fatal(format!(
            "{} is not an app's message request",
            msg.topic
        )));
    };
    let mut req: MessageRequest = msg.payload_as()?;
    let s = services(ctx)?;
    if app != crate::auth::APP && s.config.app(app).is_none() {
        return Err(HandlerError::fatal(format!(
            "{app} may not request messages: it is not in messaging's [apps], or its entry has a problem"
        )));
    }
    if let Some(role) = req.to_role.take() {
        if !req.to.is_empty() || req.to_address.is_some() {
            return Err(HandlerError::fatal(
                "a request has one of `to`, `to_role` and `to_address`",
            ));
        }
        req.to = people_with(&s, &role).await?;
        if req.to.is_empty() {
            return Ok(Outcome::Skip(format!("nobody has the role {role}")));
        }
    }
    let key = msg.message_id.to_string();
    match accept(
        ctx.tx(),
        &s.publisher,
        &s.config,
        &s.templates,
        app,
        &key,
        &req,
    )
    .await
    {
        Ok(messages) => Ok(Outcome::done_with(json!(Accepted { messages }))),
        Err(r) if r.status == StatusCode::SERVICE_UNAVAILABLE => {
            Err(HandlerError::retry(r.refusal.message))
        }
        Err(r) => Err(HandlerError::fatal(format!(
            "{}: {} {}",
            r.refusal.error,
            r.refusal.message,
            r.refusal.problems.join(" ")
        ))),
    }
}
