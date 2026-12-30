//! Unsubscribing without signing in (messaging/docs/messaging.md §6). Every non-transactional email carries a
//! link `https://baldosa.app/messaging/u/{token}` (in its footer and as `List-Unsubscribe`, with
//! `List-Unsubscribe-Post: List-Unsubscribe=One-Click`, RFC 8058).
//!
//! The token is `<user id>.<category>.<channel>.<day>.<signature>`: `day` is the Unix day it was issued,
//! the signature the first 32 hex digits of HMAC-SHA256(`[unsubscribe] secret`, everything before it).
//! No table is needed; a token works for `limits.messaging.unsubscribe_token_days`.
//!
//! | Request (public listener, no sign-in; the gateway maps `/messaging/u/*` to `/u/*`) | Does |
//! |---|---|
//! | `GET /u/{token}` | A small page with one button (mail scanners only `GET`, so nothing changes) |
//! | `POST /u/{token}` | Turns the preference off (`source = 'unsubscribe'`) and says so; the one-click POST too |

use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    error::ApiError,
    render::email::escape_html,
    templates::{Category, Channel},
};

/// Hex digits of the signature kept in a token.
const SIGNATURE_HEX: usize = 32;

/// What a valid token turns off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsubscribe {
    pub user: Uuid,
    pub category: Category,
    pub channel: Channel,
}

/// Today's Unix day.
pub fn today() -> i64 {
    OffsetDateTime::now_utc()
        .unix_timestamp()
        .div_euclid(86_400)
}

pub(crate) fn signature(secret: &str, signed: &str) -> Option<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(signed.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in mac.finalize().into_bytes() {
        hex.push_str(&format!("{b:02x}"));
    }
    hex.truncate(SIGNATURE_HEX);
    Some(hex)
}

/// A token for `u` issued on `day`. `None`: no secret, or a category without unsubscribing
/// (transactional).
pub fn token(secret: &str, u: Unsubscribe, day: i64) -> Option<String> {
    if secret.is_empty() || u.category == Category::Transactional {
        return None;
    }
    let signed = format!(
        "{}.{}.{}.{day}",
        u.user,
        u.category.as_str(),
        u.channel.as_str()
    );
    let sig = signature(secret, &signed)?;
    Some(format!("{signed}.{sig}"))
}

/// The link for `token` under `origin` (`https://baldosa.app`).
pub fn url(origin: &str, token: &str) -> String {
    format!("{}/messaging/u/{token}", origin.trim_end_matches('/'))
}

/// Constant-time comparison of two ASCII strings.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Reads a token: signed with `secret`, issued no more than `max_days` before `today`.
pub fn read(secret: &str, token: &str, today: i64, max_days: i64) -> Option<Unsubscribe> {
    if secret.is_empty() {
        return None;
    }
    let (signed, sig) = token.rsplit_once('.')?;
    if !same(&signature(secret, signed)?, sig) {
        return None;
    }
    let mut parts = signed.split('.');
    let (user, category, channel, day) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let day: i64 = day.parse().ok()?;
    if day > today || today - day > max_days {
        return None;
    }
    let u = Unsubscribe {
        user: user.parse().ok()?,
        category: Category::parse(category).filter(|c| *c != Category::Transactional)?,
        channel: Channel::parse(channel).filter(|c| *c != Channel::Inbox)?,
    };
    Some(u)
}

/// What people call a category's messages.
fn what(category: Category) -> &'static str {
    match category {
        Category::Service => "news about the service",
        Category::Invitation => "invitations",
        Category::Marketing => "offers and newsletters",
        Category::Transactional => "messages about what you did",
    }
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html>\n<html lang=\"en-GB\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"dark\"><meta name=\"robots\" content=\"noindex\">\
         <title>{t}</title><style>body{{font:16px/1.55 -apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,\
         Helvetica,Arial,sans-serif;max-width:32rem;margin:15vh auto;padding:0 1.25rem;\
         background:#0a120f;color:#ece4d0}}h1{{font:600 2rem/1.15 Georgia,'Times New Roman',serif;color:#e3c27a}}\
         a{{color:#e3c27a}}button{{font:inherit;font-weight:600;padding:.8rem 1.4rem;border-radius:14px;border:0;\
         background:#e3c27a;color:#0a120f;cursor:pointer}}</style></head>\
         <body><h1>{t}</h1>{body}<p><a href=\"/\">baldosa.app</a></p></body></html>\n",
        t = escape_html(title)
    );
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        html,
    )
        .into_response()
}

