//! Action handlers, one module per action (`docs/12-server-driven-ui.md` §12), and the registry.
//!
//! To add an action: write `fn run<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, …>` and add
//! one [`ActionRoute`] line to [`ROUTES`]. Handlers validate with the same `Form` the screen renders
//! (`Form::check`), then apply domain rules, and answer business failures with `invalid` / `error`.

pub mod admin;
pub mod listing;
pub mod profile;
pub mod rental;
pub mod session;
pub mod wallet;

use bui::{ActionResult, FormValue, Key, Params};
use uuid::Uuid;

use super::{Access, ActionRoute};

/// Banner of `invalid` results.
pub const FIX_FIELDS: &str = "Please fix the highlighted fields.";

/// A text value (empty when missing or not text).
pub fn text(values: &Params, name: &str) -> String {
    match values.get(name) {
        Some(FormValue::Text(s)) => s.clone(),
        _ => String::new(),
    }
}

/// An integer value (steppers).
pub fn integer(values: &Params, name: &str) -> Option<i64> {
    match values.get(name) {
        Some(FormValue::Integer(n)) => Some(*n),
        _ => None,
    }
}

/// A UUID sent as text (hidden inputs, `call` params).
pub fn uuid(values: &Params, name: &str) -> Option<Uuid> {
    match values.get(name) {
        Some(FormValue::Text(s)) => s.parse().ok(),
        _ => None,
    }
}

/// Adds what an outbox helper queued to an `ok` result (`docs/13-published-content.md` §5.3): the
/// `chunk:{cx}:{cy}` and `listing:{id}` invalidation keys, and the new chunk versions in `published`
/// so the grid fetches them at once.
pub fn with_queued(mut result: ActionResult, queued: &crate::outbox::Queued) -> ActionResult {
    result = result
        .invalidate(queued.chunks.keys().map(|c| Key::chunk(c.cx, c.cy)))
        .invalidate(
            queued
                .listings
                .keys()
                .chain(queued.unpublished.iter())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(Key::listing),
        );
    for (c, v) in &queued.chunks {
        result = result.published_chunk(c.cx, c.cy, *v);
    }
    result
}

/// A ledger transfer refused a reused idempotency key with a different request.
pub fn reused_key() -> ActionResult {
    ActionResult::error(
        "idempotency_key_reused",
        "This request was already sent with different values. Please try again.",
    )
}

/// Every action the API runs.
pub static ROUTES: &[ActionRoute] = &[
    ActionRoute {
        id: "profile.update",
        access: Access::Member,
        run: profile::update,
    },
    ActionRoute {
        id: "session.revoke_all",
        access: Access::Member,
        run: session::revoke_all,
    },
    ActionRoute {
        id: "voucher.redeem",
        access: Access::Member,
        run: wallet::redeem,
    },
    ActionRoute {
        id: "rental.create",
        access: Access::Member,
        run: rental::create,
    },
    ActionRoute {
        id: "rental.renew",
        access: Access::Member,
        run: rental::renew,
    },
    ActionRoute {
        id: "listing.save",
        access: Access::Member,
        run: listing::save,
    },
    ActionRoute {
        id: "listing.report",
        access: Access::Member,
        run: listing::report,
    },
    ActionRoute {
        id: "admin.listing.hide",
        access: Access::Admin,
        run: admin::listing_hide,
    },
    ActionRoute {
        id: "admin.listing.unhide",
        access: Access::Admin,
        run: admin::listing_unhide,
    },
    ActionRoute {
        id: "admin.report.resolve",
        access: Access::Admin,
        run: admin::report_resolve,
    },
    ActionRoute {
        id: "admin.world.preview",
        access: Access::Admin,
        run: admin::world_preview,
    },
    ActionRoute {
        id: "admin.world.grow",
        access: Access::Admin,
        run: admin::world_grow,
    },
    ActionRoute {
        id: "admin.grant",
        access: Access::Admin,
        run: admin::grant,
    },
    ActionRoute {
        id: "admin.voucher.create",
        access: Access::Admin,
        run: admin::voucher_create,
    },
    ActionRoute {
        id: "admin.voucher.disable",
        access: Access::Admin,
        run: admin::voucher_disable,
    },
    ActionRoute {
        id: "admin.wallet.resolve",
        access: Access::Admin,
        run: admin::wallet_resolve,
    },
    ActionRoute {
        id: "admin.user.suspend",
        access: Access::Admin,
        run: admin::user_suspend,
    },
    ActionRoute {
        id: "admin.user.reactivate",
        access: Access::Admin,
        run: admin::user_reactivate,
    },
    ActionRoute {
        id: "admin.user.search",
        access: Access::Admin,
        run: admin::user_search,
    },
    ActionRoute {
        id: bus::admin::actions::MESSAGES_FILTER,
        access: Access::Admin,
        run: admin::bus_messages_filter,
    },
    ActionRoute {
        id: bus::admin::actions::DELIVERIES_FILTER,
        access: Access::Admin,
        run: admin::bus_deliveries_filter,
    },
    ActionRoute {
        id: bus::admin::actions::REPLAY,
        access: Access::Admin,
        run: admin::bus_replay,
    },
    ActionRoute {
        id: bus::admin::actions::REPLAY_MATCHING,
        access: Access::Admin,
        run: admin::bus_replay_matching,
    },
    ActionRoute {
        id: bus::admin::actions::SKIP,
        access: Access::Admin,
        run: admin::bus_skip,
    },
    ActionRoute {
        id: bus::admin::actions::SUBSCRIPTION_PAUSE,
        access: Access::Admin,
        run: admin::bus_subscription_pause,
    },
    ActionRoute {
        id: bus::admin::actions::SUBSCRIPTION_RESUME,
        access: Access::Admin,
        run: admin::bus_subscription_resume,
    },
    ActionRoute {
        id: bus::admin::actions::SCHEDULE_PAUSE,
        access: Access::Admin,
        run: admin::bus_schedule_pause,
    },
    ActionRoute {
        id: bus::admin::actions::SCHEDULE_RESUME,
        access: Access::Admin,
        run: admin::bus_schedule_resume,
    },
    ActionRoute {
        id: bus::admin::actions::SCHEDULE_RUN,
        access: Access::Admin,
        run: admin::bus_schedule_run,
    },
];

pub fn find(id: &str) -> Option<&'static ActionRoute> {
    ROUTES.iter().find(|r| r.id == id)
}
