//! Google ID token verification (`docs/07-auth.md` §2–3).
//!
//! RS256 signature against Google's JWKS (fetched over HTTPS, cached for the response's
//! `Cache-Control: max-age` minus `Age`), then `iss`, `aud` (one of the configured client ids),
//! `exp` / `iat` with leeway, `email_verified` and, when the client sent one, `nonce`. An unknown `kid`
//! refetches the JWKS (key rotation), at most once per `jwks_refetch_min_secs`.
//!
//! The JWKS source is a trait so tests run with a locally generated key and no network.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};

use crate::config::AuthConfig;

/// Why a token was refused.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    /// No audience configured: Google sign-in is off.
    #[error("Google sign-in is not configured")]
    NotConfigured,
    /// The token is malformed, badly signed, expired, for another audience, …
    #[error("invalid Google ID token: {0}")]
    Invalid(String),
    /// Google's keys could not be fetched (and none are cached).
    #[error("fetching Google's signing keys: {0}")]
    Jwks(String),
}

/// What sign-in needs from a verified token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleIdentity {
    pub sub: String,
    pub email: String,
    pub name: Option<String>,
    pub picture: Option<String>,
    /// The token's `nonce` claim. A token bound to a nonce is only accepted with that nonce, which
    /// sign-in then consumes (`docs/07-auth.md` §2).
    pub nonce: Option<String>,
}

/// A fetched JWKS and how long it may be cached.
#[derive(Debug, Clone)]
pub struct FetchedJwks {
    pub jwks: JwkSet,
    /// From `Cache-Control: max-age` (minus `Age`); `None` when absent or unusable.
    pub max_age: Option<Duration>,
}

/// Where the keys come from: HTTPS in production, a fixed set in tests.
pub trait JwksSource: Send + Sync {
    fn fetch(&self) -> BoxFuture<'_, Result<FetchedJwks, VerifyError>>;
}

/// Fetches the JWKS from Google.
pub struct HttpJwks {
    /// `Err` if the HTTP client could not be built (reported on every fetch).
    client: Result<reqwest::Client, String>,
    url: String,
}

impl HttpJwks {
    pub fn new(config: &AuthConfig) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(config.jwks_timeout_secs))
                .build()
                .map_err(|e| e.to_string()),
            url: config.google_jwks_url.clone(),
        }
    }
}

impl JwksSource for HttpJwks {
    fn fetch(&self) -> BoxFuture<'_, Result<FetchedJwks, VerifyError>> {
        Box::pin(async move {
            let err = |e: reqwest::Error| VerifyError::Jwks(e.to_string());
            let client = self
                .client
                .as_ref()
                .map_err(|e| VerifyError::Jwks(e.clone()))?;
            let resp = client
                .get(&self.url)
                .send()
                .await
                .map_err(err)?
                .error_for_status()
                .map_err(err)?;
            let header = |name: reqwest::header::HeaderName| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            let max_age = cache_max_age(
                header(reqwest::header::CACHE_CONTROL).as_deref(),
                header(reqwest::header::AGE).as_deref(),
            );
            let body = resp.bytes().await.map_err(err)?;
            let jwks: JwkSet = serde_json::from_slice(&body)
                .map_err(|e| VerifyError::Jwks(format!("malformed JWKS: {e}")))?;
            Ok(FetchedJwks { jwks, max_age })
        })
    }
}

/// `max-age` from a `Cache-Control` value, minus `Age`. `no-store` / `no-cache` mean "do not reuse"
/// (zero); a missing or malformed `max-age` gives `None`.
pub fn cache_max_age(cache_control: Option<&str>, age: Option<&str>) -> Option<Duration> {
    let cc = cache_control?;
    let mut max_age = None;
    for directive in cc.split(',') {
        let d = directive.trim().to_ascii_lowercase();
        if d == "no-store" || d == "no-cache" {
            return Some(Duration::ZERO);
        }
        if let Some(v) = d.strip_prefix("max-age=") {
            max_age = v.trim_matches('"').parse::<u64>().ok();
        }
    }
    let age = age.and_then(|a| a.trim().parse::<u64>().ok()).unwrap_or(0);
    max_age.map(|m| Duration::from_secs(m.saturating_sub(age)))
}