fn invalid() -> Response {
    page(
        StatusCode::NOT_FOUND,
        "This link no longer works",
        "<p>It may be old or incomplete. You can change which emails you get from your inbox's \
         preferences once you sign in.</p>",
    )
}

fn checked(state: &AppState, token: &str) -> Option<Unsubscribe> {
    let secret = state.config.unsubscribe_secret()?;
    read(
        secret,
        token,
        today(),
        state.config.limits.messaging.unsubscribe_token_days,
    )
}

/// `GET /u/{token}`: the page with the button.
pub async fn get(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    let Some(u) = checked(&state, &token) else {
        return invalid();
    };
    page(
        StatusCode::OK,
        "Unsubscribe?",
        &format!(
            "<p>You will stop getting {} by {} from baldosa.app. Messages still reach your inbox.</p>\
             <form method=\"post\"><button type=\"submit\">Unsubscribe</button></form>",
            what(u.category),
            u.channel.as_str()
        ),
    )
}

/// `POST /u/{token}`: turns the preference off (also the mail client's one-click POST).
pub async fn post(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Response, ApiError> {
    let Some(u) = checked(&state, &token) else {
        return Ok(invalid());
    };
    turn_off(&state.db, u).await?;
    Ok(page(
        StatusCode::OK,
        "You're unsubscribed",
        &format!(
            "<p>You won't get {} by {} any more. You can turn them back on from your inbox's \
             preferences.</p>",
            what(u.category),
            u.channel.as_str()
        ),
    ))
}

/// Records the person's choice (harmless to repeat).
pub async fn turn_off(db: &sqlx::PgPool, u: Unsubscribe) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO preferences (user_id, category, channel, enabled, source)
         VALUES ($1, $2, $3, false, 'unsubscribe')
         ON CONFLICT (user_id, category, channel)
         DO UPDATE SET enabled = false, source = 'unsubscribe', updated_at = now()",
        u.user,
        u.category.as_str(),
        u.channel.as_str()
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "a-test-unsubscribe-secret";

    fn u() -> Unsubscribe {
        Unsubscribe {
            user: Uuid::now_v7(),
            category: Category::Marketing,
            channel: Channel::Email,
        }
    }

    #[test]
    fn tokens_round_trip_and_expire() {
        let u = u();
        let t = token(SECRET, u, 20_000).unwrap();
        assert_eq!(read(SECRET, &t, 20_000, 365), Some(u));
        assert_eq!(read(SECRET, &t, 20_365, 365), Some(u));
        assert_eq!(read(SECRET, &t, 20_366, 365), None, "expired");
        assert_eq!(read(SECRET, &t, 19_999, 365), None, "from the future");
        assert_eq!(read("another-secret", &t, 20_000, 365), None);
        assert!(url("https://baldosa.app", &t).starts_with("https://baldosa.app/messaging/u/"));
    }

    #[test]
    fn tampered_tokens_are_refused() {
        let u = u();
        let t = token(SECRET, u, 20_000).unwrap();
        let changed = t.replacen("marketing", "service", 1);
        assert_eq!(read(SECRET, &changed, 20_000, 365), None);
        assert_eq!(read(SECRET, "nonsense", 20_000, 365), None);
        assert_eq!(read("", &t, 20_000, 365), None);
        let other = Unsubscribe {
            user: Uuid::now_v7(),
            ..u
        };
        let (_, sig) = t.rsplit_once('.').unwrap();
        let (signed, _) = token(SECRET, other, 20_000)
            .unwrap()
            .rsplit_once('.')
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .unwrap();
        assert_eq!(read(SECRET, &format!("{signed}.{sig}"), 20_000, 365), None);
    }

    #[test]
    fn transactional_messages_have_no_token() {
        let t = Unsubscribe {
            category: Category::Transactional,
            ..u()
        };
        assert_eq!(token(SECRET, t, 20_000), None);
        assert_eq!(token("", u(), 20_000), None);
    }
}
