//! Brand tokens served by `GET /v1/ui/theme` (`bui/docs/server-driven-ui.md` §7).
//!
//! Ordinary components never carry colours, fonts or sizes; clients map semantic tokens to native
//! styling. Only these brand tokens come from the server, cached by `version`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::values::Colour;

/// The theme document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Theme {
    /// Protocol version, as in screens.
    pub bui: String,
    /// Bumped whenever any token changes; clients cache the theme until it does.
    pub version: u32,
    /// Accent (tint) colour in light appearance.
    pub accent: Colour,
    /// Accent colour in dark appearance.
    pub accent_dark: Colour,
    /// Corner radius of cards, sheets and buttons, in density-independent points.
    pub corner_radius_dp: u32,
    /// How coins are written.
    pub coin: CoinTokens,
}

/// Coin presentation tokens: the only place clients learn how to write an amount.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoinTokens {
    /// Symbol shown after the amount, e.g. `¢`.
    pub symbol: String,
    /// Singular noun for accessibility ("1 coin").
    pub name_singular: String,
    /// Plural noun for accessibility ("300 coins").
    pub name_plural: String,
}