/// Verification settings, from `[auth]`.
#[derive(Debug, Clone)]
pub struct VerifierSettings {
    pub audiences: Vec<String>,
    pub issuers: Vec<String>,
    pub leeway: Duration,
    pub fallback_max_age: Duration,
    pub refetch_min: Duration,
}

impl From<&AuthConfig> for VerifierSettings {
    fn from(c: &AuthConfig) -> Self {
        Self {
            audiences: c.google_audiences(),
            issuers: c.google_issuers.clone(),
            leeway: Duration::from_secs(c.token_leeway_secs),
            fallback_max_age: Duration::from_secs(c.jwks_fallback_cache_secs),
            refetch_min: Duration::from_secs(c.jwks_refetch_min_secs),
        }
    }
}

struct CachedJwks {
    jwks: JwkSet,
    fetched_at: Instant,
    expires_at: Instant,
}

/// Verifies Google ID tokens with a cached JWKS.
pub struct GoogleVerifier {
    source: Arc<dyn JwksSource>,
    settings: VerifierSettings,
    cache: RwLock<Option<CachedJwks>>,
    /// Serialises fetches so concurrent sign-ins share one request.
    fetching: Mutex<()>,
}

#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    email: Option<String>,
    /// Google sends a boolean; tolerate the string form some issuers use.
    #[serde(default)]
    email_verified: Option<serde_json::Value>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    picture: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    iat: u64,
}

impl GoogleVerifier {
    pub fn new(source: Arc<dyn JwksSource>, settings: VerifierSettings) -> Self {
        Self {
            source,
            settings,
            cache: RwLock::new(None),
            fetching: Mutex::new(()),
        }
    }

    /// `true` when at least one audience is configured.
    pub fn is_configured(&self) -> bool {
        !self.settings.audiences.is_empty()
    }

    /// Verifies `token`; `nonce` (if the client sent one) must equal the token's `nonce` claim.
    pub async fn verify(
        &self,
        token: &str,
        nonce: Option<&str>,
    ) -> Result<GoogleIdentity, VerifyError> {
        if !self.is_configured() {
            return Err(VerifyError::NotConfigured);
        }
        let invalid = |m: &str| VerifyError::Invalid(m.to_owned());
        let header = decode_header(token).map_err(|e| VerifyError::Invalid(e.to_string()))?;
        if header.alg != Algorithm::RS256 {
            return Err(invalid("algorithm must be RS256"));
        }
        let kid = header.kid.ok_or_else(|| invalid("missing kid"))?;
        let key = self.key(&kid).await?;

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&self.settings.audiences);
        validation.set_issuer(&self.settings.issuers);
        validation.set_required_spec_claims(&["exp", "iat", "iss", "aud", "sub"]);
        validation.leeway = self.settings.leeway.as_secs();
        validation.validate_exp = true;
        let data = decode::<Claims>(token, &key, &validation)
            .map_err(|e| VerifyError::Invalid(e.to_string()))?;
        let claims = data.claims;

