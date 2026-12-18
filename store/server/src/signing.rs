//! Request signing between the store and apps, both directions (store/docs/store-contract.md):
//! `Store-Signature: t=<unix seconds>,v1=<lowercase hex HMAC-SHA256(secret, "<t>.<raw body>")>`.
//! Verification compares in constant time (`Mac::verify_slice`) and refuses a `t` too far from now.
//! Internal requests sign `<t>.<METHOD>.<path?query>.<raw body>` ([`sign_request`], [`verify_request`]);
//! Stripe signs its webhooks as `<t>.<raw body>` ([`sign`], [`verify`]).

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// The signature header.
pub const SIGNATURE_HEADER: &str = "store-signature";
/// Which app is calling (app → store).
pub const SUBSCRIBER_HEADER: &str = "store-subscriber";
/// The per-intent key of state-changing calls.
pub const IDEMPOTENCY_HEADER: &str = "idempotency-key";

type HmacSha256 = Hmac<Sha256>;

fn mac(secret: &str, t: i64, body: &[u8]) -> HmacSha256 {
    // HMAC takes keys of any length (`new_from_slice` never fails for it).
    let mut m = <HmacSha256 as KeyInit>::new_from_slice(secret.as_bytes())
        .unwrap_or_else(|_| HmacSha256::new(&Default::default()));
    m.update(t.to_string().as_bytes());
    m.update(b".");
    m.update(body);
    m
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The header value signing `body` at time `t`.
pub fn sign(secret: &str, t: i64, body: &[u8]) -> String {
    format!(
        "t={t},v1={}",
        hex(&mac(secret, t, body).finalize().into_bytes())
    )
}

/// What an internal request's signature covers after `<t>.`: `<METHOD>.<path?query>.<raw body>`
/// (store/docs/store-contract.md "Signing"), so a signed request cannot be replayed against another endpoint.
pub fn request_payload(method: &str, target: &str, body: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(method.len() + target.len() + body.len() + 2);
    p.extend_from_slice(method.to_ascii_uppercase().as_bytes());
    p.push(b'.');
    p.extend_from_slice(target.as_bytes());
    p.push(b'.');
    p.extend_from_slice(body);
    p
}

/// The `Store-Signature` of an internal request.
pub fn sign_request(secret: &str, t: i64, method: &str, target: &str, body: &[u8]) -> String {
    sign(secret, t, &request_payload(method, target, body))
}

/// Checks the `Store-Signature` of an internal request.
pub fn verify_request(
    secret: &str,
    header: Option<&str>,
    method: &str,
    target: &str,
    body: &[u8],
    now: i64,
    tolerance_secs: i64,
) -> Result<(), SignatureError> {
    verify(
        secret,
        header,
        &request_payload(method, target, body),
        now,
        tolerance_secs,
    )
}

/// Why a signature was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("missing or malformed signature")]
    Malformed,
    #[error("the signature's time is too far from now")]
    Stale,
    #[error("the signature does not match")]
    Mismatch,
}

/// Checks `header` against `body` at `now`, allowing `tolerance_secs` either way.
pub fn verify(
    secret: &str,
    header: Option<&str>,
    body: &[u8],
    now: i64,
    tolerance_secs: i64,
) -> Result<(), SignatureError> {
    let header = header.ok_or(SignatureError::Malformed)?;
    let mut t = None;
    // Several `v1` are allowed (Stripe sends one per secret while a secret is being rolled).
    let mut v1 = Vec::new();
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = v.parse::<i64>().ok(),
            Some(("v1", v)) => v1.extend(unhex(v)),
            _ => {}
        }
    }
    let t = t.ok_or(SignatureError::Malformed)?;
    if v1.is_empty() {
        return Err(SignatureError::Malformed);
    }
    if (now - t).abs() > tolerance_secs {
        return Err(SignatureError::Stale);
    }
    let expected = mac(secret, t, body);
    if v1.iter().any(|s| expected.clone().verify_slice(s).is_ok()) {
        Ok(())
    } else {
        Err(SignatureError::Mismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_signatures_bind_method_and_path() {
        let h = sign_request("s", 100, "post", "/internal/wallet/holds", b"{}");
        assert_eq!(h, sign("s", 100, b"POST./internal/wallet/holds.{}"));
        assert_eq!(
            verify_request(
                "s",
                Some(&h),
                "POST",
                "/internal/wallet/holds",
                b"{}",
                100,
                300
            ),
            Ok(())
        );
        assert_eq!(
            verify_request(
                "s",
                Some(&h),
                "POST",
                "/internal/wallet/grants",
                b"{}",
                100,
                300
            ),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify_request(
                "s",
                Some(&h),
                "GET",
                "/internal/wallet/holds",
                b"{}",
                100,
                300
            ),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn signs_and_verifies() {
        let body = br#"{"a":1}"#;
        let h = sign("dev-baldosa-store-secret", 1_700_000_000, body);
        assert!(h.starts_with("t=1700000000,v1="));
        assert_eq!(h.len(), "t=1700000000,v1=".len() + 64);
        assert_eq!(
            verify(
                "dev-baldosa-store-secret",
                Some(&h),
                body,
                1_700_000_100,
                300
            ),
            Ok(())
        );
        assert_eq!(
            verify("other", Some(&h), body, 1_700_000_000, 300),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(
                "dev-baldosa-store-secret",
                Some(&h),
                b"{}",
                1_700_000_000,
                300
            ),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(
                "dev-baldosa-store-secret",
                Some(&h),
                body,
                1_700_000_301,
                300
            ),
            Err(SignatureError::Stale)
        );
        for bad in [
            None,
            Some(""),
            Some("t=1"),
            Some("t=x,v1=00"),
            Some("v1=zz"),
        ] {
            assert_eq!(
                verify("s", bad, body, 0, 300),
                Err(SignatureError::Malformed)
            );
        }
    }

    #[test]
    fn matches_a_known_vector() {
        // printf '1.' | openssl dgst -sha256 -hmac key
        let h = sign("key", 1, b"");
        assert_eq!(
            h,
            "t=1,v1=53123bc365c2fe4bee48bc5cc6cd6c19699147d43513154ed34277c7c063e80f"
        );
        // The GET body is empty and still signed.
        assert_eq!(verify("key", Some(&h), b"", 1, 0), Ok(()));
    }
}
