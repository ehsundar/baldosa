//! Who is calling, from the gateway's `X-Auth-*` headers (identity/docs/identity.md §5, ADR-0037).
//!
//! Caddy asks the identity service about the caller's platform session or bearer token and adds these
//! headers; it deletes any a client sends first, so an app reachable only through the gateway trusts
//! them as they are. They are the whole of what an app knows about the caller: apps keep no users table.

use axum::http::HeaderMap;
use uuid::Uuid;

use crate::permissions::{self, Permissions};

/// The platform user id.
pub const USER_ID: &str = "x-auth-user-id";
/// The platform session (browser or device).
pub const SESSION_ID: &str = "x-auth-session-id";
/// Email, name and picture: percent-encoded UTF-8.
pub const EMAIL: &str = "x-auth-email";
pub const NAME: &str = "x-auth-name";
pub const PICTURE: &str = "x-auth-picture";
/// `cookie` (browser) or `bearer` (native access token).
pub const VIA: &str = "x-auth-via";
/// The CSRF header every cookie-authenticated write must carry (a cross-site form cannot send it).
pub const CSRF: &str = "x-baldosa-client";

/// The signed-in caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub user_id: Uuid,
    /// The nil id when the gateway sent none.
    pub session_id: Uuid,
    pub email: String,
    pub name: Option<String>,
    pub picture: Option<String>,
    /// Authenticated by a bearer token (a native app), not a cookie.
    pub bearer: bool,
    /// What the gateway says the caller may do in this app (ADR-0023).
    pub permissions: Permissions,
}

impl Caller {
    /// A caller with these permission patterns and nothing else (tests, tools).
    pub fn new(user_id: Uuid, email: impl Into<String>, permissions: Permissions) -> Self {
        Self {
            user_id,
            session_id: Uuid::nil(),
            email: email.into(),
            name: None,
            picture: None,
            bearer: false,
            permissions,
        }
    }

    /// Reads the headers; `None` for a visitor or malformed headers (a user id and an email are
    /// required).
    pub fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let user_id = header(headers, USER_ID)?.parse().ok()?;
        let email = percent_decode(header(headers, EMAIL)?);
        Some(Self {
            user_id,
            session_id: header(headers, SESSION_ID)
                .and_then(|v| v.parse().ok())
                .unwrap_or(Uuid::nil()),
            email,
            name: header(headers, NAME)
                .map(percent_decode)
                .filter(|n| !n.trim().is_empty()),
            picture: header(headers, PICTURE).map(percent_decode),
            bearer: is_bearer(headers),
            permissions: Permissions::from_header(header(headers, permissions::HEADER)),
        })
    }

    pub fn can(&self, permission: &str) -> bool {
        self.permissions.allows(permission)
    }

    /// The name to show: the platform name, else the email's local part.
    pub fn display_name(&self) -> String {
        display_name(self.name.as_deref(), &self.email)
    }

    /// The picture, if it is an https URL (the only kind BUI documents show).
    pub fn https_picture(&self) -> Option<&str> {
        self.picture
            .as_deref()
            .filter(|p| p.to_ascii_lowercase().starts_with("https://"))
    }
}

/// A person's name to show: `name` when it has any, else the email's local part.
pub fn display_name(name: Option<&str>, email: &str) -> String {
    name.map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| email.split('@').next().unwrap_or(email).trim())
        .to_owned()
}

/// Whether the request was authenticated by a bearer token.
pub fn is_bearer(headers: &HeaderMap) -> bool {
    header(headers, VIA) == Some("bearer")
}

/// Whether a request must be refused by the CSRF rule: a write (anything but `GET`, `HEAD`,
/// `OPTIONS`) not authenticated by a bearer token, without a non-empty [`CSRF`] header.
pub fn csrf_refused(method: &axum::http::Method, headers: &HeaderMap) -> bool {
    use axum::http::Method;
    let write = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    write && !is_bearer(headers) && header(headers, CSRF).is_none()
}

/// A header's trimmed value, if present and not empty.
pub fn header<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Reverses the identity service's header encoding (percent-encoded UTF-8); junk stays as it is.
pub fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderValue, Method};

    use super::*;

    #[test]
    fn headers_are_parsed_and_decoded() {
        let mut h = HeaderMap::new();
        assert_eq!(Caller::from_headers(&h), None);
        let id = Uuid::now_v7();
        h.insert(
            USER_ID,
            HeaderValue::from_str(&id.to_string()).unwrap_or(HeaderValue::from_static("")),
        );
        assert_eq!(Caller::from_headers(&h), None, "an email is required");
        h.insert(EMAIL, HeaderValue::from_static("ana%2Bx@example.com"));
        h.insert(NAME, HeaderValue::from_static("Ana P%C3%A9rez 100%25"));
        h.insert(VIA, HeaderValue::from_static("bearer"));
        h.insert(permissions::HEADER, HeaderValue::from_static("cms.*"));
        let c = Caller::from_headers(&h);
        assert_eq!(c.as_ref().map(|c| c.user_id), Some(id));
        assert_eq!(c.as_ref().map(|c| c.session_id), Some(Uuid::nil()));
        assert_eq!(
            c.as_ref().map(|c| c.email.as_str()),
            Some("ana+x@example.com")
        );
        assert_eq!(
            c.as_ref().and_then(|c| c.name.as_deref()),
            Some("Ana Pérez 100%")
        );
        assert!(c.as_ref().is_some_and(|c| c.bearer));
        assert!(c.as_ref().is_some_and(|c| c.can("cms.admin.view")));
        h.insert(USER_ID, HeaderValue::from_static("not-a-uuid"));
        assert_eq!(Caller::from_headers(&h), None);
    }

    #[test]
    fn names_fall_back_to_the_email() {
        assert_eq!(display_name(Some(" Ana "), "x@y.z"), "Ana");
        assert_eq!(display_name(Some("  "), "bo@example.com"), "bo");
        assert_eq!(display_name(None, "ana.p@example.com"), "ana.p");
    }

    #[test]
    fn writes_need_the_csrf_header_unless_bearer() {
        let mut h = HeaderMap::new();
        assert!(!csrf_refused(&Method::GET, &h));
        assert!(csrf_refused(&Method::POST, &h));
        h.insert(CSRF, HeaderValue::from_static("web"));
        assert!(!csrf_refused(&Method::POST, &h));
        let mut b = HeaderMap::new();
        b.insert(VIA, HeaderValue::from_static("bearer"));
        assert!(!csrf_refused(&Method::POST, &b));
    }

    #[test]
    fn percent_decoding_tolerates_junk() {
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%41%42"), "AB");
    }
}