        let now = jsonwebtoken::get_current_timestamp();
        if claims.iat > now.saturating_add(self.settings.leeway.as_secs()) {
            return Err(invalid("issued in the future"));
        }
        let verified = match &claims.email_verified {
            Some(serde_json::Value::Bool(b)) => *b,
            Some(serde_json::Value::String(s)) => s == "true",
            _ => false,
        };
        let email = claims
            .email
            .filter(|e| !e.trim().is_empty())
            .ok_or_else(|| invalid("missing email"))?;
        if !verified {
            return Err(invalid("email not verified"));
        }
        if let Some(expected) = nonce
            && claims.nonce.as_deref() != Some(expected)
        {
            return Err(invalid("nonce mismatch"));
        }
        if claims.sub.is_empty() {
            return Err(invalid("empty sub"));
        }
        Ok(GoogleIdentity {
            sub: claims.sub,
            email,
            name: claims.name.filter(|n| !n.trim().is_empty()),
            picture: claims.picture.filter(|p| !p.trim().is_empty()),
            nonce: claims.nonce,
        })
    }

    /// The decoding key for `kid`: from a fresh cache, else after (re)fetching the JWKS.
    async fn key(&self, kid: &str) -> Result<DecodingKey, VerifyError> {
        if let Some(key) = self.cached_key(kid, false).await? {
            return Ok(key);
        }
        let _guard = self.fetching.lock().await;
        // Another task may have refreshed the cache while we waited.
        if let Some(key) = self.cached_key(kid, false).await? {
            return Ok(key);
        }
        let recently_fetched = self.cache.read().await.as_ref().is_some_and(|c| {
            c.expires_at > Instant::now() && c.fetched_at.elapsed() < self.settings.refetch_min
        });
        if !recently_fetched {
            match self.source.fetch().await {
                Ok(fetched) => {
                    let now = Instant::now();
                    let ttl = fetched.max_age.unwrap_or(self.settings.fallback_max_age);
                    *self.cache.write().await = Some(CachedJwks {
                        jwks: fetched.jwks,
                        fetched_at: now,
                        expires_at: now + ttl,
                    });
                }
                Err(err) => {
                    // A stale key set still beats refusing every sign-in during a Google hiccup.
                    if let Some(key) = self.cached_key(kid, true).await? {
                        tracing::warn!(%err, "JWKS refetch failed; using the stale key set");
                        return Ok(key);
                    }
                    return Err(err);
                }
            }
        }
        self.cached_key(kid, true)
            .await?
            .ok_or_else(|| VerifyError::Invalid("unknown kid".to_owned()))
    }

    async fn cached_key(
        &self,
        kid: &str,
        allow_stale: bool,
    ) -> Result<Option<DecodingKey>, VerifyError> {
        let cache = self.cache.read().await;
        let Some(c) = cache.as_ref() else {
            return Ok(None);
        };
        if !allow_stale && c.expires_at <= Instant::now() {
            return Ok(None);
        }
        c.jwks
            .find(kid)
            .map(|jwk| DecodingKey::from_jwk(jwk).map_err(|e| VerifyError::Jwks(e.to_string())))
            .transpose()
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A locally generated RSA key, a matching JWKS and a token minter. No network.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    };

    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use jsonwebtoken::{EncodingKey, Header, encode};
    use rsa::{RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, traits::PublicKeyParts};

    use super::*;

    pub const KID: &str = "test-key-1";
    pub const AUDIENCE: &str = "web-client.apps.googleusercontent.com";

    pub struct TestKey {
        der: Vec<u8>,
        n: String,
        e: String,
    }

    /// One key per test binary (generation is the slow part).
    pub fn key() -> &'static TestKey {
        static KEY: OnceLock<TestKey> = OnceLock::new();
        KEY.get_or_init(|| {
            let mut rng = rsa::rand_core::OsRng;
            let private = RsaPrivateKey::new(&mut rng, 2048).unwrap();
            TestKey {
                der: private.to_pkcs1_der().unwrap().as_bytes().to_vec(),
                n: URL_SAFE_NO_PAD.encode(private.n().to_bytes_be()),
                e: URL_SAFE_NO_PAD.encode(private.e().to_bytes_be()),
            }
        })
    }

    pub fn jwks(kid: &str) -> JwkSet {
        let k = key();
        serde_json::from_value(serde_json::json!({
            "keys": [{ "kty": "RSA", "alg": "RS256", "use": "sig", "kid": kid, "n": k.n, "e": k.e }]
        }))
        .unwrap()
    }

    pub fn sign(kid: &str, claims: &serde_json::Value) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(kid.to_owned());
        encode(&header, claims, &EncodingKey::from_rsa_der(&key().der)).unwrap()
    }

    pub fn now() -> i64 {
        i64::try_from(jsonwebtoken::get_current_timestamp()).unwrap()
    }

    /// Valid claims for `sub` / `email`, expiring in an hour.
    pub fn claims(sub: &str, email: &str) -> serde_json::Value {
        serde_json::json!({
            "iss": "https://accounts.google.com", "aud": AUDIENCE, "sub": sub, "email": email,
            "email_verified": true, "name": "Test Person", "iat": now(), "exp": now() + 3600,
        })
    }

    /// A fixed JWKS that counts fetches.
    pub struct StaticJwks {
        pub jwks: JwkSet,
        pub max_age: Option<Duration>,
        pub fetches: AtomicUsize,
    }

    impl JwksSource for StaticJwks {
        fn fetch(&self) -> BoxFuture<'_, Result<FetchedJwks, VerifyError>> {
            self.fetches.fetch_add(1, Ordering::SeqCst);
            let fetched = FetchedJwks {
                jwks: self.jwks.clone(),
                max_age: self.max_age,
            };
            Box::pin(async move { Ok(fetched) })
        }
    }

    pub fn static_source(kid: &str, max_age: Option<Duration>) -> Arc<StaticJwks> {
        Arc::new(StaticJwks {
            jwks: jwks(kid),
            max_age,
            fetches: AtomicUsize::new(0),
        })
    }

    pub fn settings() -> VerifierSettings {
        VerifierSettings {
            audiences: vec![AUDIENCE.to_owned()],
            issuers: vec![
                "accounts.google.com".to_owned(),
                "https://accounts.google.com".to_owned(),
            ],
            leeway: Duration::from_secs(60),
            fallback_max_age: Duration::from_secs(3600),
            refetch_min: Duration::from_secs(60),
        }
    }

    /// A verifier over a fixed key set, for router tests.
    pub fn verifier() -> GoogleVerifier {
        GoogleVerifier::new(static_source(KID, None), settings())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::atomic::Ordering;

    use super::{test_support::*, *};

    type Mutate = Box<dyn Fn(&mut serde_json::Value)>;

    fn verifier_with(source: Arc<StaticJwks>) -> GoogleVerifier {
        GoogleVerifier::new(source, settings())
    }

    async fn check(claims: serde_json::Value) -> Result<GoogleIdentity, VerifyError> {
        verifier_with(static_source(KID, None))
            .verify(&sign(KID, &claims), None)
            .await
    }

    #[tokio::test]
    async fn accepts_a_valid_token() {
        let id = check(claims("123", "ana@example.com")).await.unwrap();
        assert_eq!(id.sub, "123");
        assert_eq!(id.email, "ana@example.com");
        assert_eq!(id.name.as_deref(), Some("Test Person"));
    }

    #[tokio::test]
    async fn accepts_the_bare_issuer_and_string_email_verified() {
        let mut c = claims("1", "a@example.com");
        c["iss"] = "accounts.google.com".into();
        c["email_verified"] = "true".into();
        assert!(check(c).await.is_ok());
    }

    #[tokio::test]
    async fn refuses_bad_claims() {
        let cases: Vec<(&str, Mutate)> = vec![
            (
                "issuer",
                Box::new(|c| c["iss"] = "https://evil.example".into()),
            ),
            ("audience", Box::new(|c| c["aud"] = "other-client".into())),
            ("expired", Box::new(|c| c["exp"] = (now() - 3600).into())),
            ("future iat", Box::new(|c| c["iat"] = (now() + 3600).into())),
            (
                "unverified",
                Box::new(|c| c["email_verified"] = false.into()),
            ),
            (
                "no verified flag",
                Box::new(|c| {
                    c.as_object_mut().unwrap().remove("email_verified");
                }),
            ),
            (
                "no email",
                Box::new(|c| {
                    c.as_object_mut().unwrap().remove("email");
                }),
            ),
            (
                "no exp",
                Box::new(|c| {
                    c.as_object_mut().unwrap().remove("exp");
                }),
            ),
        ];
        for (name, mutate) in cases {
            let mut c = claims("1", "a@example.com");
            mutate(&mut c);
            assert!(
                matches!(check(c).await, Err(VerifyError::Invalid(_))),
                "{name} should be refused"
            );
        }
    }

    #[tokio::test]
    async fn leeway_tolerates_small_clock_skew() {
        let mut c = claims("1", "a@example.com");
        c["exp"] = (now() - 30).into();
        c["iat"] = (now() + 30).into();
        assert!(check(c).await.is_ok());
    }

    #[tokio::test]
    async fn refuses_a_forged_signature_and_unknown_kid() {
        let v = verifier_with(static_source(KID, None));
        let token = sign(KID, &claims("1", "a@example.com"));
        let mut parts: Vec<&str> = token.split('.').collect();
        let forged_payload = base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            serde_json::to_vec(&claims("2", "mallory@example.com")).unwrap(),
        );
        parts[1] = &forged_payload;
        assert!(matches!(
            v.verify(&parts.join("."), None).await,
            Err(VerifyError::Invalid(_))
        ));
        let other_kid = sign("rotated-away", &claims("1", "a@example.com"));
        assert!(matches!(
            v.verify(&other_kid, None).await,
            Err(VerifyError::Invalid(_))
        ));
        assert!(matches!(
            v.verify("not.a.jwt", None).await,
            Err(VerifyError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn checks_the_nonce_when_given() {
        let v = verifier_with(static_source(KID, None));
        let mut c = claims("1", "a@example.com");
        c["nonce"] = "n-123".into();
        let token = sign(KID, &c);
        assert!(v.verify(&token, Some("n-123")).await.is_ok());
        assert!(v.verify(&token, Some("other")).await.is_err());
        let without = sign(KID, &claims("1", "a@example.com"));
        assert!(v.verify(&without, Some("n-123")).await.is_err());
    }

    #[tokio::test]
    async fn caches_the_jwks_and_limits_refetches_for_unknown_kids() {
        let source = static_source(KID, Some(Duration::from_secs(600)));
        let v = verifier_with(source.clone());
        for _ in 0..3 {
            v.verify(&sign(KID, &claims("1", "a@example.com")), None)
                .await
                .unwrap();
        }
        assert_eq!(source.fetches.load(Ordering::SeqCst), 1);
        // Unknown kid right after a fetch: no refetch storm.
        for _ in 0..3 {
            let _ = v
                .verify(&sign("unknown", &claims("1", "a@example.com")), None)
                .await;
        }
        assert_eq!(source.fetches.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_expired_cache_is_refetched() {
        let source = static_source(KID, Some(Duration::ZERO));
        let v = verifier_with(source.clone());
        let token = sign(KID, &claims("1", "a@example.com"));
        v.verify(&token, None).await.unwrap();
        v.verify(&token, None).await.unwrap();
        assert_eq!(source.fetches.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn unconfigured_audiences_disable_sign_in() {
        let mut s = settings();
        s.audiences.clear();
        let v = GoogleVerifier::new(static_source(KID, None), s);
        assert!(matches!(
            v.verify("x", None).await,
            Err(VerifyError::NotConfigured)
        ));
    }

    #[test]
    fn cache_control_parsing() {
        let d = |s| Some(Duration::from_secs(s));
        assert_eq!(
            cache_max_age(
                Some("public, max-age=19742, must-revalidate, no-transform"),
                None
            ),
            d(19742)
        );
        assert_eq!(cache_max_age(Some("max-age=100"), Some("30")), d(70));
        assert_eq!(cache_max_age(Some("max-age=100"), Some("300")), d(0));
        assert_eq!(cache_max_age(Some("no-store"), None), d(0));
        assert_eq!(cache_max_age(Some("public"), None), None);
        assert_eq!(cache_max_age(Some("max-age=abc"), None), None);
        assert_eq!(cache_max_age(None, None), None);
    }
}
