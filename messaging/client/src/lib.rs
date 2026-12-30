//! Asking messaging for a message (messaging/docs/messaging.md §7.1, ADR-0030, ADR-0034).
//!
//! An app never calls messaging while a person waits. It publishes [`send`]'s (or [`request`]'s) bus
//! message, `<app>.messaging.request`, in the same transaction as the change that warrants it. Messaging's
//! subscription `messaging.requests` (on [`PATTERN`]) takes it from the one bus: the topic's prefix is the
//! asking app, and the bus message id is the request's idempotency key, so a redelivery answers the same
//! message ids and sends nothing twice. A refused request is a dead delivery of `messaging.requests`, read
//! in the Bus admin.
//!
//! ```text
//! // In a handler or action, in its transaction:
//! publisher.publish(&mut tx, messaging_client::send("tiles", "tiles.rental-expiring", user, json!({…}))).await?;
//! ```

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

/// The event an app publishes under its own prefix: `<app>.messaging.request`.
pub const EVENT: &str = "messaging.request";
/// What messaging subscribes to: every app's requests.
pub const PATTERN: &str = "*.messaging.request";

/// `<app>.messaging.request`.
pub fn topic(app: &str) -> String {
    format!("{app}.{EVENT}")
}

/// The asking app of a request's topic (`tiles.messaging.request` → `tiles`).
pub fn app_of(topic: &str) -> Option<&str> {
    topic
        .strip_suffix(EVENT)
        .and_then(|p| p.strip_suffix('.'))
        .filter(|a| !a.is_empty() && !a.contains('.'))
}

/// One request: a template, its recipients and its parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageRequest {
    /// `<app>.<name>`, e.g. `tiles.rental-expiring`.
    pub template: String,
    /// Identity user ids (1 … `limits.messaging.recipients_per_request`); empty with `to_role`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<Uuid>,
    /// Instead of `to`: everyone who has this role in identity when the request is taken (ADR-0066), so
    /// an app can tell "whoever answers" without knowing who they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_role: Option<String>,
    /// Instead of `to`: an email address that need not be anybody's here (ADR-0067). Only for templates
    /// with `to_address = true`: a sign-in link, the answer to a visitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_address: Option<String>,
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
            to_role: None,
            to_address: None,
            params,
            correlation_id: None,
            send_at: None,
        }
    }

    /// To everyone who has `role` (see [`MessageRequest::to_role`]).
    pub fn to_role(
        template: impl Into<String>,
        role: impl Into<String>,
        params: Map<String, Value>,
    ) -> Self {
        Self {
            to_role: Some(role.into()),
            ..Self::new(template, Vec::new(), params)
        }
    }

    /// To an email address, whoever reads it (see [`MessageRequest::to_address`]).
    pub fn to_address(
        template: impl Into<String>,
        address: impl Into<String>,
        params: Map<String, Value>,
    ) -> Self {
        Self {
            to_address: Some(address.into()),
            ..Self::new(template, Vec::new(), params)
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

/// What a request became: one message per recipient (the same ids again for a redelivery).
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

/// A bus message from `app` asking messaging to send `template` to `user` with `params` (a JSON
/// object; anything else is sent as no parameters, and messaging refuses it if the template needs some).
pub fn send(app: &str, template: &str, user: Uuid, params: Value) -> bus::Message {
    let params = match params {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    request(app, &MessageRequest::new(template, vec![user], params))
}

/// A bus message from `app` for any request (several recipients, a correlation, a time). Its key is
/// `<app>:<first recipient>`, so one app's requests for a person keep their order, and a refused one
/// (dead until replayed) holds back only that app's. A request to a role or an address has a key of its own.
pub fn request(app: &str, req: &MessageRequest) -> bus::Message {
    let key = req
        .to
        .first()
        .map(|u| format!("{app}:{u}"))
        .or_else(|| {
            req.to_role.as_ref().map(|r| {
                // No person whose order matters: a story of its own, so a refused one holds back no other.
                let story = req.correlation_id.unwrap_or_else(Uuid::now_v7);
                format!("{app}:role:{r}:{story}")
            })
        })
        .unwrap_or_else(|| format!("{app}:{}", Uuid::now_v7()));
    let mut m = bus::Message::new(topic(app), json!(req)).key(key);
    if let Some(c) = req.correlation_id {
        m = m.correlation(c);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_and_become_bus_messages() {
        let user = Uuid::now_v7();
        let m = send("tiles", "tiles.x", user, json!({"x": 1}));
        let wire = json!({"template": "tiles.x", "to": [user], "params": {"x": 1}});
        assert_eq!(
            m,
            bus::Message::new("tiles.messaging.request", wire.clone()).key(format!("tiles:{user}"))
        );
        let req: MessageRequest = serde_json::from_value(wire).unwrap();
        assert_eq!(
            req,
            MessageRequest::new(
                "tiles.x",
                vec![user],
                json!({"x": 1}).as_object().unwrap().clone()
            )
        );
        // No optional fields on the wire unless set; send_at is RFC 3339.
        assert_eq!(
            serde_json::to_value(&req).unwrap(),
            json!({"template": "tiles.x", "to": [user], "params": {"x": 1}})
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
    fn the_topic_names_the_app() {
        assert_eq!(app_of("tiles.messaging.request"), Some("tiles"));
        assert_eq!(app_of(&topic("store")), Some("store"));
        assert_eq!(app_of("messaging.request"), None);
        assert_eq!(app_of("a.b.messaging.request"), None);
        assert_eq!(app_of("tiles.messaging.requests"), None);
        assert!(bus::topic_matches(PATTERN, "tiles.messaging.request"));
    }
}
