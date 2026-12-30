//! The admin area (`tiles/docs/api.md` §3.1): admin only (403 for members), served to every platform.
//! `/admin` is [`today`].

pub mod audit;
pub mod hide;
pub mod reports;
pub mod so_far;
pub mod today;
pub mod users;
pub mod wallet;
pub mod world;

use bui::{Key, build::*};
use bui_server::admin::in_app;
use tiles_core::grid::format_deep_link;
use uuid::Uuid;

use crate::{
    auth::session::APP, config::Config, error::ApiError, repo::listings::Lit, ui::RouteParams,
    ui::screens::my_tiles::picture_url,
};

/// `admin:users`, `admin:audit`.
pub fn area_key(area: &str) -> Key {
    Key::admin(area)
}

/// `admin:users:{id}`: one admin detail screen.
pub fn item_key(area: &str, id: Uuid) -> Key {
    Key(format!("admin:{area}:{id}"))
}

/// A UUID path segment; anything else is "no such screen".
pub fn uuid_param(p: &RouteParams, name: &str) -> Result<Uuid, ApiError> {
    p.path(name)?.parse().map_err(|_| ApiError::NotFound)
}

/// Pictures on the wall, each leading to its tile there, also where another app embeds them (ADR-0072).
fn on_the_wall(config: &Config, lit: &[Lit]) -> Pictures {
    let urls = config.into();
    pictures(lit.iter().map(|l| {
        picture(
            picture_url(&urls, l.image_id),
            l.title.clone(),
            Action::navigate(in_app(APP, &format_deep_link(l.x, l.y, None))),
        )
    }))
}

/// Baldosa's section of the admin site (ADR-0024, `bui_server::admin`): what its navigation offers.
/// A new admin screen gets its entry here, next to the screen.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new("tiles", "Baldosa")
        .icon(Icon::Grid)
        .entry("Today", "/admin", Icon::Admin)
        .entry("Users", "/admin/users", Icon::User)
        .entry("Wallet", "/admin/wallet", Icon::Wallet)
        .entry("Reports", "/admin/reports", Icon::Flag)
        .entry("World", "/admin/world", Icon::Grid)
        .entry("Audit log", "/admin/audit", Icon::History)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
