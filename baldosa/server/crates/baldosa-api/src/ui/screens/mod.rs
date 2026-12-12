//! Screen builders, one module per screen (`docs/12-server-driven-ui.md` §12), and the route registry.
//!
//! To add a screen: write `fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, …>` in a
//! module here and add one [`ScreenRoute`] line to [`ROUTES`].

pub mod admin;
pub mod gallery;
pub mod listing;
pub mod me;
pub mod my_tiles;
pub mod rent;
pub mod report;
pub mod sign_in;
pub mod tile;
pub mod wallet;

use std::collections::BTreeMap;

use time::{OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description};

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
        pattern: "/me/tiles",
        access: Access::Member,
        build: my_tiles::build,
    },
    ScreenRoute {
        pattern: "/rent/{x}/{y}",
        access: Access::Member,
        build: rent::build,
    },
    ScreenRoute {
        pattern: "/listing/edit",
        access: Access::Member,
        build: listing::build,
    },
    ScreenRoute {
        pattern: "/report/{listing_id}",
        access: Access::Member,
        build: report::build,
    },
    ScreenRoute {
        pattern: "/wallet",
        access: Access::Member,
        build: wallet::build,
    },
    ScreenRoute {
        pattern: "/admin",
        access: Access::Admin,
        build: admin::build_home,
    },
    ScreenRoute {
        pattern: "/admin/users",
        access: Access::Admin,
        build: admin::users::build_list,
    },
    ScreenRoute {
        pattern: "/admin/users/{id}",
        access: Access::Admin,
        build: admin::users::build_detail,
    },
    ScreenRoute {
        pattern: "/admin/vouchers",
        access: Access::Admin,
        build: admin::vouchers::build_list,
    },
    ScreenRoute {
        pattern: "/admin/vouchers/new",
        access: Access::Admin,
        build: admin::vouchers::build_new,
    },
    ScreenRoute {
        pattern: "/admin/vouchers/{id}",
        access: Access::Admin,
        build: admin::vouchers::build_detail,
    },
    ScreenRoute {
        pattern: "/admin/wallet",
        access: Access::Admin,
        build: admin::wallet::build,
    },
    ScreenRoute {
        pattern: "/admin/reports",
        access: Access::Admin,
        build: admin::reports::build_list,
    },
    ScreenRoute {
        pattern: "/admin/reports/{id}",
        access: Access::Admin,
        build: admin::reports::build_detail,
    },
    ScreenRoute {
        pattern: "/admin/world",
        access: Access::Admin,
        build: admin::world::build,
    },
    ScreenRoute {
        pattern: "/admin/audit",
        access: Access::Admin,
        build: admin::audit::build,
    },
    ScreenRoute {
        pattern: "/admin/bus",
        access: Access::Admin,
        build: admin::bus::build_overview,
    },
    ScreenRoute {
        pattern: "/admin/bus/messages",
        access: Access::Admin,
        build: admin::bus::build_messages,
    },
    ScreenRoute {
        pattern: "/admin/bus/messages/{id}",
        access: Access::Admin,
        build: admin::bus::build_message,
    },
    ScreenRoute {
        pattern: "/admin/bus/deliveries",
        access: Access::Admin,
        build: admin::bus::build_deliveries,
    },
    ScreenRoute {
        pattern: "/admin/bus/deliveries/{id}",
        access: Access::Admin,
        build: admin::bus::build_delivery,
    },
    ScreenRoute {
        pattern: "/admin/bus/timeline/{correlation}",
        access: Access::Admin,
        build: admin::bus::build_timeline,
    },
    ScreenRoute {
        pattern: "/admin/bus/schedules",
        access: Access::Admin,
        build: admin::bus::build_schedules,
    },
    ScreenRoute {
        pattern: "/admin/bus/schedules/{name}",
        access: Access::Admin,
        build: admin::bus::build_schedule,
    },
    ScreenRoute {
        pattern: "/admin/bus/log",
        access: Access::Admin,
        build: admin::bus::build_log,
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

/// An instant as a BUI `datetime` value (RFC 3339, UTC, whole seconds).
pub fn rfc3339(t: OffsetDateTime) -> String {
    t.to_offset(time::UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(t)
        .format(&Rfc3339)
        .unwrap_or_default()
}

/// A day for row subtitles, e.g. `30 Nov 2026` (UTC; v1 ships English only, docs/12 §11).
pub fn short_date(t: OffsetDateTime) -> String {
    t.to_offset(time::UtcOffset::UTC)
        .format(format_description!(
            "[day padding:none] [month repr:short] [year]"
        ))
        .unwrap_or_default()
}

/// `?before=` cursor of a paginated list; anything unparsable is a 404 (no such page).
pub fn cursor<T: std::str::FromStr>(
    p: &super::RouteParams,
) -> Result<Option<T>, crate::error::ApiError> {
    p.query("before")
        .map(|v| v.parse().map_err(|_| crate::error::ApiError::NotFound))
        .transpose()
}

/// One page of rows: the first `page` of `rows` (fetched with `page + 1`) and whether more follow.
pub fn split_page<T>(mut rows: Vec<T>, page: usize) -> (Vec<T>, bool) {
    let more = rows.len() > page;
    rows.truncate(page);
    (rows, more)
}

/// Content from the CMS (ADR-0021): the body of `/pages/{path}` (the gateway's mount) drawn in place
/// by BUI 1.2 clients; older clients, or a CMS that cannot answer, show a link to `fallback_route`.
pub fn cms_content(path: &str, fallback_label: &str, fallback_route: &str) -> bui::Component {
    use bui::build::*;
    embed(
        format!("/pages/{path}"),
        link(fallback_label, bui::Action::navigate(fallback_route)),
    )
    .id(format!("cms-{}", path.replace('/', "-")))
    .into()
}

/// Copy editors own (ADR-0021): the CMS fragment `blocks/{name}` drawn in place. `fallback` is what older
/// clients, or a CMS that cannot answer, show instead; keep it to the copy as first written.
pub fn cms_copy(name: &str, fallback: impl Into<bui::Component>) -> bui::Component {
    bui::build::embed(format!("/pages/blocks/{name}"), fallback)
        .id(format!("cms-blocks-{name}"))
        .into()
}

/// The CMS page describing what a listing gets you.
pub const LISTING_FEATURES: &str = "/pages/listing/features";
