//! Calls to the platform identity service's internal API (`docs/16-identity.md` §7), authenticated
//! with Baldosa's `auth.service_secret`.

use std::time::Duration;

use uuid::Uuid;

use crate::{config::Config, error::ApiError};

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
