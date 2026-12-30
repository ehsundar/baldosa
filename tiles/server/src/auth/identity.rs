//! Calls to the platform identity service's internal API (`identity/docs/identity.md` §7), authenticated
//! with Baldosa's `auth.service_secret`.

use std::time::Duration;

use uuid::Uuid;

use crate::{config::Config, error::ApiError};

/// A platform user's profile (`GET /internal/users/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct IdentityUser {
    pub id: Uuid,
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
    /// `active` · `suspended`.
    pub status: String,
}

/// Why a profile could not be read (the caller retries later).
#[derive(Debug, thiserror::Error)]
#[error("identity service unavailable: {0}")]
pub struct IdentityUnavailable(pub String);

/// What a person is told when identity does not answer.
impl From<IdentityUnavailable> for ApiError {
    fn from(e: IdentityUnavailable) -> Self {
        tracing::warn!(error = %e, "identity service unavailable");
        Self::Unavailable("Your account cannot be changed right now. Try again shortly.")
    }
}

#[derive(Clone)]
pub struct IdentityClient {
    base: String,
    secret: String,
    http: reqwest::Client,
}

impl IdentityClient {
    pub fn new(config: &Config) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.auth.identity_timeout_secs))
            .build()
            .unwrap_or_default();
        Self {
            base: config
                .auth
                .identity_internal_url
                .trim_end_matches('/')
                .to_owned(),
            secret: config.auth.service_secret.clone(),
            http,
        }
    }

    /// The platform user's profile; `None` when identity knows no such user.
    pub async fn user(&self, user: Uuid) -> Result<Option<IdentityUser>, IdentityUnavailable> {
        let url = format!("{}/internal/users/{user}", self.base);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&self.secret)
            .send()
            .await
            .map_err(|e| IdentityUnavailable(e.to_string()))?;
        match resp.status() {
            s if s.is_success() => {
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| IdentityUnavailable(e.to_string()))?;
                serde_json::from_slice::<IdentityUser>(&bytes)
                    .map(Some)
                    .map_err(|e| IdentityUnavailable(format!("unreadable profile: {e}")))
            }
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            s => Err(IdentityUnavailable(format!("status {s}"))),
        }
    }

    /// Gives the person the name they chose; `false` when identity does not take it.
    pub async fn rename(&self, user: Uuid, name: &str) -> Result<bool, IdentityUnavailable> {
        let url = format!("{}/internal/users/{user}", self.base);
        let resp = self
            .http
            .patch(&url)
            .bearer_auth(&self.secret)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::json!({ "name": name }).to_string())
            .send()
            .await
            .map_err(|e| IdentityUnavailable(e.to_string()))?;
        match resp.status() {
            s if s.is_success() => Ok(true),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY => Ok(false),
            s => Err(IdentityUnavailable(format!("status {s}"))),
        }
    }

    /// Deletes the person's account, in every app (ADR-0070); `false` while they look after something.
    pub async fn delete_account(&self, user: Uuid) -> Result<bool, IdentityUnavailable> {
        let url = format!("{}/internal/users/{user}", self.base);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(&self.secret)
            .send()
            .await
            .map_err(|e| IdentityUnavailable(e.to_string()))?;
        match resp.status() {
            s if s.is_success() => Ok(true),
            reqwest::StatusCode::CONFLICT => Ok(false),
            s => Err(IdentityUnavailable(format!("status {s}"))),
        }
    }

    /// Ends every platform session of the user ("sign out everywhere": every device and app).
    pub async fn sign_out_everywhere(&self, user: Uuid) -> Result<(), ApiError> {
        let url = format!("{}/internal/users/{user}/sign-out", self.base);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.secret)
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "identity service unreachable");
                ApiError::Unavailable("Signing out everywhere is unavailable. Try again shortly.")
            })?;
        if resp.status().is_success() {
            Ok(())
        } else {
            tracing::warn!(status = %resp.status(), "identity service refused sign-out everywhere");
            Err(ApiError::Unavailable(
                "Signing out everywhere is unavailable. Try again shortly.",
            ))
        }
    }
}
