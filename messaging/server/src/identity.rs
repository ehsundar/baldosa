//! Identity's internal API, for person facts (messaging/docs/messaging.md §4): `GET /internal/users/{id}` with
//! `Authorization: Bearer <identity.service_secret>`, at plan time (status, first sign-in, names of `user`
//! parameters) and at send time (the address, as it is then); `GET /internal/users?…` pages through
//! people's ids for campaigns' audiences (`list_people`).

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
    /// Whoever reads `email`, who need not be anybody identity knows: active, and never signed in.
    pub fn at(id: Uuid, email: &str) -> Self {
        Self {
            id,
            email: email.to_owned(),
            email_verified: false,
            name: None,
            status: "active".to_owned(),
            first_sign_in_at: None,
        }
    }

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

/// Who to list: identity's filters (`role`, `signed_in`, `origin`); none lists everyone active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeopleFilter {
    pub role: Option<String>,
    pub signed_in: Option<bool>,
    pub origin: Option<String>,
}

/// A page of people's ids, in id order; `next` is the cursor of the following page (none at the end).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PeoplePage {
    pub ids: Vec<Uuid>,
    pub next: Option<Uuid>,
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

    /// A page of active people's ids after `after` (identity caps `limit` at its own page size).
    pub async fn people(
        &self,
        filter: &PeopleFilter,
        after: Option<Uuid>,
        limit: i64,
    ) -> Result<PeoplePage, IdentityError> {
        if !self.available {
            return Err(IdentityError::Off);
        }
        // Every value is a uuid, a boolean or a role or origin name ([a-z0-9._-], checked when the
        // campaign was composed), so none needs escaping.
        let mut query: Vec<(&str, String)> = vec![("limit", limit.to_string())];
        if let Some(r) = &filter.role {
            query.push(("role", r.clone()));
        }
        if let Some(s) = filter.signed_in {
            query.push(("signed_in", s.to_string()));
        }
        if let Some(o) = &filter.origin {
            query.push(("origin", o.clone()));
        }
        if let Some(a) = after {
            query.push(("after", a.to_string()));
        }
        let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let res = self
            .http
            .get(format!("{}/internal/users?{}", self.base, query.join("&")))
            .bearer_auth(&self.secret)
            .send()
            .await
            .map_err(|e| IdentityError::Unavailable(e.to_string()))?;
        match res.status().as_u16() {
            200 => res
                .json::<PeoplePage>()
                .await
                .map_err(|e| IdentityError::Unavailable(format!("an unreadable page: {e}"))),
            403 => Err(IdentityError::Unavailable(
                "identity refuses to list people: give [identity.apps.messaging] list_people"
                    .into(),
            )),
            s => Err(IdentityError::Unavailable(format!("status {s}"))),
        }
    }
}
