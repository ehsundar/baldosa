//! Brand tokens (`GET /v1/ui/theme`, `docs/12-server-driven-ui.md` §7). Bump `version` whenever a
//! token changes so clients refetch.

use baldosa_ui::{BUI_VERSION, CoinTokens, Colour, Theme};

/// Theme version; clients cache the theme until it changes.
pub const THEME_VERSION: u32 = 2;

pub fn theme() -> Theme {
    Theme {
        bui: BUI_VERSION.to_owned(),
        version: THEME_VERSION,
        // Brand cobalt (docs/15-design-system.md §1).
        accent: Colour("#2B4FD8".to_owned()),
        accent_dark: Colour("#8FA8FF".to_owned()),
        corner_radius_dp: 12,
        coin: CoinTokens {
            symbol: "¢".to_owned(),
            name_singular: "coin".to_owned(),
            name_plural: "coins".to_owned(),
        },
    }
}
