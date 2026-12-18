//! Requests for messages (messaging/docs/messaging.md §7.1): `POST /internal/messages` on the internal listener,
//! signed by the asking app (`Messaging-App`, `Messaging-Signature`, its `apps.<id>.secret`), with an
//! `Idempotency-Key`. The wire types are `messaging_client`'s.
//!
//! [`accept`] checks the template and the parameters, writes one `messages` row per recipient and
//! publishes `message.requested` for each (key = the user id, so one person's messages are planned in
//! order; not before `send_at`). Nothing is checked against the person here: that is plan time, so a
//! request never needs identity. The same `(app, key, user)` again answers the same message id and does
//! nothing; messaging's own messages (invitations) use [`accept`] directly with app `messaging`.
//!
//! | Answer | When |
//! |---|---|
//! | `202 {"messages": [{user_id, message_id}]}` | accepted, or already accepted for this key |
//! | `400 invalid` · `missing_idempotency_key` | an unreadable body or key |
//! | `401 invalid_signature` | unknown app, not connected, or a bad signature |
//! | `409 idempotency_key_reused` | the key was used for another template |
//! | `422 unknown_template` · `template_not_allowed` · `invalid_params` · `params_too_large` · `bad_recipients` · `send_at_too_late` | named, as sentences |
//! | `503 unavailable` | the database |

use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use messaging_client::{
    APP_HEADER, Accepted, IDEMPOTENCY_HEADER, MessageRequest, Queued, Refusal, SIGNATURE_HEADER,
};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    app::AppState,
    config::Config,
    templates::{ParamType, Templates},
};

/// Published for every new message; `message-plan` takes it from there.
pub const MESSAGE_REQUESTED: &str = "message.requested";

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
    let mut to = req.to.clone();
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
                                   inviter, correlation_id, send_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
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

/// `POST /internal/messages`.
pub async fn post(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Accepted>), Refused> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let app = header(APP_HEADER).unwrap_or_default().to_owned();
    let unsigned = || {
        refused(
            StatusCode::UNAUTHORIZED,
            "invalid_signature",
            "Sign the request with the app's messaging secret.",
        )
    };
    let secret = state.config.app(&app).ok_or_else(unsigned)?.secret.clone();
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    if let Err(e) = bui_server::signing::verify(
        &secret,
        header(SIGNATURE_HEADER),
        method.as_str(),
        target,
        &body,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.messaging.signature_tolerance_secs,
    ) {
        tracing::warn!(%app, error = %e, "message request with a bad signature");
        return Err(unsigned());
    }
    let key = header(IDEMPOTENCY_HEADER)
        .map(str::trim)
        .filter(|k| {
            !k.is_empty()
                && k.chars().count() <= state.config.limits.messaging.idempotency_key_chars
        })
        .ok_or_else(|| {
            refused(
                StatusCode::BAD_REQUEST,
                "missing_idempotency_key",
                format!(
                    "Send an Idempotency-Key of 1 to {} characters.",
                    state.config.limits.messaging.idempotency_key_chars
                ),
            )
        })?
        .to_owned();
    let req: MessageRequest = serde_json::from_slice(&body).map_err(|e| {
        refused(
            StatusCode::BAD_REQUEST,
            "invalid",
            format!("The body is not a message request: {e}"),
        )
    })?;
    let mut tx = state.db.begin().await?;
    let messages = accept(
        &mut tx,
        &state.publisher,
        &state.config,
        &state.templates,
        &app,
        &key,
        &req,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::ACCEPTED, Json(Accepted { messages })))
}
