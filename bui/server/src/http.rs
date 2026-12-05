//! HTTP pieces of BUI: the capability headers (§9), `Idempotency-Key` (§4.3), strong ETags with
//! `If-None-Match` (§8), and JSON responses.

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bui::{
    Capabilities,
    capabilities::{HEADER_CLIENT, HEADER_ISLANDS, HEADER_UI},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Headers that change a screen: the session and the capability headers.
pub const VARY: &str = "Cookie, Authorization, Baldosa-UI, Baldosa-Islands, Baldosa-Client";

/// The request header carrying the client's per-intent key.
pub const IDEMPOTENCY_KEY: &str = "idempotency-key";

/// A malformed request header (answer 400 with the message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadHeader(pub String);

impl std::fmt::Display for BadHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BadHeader {}

/// Parses `Baldosa-UI`, `Baldosa-Islands` and `Baldosa-Client`.
pub fn capabilities(headers: &HeaderMap) -> Result<Capabilities, BadHeader> {
    let get = |name: &str| -> Result<Option<&str>, BadHeader> {
        headers
            .get(name)
            .map(|v| {
                v.to_str()
                    .map_err(|_| BadHeader(format!("{name} must be ASCII")))
            })
            .transpose()
    };
    Capabilities::from_headers(get(HEADER_UI)?, get(HEADER_ISLANDS)?, get(HEADER_CLIENT)?)
        .map_err(|e| BadHeader(e.to_string()))
}

/// The `Idempotency-Key` header: visible ASCII, at most `max_bytes`; absent or blank is `None`.
pub fn idempotency_key(headers: &HeaderMap, max_bytes: usize) -> Result<Option<String>, BadHeader> {
    let Some(v) = headers.get(IDEMPOTENCY_KEY) else {
        return Ok(None);
    };
    let v = v
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|k| k.len() <= max_bytes && k.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| {
            BadHeader(format!(
                "Idempotency-Key must be up to {max_bytes} visible ASCII characters"
            ))
        })?;
    Ok((!v.is_empty()).then(|| v.to_owned()))
}

/// A strong ETag over a body.
pub fn etag(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Whether `If-None-Match` names `tag` (or `*`); weak forms of the tag match too.
pub fn matches_etag(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// `doc` as JSON with an `ETag`, `Cache-Control: cache` and `Vary` (if given); `304 Not Modified` when
/// the request's `If-None-Match` already has it.
pub fn cached_json<T: Serialize>(
    request: &HeaderMap,
    doc: &T,
    cache: HeaderValue,
    vary: Option<&'static str>,
) -> Result<Response, serde_json::Error> {
    let body = serde_json::to_vec(doc)?;
    let tag = etag(&body);
    let mut resp = if matches_etag(request, &tag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )],
            body,
        )
            .into_response()
    };
    let h = resp.headers_mut();
    // A hex digest in quotes is always a valid header value.
    if let Ok(v) = HeaderValue::from_str(&tag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, cache);
    if let Some(vary) = vary {
        h.insert(header::VARY, HeaderValue::from_static(vary));
    }
    Ok(resp)
}

/// [`cached_json`] for a viewer's screen: `private, no-cache`, varying by session and capabilities.
pub fn screen_json<T: Serialize>(
    request: &HeaderMap,
    doc: &T,
) -> Result<Response, serde_json::Error> {
    cached_json(
        request,
        doc,
        HeaderValue::from_static("private, no-cache"),
        Some(VARY),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etags_are_strong_and_if_none_match_is_lenient() {
        let tag = etag(b"{}");
        assert!(tag.starts_with('"') && tag.ends_with('"') && tag.len() == 34);
        let mut h = HeaderMap::new();
        h.insert(
            header::IF_NONE_MATCH,
            format!("\"x\", W/{tag}").parse().unwrap(),
        );
        assert!(matches_etag(&h, &tag));
        h.insert(header::IF_NONE_MATCH, "\"other\"".parse().unwrap());
        assert!(!matches_etag(&h, &tag));
    }

    #[test]
    fn a_matching_etag_is_not_modified() {
        let first = screen_json(&HeaderMap::new(), &serde_json::json!({"a": 1})).unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        let tag = first.headers()[header::ETAG].clone();
        let mut h = HeaderMap::new();
        h.insert(header::IF_NONE_MATCH, tag);
        let again = screen_json(&h, &serde_json::json!({"a": 1})).unwrap();
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(again.headers()[header::VARY], VARY);
    }

    #[test]
    fn idempotency_keys_are_visible_ascii_and_bounded() {
        let mut h = HeaderMap::new();
        assert_eq!(idempotency_key(&h, 8), Ok(None));
        h.insert(IDEMPOTENCY_KEY, "abc-123".parse().unwrap());
        assert_eq!(idempotency_key(&h, 8), Ok(Some("abc-123".into())));
        assert!(idempotency_key(&h, 3).is_err());
        h.insert(IDEMPOTENCY_KEY, "  ".parse().unwrap());
        assert_eq!(idempotency_key(&h, 8), Ok(None));
    }

    #[test]
    fn malformed_capabilities_are_bad_requests() {
        let mut h = HeaderMap::new();
        assert!(capabilities(&h).is_ok());
        h.insert(HEADER_UI, "one".parse().unwrap());
        assert!(capabilities(&h).is_err());
    }
}
