//! Resend (messaging/docs/messaging.md §5): email over `POST {base_url}/emails`, and its webhooks.
//!
//! - **Send.** `Authorization: Bearer <api_key>`, `Idempotency-Key: <dispatch id>` (Resend keeps it 24 h,
//!   so a retried send never goes out twice), JSON `from`, `to`, `subject`, `html`, `text`, `reply_to`,
//!   `headers` (`List-Unsubscribe`…) and `tags` (template and message; ASCII letters, digits, `_`, `-`).
//!   `200 {"id"}` → [`Sent`] with the provider id. 429, 5xx, 409 `concurrent_idempotent_requests`,
//!   401/403 (a key or domain problem the owner fixes) and network errors are retried; other 4xx are
//!   permanent.
//! - **Webhooks** are Svix-signed: `svix-id`, `svix-timestamp`, `svix-signature` (`v1,<base64>` entries,
//!   space separated); the signed content is `<id>.<timestamp>.<raw body>`, the key the base64 after
//!   `whsec_`. [`verify`] checks it and reads the event into a [`ProviderEvent`].

use std::time::Duration;

use axum::http::HeaderMap;
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;

use super::{
    Address, BoxFuture, Connector, Content, EventKind, Outgoing, ProviderEvent, SendError, Sent,
};
use crate::{config::ResendConfig, templates::Channel};

pub struct Resend {
    id: String,
    client: reqwest::Client,
    api_key: String,
    endpoint: String,
}

impl Resend {
    pub fn new(id: &str, config: &ResendConfig, timeout: Duration) -> Result<Self, reqwest::Error> {
        Ok(Self {
            id: id.to_owned(),
            client: reqwest::Client::builder()
                .timeout(timeout)
                .user_agent("ehsandar.dev-messaging")
                .build()?,
            api_key: config.api_key.clone(),
            endpoint: format!("{}/emails", config.base_url.trim_end_matches('/')),
        })
    }
}

/// A tag value Resend accepts: ASCII letters, digits, `_` and `-` (anything else becomes `_`), at most
/// 256 characters.
fn tag_value(s: &str) -> String {
    s.chars()
        .take(256)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The request body for one send; `None` when it is not an email.
pub fn body(out: &Outgoing<'_>) -> Option<Value> {
    let (Address::Email(to), Content::Email(e)) = (out.address, out.content) else {
        return None;
    };
    let mut b = json!({
        "from": out.sender.from,
        "to": [to],
        "subject": e.subject,
        "html": e.html,
        "text": e.text,
        "tags": out.tags.iter().map(|(k, v)| json!({ "name": k, "value": tag_value(v) })).collect::<Vec<_>>(),
    });
    if let Some(r) = &out.sender.reply_to {
        b["reply_to"] = json!(r);
    }
    if !e.headers.is_empty() {
        b["headers"] = json!(e.headers);
    }
    Some(b)
}

#[derive(Deserialize)]
struct Accepted {
    id: String,
}

#[derive(Deserialize, Default)]
struct Refused {
    #[serde(default)]
    name: String,
    #[serde(default)]
    message: String,
}

/// What a refused send means.
pub fn refusal(status: u16, body: &[u8], retry_after: Option<Duration>) -> SendError {
    let r: Refused = serde_json::from_slice(body).unwrap_or_default();
    let reason = format!(
        "resend {status} {}: {}",
        if r.name.is_empty() { "error" } else { &r.name },
        r.message.chars().take(300).collect::<String>()
    );
    let retry = match status {
        429 | 500..=599 | 401 | 403 => true,
        409 => matches!(
            r.name.as_str(),
            "concurrent_idempotent_requests" | "resource_locked"
        ),
        _ => false,
    };
    if retry {
        SendError::Retry {
            reason,
            after: retry_after,
        }
    } else {
        // Suppression follows the provider's bounce and complaint webhooks, not a refused request (a
        // refusal is usually our own request's fault).
        SendError::Permanent {
            reason,
            suppress: false,
        }
    }
}

impl Connector for Resend {
    fn id(&self) -> &str {
        &self.id
    }

    fn channel(&self) -> Channel {
        Channel::Email
    }

    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>> {
        Box::pin(async move {
            let Some(request) = body(&out) else {
                return Err(SendError::Permanent {
                    reason: "not an email".into(),
                    suppress: false,
                });
            };
            let response = self
                .client
                .post(&self.endpoint)
                .bearer_auth(&self.api_key)
                .header("Idempotency-Key", out.dispatch_id.to_string())
                .json(&request)
                .send()
                .await
                .map_err(|e| SendError::Retry {
                    reason: format!("resend unreachable: {e}"),
                    after: None,
                })?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .map(Duration::from_secs);
            let bytes = response.bytes().await.map_err(|e| SendError::Retry {
                reason: format!("resend answer unreadable: {e}"),
                after: None,
            })?;
            if (200..300).contains(&status) {
                let a: Accepted = serde_json::from_slice(&bytes).map_err(|e| SendError::Retry {
                    reason: format!("resend answer without an id: {e}"),
                    after: None,
                })?;
                Ok(Sent {
                    provider_id: Some(a.id),
                    publish: None,
                })
            } else {
                Err(refusal(status, &bytes, retry_after))
            }
        })
    }
}

/// Why a webhook was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
    #[error("missing svix headers")]
    Missing,
    #[error("timestamp outside the tolerance")]
    Expired,
    #[error("signature does not match")]
    Mismatch,
    #[error("unreadable secret")]
    Secret,
    #[error("unreadable event")]
    Invalid,
}

