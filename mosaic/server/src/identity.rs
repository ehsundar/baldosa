//! Identity's internal API: the sessions of paired devices (identity/docs/identity.md §9), and the owner's
//! name to show on the device.

use std::time::Duration;

use reqwest::{Response, StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::IdentityConfig;

#[derive(Debug, Deserialize)]
pub struct Person {
    pub email: String,
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Session {
    id: Uuid,
}

/// What a device sends as `Authorization: Bearer …`.
#[derive(Debug, Serialize, Deserialize)]
pub struct AccessToken {
    pub access_token: String,
    pub expires_in: i64,
}

#[derive(Debug, Clone)]
pub struct Identity {
    base: String,
    secret: String,
    http: reqwest::Client,
}

impl Identity {
    pub fn new(config: &IdentityConfig) -> anyhow::Result<Self> {
        Ok(Self {
            base: config.internal_url.trim_end_matches('/').to_owned(),
            secret: config.service_secret.clone(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.timeout_secs))
                .build()?,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.secret)
    }

    /// A session for a device of this person, or `None` if they are not (or no longer) allowed in.
    pub async fn create_session(&self, user: Uuid, label: &str) -> anyhow::Result<Option<Uuid>> {
        let r = self
            .request(reqwest::Method::POST, "/internal/sessions")
            .json(&serde_json::json!({ "user_id": user, "label": label }))
            .send()
            .await?;
        match found(r)? {
            Some(r) => Ok(Some(r.json::<Session>().await?.id)),
            None => Ok(None),
        }
    }

    /// An access token, or `None` when the session has ended.
    pub async fn token(&self, session: Uuid) -> anyhow::Result<Option<AccessToken>> {
        let path = format!("/internal/sessions/{session}/token");
        let r = self.request(reqwest::Method::POST, &path).send().await?;
        match found(r)? {
            Some(r) => Ok(Some(r.json().await?)),
            None => Ok(None),
        }
    }

    pub async fn end_session(&self, session: Uuid) -> anyhow::Result<()> {
        let path = format!("/internal/sessions/{session}");
        found(self.request(reqwest::Method::DELETE, &path).send().await?)?;
        Ok(())
    }

    pub async fn person(&self, user: Uuid) -> anyhow::Result<Option<Person>> {
        let path = format!("/internal/users/{user}");
        match found(self.request(reqwest::Method::GET, &path).send().await?)? {
            Some(r) => Ok(Some(r.json().await?)),
            None => Ok(None),
        }
    }
}

/// `None` for 404; an error for anything else that is not a success.
fn found(r: Response) -> anyhow::Result<Option<Response>> {
    if r.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    Ok(Some(r.error_for_status()?))
}
