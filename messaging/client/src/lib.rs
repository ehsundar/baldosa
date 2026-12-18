//! Asking messaging for a message (messaging/docs/messaging.md §7.1, ADR-0030).
//!
//! An app never calls messaging while a person waits. It publishes [`send`]'s (or [`request`]'s) bus
//! message in the same transaction as the change that warrants it, and its bus's subscription
//! `deliver.messaging` ([`SUBSCRIPTION`], on [`TOPIC`]) posts it with [`deliver`], retrying while
//! messaging is away. The bus message id is the request's `Idempotency-Key`, so a retried delivery
//! answers the same message ids and sends nothing twice.
//!
//! ```text
//! // At start-up:
//! let client = messaging_client::Client::new(messaging_client::Settings {
//!     app: "baldosa".into(),
//!     secret: config.messaging.secret.clone(),
//!     internal_url: "http://127.0.0.1:8089".into(),
//!     timeout_secs: 10,
//! })?;
//! Bus::builder(pool, …)
//!     .state(client)
//!     .subscribe(messaging_client::SUBSCRIPTION, messaging_client::TOPIC, messaging_client::deliver)
//! // In a handler or action, in its transaction:
//! publisher.publish(&mut tx, messaging_client::send("baldosa.rental-expiring", user, json!({…}))).await?;
//! ```
//!
//! Requests are signed like the store's ([store contract](../../../store/docs/store-contract.md)): HMAC-SHA256 over
//! `t.METHOD.target.body` with the app's secret, headers `Messaging-App` and `Messaging-Signature`.

use std::time::Duration;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

/// Who is asking (`baldosa`).
pub const APP_HEADER: &str = "messaging-app";
/// `t=…,v1=…` (`bui_server::signing`).
pub const SIGNATURE_HEADER: &str = "messaging-signature";
/// The request's idempotency key: the bus message id, or a business key.
pub const IDEMPOTENCY_HEADER: &str = "idempotency-key";
/// Where requests go on messaging's internal listener.
pub const PATH: &str = "/internal/messages";
/// The topic an app publishes on its own bus.
pub const TOPIC: &str = "messaging.send";
/// The app's subscription that posts them.
pub const SUBSCRIPTION: &str = "deliver.messaging";

/// One request: a template, its recipients and its parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageRequest {
    /// `<app>.<name>`, e.g. `baldosa.rental-expiring`.
    pub template: String,
    /// Identity user ids (1 … `limits.messaging.recipients_per_request`).
    pub to: Vec<Uuid>,
    /// The template's parameters by name.
    #[serde(default)]
    pub params: Map<String, Value>,
    /// The app's story (a rental, an order): shown in messaging's admin, kept on the bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<Uuid>,
    /// Not before (at most `limits.messaging.max_delay_days` ahead); none or past: now.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub send_at: Option<OffsetDateTime>,
}

impl MessageRequest {
    pub fn new(template: impl Into<String>, to: Vec<Uuid>, params: Map<String, Value>) -> Self {
        Self {
            template: template.into(),
            to,
            params,
            correlation_id: None,
            send_at: None,
        }
    }

    #[must_use]
    pub fn correlation(mut self, id: Uuid) -> Self {
        self.correlation_id = Some(id);
        self
    }

    #[must_use]
    pub fn send_at(mut self, at: OffsetDateTime) -> Self {
        self.send_at = Some(at);
        self
    }
}

/// One recipient's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub user_id: Uuid,
    pub message_id: Uuid,
}

/// `202`: one message per recipient (the same ids again for a repeated key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub messages: Vec<Queued>,
}

/// Any other answer's body: a code, a sentence and, for parameters, one sentence per problem.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Refusal {
    pub error: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// A bus message asking messaging to send `template` to `user` with `params` (a JSON object; anything
