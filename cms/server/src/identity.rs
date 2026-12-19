//! Identity's internal API, for sharing restricted pages (cms/docs/shared-pages-and-print.md §1.2):
//! `POST /internal/users` finds the person with an email, or creates them before they ever sign in
//! (ADR-0031), with `Authorization: Bearer <identity.service_secret>`. Identity needs `create_people`
//! for the CMS. Reading pages never calls identity.

use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::config::Config;

/// Why identity gave no person.
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    /// The configuration has no usable secret.
    #[error("sharing is switched off: no identity secret is configured")]
    Off,
    /// Identity does not accept this as an email.
    #[error("not an email identity accepts")]
    InvalidEmail,
    /// The CMS created too many people today (`people_created_per_app_per_day`).
    #[error("too many people were added today")]
    OverCap,
    #[error("identity is unavailable: {0}")]
    Unavailable(String),
}

#[derive(Deserialize)]
struct Created {
    id: Uuid,
}

/// A client of identity's internal API.
#[derive(Debug, Clone)]
pub struct Identity {
    base: String,
    secret: String,
    on: bool,
    http: reqwest::Client,
}

impl Identity {
    pub fn new(config: &Config) -> Self {
        Self {
            base: config
                .identity
                .internal_url
                .trim_end_matches('/')
                .to_owned(),
            secret: config.identity.service_secret.clone(),
            on: config.identity_on(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.limits.api.identity_timeout_secs))
                .build()
                .unwrap_or_default(),
        }
    }

    /// The platform user id of the person with `email`, created as `invited` by `on_behalf_of` when
    /// there is none.
    pub async fn person(&self, email: &str, on_behalf_of: Uuid) -> Result<Uuid, IdentityError> {
        if !self.on {
            return Err(IdentityError::Off);
        }
        let res = self
            .http
            .post(format!("{}/internal/users", self.base))
            .bearer_auth(&self.secret)
            .json(&json!({ "email": email, "origin": "invited", "on_behalf_of": on_behalf_of }))
            .send()
            .await
            .map_err(|e| IdentityError::Unavailable(e.to_string()))?;
        match res.status().as_u16() {
            200 | 201 => res
                .json::<Created>()
                .await
                .map(|c| c.id)
                .map_err(|e| IdentityError::Unavailable(format!("an unreadable answer: {e}"))),
            422 => {
                let code = res
                    .json::<serde_json::Value>()
                    .await
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_owned));
                if code.as_deref() == Some("invalid_person") {
                    Err(IdentityError::InvalidEmail)
                } else {
                    Err(IdentityError::Unavailable(format!(
                        "identity refused the request: {}",
                        code.unwrap_or_default()
                    )))
                }
            }
            429 => Err(IdentityError::OverCap),
            403 => Err(IdentityError::Unavailable(
                "identity refuses to create people: give [identity.apps.cms] create_people".into(),
            )),
            s => Err(IdentityError::Unavailable(format!("status {s}"))),
        }
    }
}
