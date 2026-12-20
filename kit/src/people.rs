//! Other people, for apps that show them (ADR-0037, identity/docs/identity.md §14).
//!
//! Apps keep no users table: the caller comes from the gateway's headers on every request
//! (`bui_server::gateway::Caller`). An app that shows **other** people's names (owners, editors, buyers)
//! keeps a `people` cache in its own schema, filled by a bus subscription to `identity.user.*`
//! ([`TOPICS`]) and, on the caller's own writes, from their headers. This module reads identity's events;
//! the SQL stays in the app (ADR-0009). The table every such app creates:
//!
//! ```sql
//! CREATE TABLE people (
//!     id         uuid        PRIMARY KEY,           -- the platform user id
//!     email      text        NOT NULL,
//!     name       text,
//!     picture    text,
//!     status     text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
//!     updated_at timestamptz NOT NULL DEFAULT now()
//! );
//! ```
//!
//! A row may be missing (someone who never acted since the cache began): screens show the id instead.

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// The subscription pattern for identity's events about people.
pub const TOPICS: &str = "identity.user.*";
/// The topic that means "forget this id".
pub const ERASED: &str = "identity.user.erased";

/// A person as identity says they are after a change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Profile {
    pub email: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
    /// `active` or `suspended`.
    pub status: String,
}

impl Profile {
    pub fn suspended(&self) -> bool {
        self.status == "suspended"
    }
}

/// What an `identity.user.*` event asks of a people cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Store this profile (created, first sign-in, updated, suspended, restored).
    Changed { user_id: Uuid, profile: Profile },
    /// Forget the person.
    Erased { user_id: Uuid },
    /// Nothing for a cache (an event without a profile).
    Ignored,
}

#[derive(Deserialize)]
struct Payload {
    user_id: Uuid,
    #[serde(default)]
    profile: Option<Profile>,
}

/// Reads an `identity.user.*` event. `Err` for a payload that does not fit (retrying will not help).
pub fn event(topic: &str, payload: &Value) -> Result<Event, String> {
    let p: Payload =
        serde_json::from_value(payload.clone()).map_err(|e| format!("payload of {topic}: {e}"))?;
    if topic == ERASED {
        return Ok(Event::Erased { user_id: p.user_id });
    }
    Ok(match p.profile {
        Some(profile) => Event::Changed {
            user_id: p.user_id,
            profile,
        },
        None => Event::Ignored,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn events_are_read() {
        let id = Uuid::now_v7();
        let changed = event(
            "identity.user.updated",
            &json!({"user_id": id, "profile": {"email": "a@b.c", "name": "Ana", "picture": null, "status": "active"}}),
        );
        assert_eq!(
            changed,
            Ok(Event::Changed {
                user_id: id,
                profile: Profile {
                    email: "a@b.c".into(),
                    name: Some("Ana".into()),
                    picture: None,
                    status: "active".into(),
                },
            })
        );
        assert_eq!(
            event(ERASED, &json!({"user_id": id})),
            Ok(Event::Erased { user_id: id })
        );
        assert_eq!(
            event("identity.user.other", &json!({"user_id": id})),
            Ok(Event::Ignored)
        );
        assert!(event("identity.user.created", &json!({"nope": 1})).is_err());
    }
}
