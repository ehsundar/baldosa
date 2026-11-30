//! Action handlers, one module per action (`docs/12-server-driven-ui.md` §12), and the registry.
//!
//! To add an action: write `fn run<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, …>` and add
//! one [`ActionRoute`] line to [`ROUTES`]. Handlers validate with the same `Form` the screen renders
//! (`Form::check`), then apply domain rules, and answer business failures with `invalid` / `error`.

pub mod profile;
pub mod session;

use super::{Access, ActionRoute};

/// Every action the API runs.
pub static ROUTES: &[ActionRoute] = &[
    ActionRoute {
        id: "profile.update",
        access: Access::Member,
        run: profile::update,
    },
    ActionRoute {
        id: "session.revoke",
        access: Access::Member,
        run: session::revoke,
    },
    ActionRoute {
        id: "session.revoke_all",
        access: Access::Member,
        run: session::revoke_all,
    },
];

pub fn find(id: &str) -> Option<&'static ActionRoute> {
    ROUTES.iter().find(|r| r.id == id)
}
