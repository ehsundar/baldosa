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
    /// Short symbol for small screens (mosaic), e.g. `¢`. The web and iOS write the noun.
    pub symbol: String,
    /// Singular noun ("1 coin").
    pub name_singular: String,
    /// Plural noun ("300 coins").
    pub name_plural: String,
}

impl Theme {
    /// Baldosa's look (`docs/baldosa-logo/README.md`), the same in every app: gold on night. `accent`
    /// is a darker gold for paper and light screens, where the brand's own is too pale to read. Bump
    /// `version` when a token changes, so clients fetch it again.
    pub fn baldosa(version: u32) -> Self {
        Self {
            bui: crate::BUI_VERSION.to_owned(),
            version,
            accent: Colour("#7A5F24".to_owned()),
            accent_dark: Colour("#D4B26A".to_owned()),
            corner_radius_dp: 12,
            coin: CoinTokens {
                symbol: "¢".to_owned(),
                name_singular: "coin".to_owned(),
                name_plural: "coins".to_owned(),
            },
        }
    }
}