fn header<'h>(h: &'h HeaderMap, name: &str) -> Option<&'h str> {
    h.get(name).and_then(|v| v.to_str().ok()).map(str::trim)
}

/// Checks a webhook's Svix signature (`secret` is `whsec_<base64>`) and `now` against its timestamp.
pub fn check_signature(
    secret: &str,
    headers: &HeaderMap,
    body: &[u8],
    now: i64,
    tolerance_secs: u64,
) -> Result<(), WebhookError> {
    let (Some(id), Some(ts), Some(sigs)) = (
        header(headers, "svix-id"),
        header(headers, "svix-timestamp"),
        header(headers, "svix-signature"),
    ) else {
        return Err(WebhookError::Missing);
    };
    let t: i64 = ts.parse().map_err(|_| WebhookError::Missing)?;
    if t.abs_diff(now) > tolerance_secs {
        return Err(WebhookError::Expired);
    }
    let key = STANDARD
        .decode(secret.strip_prefix("whsec_").unwrap_or(secret))
        .map_err(|_| WebhookError::Secret)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).map_err(|_| WebhookError::Secret)?;
    mac.update(id.as_bytes());
    mac.update(b".");
    mac.update(ts.as_bytes());
    mac.update(b".");
    mac.update(body);
    let ok = sigs
        .split(' ')
        .filter_map(|s| s.strip_prefix("v1,"))
        .filter_map(|s| STANDARD.decode(s).ok())
        .any(|tag| mac.clone().verify_slice(&tag).is_ok());
    if ok {
        Ok(())
    } else {
        Err(WebhookError::Mismatch)
    }
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    data: Value,
}

