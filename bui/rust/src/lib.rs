//! BUI: the server-driven UI protocol shared by every app in this repository
//! (`bui/docs/server-driven-ui.md`, ADR-0020). It started as Baldosa UI; some vocabulary is still
//! Baldosa's (`coin_amount`, `grid_focus`, the `tile_preview` and `grid_locator` islands, the theme's
//! coin) and moves behind an app extension when Baldosa's web client migrates.
//!
//! The Rust types here are the single source of truth. `bui/contracts/bui.schema.json` is generated
//! from them with [`json_schema`] and the conformance fixtures in `bui/contracts/bui-fixtures/` with
//! [`fixtures::all`]; both are written by `cargo run --bin bui-contracts` ([`contracts`]).
//!
//! - [`Screen`] (§4.1), [`Component`] (§4.2), [`Native`] islands, [`Action`] (§4.3),
//!   [`ActionResult`] (§4.4), [`Theme`] (§7), invalidation [`Key`]s (§8).
//! - [`Capabilities`] parses the `Baldosa-UI`, `Baldosa-Client` and `Baldosa-Islands` headers (§9);
//!   [`Screen::for_client`] replaces what a client cannot render by its fallback.
//! - [`build`] has the builders; [`validate`] the document checks and authoritative form checks.
//!
//! Data only: no scripts, no expressions, no templates.

pub mod actions;
pub mod builder;
pub mod capabilities;
pub mod components;
pub mod contracts;
pub mod fixtures;
pub mod islands;
pub mod result;
pub mod screen;
pub mod theme;
pub mod validate;
pub mod values;

/// Builders: `use bui::build::*;`.
pub mod build {
    pub use crate::builder::*;
    pub use crate::ui;
}

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use actions::{Action, GridZoom, Params};
pub use capabilities::{
    AppVersion, BuiVersion, Capabilities, CapabilityError, ClientInfo, Platform,
};
pub use components::*;
pub use islands::{Island, IslandKind, Native};
pub use result::{ActionResult, Toast};
pub use screen::{
    Detent, Document, DocumentLook, MAX_FILE_NAME_CHARS, Paper, Presentation, Refresh, Screen,
};
pub use theme::{CoinTokens, Theme};
pub use validate::{FieldErrors, InvalidDocument, Policy, Severity};
pub use values::{Colour, DateStyle, DisplayValue, FormValue, Icon, Key};

/// The BUI protocol version this server builds documents for ([`BuiVersion::CURRENT`]).
pub const BUI_VERSION: &str = "1.5";

/// The version every client speaks: what pre-built public documents are written for, and what a
/// request without `Baldosa-UI` gets ([`Capabilities::baseline`]).
pub const BUI_BASELINE: &str = "1.0";

/// Any top-level BUI document: what `GET /v1/ui/screens/…` (a [`Screen`]), `POST /v1/ui/actions/…`
/// (an [`ActionResult`]) and `GET /v1/ui/theme` (a [`Theme`]) return. The schema's root, so generated
/// client types include every document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BuiDocument {
    Screen(Screen),
    ActionResult(ActionResult),
    Theme(Theme),
}

/// JSON Schema (draft 2020-12) of every BUI document: the contract clients generate types from.
pub fn json_schema() -> serde_json::Value {
    let mut schema = serde_json::Value::from(schemars::schema_for!(BuiDocument));
    if let Some(obj) = schema.as_object_mut() {
        obj.insert(
            "description".into(),
            "BUI 1.4 documents: Screen, ActionResult or Theme. See bui/docs/server-driven-ui.md."
                .into(),
        );
    }
    schema
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_every_document() {
        let schema = json_schema();
        assert_eq!(schema["title"], "BuiDocument");
        for def in [
            "Screen",
            "ActionResult",
            "Theme",
            "Component",
            "Action",
            "Native",
        ] {
            assert!(schema["$defs"][def].is_object(), "{def}");
        }
    }
}
