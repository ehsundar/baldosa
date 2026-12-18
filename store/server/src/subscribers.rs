//! Subscribers: the apps that own grant types (store/docs/store.md §5, store/docs/store-contract.md). They are
//! configuration (`[subscribers.<id>]`), not code. The store
//!
//! - fetches each app's grant types (`GET {internal_url}/grant-types`) at start-up and on a bus schedule,
//!   and keeps the answer and the app's health in `subscribers` ([`refresh`]);
//! - asks the app to describe grants when a product revision is saved ([`describe`]);
//! - delivers grant events to it (`POST {internal_url}/events`, [`post_event`]; the bus handler is
//!   `shop::flow::deliver`).
//!
//! Every call is signed (`crate::signing`). A type must start with `<id>.`; others are ignored and logged.
//! `wallet.*` belongs to the store ([`store_grant_types`]).

use std::{collections::HashMap, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::{
    config::{Config, EventLimits, STORE_GRANT_PREFIX, SubscriberConfig, is_word},
    signing,
};

/// The store's own grant type: coins into the buyer's wallet.
pub const WALLET_COINS: &str = "wallet.coins";

/// A grant type as an app declares it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrantType {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub revocable: bool,
    #[serde(default = "empty_object")]
    pub params_schema: Value,
}

fn empty_object() -> Value {
    json!({})
}

/// How a grant is shown (the app's answer to describe), stored with the revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub title: String,
    #[serde(default)]
    pub lines: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

/// One grant as sent to describe: `{type, quantity, params}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    #[serde(rename = "type")]
    pub kind: String,
    pub quantity: i64,
    #[serde(default = "empty_object")]
    pub params: Value,
}

/// The grant types the store handles itself.
pub fn store_grant_types() -> Vec<GrantType> {
    vec![GrantType {
        kind: WALLET_COINS.to_owned(),
        name: "Coins".to_owned(),
        unit: Some("coin".to_owned()),
        revocable: true,
        params_schema: json!({ "type": "object", "maxProperties": 0 }),
    }]
}

/// The store's description of its own grants.
pub fn describe_store_grant(g: &Grant) -> Display {
    Display {
        title: crate::currency::format(crate::currency::COIN, g.quantity),
        lines: vec!["Added to your wallet at once".to_owned()],
        icon: Some("coin".to_owned()),
    }
}

/// The app id that owns `grant_type` (the part before the first dot), if the name is well formed.
pub fn owner(grant_type: &str) -> Option<&str> {
    let (owner, rest) = grant_type.split_once('.')?;
    (is_word(owner) && rest.split('.').all(is_word)).then_some(owner)
}

/// A client for apps' internal APIs.
pub fn http_client(limits: &EventLimits) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(limits.timeout_secs))
        .build()
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "falling back to the default HTTP client");
            reqwest::Client::new()
        })
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// What went wrong talking to an app.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    /// Network, timeout, 409 or 5xx, or an answer that cannot be read: try again later.
    #[error("{0}")]
    Unavailable(String),
    /// The app refused the request (describe: 422 with per-grant errors).
    #[error("refused")]
    Refused(Vec<(usize, String)>),
}

async fn send(
    http: &reqwest::Client,
    limits: &EventLimits,
    sub: &SubscriberConfig,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
    idempotency_key: Option<&str>,
) -> Result<(u16, Value), CallError> {
    let bytes = match body {
        Some(b) => serde_json::to_vec(b).map_err(|e| CallError::Unavailable(e.to_string()))?,
        None => Vec::new(),
    };
    let url = format!("{}{path}", sub.internal_url.trim_end_matches('/'));
    let target = reqwest::Url::parse(&url)
        .map(|u| match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_owned(),
        })
        .map_err(|e| CallError::Unavailable(format!("{url}: {e}")))?;
    let signature = signing::sign_request(&sub.secret, now(), method.as_str(), &target, &bytes);
    let mut req = http
        .request(method, &url)
        .header(signing::SIGNATURE_HEADER, signature);
    if body.is_some() {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(bytes);
    }
    if let Some(k) = idempotency_key {
        req = req.header(signing::IDEMPOTENCY_HEADER, k);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| CallError::Unavailable(format!("{url}: {e}")))?;
    let status = resp.status().as_u16();
    if resp
        .content_length()
        .is_some_and(|n| n > limits.response_bytes as u64)
    {
        return Err(CallError::Unavailable(format!(
            "{url}: the answer is too large"
        )));
    }
    let raw = resp
        .bytes()
        .await
        .map_err(|e| CallError::Unavailable(format!("{url}: {e}")))?;
    if raw.len() > limits.response_bytes {
        return Err(CallError::Unavailable(format!(
            "{url}: the answer is too large"
        )));
    }
    let value = if raw.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&raw).unwrap_or(Value::Null)
    };
    Ok((status, value))
}