/// Verifies a webhook and reads its event.
pub fn verify(
    secret: &str,
    headers: &HeaderMap,
    body: &[u8],
    now: i64,
    tolerance_secs: u64,
) -> Result<ProviderEvent, WebhookError> {
    check_signature(secret, headers, body, now, tolerance_secs)?;
    let id = header(headers, "svix-id")
        .ok_or(WebhookError::Missing)?
        .to_owned();
    let e: Event = serde_json::from_slice(body).map_err(|_| WebhookError::Invalid)?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let (kind, detail) = match e.kind.as_str() {
        "email.delivered" => (EventKind::Delivered, None),
        "email.bounced" => {
            let b = e.data.get("bounce").cloned().unwrap_or_default();
            let kind = text(&b, "type").unwrap_or_default();
            let detail = [text(&b, "subType"), text(&b, "message")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(": ");
            // Only a permanent bounce suppresses; "Temporary", "Transient" and the like do not.
            let hard = kind.eq_ignore_ascii_case("permanent");
            (
                EventKind::Bounced { hard },
                Some(format!("{kind} {detail}").trim().to_owned()),
            )
        }
        "email.complained" => (EventKind::Complained, None),
        "email.failed" => (
            EventKind::Failed,
            e.data.get("failed").and_then(|f| text(f, "reason")),
        ),
        "email.suppressed" => (
            EventKind::Suppressed,
            e.data.get("suppressed").and_then(|f| text(f, "type")),
        ),
        "email.opened" => (EventKind::Opened, None),
        "email.clicked" => (EventKind::Clicked, None),
        _ => (EventKind::Other, None),
    };
    Ok(ProviderEvent {
        id,
        provider_kind: e.kind,
        provider_id: text(&e.data, "email_id"),
        kind,
        detail: detail.filter(|d| !d.is_empty()),
        payload: e.data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{connectors::Sender, render::Email, templates::Category};
    use axum::http::HeaderValue;
    use std::collections::BTreeMap;
    use uuid::Uuid;

    // Svix's published example (docs.svix.com, "Verifying payloads manually").
    const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
    const ID: &str = "msg_p5jXN8AQM9LWM0D4loKWxJek";
    const TS: i64 = 1_614_265_330;
    const BODY: &str = r#"{"test": 2432232314}"#;
    const SIG: &str = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=";

    fn headers(id: &str, ts: i64, sig: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("svix-id", HeaderValue::from_str(id).unwrap());
        h.insert(
            "svix-timestamp",
            HeaderValue::from_str(&ts.to_string()).unwrap(),
        );
        h.insert("svix-signature", HeaderValue::from_str(sig).unwrap());
        h
    }

    fn sign(id: &str, ts: i64, body: &str) -> String {
        let key = STANDARD
            .decode(SECRET.strip_prefix("whsec_").unwrap())
            .unwrap();
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        mac.update(format!("{id}.{ts}.{body}").as_bytes());
        format!("v1,{}", STANDARD.encode(mac.finalize().into_bytes()))
    }

    #[test]
    fn svix_signatures_are_checked() {
        let h = headers(ID, TS, SIG);
        assert_eq!(
            check_signature(SECRET, &h, BODY.as_bytes(), TS, 300),
            Ok(())
        );
        let rotated = headers(ID, TS, &format!("v1,bm9wZQ== {SIG}"));
        assert_eq!(
            check_signature(SECRET, &rotated, BODY.as_bytes(), TS, 300),
            Ok(())
        );
        assert_eq!(
            check_signature(SECRET, &h, b"{\"test\": 1}", TS, 300),
            Err(WebhookError::Mismatch)
        );
        assert_eq!(
            check_signature(SECRET, &h, BODY.as_bytes(), TS + 301, 300),
            Err(WebhookError::Expired)
        );
        assert_eq!(
            check_signature(SECRET, &HeaderMap::new(), BODY.as_bytes(), TS, 300),
            Err(WebhookError::Missing)
        );
    }

    #[test]
    fn events_are_read() {
        let body = r#"{"type":"email.bounced","created_at":"2026-12-17T10:00:00.000Z","data":{"email_id":"re-1","to":["a@b.c"],"bounce":{"type":"Permanent","subType":"General","message":"no such mailbox"}}}"#;
        let h = headers("msg_1", TS, &sign("msg_1", TS, body));
        let e = verify(SECRET, &h, body.as_bytes(), TS, 300).unwrap();
        assert_eq!(e.id, "msg_1");
        assert_eq!(e.provider_id.as_deref(), Some("re-1"));
        assert_eq!(e.kind, EventKind::Bounced { hard: true });
        assert_eq!(
            e.detail.as_deref(),
            Some("Permanent General: no such mailbox")
        );
        let soft = body.replace("Permanent", "Temporary");
        let h = headers("msg_2", TS, &sign("msg_2", TS, &soft));
        assert_eq!(
            verify(SECRET, &h, soft.as_bytes(), TS, 300).unwrap().kind,
            EventKind::Bounced { hard: false }
        );
        let other = r#"{"type":"domain.updated","data":{}}"#;
        let h = headers("msg_3", TS, &sign("msg_3", TS, other));
        assert_eq!(
            verify(SECRET, &h, other.as_bytes(), TS, 300).unwrap().kind,
            EventKind::Other
        );
    }

    #[test]
    fn the_request_body_has_what_resend_needs() {
        let address = Address::Email("ana@example.com".into());
        let content = Content::Email(Email {
            subject: "Hi".into(),
            preheader: String::new(),
            html: "<p>Hi</p>".into(),
            text: "Hi".into(),
            headers: BTreeMap::from([("List-Unsubscribe".into(), "<https://x/u>".into())]),
        });
        let sender = Sender {
            from: "Baldosa <baldosa@ehsandar.dev>".into(),
            reply_to: Some("help@ehsandar.dev".into()),
        };
        let tags = [("template", "tiles.rental-expiring".to_owned())];
        let b = body(&Outgoing {
            dispatch_id: Uuid::now_v7(),
            address: &address,
            content: &content,
            sender: &sender,
            category: Category::Service,
            tags: &tags,
        })
        .unwrap();
        assert_eq!(b["from"], "Baldosa <baldosa@ehsandar.dev>");
        assert_eq!(b["to"], json!(["ana@example.com"]));
        assert_eq!(b["reply_to"], "help@ehsandar.dev");
        assert_eq!(b["headers"]["List-Unsubscribe"], "<https://x/u>");
        assert_eq!(
            b["tags"][0],
            json!({ "name": "template", "value": "tiles_rental-expiring" })
        );
    }

    #[test]
    fn refusals_are_retried_or_permanent() {
        assert!(matches!(refusal(429, b"{}", None), SendError::Retry { .. }));
        assert!(matches!(refusal(503, b"", None), SendError::Retry { .. }));
        assert!(matches!(
            refusal(409, br#"{"name":"concurrent_idempotent_requests"}"#, None),
            SendError::Retry { .. }
        ));
        assert!(matches!(
            refusal(409, br#"{"name":"invalid_idempotent_request"}"#, None),
            SendError::Permanent { .. }
        ));
        assert!(matches!(
            refusal(
                422,
                br#"{"name":"validation_error","message":"Invalid `to` field."}"#,
                None
            ),
            SendError::Permanent {
                suppress: false,
                ..
            }
        ));
    }
}
