//! What identity publishes on its bus about people (ADR-0031, identity/docs/identity.md §14), each in the
//! transaction of the change. Subscribers listed under `[subscribers.<id>]` get them signed and retried
//! ([`crate::jobs`]); with none, they are history in `/admin/bus`.
//!
//! | Topic | Payload | When |
//! |---|---|---|
//! | `user.created` | `{user_id, origin, created_by_app, created_by_user, signed_in}` | A person is created: by signing in (`origin` `sign_in`, `signed_in` true) or before (`invited`, `imported`) |
//! | `user.first_sign_in` | `{user_id, origin}` | A person created before signing in signs in for the first time |
//! | `user.suspended` · `user.restored` | `{user_id}` | Status changes (admin site or CLI) |
//! | `user.erased` | `{user_id}` | A person who never signed in is deleted: subscribers forget the id |
//!
//! Every message's key is the user id, so one person's events are handled in order.

use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

pub const CREATED: &str = "user.created";
pub const FIRST_SIGN_IN: &str = "user.first_sign_in";
pub const SUSPENDED: &str = "user.suspended";
pub const RESTORED: &str = "user.restored";
pub const ERASED: &str = "user.erased";

/// Every topic identity publishes (subscribers' `topics` must match one of these patterns).
pub const ALL: &[&str] = &[CREATED, FIRST_SIGN_IN, SUSPENDED, RESTORED, ERASED];

/// Why a person row exists ([`crate::repo`]'s `users.origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    SignIn,
    Invited,
    Imported,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignIn => "sign_in",
            Self::Invited => "invited",
            Self::Imported => "imported",
        }
    }

    /// The origins an app or an admin may ask for (`sign_in` only happens by signing in).
    pub fn parse_requested(s: &str) -> Option<Self> {
        match s {
            "invited" => Some(Self::Invited),
            "imported" => Some(Self::Imported),
            _ => None,
        }
    }
}

/// Who created a person before they signed in.
#[derive(Debug, Clone, Copy)]
pub struct CreatedBy<'a> {
    pub app: &'a str,
    pub user: Option<Uuid>,
}

async fn publish(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    topic: &str,
    user: Uuid,
    payload: serde_json::Value,
) -> Result<(), bus::Error> {
    publisher
        .publish(
            conn,
            bus::Message::new(topic, payload)
                .key(user.to_string())
                .correlation(user),
        )
        .await
        .map(|_| ())
}

pub async fn created(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    user: Uuid,
    origin: Origin,
    by: Option<CreatedBy<'_>>,
) -> Result<(), bus::Error> {
    publish(
        publisher,
        conn,
        CREATED,
        user,
        json!({
            "user_id": user,
            "origin": origin.as_str(),
            "created_by_app": by.map(|b| b.app),
            "created_by_user": by.and_then(|b| b.user),
            "signed_in": origin == Origin::SignIn,
        }),
    )
    .await
}

pub async fn first_sign_in(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    user: Uuid,
    origin: &str,
) -> Result<(), bus::Error> {
    publish(
        publisher,
        conn,
        FIRST_SIGN_IN,
        user,
        json!({ "user_id": user, "origin": origin }),
    )
    .await
}

/// `user.suspended` or `user.restored`, for a status that changed.
pub async fn status(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    user: Uuid,
    suspended: bool,
) -> Result<(), bus::Error> {
    let topic = if suspended { SUSPENDED } else { RESTORED };
    publish(publisher, conn, topic, user, json!({ "user_id": user })).await
}

pub async fn erased(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<(), bus::Error> {
    publish(publisher, conn, ERASED, user, json!({ "user_id": user })).await
}
