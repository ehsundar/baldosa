//! `Store-Signature` (`store/docs/store-contract.md` "Signing"): `t=<unix seconds>,v1=<lowercase hex
//! HMAC-SHA256(secret, "<t>.<METHOD>.<path?query>.<raw body>")>`, the same in both directions. The
//! method (upper case) and the request target as sent (path with its prefix, plus `?query`) are
//! signed, so a signed request cannot be replayed against another endpoint. Receivers refuse a missing or
//! wrong signature, and a `t` more than `limits.store.signature_tolerance_secs` from now. Several `v1`
//! entries are allowed (secret rotation); any one matching is enough. Compared in constant time.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// The header carrying the signature.
pub const HEADER: &str = "store-signature";
/// The header naming the subscriber on app → store calls.
pub const SUBSCRIBER_HEADER: &str = "store-subscriber";

type HmacSha256 = Hmac<Sha256>;

/// Why a signature was refused (every case is answered `401`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("missing Store-Signature header")]
    Missing,
    #[error("malformed Store-Signature header")]
    Malformed,
    #[error("Store-Signature timestamp outside the tolerance")]
    Expired,
    #[error("Store-Signature does not match")]
    Mismatch,
    #[error("no secret configured")]
    NoSecret,
}

fn mac(
    secret: &[u8],
    t: i64,
    method: &str,
    target: &str,
    body: &[u8],
) -> Result<HmacSha256, SignatureError> {
    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| SignatureError::NoSecret)?;
    mac.update(t.to_string().as_bytes());
    mac.update(b".");
    mac.update(method.to_ascii_uppercase().as_bytes());
    mac.update(b".");
    mac.update(target.as_bytes());
    mac.update(b".");
    mac.update(body);
    Ok(mac)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    s.as_bytes()
        .chunks(2)
        .map(|p| Some(digit(p[0])? << 4 | digit(p[1])?))
        .collect()
}

/// The header value signing a `method` request to `target` (path and `?query`) with `body` at time
/// `t` with `secret`.
pub fn sign(
    secret: &str,
    t: i64,
    method: &str,
    target: &str,
    body: &[u8],
) -> Result<String, SignatureError> {
    if secret.is_empty() {
        return Err(SignatureError::NoSecret);
    }
    let tag = mac(secret.as_bytes(), t, method, target, body)?
        .finalize()
        .into_bytes();
    Ok(format!("t={t},v1={}", hex(&tag)))
}