/// `GET /grant-types`: the app's well-formed types (named `<id>.…`, with a schema that compiles).
pub async fn fetch_grant_types(
    http: &reqwest::Client,
    limits: &EventLimits,
    id: &str,
    sub: &SubscriberConfig,
) -> Result<Vec<GrantType>, CallError> {
    let (status, body) = send(
        http,
        limits,
        sub,
        reqwest::Method::GET,
        "/grant-types",
        None,
        None,
    )
    .await?;
    if status != 200 {
        return Err(CallError::Unavailable(format!(
            "grant-types answered {status}"
        )));
    }
    let types: Vec<GrantType> = serde_json::from_value(body)
        .map_err(|e| CallError::Unavailable(format!("grant-types: {e}")))?;
    Ok(types
        .into_iter()
        .filter(|t| {
            let ok = owner(&t.kind) == Some(id)
                && t.params_schema.is_object()
                && jsonschema::validator_for(&t.params_schema).is_ok();
            if !ok {
                tracing::warn!(subscriber = id, grant_type = %t.kind, "ignoring a grant type");
            }
            ok
        })
        .collect())
}

/// Records the configured subscribers (and marks the ones no longer configured), then fetches every
/// app's grant types once. Returns `(id, error)` for the apps that did not answer.
pub async fn refresh(
    pool: &PgPool,
    http: &reqwest::Client,
    config: &Config,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    let ids: Vec<String> = config.subscribers.keys().cloned().collect();
    sqlx::query!(
        "UPDATE subscribers SET configured = false, healthy = false WHERE NOT (id = ANY($1))",
        &ids
    )
    .execute(pool)
    .await?;
    let mut failed = Vec::new();
    for (id, sub) in &config.subscribers {
        let result = match config.subscriber_problem(id) {
            // Misconfigured: never called, so unhealthy and its products off sale; others unaffected.
            Some(why) => Err(CallError::Unavailable(format!(
                "configuration problem: {why}"
            ))),
            None => fetch_grant_types(http, &config.limits.events, id, sub).await,
        };
        match &result {
            Ok(types) => {
                let types = serde_json::to_value(types).unwrap_or_else(|_| json!([]));
                sqlx::query!(
                    "INSERT INTO subscribers (id, internal_url, configured, healthy, grant_types,
                                              checked_at, last_ok_at, last_error)
                     VALUES ($1, $2, true, true, $3, now(), now(), NULL)
                     ON CONFLICT (id) DO UPDATE SET internal_url = EXCLUDED.internal_url,
                         configured = true, healthy = true, grant_types = EXCLUDED.grant_types,
                         checked_at = now(), last_ok_at = now(), last_error = NULL",
                    id,
                    sub.internal_url,
                    types
                )
                .execute(pool)
                .await?;
            }
            Err(e) => {
                let msg = e.to_string();
                tracing::warn!(subscriber = %id, error = %msg, "grant types not fetched");
                sqlx::query!(
                    "INSERT INTO subscribers (id, internal_url, configured, healthy, checked_at, last_error)
                     VALUES ($1, $2, true, false, now(), $3)
                     ON CONFLICT (id) DO UPDATE SET internal_url = EXCLUDED.internal_url,
                         configured = true, healthy = false, checked_at = now(), last_error = $3",
                    id,
                    sub.internal_url,
                    msg
                )
                .execute(pool)
                .await?;
                failed.push((id.clone(), msg));
            }
        }
    }
    Ok(failed)
}

