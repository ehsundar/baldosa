//! Actions (`bui/docs/server-driven-ui.md` §4.3): data describing what should happen; the client executes them.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    screen::Presentation,
    values::{FormValue, Key},
};

/// Parameters or extra values: a flat JSON object of [`FormValue`]s.
pub type Params = BTreeMap<String, FormValue>;

/// An action, discriminated by `type`.
///
/// Forward compatibility (§9): a client that meets an action `type` it does not know runs the action's
/// `fallback` (an action) when present, otherwise shows its native "Update the app to use this." message.
/// No 1.0 action carries `fallback`; actions added in 1.x will.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Fetch and show the screen for `route` (`GET /v1/ui/screens{route}`).
    Navigate {
        route: String,
        /// Overrides the screen's own `presentation`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        presentation: Option<Presentation>,
    },
    /// Close the current sheet, or pop the current pushed screen.
    Dismiss {},
    /// POST the form's values (plus `extra`) to `/v1/ui/actions/{action_id}`.
    Submit {
        action_id: String,
        /// Values merged over the form's values (same names win for `extra`).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        extra: Params,
        /// `id` of the form to submit; absent = the enclosing form. Needed for footer buttons, which
        /// sit outside the body's form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        form: Option<String>,
    },
    /// POST `params` to `/v1/ui/actions/{action_id}` without a form (e.g. "Hide listing").
    Call {
        action_id: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: Params,
    },
    /// Open `url` outside the app. Schemes: `https`, `mailto`, `tel` only (§10). Unless `trusted`, the
    /// client shows the destination and asks before leaving.
    OpenUrl {
        url: String,
        /// Set by the server for its own domains only.
        #[serde(default, skip_serializing_if = "is_false")]
        trusted: bool,
    },
    /// Native share sheet / Web Share API (`https` URL).
    Share {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Copy `text` to the clipboard and show `toast`.
    Copy { text: String, toast: String },
    /// Re-fetch screens and grid data that depend on these keys (§8).
    Refresh { keys: Vec<Key> },
    /// Close sheets and fly the grid camera to tile `(x, y)`.
    GridFocus {
        x: i32,
        y: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<GridZoom>,
    },
    /// Hand over to the native sign-in flow; on success run `then` (if any) and refetch visible screens.
    SignIn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Box<Action>>,
    },
    /// Sign out natively (ends the session), then return to the grid.
    SignOut {},
    /// Open the platform's print dialog for the current screen (BUI 1.3). Meant for screens with a
    /// `document`; servers send it to 1.3 clients only, and [`crate::Screen::for_client`] drops
    /// toolbar items that print for older ones.
    Print {
        /// Run by clients that do not know `print` (§9).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback: Option<Box<Action>>,
    },
}

/// Target zoom for `grid_focus`, by level of detail (`tiles/docs/grid-and-rendering.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GridZoom {
    /// Colours only (L0): the tile in its surroundings.
    Overview,
    /// Around the L1/L2 threshold: the default first view.
    Medium,
    /// Large picture (L3): the tile fills most of the viewport.
    Close,
}

impl Action {
    /// The JSON `type` of this action.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Navigate { .. } => "navigate",
            Self::Dismiss {} => "dismiss",
            Self::Submit { .. } => "submit",
            Self::Call { .. } => "call",
            Self::OpenUrl { .. } => "open_url",
            Self::Share { .. } => "share",
            Self::Copy { .. } => "copy",
            Self::Refresh { .. } => "refresh",
            Self::GridFocus { .. } => "grid_focus",
            Self::SignIn { .. } => "sign_in",
            Self::SignOut {} => "sign_out",
            Self::Print { .. } => "print",
        }
    }

    /// `true` for actions that POST to the API and need an idempotency key (§4.3).
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Submit { .. } | Self::Call { .. })
    }
}

pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unit_like_actions_serialise_as_bare_tags() {
        assert_eq!(
            serde_json::to_value(Action::Dismiss {}).unwrap(),
            json!({ "type": "dismiss" })
        );
        let a: Action = serde_json::from_value(json!({ "type": "sign_out" })).unwrap();
        assert_eq!(a, Action::SignOut {});
    }

    #[test]
    fn optional_fields_are_omitted() {
        let a = Action::Submit {
            action_id: "listing.save".into(),
            extra: Params::new(),
            form: None,
        };
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            json!({ "type": "submit", "action_id": "listing.save" })
        );
        assert!(a.is_remote());
        assert_eq!(a.type_name(), "submit");
    }
}