/// Checks `header` (the `Store-Signature` value) for a `method` request to `target` with `body` at
/// `now` (Unix seconds).
#[allow(clippy::too_many_arguments)]
pub fn verify(
    secret: &str,
    header: Option<&str>,
    method: &str,
    target: &str,
    body: &[u8],
    now: i64,
    tolerance_secs: u64,
) -> Result<(), SignatureError> {
    if secret.is_empty() {
        return Err(SignatureError::NoSecret);
    }
    let header = header
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or(SignatureError::Missing)?;
    let mut t = None;
    let mut tags = Vec::new();
    for part in header.split(',') {
        let (k, v) = part
            .trim()
            .split_once('=')
            .ok_or(SignatureError::Malformed)?;
        match k {
            "t" if t.is_none() => {
                t = Some(v.parse::<i64>().map_err(|_| SignatureError::Malformed)?);
            }
            "t" => return Err(SignatureError::Malformed),
            "v1" => tags.push(unhex(v).ok_or(SignatureError::Malformed)?),
            // Other schemes (a future v2) are ignored.
            _ => {}
        }
    }
    let t = t.ok_or(SignatureError::Malformed)?;
    if tags.is_empty() {
        return Err(SignatureError::Malformed);
    }
    let tolerance = i64::try_from(tolerance_secs).unwrap_or(i64::MAX);
    if now.abs_diff(t) > tolerance.unsigned_abs() {
        return Err(SignatureError::Expired);
    }
    let expected = mac(secret.as_bytes(), t, method, target, body)?;
    // `verify_slice` compares in constant time.
    if tags
        .iter()
        .any(|tag| expected.clone().verify_slice(tag).is_ok())
    {
        Ok(())
    } else {
        Err(SignatureError::Mismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "dev-baldosa-store-secret";
    const NOW: i64 = 1_800_000_000;
    const BODY: &[u8] = br#"{"message_id":"m","topic":"grant.issued","payload":{}}"#;
    const M: &str = "POST";
    const P: &str = "/internal/store/events";

    #[test]
    fn signs_t_method_target_and_body_with_hmac_sha256() {
        // The MAC covers "<t>.<METHOD>.<path?query>.<body>" exactly (method upper-cased).
        let h = sign("Jefe", 0, "post", "/a?b=1", b"what do ya want for nothing?").unwrap();
        assert!(h.starts_with("t=0,v1="), "{h}");
        let mut m = HmacSha256::new_from_slice(b"Jefe").unwrap();
        m.update(b"0.POST./a?b=1.what do ya want for nothing?");
        assert_eq!(h, format!("t=0,v1={}", hex(&m.finalize().into_bytes())));
        let rfc = sign("Jefe", 0, M, P, b"").unwrap();
        assert_eq!(rfc.len(), "t=0,v1=".len() + 64);
    }

    #[test]
    fn a_fresh_signature_verifies() {
        let h = sign(SECRET, NOW, M, P, BODY).unwrap();
        assert_eq!(verify(SECRET, Some(&h), M, P, BODY, NOW, 300), Ok(()));
        assert_eq!(verify(SECRET, Some(&h), M, P, BODY, NOW + 300, 300), Ok(()));
        assert_eq!(verify(SECRET, Some(&h), M, P, BODY, NOW - 300, 300), Ok(()));
        // GET: the body is the empty string.
        let g = sign(SECRET, NOW, M, P, b"").unwrap();
        assert_eq!(verify(SECRET, Some(&g), M, P, b"", NOW, 300), Ok(()));
        // Whitespace around parts and unknown schemes are tolerated.
        let spaced = format!(" {} , v2=zz", h.replace(',', " , "));
        assert_eq!(verify(SECRET, Some(&spaced), M, P, BODY, NOW, 300), Ok(()));
    }

    #[test]
    fn any_matching_v1_is_enough() {
        let good = sign(SECRET, NOW, M, P, BODY).unwrap();
        let tag = good.split("v1=").nth(1).unwrap();
        let rotated = format!("t={NOW},v1={},v1={tag}", "ab".repeat(32));
        assert_eq!(verify(SECRET, Some(&rotated), M, P, BODY, NOW, 300), Ok(()));
    }

    #[test]
    fn stale_or_future_timestamps_are_refused() {
        let h = sign(SECRET, NOW, M, P, BODY).unwrap();
        assert_eq!(
            verify(SECRET, Some(&h), M, P, BODY, NOW + 301, 300),
            Err(SignatureError::Expired)
        );
        assert_eq!(
            verify(SECRET, Some(&h), M, P, BODY, NOW - 301, 300),
            Err(SignatureError::Expired)
        );
    }

    #[test]
    fn tampering_is_refused() {
        let h = sign(SECRET, NOW, M, P, BODY).unwrap();
        assert_eq!(
            verify(SECRET, Some(&h), M, P, b"{}", NOW, 300),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify("another-secret", Some(&h), M, P, BODY, NOW, 300),
            Err(SignatureError::Mismatch)
        );
        // The timestamp is signed too.
        let moved = h.replace(&format!("t={NOW}"), &format!("t={}", NOW + 1));
        assert_eq!(
            verify(SECRET, Some(&moved), M, P, BODY, NOW, 300),
            Err(SignatureError::Mismatch)
        );
        // Upper-case hex is not the contract's lower-case hex.
        assert_eq!(
            verify(SECRET, Some(&h.to_uppercase()), M, P, BODY, NOW, 300),
            Err(SignatureError::Malformed)
        );
    }

    #[test]
    fn missing_or_malformed_headers_are_refused() {
        assert_eq!(
            verify(SECRET, None, M, P, BODY, NOW, 300),
            Err(SignatureError::Missing)
        );
        assert_eq!(
            verify(SECRET, Some("  "), M, P, BODY, NOW, 300),
            Err(SignatureError::Missing)
        );
        for bad in [
            "v1=abcd",
            "t=1800000000",
            "t=soon,v1=abcd",
            "t=1800000000,v1=xyz",
            "t=1800000000,v1=abc",
            "t=1,t=2,v1=abcd",
            "garbage",
        ] {
            assert_eq!(
                verify(SECRET, Some(bad), M, P, BODY, NOW, 300),
                Err(SignatureError::Malformed),
                "{bad}"
            );
        }
        assert_eq!(
            verify("", Some("t=1,v1=ab"), M, P, BODY, NOW, 300),
            Err(SignatureError::NoSecret)
        );
        assert_eq!(sign("", NOW, M, P, BODY), Err(SignatureError::NoSecret));
    }

    #[test]
    fn another_method_or_endpoint_is_refused() {
        let h = sign(SECRET, NOW, M, P, BODY).unwrap();
        assert_eq!(
            verify(SECRET, Some(&h), "GET", P, BODY, NOW, 300),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(
                SECRET,
                Some(&h),
                M,
                "/internal/store/grants/describe",
                BODY,
                NOW,
                300
            ),
            Err(SignatureError::Mismatch)
        );
        assert_eq!(
            verify(
                SECRET,
                Some(&h),
                M,
                "/internal/store/events?x=1",
                BODY,
                NOW,
                300
            ),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn hex_round_trips() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(unhex(&hex(&bytes)), Some(bytes));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("0G"), None);
    }
}