/// `POST /grants/describe` for grants of one app (same length and order in the answer).
pub async fn describe(
    http: &reqwest::Client,
    limits: &EventLimits,
    sub: &SubscriberConfig,
    grants: &[Grant],
) -> Result<Vec<Display>, CallError> {
    let (status, body) = send(
        http,
        limits,
        sub,
        reqwest::Method::POST,
        "/grants/describe",
        Some(&json!({ "grants": grants })),
        None,
    )
    .await?;
    match status {
        200 => {
            let d: Vec<Display> = serde_json::from_value(body)
                .map_err(|e| CallError::Unavailable(format!("describe: {e}")))?;
            if d.len() != grants.len() {
                return Err(CallError::Unavailable(
                    "describe answered for other grants".into(),
                ));
            }
            Ok(d)
        }
        422 => {
            let errors = body["errors"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|e| {
                            (
                                e["index"]
                                    .as_u64()
                                    .map_or(0, |i| usize::try_from(i).unwrap_or(0)),
                                e["message"].as_str().unwrap_or("not accepted").to_owned(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            Err(CallError::Refused(errors))
        }
        s => Err(CallError::Unavailable(format!("describe answered {s}"))),
    }
}

/// An app's answer to an event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EventAnswer {
    Applied {
        #[serde(default)]
        summary: Option<String>,
    },
    Rejected {
        #[serde(default)]
        reason: Option<String>,
    },
    Revoked {
        #[serde(default)]
        summary: Option<String>,
    },
    NotRevocable {
        #[serde(default)]
        used: Option<i64>,
        #[serde(default)]
        summary: Option<String>,
    },
    Skipped,
}

/// `POST /events`: 200 with an answer; 409, 5xx, anything unreadable or a network error is
/// [`CallError::Unavailable`] (retry).
pub async fn post_event(
    http: &reqwest::Client,
    limits: &EventLimits,
    sub: &SubscriberConfig,
    message_id: uuid::Uuid,
    topic: &str,
    payload: &Value,
) -> Result<EventAnswer, CallError> {
    let body = json!({ "message_id": message_id, "topic": topic, "payload": payload });
    let (status, answer) = send(
        http,
        limits,
        sub,
        reqwest::Method::POST,
        "/events",
        Some(&body),
        Some(&message_id.to_string()),
    )
    .await?;
    if status != 200 {
        return Err(CallError::Unavailable(format!("events answered {status}")));
    }
    serde_json::from_value(answer.clone())
        .map_err(|e| CallError::Unavailable(format!("events answered {answer}: {e}")))
}

/// What the store knows about every subscriber now (from `subscribers`, plus its own types).
#[derive(Debug, Clone, Default)]
pub struct Registry {
    types: HashMap<String, GrantType>,
    apps: HashMap<String, AppState>,
}

/// One app's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub configured: bool,
    pub healthy: bool,
}

/// Why a grant type cannot be sold now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unavailable {
    #[error("{0} is not a grant type name")]
    BadName(String),
    #[error("no app {0} is subscribed")]
    NoApp(String),
    #[error("{0} is not answering")]
    Unhealthy(String),
    #[error("{0} does not declare {1}")]
    Undeclared(String, String),
}

impl Registry {
    pub async fn load(pool: &PgPool) -> Result<Self, sqlx::Error> {
        let rows = sqlx::query!("SELECT id, configured, healthy, grant_types FROM subscribers")
            .fetch_all(pool)
            .await?;
        let mut r = Self::default();
        for t in store_grant_types() {
            r.types.insert(t.kind.clone(), t);
        }
        for row in rows {
            let types: Vec<GrantType> = serde_json::from_value(row.grant_types).unwrap_or_default();
            for t in types
                .into_iter()
                .filter(|t| owner(&t.kind) == Some(row.id.as_str()))
            {
                r.types.insert(t.kind.clone(), t);
            }
            r.apps.insert(
                row.id,
                AppState {
                    configured: row.configured,
                    healthy: row.healthy,
                },
            );
        }
        Ok(r)
    }

    /// A registry with the store's types and one healthy app declaring `types` (tests and tools).
    pub fn for_tests(app: &str, types: Vec<GrantType>) -> Self {
        let mut r = Self::default();
        for t in store_grant_types().into_iter().chain(types) {
            r.types.insert(t.kind.clone(), t);
        }
        r.apps.insert(
            app.to_owned(),
            AppState {
                configured: true,
                healthy: true,
            },
        );
        r
    }

    /// The declaration of `grant_type`, whether or not its app is healthy now.
    pub fn declared(&self, grant_type: &str) -> Result<&GrantType, Unavailable> {
        let app = owner(grant_type).ok_or_else(|| Unavailable::BadName(grant_type.to_owned()))?;
        if app != STORE_GRANT_PREFIX && !self.apps.get(app).is_some_and(|a| a.configured) {
            return Err(Unavailable::NoApp(app.to_owned()));
        }
        self.types
            .get(grant_type)
            .ok_or_else(|| Unavailable::Undeclared(app.to_owned(), grant_type.to_owned()))
    }

    /// Whether `grant_type` can be sold now: declared by a configured, healthy app (or the store's).
    pub fn sellable(&self, grant_type: &str) -> Result<&GrantType, Unavailable> {
        let t = self.declared(grant_type)?;
        let app = owner(grant_type).unwrap_or_default();
        if app != STORE_GRANT_PREFIX && !self.apps.get(app).is_some_and(|a| a.healthy) {
            return Err(Unavailable::Unhealthy(app.to_owned()));
        }
        Ok(t)
    }

    /// Whether every grant type in `types` can be sold now.
    pub fn all_sellable<'a>(
        &self,
        mut types: impl Iterator<Item = &'a str>,
    ) -> Result<(), Unavailable> {
        types.try_for_each(|t| self.sellable(t).map(|_| ()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_come_from_the_prefix() {
        assert_eq!(owner("baldosa.tile_pass"), Some("baldosa"));
        assert_eq!(owner("wallet.coins"), Some("wallet"));
        assert_eq!(owner("baldosa"), None);
        assert_eq!(owner("Baldosa.x"), None);
        assert_eq!(owner("baldosa..x"), None);
    }

    #[test]
    fn answers_parse_per_contract() {
        let a: EventAnswer =
            serde_json::from_value(json!({"status":"applied","summary":"3 tile passes added"}))
                .unwrap();
        assert_eq!(
            a,
            EventAnswer::Applied {
                summary: Some("3 tile passes added".into())
            }
        );
        let a: EventAnswer =
            serde_json::from_value(json!({"status":"not_revocable","used":2})).unwrap();
        assert_eq!(
            a,
            EventAnswer::NotRevocable {
                used: Some(2),
                summary: None
            }
        );
        let a: EventAnswer = serde_json::from_value(json!({"status":"skipped"})).unwrap();
        assert_eq!(a, EventAnswer::Skipped);
        assert!(serde_json::from_value::<EventAnswer>(json!({"status":"maybe"})).is_err());
    }
}
