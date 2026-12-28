//! Brand tokens (`GET /v1/ui/theme`, `bui/docs/server-driven-ui.md` §7). Bump `version` whenever a
//! token changes so clients refetch.

use bui::Theme;

/// Theme version; clients cache the theme until it changes.
pub const THEME_VERSION: u32 = 3;

pub fn theme() -> Theme {
    Theme::baldosa(THEME_VERSION)
}
