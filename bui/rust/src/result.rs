//! Action results (`bui/docs/server-driven-ui.md` §4.4): every `POST /v1/ui/actions/{id}` returns one.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    actions::Action,
    components::{Banner, Tone},
    screen::Screen,
    values::{FormValue, Key},
};

/// The outcome of an action, discriminated by `status`.
///
/// Forward compatibility: a client that meets an unknown `status` treats the result as `error`
/// (shows `banner` if present, else its native generic error message) and runs nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ActionResult {
    /// Done: show `toast`, invalidate `invalidate`, then run `then`.
    Ok {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toast: Option<Toast>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        invalidate: Vec<Key>,
        /// Versions just published to the bucket, so the grid fetches them at once instead of waiting
        /// for `world.json`. Keys are `chunk:{cx},{cy}` (the `world.json` chunk key with a prefix);
        /// values are chunk versions.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        published: BTreeMap<String, i64>,
        /// BUI 1.5: new values for the form's inputs, by `name` (a hidden `version` after a save). With
        /// them the form keeps what people typed instead of starting again.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, FormValue>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Action>,
    },
    /// Field errors: show each message under the input with that `name`, keep form state, move focus
    /// to the first errored field. Errors for names not on screen go to the banner.
    Invalid {
        field_errors: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        banner: Option<Banner>,
    },
    /// Business error (`insufficient_funds`, `tile_taken`, …): show `banner`, keep the screen, run
    /// `then` if present (e.g. navigate to the wallet).
    Error {
        /// Stable machine-readable code (analytics, tests); never shown.
        code: String,
        banner: Banner,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        invalidate: Vec<Key>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Action>,
    },
    /// Swap the current screen in place for `screen` (dynamic forms: `call` → `replace`).
    Replace {
        screen: Box<Screen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toast: Option<Toast>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        invalidate: Vec<Key>,
    },
}

/// A short transient message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Toast {
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
}

impl ActionResult {
    /// `ok` with nothing to do.
    pub fn ok() -> Self {
        Self::Ok {
            toast: None,
            invalidate: Vec::new(),
            published: BTreeMap::new(),
            values: BTreeMap::new(),
            then: None,
        }
    }

    /// Adds a toast (`ok` and `replace` only; ignored otherwise).
    pub fn toast(mut self, text: impl Into<String>, tone: Tone) -> Self {
        if let Self::Ok { toast, .. } | Self::Replace { toast, .. } = &mut self {
            *toast = Some(Toast {
                text: text.into(),
                tone,
            });
        }
        self
    }

    /// Adds invalidation keys (`ok`, `error`, `replace`; ignored for `invalid`).
    pub fn invalidate(mut self, keys: impl IntoIterator<Item = Key>) -> Self {
        if let Self::Ok { invalidate, .. }
        | Self::Error { invalidate, .. }
        | Self::Replace { invalidate, .. } = &mut self
        {
            invalidate.extend(keys);
        }
        self
    }

    /// Records a published chunk version (`ok` only).
    pub fn published_chunk(mut self, cx: i32, cy: i32, version: i64) -> Self {
        if let Self::Ok { published, .. } = &mut self {
            published.insert(format!("chunk:{cx},{cy}"), version);
        }
        self
    }

    /// Sets the form's input `name` to `value` and keeps the form as it is (`ok` only; BUI 1.5).
    pub fn value(mut self, name: impl Into<String>, value: impl Into<FormValue>) -> Self {
        if let Self::Ok { values, .. } = &mut self {
            values.insert(name.into(), value.into());
        }
        self
    }

    /// Sets the follow-up action (`ok` and `error`).
    pub fn then(mut self, action: Action) -> Self {
        if let Self::Ok { then, .. } | Self::Error { then, .. } = &mut self {
            *then = Some(action);
        }
        self
    }

    /// `invalid` with the given field errors and a danger banner.
    pub fn invalid(
        field_errors: impl IntoIterator<Item = (String, String)>,
        banner_text: impl Into<String>,
    ) -> Self {
        Self::Invalid {
            field_errors: field_errors.into_iter().collect(),
            banner: Some(Banner {
                id: None,
                tone: Tone::Danger,
                title: None,
                text: banner_text.into(),
                button: None,
            }),
        }
    }

    /// `error` with a danger banner.
    pub fn error(code: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Error {
            code: code.into(),
            banner: Banner {
                id: None,
                tone: Tone::Danger,
                title: None,
                text: text.into(),
                button: None,
            },
            invalidate: Vec::new(),
            then: None,
        }
    }

    /// `replace` with a new screen.
    pub fn replace(screen: Screen) -> Self {
        Self::Replace {
            screen: Box::new(screen),
            toast: None,
            invalidate: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ok_matches_the_documented_shape() {
        let r = ActionResult::ok()
            .toast("Tile rented until 28 Dec", Tone::Positive)
            .invalidate([Key::tile(3, -4), Key::chunk(0, -1), Key::wallet()])
            .published_chunk(0, -1, 43)
            .then(Action::Navigate {
                route: "/listing/edit?rental=01JD".into(),
                presentation: Some(crate::Presentation::Replace),
            });
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({
                "status": "ok",
                "toast": { "text": "Tile rented until 28 Dec", "tone": "positive" },
                "invalidate": ["tile:3:-4", "chunk:0:-1", "wallet"],
                "published": { "chunk:0,-1": 43 },
                "then": { "type": "navigate", "route": "/listing/edit?rental=01JD", "presentation": "replace" }
            })
        );
    }

    #[test]
    fn invalid_matches_the_documented_shape() {
        let r = ActionResult::invalid(
            [(
                "title".to_owned(),
                "Title must be 60 characters or fewer.".to_owned(),
            )],
            "Please fix the highlighted fields.",
        );
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({
                "status": "invalid",
                "field_errors": { "title": "Title must be 60 characters or fewer." },
                "banner": { "tone": "danger", "text": "Please fix the highlighted fields." }
            })
        );
    }

    #[test]
    fn builders_ignore_fields_a_status_lacks() {
        let r = ActionResult::invalid([], "x")
            .toast("t", Tone::Neutral)
            .invalidate([Key::me()])
            .then(Action::Dismiss {});
        assert!(matches!(r, ActionResult::Invalid { .. }));
        assert_eq!(r, ActionResult::invalid([], "x"));
    }
}
