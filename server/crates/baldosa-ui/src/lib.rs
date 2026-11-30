//! Baldosa UI (BUI): the server-driven UI protocol (`docs/12-server-driven-ui.md`).
//!
//! The Rust types here are the single source of truth; `contracts/bui.schema.json` is generated from
//! them with [`json_schema`]. M0 only defines the screen envelope and a few core components; the full
//! 1.0 vocabulary, actions, `ActionResult` and capability negotiation arrive in M2.

pub mod screen;

pub use screen::{Component, Presentation, Screen, Spacing, TextStyle, TextTone};

/// The BUI protocol version this server builds documents for.
pub const BUI_VERSION: &str = "1.0";

/// JSON Schema (draft 2020-12) of a BUI screen document: the contract clients generate types from.
pub fn json_schema() -> serde_json::Value {
    let schema = schemars::schema_for!(Screen);
    serde_json::Value::from(schema)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_the_envelope_and_components() {
        let schema = json_schema();
        assert_eq!(schema["title"], "Screen");
        assert!(schema["$defs"]["Component"].is_object());
    }
}
