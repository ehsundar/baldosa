//! The admin area (`docs/06-api.md` §3.1): admin only (403 for members), served to every platform.

pub mod audit;
pub mod bus;
pub mod reports;
pub mod users;
pub mod vouchers;
pub mod wallet;
pub mod world;

use bui::{Key, Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    error::ApiError,
    ui::{RouteParams, UiCtx},
};

/// `admin:users`, `admin:vouchers`, `admin:audit`.
pub fn area_key(area: &str) -> Key {
    Key::admin(area)
}

/// `admin:users:{id}`, `admin:vouchers:{id}`: one admin detail screen.
pub fn item_key(area: &str, id: Uuid) -> Key {
    Key(format!("admin:{area}:{id}"))
}

/// A UUID path segment; anything else is "no such screen".
pub fn uuid_param(p: &RouteParams, name: &str) -> Result<Uuid, ApiError> {
    p.path(name)?.parse().map_err(|_| ApiError::NotFound)
}

/// Baldosa's section of the admin site (ADR-0024, `bui_server::admin`): what its navigation offers.
/// A new admin screen gets its entry here, next to the screen.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new("baldosa", "Baldosa")
        .icon(Icon::Grid)
        .entry("Overview", "/admin", Icon::Admin)
        .entry("Users", "/admin/users", Icon::User)
        .entry("Vouchers", "/admin/vouchers", Icon::Ticket)
        .entry("Wallet", "/admin/wallet", Icon::Wallet)
        .entry("Reports", "/admin/reports", Icon::Flag)
        .entry("World", "/admin/world", Icon::Grid)
        .entry("Audit log", "/admin/audit", Icon::History)
        .entry("Bus", ::bus::admin::ROUTE, Icon::Inbox)
}

pub fn build_home<'a>(_: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move { Ok(home()) })
}

/// `/admin`.
pub fn home() -> Screen {
    Screen::push("admin", "/admin").title("Admin").body(ui![
        section(
            "Members and coins",
            ui![
                row("Users")
                    .icon(Icon::User)
                    .subtitle("Search, grant coins, suspend")
                    .action(Action::navigate("/admin/users")),
                row("Vouchers")
                    .icon(Icon::Ticket)
                    .subtitle("Create, share and disable codes")
                    .action(Action::navigate("/admin/vouchers")),
                row("Wallet")
                    .icon(Icon::Wallet)
                    .subtitle("Holds and rentals whose coins need attention")
                    .action(Action::navigate("/admin/wallet")),
                row("Reports")
                    .icon(Icon::Flag)
                    .subtitle("Member reports: hide or unhide listings")
                    .action(Action::navigate("/admin/reports")),
                row("World")
                    .icon(Icon::Grid)
                    .subtitle("Bounds and growth")
                    .action(Action::navigate("/admin/world")),
                row("Audit log")
                    .icon(Icon::History)
                    .subtitle("Every admin action")
                    .action(Action::navigate("/admin/audit")),
            ]
        ),
        section(
            "Background work",
            ui![row("Bus")
                .icon(Icon::Inbox)
                .subtitle("Schedules, retries and dead letters: see, filter, retry")
                .action(Action::navigate(::bus::admin::ROUTE))]
        ),
        caption("Coins have no cash value: they are issued only by grants and vouchers."),
    ])
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
