//! Identity's internal API, for person facts (docs/23-messaging.md §4): `GET /internal/users/{id}` with
//! `Authorization: Bearer <identity.service_secret>`, at plan time (status, first sign-in, names of `user`
//! parameters) and at send time (the address, as it is then).

use std::time::Duration;

use serde::Deserialize;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::config::Config;

/// What messaging needs to know about a person (identity sends more; the rest is ignored).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Person {
    pub id: Uuid,
    pub email: String,
    #[serde(default)]
    pub email_verified: bool,
    #[serde(default)]
    pub name: Option<String>,
    /// `active` or `suspended`.
    pub status: String,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub first_sign_in_at: Option<OffsetDateTime>,
}

impl Person {
    pub fn active(&self) -> bool {
        self.status == "active"
    }

    pub fn signed_in(&self) -> bool {
        self.first_sign_in_at.is_some()
    }

    /// The name to show for them (empty names count as none).
    pub fn display_name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
    }
}

/// Why identity could not answer (every case is retried by the caller's bus delivery).
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("identity is switched off by the configuration")]
    Off,
    #[error("identity is unavailable: {0}")]
    Unavailable(String),
}

/// A client of identity's internal API.
#[derive(Debug, Clone)]
pub struct Identity {
    base: String,
    secret: String,
    available: bool,
    http: reqwest::Client,
}

impl Identity {
    pub fn new(config: &Config) -> Result<Self, reqwest::Error> {
        Ok(Self {
            base: config
                .identity
                .internal_url
                .trim_end_matches('/')
                .to_owned(),
            secret: config.identity.service_secret.clone(),
            available: config.identity_available(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(
                    config.limits.messaging.identity_timeout_secs,
                ))
                .build()?,
        })
    }

    /// The person, or `None` when identity does not know them.
    pub async fn person(&self, id: Uuid) -> Result<Option<Person>, IdentityError> {
        if !self.available {
            return Err(IdentityError::Off);
        }
        let res = self
            .http
            .get(format!("{}/internal/users/{id}", self.base))
            .bearer_auth(&self.secret)
            .send()
            .await
            .map_err(|e| IdentityError::Unavailable(e.to_string()))?;
        match res.status().as_u16() {
            200 => res
                .json::<Person>()
                .await
                .map(Some)
                .map_err(|e| IdentityError::Unavailable(format!("an unreadable person: {e}"))),
            404 => Ok(None),
            s => Err(IdentityError::Unavailable(format!("status {s}"))),
        }
    }
}
