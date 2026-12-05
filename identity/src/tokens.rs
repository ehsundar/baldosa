//! Opaque tokens, PKCE and return-path checks (pure).

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

/// Random bytes in every opaque token (session, refresh, flow, code).
const TOKEN_BYTES: usize = 32;

/// A new opaque token (32 random bytes, base64url) and its SHA-256, which is all the database keeps.
pub fn new_token() -> Result<(String, [u8; 32]), getrandom::Error> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let hash = hash(&token);
    Ok((token, hash))
}

pub fn hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// The PKCE `S256` challenge of `verifier` (RFC 7636).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// RFC 7636 §4.1: 43–128 characters of `[A-Za-z0-9-._~]`.
pub fn valid_verifier(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// A `S256` challenge: 43 base64url characters.
pub fn valid_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `verifier` answers `challenge`. Both sides are hashed before comparing, so the comparison
/// leaks nothing useful through timing.
pub fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    valid_verifier(verifier) && hash(&pkce_challenge(verifier)) == hash(challenge)
}

/// `value` if it is a same-origin path inside the app's `prefix` (`/baldosa`, `/baldosa/…`,
/// `/baldosa?…`, `/baldosa#…`): no scheme, no `//host`, no backslashes or control characters, so the
/// browser can never be sent off-site after signing in.
pub fn safe_return_to(prefix: &str, value: &str, max: usize) -> Option<String> {
    if value.len() > max
        || !value.starts_with('/')
        || value.starts_with("//")
        || value.contains('\\')
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let rest = value.strip_prefix(prefix)?;
    let inside = rest.is_empty() || rest.starts_with(['/', '?', '#']);
    // `/baldosa/../auth` would leave the prefix once normalised.
    let climbs = value.split(['?', '#']).next().is_some_and(|p| {
        p.split('/')
            .any(|seg| seg == ".." || seg == "." || seg.eq_ignore_ascii_case("%2e%2e"))
    });
    (inside && !climbs).then(|| value.to_owned())
}

/// Percent-encodes everything outside printable ASCII (and `%` itself), so any name fits an HTTP header.
pub fn header_safe(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if (0x20..0x7f).contains(&b) && b != b'%' {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_hashed() {
        let (a, ha) = new_token().unwrap();
        let (b, _) = new_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(URL_SAFE_NO_PAD.decode(&a).unwrap().len(), TOKEN_BYTES);
        assert_eq!(ha, hash(&a));
    }

    #[test]
    fn pkce_follows_rfc_7636() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_challenge(verifier), challenge);
        assert!(valid_challenge(challenge));
        assert!(pkce_matches(verifier, challenge));
        assert!(!pkce_matches("short", challenge));
        assert!(!pkce_matches(&verifier.replace('d', "e"), challenge));
    }

    #[test]
    fn return_paths_stay_inside_the_app() {
        let ok = |v: &str| safe_return_to("/baldosa", v, 2048);
        assert_eq!(ok("/baldosa").as_deref(), Some("/baldosa"));
        assert_eq!(
            ok("/baldosa/@12,-4?z=3").as_deref(),
            Some("/baldosa/@12,-4?z=3")
        );
        assert_eq!(ok("/baldosa?x#y").as_deref(), Some("/baldosa?x#y"));
        for bad in [
            "https://evil.example/baldosa",
            "//evil.example/baldosa",
            "/baldosax",
            "/finexito",
            "/baldosa/../auth/logout",
            "/baldosa/\\evil",
            "/baldosa/\nx",
            "baldosa",
            "",
        ] {
            assert_eq!(ok(bad), None, "{bad:?}");
        }
        assert_eq!(
            safe_return_to("/baldosa", &format!("/baldosa/{}", "x".repeat(50)), 20),
            None
        );
    }

    #[test]
    fn header_values_are_ascii() {
        assert_eq!(header_safe("Ana Pérez"), "Ana P%C3%A9rez");
        assert_eq!(header_safe("100%"), "100%25");
        assert_eq!(header_safe("a\r\nb"), "a%0D%0Ab");
    }
}
