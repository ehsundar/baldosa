//! Screen builders, one module per screen (`docs/12-server-driven-ui.md` §12), and the route registry.
//!
//! To add a screen: write `fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, …>` in a
//! module here and add one [`ScreenRoute`] line to [`ROUTES`].

pub mod gallery;
pub mod me;
pub mod sign_in;
pub mod tile;

use std::collections::BTreeMap;

use super::{Access, ScreenRoute, match_route};

/// Every screen route the API serves. First match wins.
pub static ROUTES: &[ScreenRoute] = &[
    ScreenRoute {
        pattern: "/sign-in",
        access: Access::Public,
        build: sign_in::build,
    },
    ScreenRoute {
        pattern: "/me",
        access: Access::Member,
        build: me::build,
    },
    ScreenRoute {
        pattern: "/tile/{x}/{y}/actions",
        access: Access::Public,
        build: tile::build_actions,
    },
    ScreenRoute {
        pattern: "/dev/gallery",
        access: Access::DevOrAdmin,
        build: gallery::build_index,
    },
    ScreenRoute {
        pattern: "/dev/gallery/{name}",
        access: Access::DevOrAdmin,
        build: gallery::build_fixture,
    },
];

/// The route entry for `path` and its captures.
pub fn find(path: &str) -> Option<(&'static ScreenRoute, BTreeMap<String, String>)> {
    ROUTES
        .iter()
        .find_map(|r| match_route(r.pattern, path).map(|c| (r, c)))
}
