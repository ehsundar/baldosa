//! Access tokens: Ed25519-signed JWTs (`EdDSA`), and the JWKS that publishes the public keys.
//!
//! The current key signs; retired keys stay in the JWKS (`signing.previous_public_keys`) until every
//! token they signed has expired, so rotation never signs anyone out.

use std::collections::HashMap;

use aws_lc_rs::{rand::SystemRandom, signature::Ed25519KeyPair, signature::KeyPair};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::SigningConfig;

#[derive(Debug, thiserror::Error)]
pub enum SigningError {
    #[error("signing.private_key is not a base64 Ed25519 PKCS#8 key")]
    BadPrivateKey,
    #[error("signing.previous_public_keys has an entry that is not a base64 32-byte key")]
    BadPublicKey,
    #[error("generating a key failed")]
    Generate,
    #[error("signing failed: {0}")]
    Sign(jsonwebtoken::errors::Error),
}

/// Claims of an access token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessClaims {
    pub iss: String,
    /// The platform user id.
    pub sub: String,
    /// The app id the token is for.
    pub aud: String,
    pub iat: i64,
    pub exp: i64,
    /// The session (grant) the token belongs to, so revoking the session stops its tokens at the gateway.
    pub sid: String,
}

pub struct Signer {
    kid: String,
    encoding: EncodingKey,
    keys: HashMap<String, DecodingKey>,
    jwks: serde_json::Value,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer")
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

/// A fresh private key: base64 of its PKCS#8 document (`identity keygen`).
pub fn generate_private_key() -> Result<String, SigningError> {
    let doc =
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| SigningError::Generate)?;
    Ok(STANDARD.encode(doc.as_ref()))
}

/// The base64 raw public key of a base64 PKCS#8 private key (for `previous_public_keys`).
pub fn public_key_of(private_key: &str) -> Result<String, SigningError> {
    let der = STANDARD
        .decode(private_key.trim())
        .map_err(|_| SigningError::BadPrivateKey)?;
    let pair = Ed25519KeyPair::from_pkcs8(&der).map_err(|_| SigningError::BadPrivateKey)?;
    Ok(STANDARD.encode(pair.public_key().as_ref()))
}

fn kid_of(public: &[u8]) -> String {
    let digest = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    digest.chars().take(16).collect()
}

impl Signer {
    /// From config; an empty private key generates a throwaway one (development only: `Config::validate`
    /// refuses it in production).
    pub fn from_config(config: &SigningConfig) -> Result<Self, SigningError> {
        let private = if config.private_key.trim().is_empty() {
            tracing::warn!("no signing.private_key: using a throwaway key (development only)");
            generate_private_key()?
        } else {
            config.private_key.trim().to_owned()
        };
        let der = STANDARD
            .decode(&private)
            .map_err(|_| SigningError::BadPrivateKey)?;
        let pair = Ed25519KeyPair::from_pkcs8(&der).map_err(|_| SigningError::BadPrivateKey)?;
        let current = pair.public_key().as_ref().to_vec();
        let mut publics = vec![current.clone()];
        for p in &config.previous_public_keys {
            let raw = STANDARD
                .decode(p.trim())
                .map_err(|_| SigningError::BadPublicKey)?;
            if raw.len() != 32 {
                return Err(SigningError::BadPublicKey);
            }
            publics.push(raw);
        }
        let mut keys = HashMap::new();
        let mut jwk_list = Vec::new();
        for raw in &publics {
            let kid = kid_of(raw);
            let x = URL_SAFE_NO_PAD.encode(raw);
            let key =
                DecodingKey::from_ed_components(&x).map_err(|_| SigningError::BadPublicKey)?;
            keys.insert(kid.clone(), key);
            jwk_list.push(serde_json::json!({
                "kty": "OKP", "crv": "Ed25519", "alg": "EdDSA", "use": "sig", "kid": kid, "x": x,
            }));
        }
        Ok(Self {
            kid: kid_of(&current),
            encoding: EncodingKey::from_ed_der(&der),
            keys,
            jwks: serde_json::json!({ "keys": jwk_list }),
        })
    }

