//! Google as a sign-in provider: the authorisation code flow (with PKCE and a nonce) run by this
//! service, with the client secret. The ID token arrives straight from Google's token endpoint over
//! TLS, so its issuer is authenticated by TLS (OpenID Connect Core §3.1.3.7, item 6); its claims are
//! still checked: issuer, audience, expiry, nonce and a verified email.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::future::BoxFuture;
use serde::Deserialize;

use crate::config::GoogleConfig;

/// Who the provider says signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderIdentity {
    pub subject: String,
    pub email: String,
    pub name: Option<String>,
    pub picture: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// Google could not be reached or answered with an error.
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    /// The answer was not acceptable (bad claims, unverified email, wrong nonce…).
    #[error("refused: {0}")]
    Refused(String),
}

/// The code exchange, behind a trait so tests can stand in for Google.
pub trait GoogleExchange: Send + Sync {
    fn exchange<'a>(
        &'a self,
        code: &'a str,
        verifier: &'a str,
        redirect_uri: &'a str,
        nonce: &'a str,
    ) -> BoxFuture<'a, Result<ProviderIdentity, ProviderError>>;
}

/// Google's consent page URL for this sign-in.
pub fn authorize_url(
    config: &GoogleConfig,
    redirect_uri: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> Result<String, ProviderError> {
    reqwest::Url::parse_with_params(
        &config.auth_url,
        &[
            ("client_id", config.client_id.as_str()),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("scope", "openid email profile"),
            ("state", state),
            ("nonce", nonce),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ],
    )
    .map(String::from)
    .map_err(|e| ProviderError::Unavailable(format!("google.auth_url: {e}")))
}

pub struct HttpGoogle {
    config: GoogleConfig,
    http: reqwest::Client,
}

impl HttpGoogle {
    pub fn new(config: &GoogleConfig) -> Result<Self, reqwest::Error> {
        Ok(Self {
            config: config.clone(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.timeout_secs))
                .build()?,
        })
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
}

impl GoogleExchange for HttpGoogle {
    fn exchange<'a>(
        &'a self,
        code: &'a str,
        verifier: &'a str,
        redirect_uri: &'a str,
        nonce: &'a str,
    ) -> BoxFuture<'a, Result<ProviderIdentity, ProviderError>> {
        Box::pin(async move {
            let resp = self
                .http
                .post(&self.config.token_url)
                .form(&[
                    ("code", code),
                    ("client_id", self.config.client_id.as_str()),
                    ("client_secret", self.config.client_secret.as_str()),
                    ("redirect_uri", redirect_uri),
                    ("grant_type", "authorization_code"),
                    ("code_verifier", verifier),
                ])
                .send()
                .await
                .map_err(|e| ProviderError::Unavailable(e.to_string()))?;
            let status = resp.status();
            if !status.is_success() {
                let body = resp.text().await.unwrap_or_default();
                // 400 invalid_grant: a reused or expired code (back button, double submit).
                return Err(if status.is_client_error() {
                    ProviderError::Refused(format!("token endpoint {status}: {body}"))
                } else {
                    ProviderError::Unavailable(format!("token endpoint {status}"))
                });
            }
            let body: TokenResponse = resp
                .json()
                .await
                .map_err(|e| ProviderError::Unavailable(format!("token response: {e}")))?;
            let id_token = body
                .id_token
                .ok_or_else(|| ProviderError::Refused("no id_token".into()))?;
            check_id_token(&self.config, &id_token, nonce, now())
        })
    }
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Deserialize)]
struct IdClaims {
    iss: String,
    aud: Audience,
    sub: String,
    exp: i64,
    #[serde(default)]
    iat: Option<i64>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<EmailVerified>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    picture: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

/// Google sends a boolean; some older tokens carry the string "true".
#[derive(Deserialize)]
#[serde(untagged)]
enum EmailVerified {
    Bool(bool),
    Str(String),
}

/// Checks the claims of an ID token received directly from Google's token endpoint.
pub fn check_id_token(
    config: &GoogleConfig,
    id_token: &str,
    nonce: &str,
    now: i64,
) -> Result<ProviderIdentity, ProviderError> {
    let refuse = |m: &str| Err(ProviderError::Refused(m.to_owned()));
    let payload = id_token
        .split('.')
        .nth(1)
        .and_then(|p| URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok())
        .ok_or_else(|| ProviderError::Refused("malformed id_token".into()))?;
    let c: IdClaims = serde_json::from_slice(&payload)
        .map_err(|e| ProviderError::Refused(format!("id_token claims: {e}")))?;
    let leeway = i64::try_from(config.token_leeway_secs).unwrap_or(0);
    if !config.issuers.contains(&c.iss) {
        return refuse("issuer");
    }
    let aud_ok = match &c.aud {
        Audience::One(a) => *a == config.client_id,
        Audience::Many(v) => v.contains(&config.client_id),
    };
    if !aud_ok {
        return refuse("audience");
    }
    if c.exp + leeway < now || c.iat.is_some_and(|iat| iat - leeway > now) {
        return refuse("expired or not yet valid");
    }
    if c.nonce.as_deref() != Some(nonce) {
        return refuse("nonce");
    }
    let verified = matches!(c.email_verified, Some(EmailVerified::Bool(true)))
        || matches!(&c.email_verified, Some(EmailVerified::Str(s)) if s == "true");
    let email = match c.email {
        Some(e) if verified && !e.trim().is_empty() => e.trim().to_owned(),
        _ => return refuse("no verified email"),
    };
    if c.sub.is_empty() {
        return refuse("subject");
    }
    Ok(ProviderIdentity {
        subject: c.sub,
        email,
        name: c.name.filter(|n| !n.trim().is_empty()),
        picture: c.picture.filter(|p| p.starts_with("https://")),
    })
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// An unsigned token with these claims (the signature is not checked; see the module docs).
    pub fn id_token(claims: &serde_json::Value) -> String {
        let enc = |v: &serde_json::Value| {
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap_or_default())
        };
        format!(
            "{}.{}.sig",
            enc(&serde_json::json!({"alg": "RS256"})),
            enc(claims)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::id_token, *};
    use crate::config::Config;

    fn config() -> GoogleConfig {
        let mut c = Config::defaults().unwrap().google;
        c.client_id = "web-client".into();
        c.client_secret = "secret".into();
        c
    }

    fn claims() -> serde_json::Value {
        serde_json::json!({
            "iss": "https://accounts.google.com", "aud": "web-client", "sub": "123",
            "exp": 2_000, "iat": 1_000, "nonce": "n", "email": "ana@example.com",
            "email_verified": true, "name": "Ana", "picture": "https://lh3/ana.png",
        })
    }

    #[test]
    fn accepts_good_claims() {
        let id = check_id_token(&config(), &id_token(&claims()), "n", 1_500).unwrap();
        assert_eq!(id.subject, "123");
        assert_eq!(id.email, "ana@example.com");
        assert_eq!(id.picture.as_deref(), Some("https://lh3/ana.png"));
    }

    #[test]
    fn refuses_bad_claims() {
        let c = config();
        let bad = |patch: serde_json::Value, nonce: &str, now: i64| {
            let mut claims = claims();
            for (k, v) in patch.as_object().unwrap() {
                claims[k] = v.clone();
            }
            check_id_token(&c, &id_token(&claims), nonce, now).is_err()
        };
        assert!(bad(serde_json::json!({}), "other", 1_500), "nonce");
        assert!(bad(serde_json::json!({"aud": "else"}), "n", 1_500));
        assert!(bad(serde_json::json!({"iss": "https://evil"}), "n", 1_500));
        assert!(bad(
            serde_json::json!({"email_verified": false}),
            "n",
            1_500
        ));
        assert!(bad(serde_json::json!({}), "n", 9_000), "expired");
        assert!(check_id_token(&c, "garbage", "n", 1_500).is_err());
    }

    #[test]
    fn builds_the_consent_url() {
        let url = authorize_url(
            &config(),
            "https://ehsandar.dev/auth/google/callback",
            "st",
            "no",
            "ch",
        )
        .unwrap();
        assert!(
            url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=web-client")
        );
        assert!(url.contains("redirect_uri=https%3A%2F%2Fehsandar.dev%2Fauth%2Fgoogle%2Fcallback"));
        assert!(url.contains("code_challenge_method=S256"));
    }
}