/// else is sent as no parameters, and messaging refuses it if the template needs some).
pub fn send(template: &str, user: Uuid, params: Value) -> bus::Message {
    let params = match params {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    request(&MessageRequest::new(template, vec![user], params))
}

/// A bus message for any request (several recipients, a correlation, a time). Its key is the first
/// recipient, so one person's requests keep their order.
pub fn request(req: &MessageRequest) -> bus::Message {
    let key = req.to.first().map(Uuid::to_string).unwrap_or_default();
    let mut m = bus::Message::new(TOPIC, json!(req)).key(key);
    if let Some(c) = req.correlation_id {
        m = m.correlation(c);
    }
    m
}

/// The two headers signing `body` for `app` at `now` (Unix seconds).
pub fn signed_headers(
    app: &str,
    secret: &str,
    body: &[u8],
    now: i64,
) -> Result<[(&'static str, String); 2], bui_server::signing::SignatureError> {
    let sig = bui_server::signing::sign(secret, now, "POST", PATH, body)?;
    Ok([(APP_HEADER, app.to_owned()), (SIGNATURE_HEADER, sig)])
}

/// How to reach messaging.
#[derive(Debug, Clone)]
pub struct Settings {
    /// This app's id, as in messaging's `[apps.<id>]`.
    pub app: String,
    /// The shared secret. Empty: not connected, and every delivery is retried (so it is not lost).
    pub secret: String,
    /// Messaging's internal listener, e.g. `http://127.0.0.1:8089`.
    pub internal_url: String,
    pub timeout_secs: u64,
}

/// Why a request did not get through.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Messaging said no (a 4xx other than 429): retrying would not help.
    #[error("messaging refused the request ({status}): {} {} {}", refusal.error, refusal.message, refusal.problems.join(" "))]
    Refused { status: u16, refusal: Refusal },
    /// Messaging is away, busy or failing: try later.
    #[error("messaging is unavailable: {0}")]
    Unavailable(String),
    #[error("not connected: {0}")]
    NotConnected(String),
}

/// Posts requests to messaging. Put one in the app's bus state for [`deliver`].
#[derive(Debug, Clone)]
pub struct Client {
    settings: Settings,
    http: reqwest::Client,
}

impl Client {
    pub fn new(settings: Settings) -> Result<Self, ClientError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(settings.timeout_secs))
            .build()
            .map_err(|e| ClientError::NotConnected(e.to_string()))?;
        Ok(Self { settings, http })
    }

    /// Posts `req` with `idempotency_key`.
    pub async fn post(
        &self,
        req: &MessageRequest,
        idempotency_key: &str,
    ) -> Result<Accepted, ClientError> {
        let s = &self.settings;
        let body = serde_json::to_vec(req).map_err(|e| ClientError::NotConnected(e.to_string()))?;
        let headers = signed_headers(
            &s.app,
            &s.secret,
            &body,
            OffsetDateTime::now_utc().unix_timestamp(),
        )
        .map_err(|e| ClientError::NotConnected(e.to_string()))?;
        let url = format!("{}{PATH}", s.internal_url.trim_end_matches('/'));
        let mut b = self
            .http
            .post(url)
            .header("content-type", "application/json")
            .header(IDEMPOTENCY_HEADER, idempotency_key)
            .body(body);
        for (k, v) in headers {
            b = b.header(k, v);
        }
        let res = b
            .send()
            .await
            .map_err(|e| ClientError::Unavailable(e.to_string()))?;
        let status = res.status().as_u16();
        let bytes = res
            .bytes()
            .await
            .map_err(|e| ClientError::Unavailable(e.to_string()))?;
        match status {
            200..=299 => serde_json::from_slice(&bytes)
                .map_err(|e| ClientError::Unavailable(format!("an unreadable answer: {e}"))),
            400..=499 if status != 429 => Err(ClientError::Refused {
                status,
                refusal: serde_json::from_slice(&bytes).unwrap_or_default(),
            }),
            _ => Err(ClientError::Unavailable(format!("status {status}"))),
        }
    }
}

/// The `deliver.messaging` handler: posts the message's request with its id as the idempotency key.
/// A refusal is fatal (a dead delivery to read in the app's bus admin, fix and replay); anything else is
/// retried.
pub async fn deliver(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let req: MessageRequest = msg.payload_as()?;
    let client = ctx.state::<Client>().cloned().ok_or_else(|| {
        HandlerError::fatal("the bus was built without a messaging_client::Client")
    })?;
    match client.post(&req, &msg.message_id.to_string()).await {
        Ok(a) => Ok(Outcome::done_with(json!(a))),
        Err(e @ ClientError::Refused { .. }) => Err(HandlerError::fatal(e)),
        Err(e) => Err(HandlerError::retry(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_and_become_bus_messages() {
        let user = Uuid::now_v7();
        let m = send("baldosa.x", user, json!({"x": 1}));
        let wire = json!({"template": "baldosa.x", "to": [user], "params": {"x": 1}});
        assert_eq!(
            m,
            bus::Message::new(TOPIC, wire.clone()).key(user.to_string())
        );
        let req: MessageRequest = serde_json::from_value(wire).unwrap();
        assert_eq!(
            req,
            MessageRequest::new(
                "baldosa.x",
                vec![user],
                json!({"x": 1}).as_object().unwrap().clone()
            )
        );
        // No optional fields on the wire unless set; send_at is RFC 3339.
        assert_eq!(
            serde_json::to_value(&req).unwrap(),
            json!({"template": "baldosa.x", "to": [user], "params": {"x": 1}})
        );
        let at = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let v = serde_json::to_value(req.send_at(at)).unwrap();
        assert_eq!(v["send_at"], "2027-01-15T08:00:00Z");
        assert!(
            serde_json::from_value::<MessageRequest>(json!({"template": "x", "to": [], "y": 1}))
                .is_err()
        );
    }

    #[test]
    fn signatures_verify_on_the_other_side() {
        let body = br#"{"template":"x"}"#;
        let [(app_h, app), (sig_h, sig)] = signed_headers("baldosa", "secret", body, 1000).unwrap();
        assert_eq!((app_h, app.as_str()), (APP_HEADER, "baldosa"));
        assert_eq!(sig_h, SIGNATURE_HEADER);
        bui_server::signing::verify("secret", Some(&sig), "POST", PATH, body, 1001, 300).unwrap();
        assert!(signed_headers("baldosa", "", body, 1000).is_err());
    }
}
