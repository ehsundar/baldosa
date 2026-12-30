//! What identity publishes on the bus about people (ADR-0031, ADR-0034, identity/docs/identity.md §14),
//! each in the transaction of the change. Any app that wants them subscribes to `identity.user.*`
//! (messaging does); with no subscriber they are history in the Bus section of the admin site.
//!
//! | Topic | Payload | When |
//! |---|---|---|
//! | `identity.user.created` | `{user_id, origin, created_by_app, created_by_user, signed_in}` | A person is created: by signing in (`origin` `sign_in`, `signed_in` true) or before (`invited`, `imported`) |
//! | `identity.user.first_sign_in` | `{user_id, origin}` | A person created before signing in signs in for the first time |
//! | `identity.user.updated` | `{user_id}` | A sign-in changed their email, name or picture, or they changed their name |
//! | `identity.user.suspended` · `identity.user.restored` | `{user_id}` | Status changes (admin site or CLI) |
//! | `identity.user.erased` | `{user_id}` | A person who never signed in is deleted, or somebody deleted their account (ADR-0070): subscribers forget the id and what is theirs |
//!
//! Every payload but `erased`'s also carries `profile: {email, name, picture, status}` as it is after
//! the change, read in the same transaction, so apps keep their `people` caches from the events alone
//! (ADR-0037, `kit::people`). Every message's key is the user id, so one person's events are handled in
//! order.

use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

pub const CREATED: &str = "identity.user.created";
pub const FIRST_SIGN_IN: &str = "identity.user.first_sign_in";
pub const UPDATED: &str = "identity.user.updated";
pub const SUSPENDED: &str = "identity.user.suspended";
pub const RESTORED: &str = "identity.user.restored";
pub const ERASED: &str = "identity.user.erased";

/// Every topic identity publishes about people.
pub const ALL: &[&str] = &[CREATED, FIRST_SIGN_IN, UPDATED, SUSPENDED, RESTORED, ERASED];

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

/// The person as they are now, for an event's `profile` (`None` once they are gone).
async fn profile(conn: &mut PgConnection, user: Uuid) -> Result<Option<Value>, bus::Error> {
    let row = sqlx::query!(
        "SELECT email, name, picture_url, status FROM users WHERE id = $1",
        user
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(bus::Error::from)?;
    Ok(row.map(|r| {
        json!({ "email": r.email, "name": r.name, "picture": r.picture_url, "status": r.status })
    }))
}

async fn publish(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    topic: &str,
    user: Uuid,
    mut payload: Value,
) -> Result<(), bus::Error> {
    if topic != ERASED
        && let Some(p) = profile(&mut *conn, user).await?
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("profile".to_owned(), p);
    }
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

/// `user.updated`: a sign-in changed the person's email, name or picture.
pub async fn updated(
    publisher: &bus::Publisher,
    conn: &mut PgConnection,
    user: Uuid,
) -> Result<(), bus::Error> {
    publish(publisher, conn, UPDATED, user, json!({ "user_id": user })).await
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
