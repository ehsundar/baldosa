//! The admin area (`docs/06-api.md` §3.1): admin only (403 for members), served to every platform.

pub mod audit;
pub mod reports;
pub mod users;
pub mod vouchers;
pub mod world;

use baldosa_ui::{Key, Screen, build::*};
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
        caption("Coins have no cash value: they are issued only by grants and vouchers."),
    ])
}