    pub fn jwks(&self) -> &serde_json::Value {
        &self.jwks
    }

    pub fn sign(&self, claims: &AccessClaims) -> Result<String, SigningError> {
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some(self.kid.clone());
        header.typ = Some("at+jwt".to_owned());
        jsonwebtoken::encode(&header, claims, &self.encoding).map_err(SigningError::Sign)
    }

    /// Verifies signature, issuer, audience and expiry. `None` for anything wrong with the token.
    pub fn verify(
        &self,
        token: &str,
        issuer: &str,
        audience: &str,
        leeway: u64,
    ) -> Option<AccessClaims> {
        let header = jsonwebtoken::decode_header(token).ok()?;
        if header.alg != Algorithm::EdDSA {
            return None;
        }
        let key = self.keys.get(header.kid.as_deref()?)?;
        let mut v = Validation::new(Algorithm::EdDSA);
        v.set_issuer(&[issuer]);
        v.set_audience(&[audience]);
        v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        v.leeway = leeway;
        jsonwebtoken::decode::<AccessClaims>(token, key, &v)
            .ok()
            .map(|d| d.claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_an_openssl_pkcs8_v1_key() {
        // `openssl genpkey -algorithm ed25519 -outform DER | base64` (test key, used nowhere else).
        let key = "MC4CAQAwBQYDK2VwBCIEIF3TgHBSEALq64WRtzxnvrbVBBeA5Z6KMUMkeBHai+pE";
        assert!(public_key_of(key).is_ok());
    }

    fn now() -> i64 {
        time::OffsetDateTime::now_utc().unix_timestamp()
    }

    fn claims(aud: &str, exp: i64) -> AccessClaims {
        AccessClaims {
            iss: "https://ehsandar.dev/auth".into(),
            sub: "u".into(),
            aud: aud.into(),
            iat: now(),
            exp,
            sid: "s".into(),
        }
    }

    #[test]
    fn signs_and_verifies_with_rotation() {
        let old_key = generate_private_key().unwrap();
        let old = Signer::from_config(&SigningConfig {
            private_key: old_key.clone(),
            previous_public_keys: vec![],
        })
        .unwrap();
        let new = Signer::from_config(&SigningConfig {
            private_key: generate_private_key().unwrap(),
            previous_public_keys: vec![public_key_of(&old_key).unwrap()],
        })
        .unwrap();
        let iss = "https://ehsandar.dev/auth";
        let by_old = old.sign(&claims("baldosa", now() + 60)).unwrap();
        let by_new = new.sign(&claims("baldosa", now() + 60)).unwrap();
        assert!(
            new.verify(&by_old, iss, "baldosa", 0).is_some(),
            "retired keys still verify"
        );
        assert!(new.verify(&by_new, iss, "baldosa", 0).is_some());
        assert!(
            old.verify(&by_new, iss, "baldosa", 0).is_none(),
            "unknown kid"
        );
        assert!(
            new.verify(&by_new, iss, "finexito", 0).is_none(),
            "wrong audience"
        );
        assert!(
            new.verify(&by_new, "https://evil/auth", "baldosa", 0)
                .is_none()
        );
        let expired = new.sign(&claims("baldosa", now() - 120)).unwrap();
        assert!(new.verify(&expired, iss, "baldosa", 0).is_none());
        assert_eq!(new.jwks()["keys"].as_array().unwrap().len(), 2);
        // A tampered payload fails the signature.
        let mut parts: Vec<&str> = by_new.split('.').collect();
        let forged =
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims("baldosa", now() + 9999)).unwrap());
        parts[1] = &forged;
        assert!(new.verify(&parts.join("."), iss, "baldosa", 0).is_none());
    }
}
