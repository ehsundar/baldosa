//! Admin actions (`docs/06-api.md` §3.2): `admin.grant`, `admin.voucher.create`,
//! `admin.voucher.disable`, `admin.user.suspend`, `admin.user.reactivate`, `admin.user.search` and the
//! bus's `admin.bus.*` (screens in `ui::screens::admin::bus`).
//! Access is checked by the registry (admin only); each handler validates with the form its screen
//! renders, then calls the same services as the CLI (`coins`, `admin`), which write the audit log.

use baldosa_core::{
    grid::{Edge, GridError},
    ledger::LedgerError,
    voucher::VoucherError,
};
use bui::{Action, ActionResult, Key, Params, Presentation, Tone};
use futures::future::BoxFuture;
use time::{Date, macros::format_description};

use crate::{
    admin::{self, AdminError, ModerationError},
    coins::{self, Actor, CoinsError, VoucherInput},
    error::ApiError,
    repo::world::{self as repo_world, WorldError},
    store::client::WalletError,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, integer, reused_key, text, uuid, with_queued},
        screens::{
            admin::{
                area_key, item_key,
                users::{AMOUNT, MEMO, QUERY, USER_ID, grant_form, search_form},
                vouchers::{CODE, EXPIRES_ON, MAX_REDEMPTIONS, NOTE, VOUCHER_ID, new_form},
                wallet::ATTENTION_ID,
                world::{self, EDGES},
            },
            my_tiles::my_tiles_key,
            sign_in::encode_query,
        },
    },
};

fn invalid(field: &str, message: impl Into<String>) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.into())], FIX_FIELDS)
}

fn not_found(what: &str) -> ActionResult {
    ActionResult::error("not_found", format!("That {what} no longer exists."))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(anyhow::anyhow!("{e}"))
}

/// `store.wallet = "store"`: vouchers are created and disabled in the store's admin.
fn vouchers_moved() -> ActionResult {
    ActionResult::error(
        "vouchers_moved",
        "Vouchers live in the store's wallet now: create and disable them in the store admin.",
    )
}

/// An admin grant the platform wallet refused or could not take.
fn wallet_refused(e: &WalletError) -> ActionResult {
    if e.is_transient() {
        ActionResult::error(
            "wallet_unavailable",
            "The wallet can't be reached right now. Nothing was granted; try again shortly.",
        )
    } else {
        ActionResult::error(
            "wallet_refused",
            format!("The wallet refused the grant: {e}."),
        )
    }
}

/// `admin.grant {user_id, amount, memo}`: mint → member, audited.
pub fn grant<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        let Some(user) = uuid(&values, USER_ID) else {
            return Ok(not_found("member"));
        };
        if let Some(r) = grant_form(ctx.config(), user).invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let amount = integer(&values, AMOUNT).unwrap_or_default();
        let memo = text(&values, MEMO);
        let actor = Actor::Admin(admin.user_id);
        match coins::grant_in(
            &ctx.state.db,
            ctx.config(),
            &ctx.state.wallet,
            actor,
            user,
            amount,
            &memo,
            key,
        )
        .await
        {
            Ok(_) => {
                let mut keys = vec![
                    area_key("users"),
                    item_key("users", user),
                    area_key("audit"),
                ];
                if user == admin.user_id {
                    keys.push(Key::wallet());
                }
                Ok(ActionResult::ok()
                    .toast(format!("Granted {amount} coins."), Tone::Positive)
                    .invalidate(keys))
            }
            Err(CoinsError::NoSuchUser) => Ok(not_found("member")),
            Err(CoinsError::Memo { max }) => Ok(invalid(
                MEMO,
                format!("Memo is required, up to {max} characters."),
            )),
            Err(CoinsError::Ledger(LedgerError::BalanceCap { max })) => Ok(ActionResult::error(
                "balance_cap",
                format!("A wallet can hold at most {max} coins."),
            )),
            Err(CoinsError::Ledger(e)) => Ok(invalid(AMOUNT, format!("{e}."))),
            Err(CoinsError::IdempotencyConflict) => Ok(reused_key()),
            Err(CoinsError::Wallet(WalletError::IdempotencyConflict)) => Ok(reused_key()),
            Err(CoinsError::Wallet(e)) => Ok(wallet_refused(&e)),
            Err(CoinsError::Database(e)) => Err(e.into()),
            Err(e) => Err(internal(e)),
        }
    })
}

/// `admin.voucher.create {code?, amount, max_redemptions, expires_on?, note?}`.
pub fn voucher_create<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        if let Some(r) = new_form(ctx.config()).invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let expires = text(&values, EXPIRES_ON);
        let expires_on = if expires.trim().is_empty() {
            None
        } else {
            match Date::parse(expires.trim(), format_description!("[year]-[month]-[day]")) {
                Ok(d) => Some(d),
                Err(_) => return Ok(invalid(EXPIRES_ON, "Use a real date like 2027-01-31.")),
            }
        };
        let input = VoucherInput {
            code: Some(text(&values, CODE)),
            amount: integer(&values, AMOUNT).unwrap_or_default(),
            max_redemptions: i32::try_from(integer(&values, MAX_REDEMPTIONS).unwrap_or_default())
                .unwrap_or(0),
            expires_on,
            note: Some(text(&values, NOTE)),
        };
        let caps = &ctx.config().limits.coins;
        match coins::create_voucher(
            &ctx.state.db,
            ctx.config(),
            Actor::Admin(admin.user_id),
            &input,
            ctx.idempotency_key.as_deref(),
        )
        .await
        {
            Ok((v, _)) => Ok(ActionResult::ok()
                .toast(format!("Voucher {} created.", v.code), Tone::Positive)
                .invalidate([area_key("vouchers"), area_key("audit")])
                .then(Action::navigate_as(
                    format!("/admin/vouchers/{}", v.id),
                    Presentation::Replace,
                ))),
            Err(CoinsError::Voucher(VoucherError::BadCode { min, max })) => Ok(invalid(
                CODE,
                format!("A code has {min} to {max} letters, digits and hyphens."),
            )),
            Err(CoinsError::CodeTaken) => Ok(invalid(CODE, "That code is already in use.")),
            Err(CoinsError::VouchersMoved) => Ok(vouchers_moved()),
            Err(CoinsError::IdempotencyConflict) => Ok(reused_key()),
            Err(CoinsError::Voucher(VoucherError::BadAmount { max })) => Ok(invalid(
                AMOUNT,
                format!("Coins must be between 1 and {max}."),
            )),
            Err(CoinsError::Voucher(VoucherError::BadMaxRedemptions { max })) => Ok(invalid(
                MAX_REDEMPTIONS,
                format!("Maximum redemptions must be between 1 and {max}."),
            )),
            Err(CoinsError::Voucher(VoucherError::ExpiryInPast)) => {
                Ok(invalid(EXPIRES_ON, "The last day must not be in the past."))
            }
            Err(CoinsError::Memo { .. }) => Ok(invalid(
                NOTE,
                format!("Note must be {} characters or fewer.", caps.memo_max),
            )),
            Err(CoinsError::Database(e)) => Err(e.into()),
            Err(e) => Err(internal(e)),
        }
    })
}

/// `admin.voucher.disable {voucher_id}`.
pub fn voucher_disable<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        let Some(id) = uuid(&values, VOUCHER_ID) else {
            return Ok(not_found("voucher"));
        };
        let keys = [
            area_key("vouchers"),
            item_key("vouchers", id),
            area_key("audit"),
        ];
        match coins::disable_voucher(&ctx.state.db, ctx.config(), Actor::Admin(admin.user_id), id)
            .await
        {
            Ok(true) => Ok(ActionResult::ok()
                .toast("Voucher disabled.", Tone::Neutral)
                .invalidate(keys)),
            Ok(false) => Ok(ActionResult::ok()
                .toast("Voucher was already disabled.", Tone::Neutral)
                .invalidate(keys)),
            Err(CoinsError::NoSuchVoucher) => Ok(not_found("voucher")),
            Err(CoinsError::VouchersMoved) => Ok(vouchers_moved()),
            Err(CoinsError::Database(e)) => Err(e.into()),
            Err(e) => Err(internal(e)),
        }
    })
}

async fn set_status(ctx: &UiCtx, values: Params, active: bool) -> Result<ActionResult, ApiError> {
    let admin = ctx.user()?;
    let Some(user) = uuid(&values, USER_ID) else {
        return Ok(not_found("member"));
    };
    let actor = Actor::Admin(admin.user_id);
    let outcome = if active {
        admin::reactivate(&ctx.state.db, actor, user).await
    } else {
        admin::suspend(&ctx.state.db, actor, user).await
    };
    let change = match outcome {
        Ok(c) => c,
        Err(AdminError::NoSuchUser) => return Ok(not_found("member")),
        Err(AdminError::SelfSuspension) => {
            return Ok(ActionResult::error(
                "self_suspension",
                "You cannot suspend yourself.",
            ));
        }
        Err(AdminError::Database(e)) => return Err(e.into()),
    };
    ctx.state.users.evict(user);
    let toast = match (change.changed, active) {
        (true, true) => "Reactivated.",
        (true, false) => "Suspended: they can browse but no longer act in Baldosa.",
        (false, true) => "Already active.",
        (false, false) => "Already suspended.",
    };
    let mut result = ActionResult::ok()
        .toast(toast, Tone::Neutral)
        .invalidate([
            area_key("users"),
            item_key("users", user),
            area_key("audit"),
        ])
        .invalidate(change.queued.chunks.keys().map(|c| Key::chunk(c.cx, c.cy)))
        .invalidate(change.queued.listings.keys().map(|id| Key::listing(*id)));
    for (c, v) in &change.queued.chunks {
        result = result.published_chunk(c.cx, c.cy, *v);
    }
    Ok(result)
}

/// `admin.user.suspend {user_id}`.
pub fn user_suspend<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(set_status(ctx, values, false))
}

/// `admin.user.reactivate {user_id}`.
pub fn user_reactivate<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(set_status(ctx, values, true))
}

async fn moderate(ctx: &UiCtx, values: Params, visible: bool) -> Result<ActionResult, ApiError> {
    let admin = ctx.user()?;
    let Some(listing) = uuid(&values, "listing_id") else {
        return Ok(not_found("listing"));
    };
    let actor = Actor::Admin(admin.user_id);
    let outcome = if visible {
        admin::unhide_listing(&ctx.state.db, actor, listing).await
    } else {
        admin::hide_listing(&ctx.state.db, actor, listing).await
    };
    let m = match outcome {
        Ok(m) => m,
        Err(ModerationError::NoSuchListing | ModerationError::NoSuchReport) => {
            return Ok(not_found("listing"));
        }
        Err(ModerationError::Database(e)) => return Err(e.into()),
    };
    let toast = match (m.changed, visible) {
        (true, false) => "Listing hidden.",
        (true, true) => "Listing visible again.",
        (false, false) => "Listing was already hidden.",
        (false, true) => "Listing was already visible.",
    };
    let mut keys = vec![
        Key::listing(listing),
        area_key("reports"),
        area_key("audit"),
        my_tiles_key(),
    ];
    if let Some(owner) = m.owner {
        keys.push(item_key("users", owner));
    }
    Ok(with_queued(
        ActionResult::ok()
            .toast(toast, Tone::Neutral)
            .invalidate(keys),
        &m.queued,
    ))
}

/// `admin.listing.hide {listing_id}`.
pub fn listing_hide<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(moderate(ctx, values, false))
}

/// `admin.listing.unhide {listing_id}`.
pub fn listing_unhide<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(moderate(ctx, values, true))
}

/// `admin.report.resolve {report_id}`.
pub fn report_resolve<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        let Some(report) = uuid(&values, "report_id") else {
            return Ok(not_found("report"));
        };
        match admin::resolve_report(&ctx.state.db, Actor::Admin(admin.user_id), report).await {
            Ok(changed) => Ok(ActionResult::ok()
                .toast(
                    if changed {
                        "Report resolved."
                    } else {
                        "Report was already resolved."
                    },
                    Tone::Neutral,
                )
                .invalidate([
                    area_key("reports"),
                    item_key("reports", report),
                    area_key("audit"),
                ])),
            Err(ModerationError::NoSuchReport | ModerationError::NoSuchListing) => {
                Ok(not_found("report"))
            }
            Err(ModerationError::Database(e)) => Err(e.into()),
        }
    })
}

/// `admin.wallet.resolve {attention_id}`: closes an attention row (audited).
pub fn wallet_resolve<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        let Some(id) = text(&values, ATTENTION_ID).parse::<i64>().ok() else {
            return Ok(not_found("attention item"));
        };
        let changed =
            crate::admin::resolve_wallet_attention(&ctx.state.db, Actor::Admin(admin.user_id), id)
                .await?;
        Ok(ActionResult::ok()
            .toast(
                if changed {
                    "Marked as resolved."
                } else {
                    "It was already resolved."
                },
                Tone::Neutral,
            )
            .invalidate([area_key("wallet"), area_key("audit")]))
    })
}

/// The growth in a world form submission (validated with [`grow_form`]).
fn growth_of(values: &Params) -> [i64; 4] {
    EDGES.map(|(name, _)| integer(values, name).unwrap_or_default())
}

fn edges(g: [i64; 4]) -> Vec<(Edge, u32)> {
    [Edge::North, Edge::South, Edge::East, Edge::West]
        .into_iter()
        .zip(g)
        .map(|(e, v)| (e, u32::try_from(v).unwrap_or(0)))
        .collect()
}

fn world_refused(e: WorldError) -> Result<ActionResult, ApiError> {
    match e {
        WorldError::Grid(GridError::ZeroGrowth) => Ok(invalid(
            world::NORTH,
            "Grow at least one edge by one tile or more.",
        )),
        WorldError::Grid(g) => Ok(ActionResult::error("world_limit", format!("{g}."))),
        WorldError::Missing => Err(ApiError::NotFound),
        WorldError::Database(e) => Err(e.into()),
    }
}

/// `admin.world.preview {north, south, east, west}`: replaces the screen with the bounds after growth.
pub fn world_preview<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        if let Some(r) = world::grow_form(ctx.config(), [0; 4]).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let g = growth_of(&values);
        let w = repo_world::get(&ctx.state.db)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .ok_or(ApiError::NotFound)?;
        let limits = repo_world::growth_limits(ctx.config());
        let mut after = w.bounds;
        for (edge, by) in edges(g).into_iter().filter(|(_, by)| *by > 0) {
            match after.grow(edge, by, &limits) {
                Ok(b) => after = b,
                Err(e) => return world_refused(WorldError::Grid(e)),
            }
        }
        if after == w.bounds {
            return world_refused(WorldError::Grid(GridError::ZeroGrowth));
        }
        Ok(ActionResult::replace(world::preview_screen(
            w.bounds, after, g,
        )))
    })
}

/// `admin.world.grow {north, south, east, west}`: grows the world (audited); `world.json` follows.
pub fn world_grow<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        if let Some(r) = world::grow_form(ctx.config(), [0; 4]).invalid_result(&values, FIX_FIELDS)
        {
            return Ok(r);
        }
        let g = growth_of(&values);
        match admin::grow_world(
            &ctx.state.db,
            ctx.config(),
            Actor::Admin(admin.user_id),
            &edges(g),
        )
        .await
        {
            Ok((_, after)) => Ok(ActionResult::ok()
                .toast(
                    format!("The world is now {}.", world::describe(after)),
                    Tone::Positive,
                )
                .invalidate([area_key("world"), area_key("audit")])
                .then(Action::navigate_as("/admin/world", Presentation::Replace))),
            Err(e) => world_refused(e),
        }
    })
}

/// `admin.user.search {q}`: opens `/admin/users?q=…` in place.
pub fn user_search<'a>(
    ctx: &'a UiCtx,
    values: Params,
) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        if let Some(r) = search_form(ctx.config(), "").invalid_result(&values, FIX_FIELDS) {
            return Ok(r);
        }
        let q = text(&values, QUERY).trim().to_owned();
        let route = if q.is_empty() {
            "/admin/users".to_owned()
        } else {
            format!("/admin/users?{QUERY}={}", encode_query(&q))
        };
        Ok(ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace)))
    })
}

/// The bus's admin actions (`bus::admin`, `admin.bus.*`), each needing `baldosa.admin.bus.…`.
macro_rules! bus_actions {
    ($($name:ident => $id:ident),+ $(,)?) => {$(
        pub fn $name<'a>(
            ctx: &'a UiCtx,
            values: Params,
        ) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
            crate::ui::screens::admin::bus::action(ctx, values, bus::admin::actions::$id)
        }
    )+};
}

bus_actions! {
    bus_messages_filter => MESSAGES_FILTER,
    bus_deliveries_filter => DELIVERIES_FILTER,
    bus_replay => REPLAY,
    bus_replay_matching => REPLAY_MATCHING,
    bus_skip => SKIP,
    bus_subscription_pause => SUBSCRIPTION_PAUSE,
    bus_subscription_resume => SUBSCRIPTION_RESUME,
    bus_schedule_pause => SCHEDULE_PAUSE,
    bus_schedule_resume => SCHEDULE_RESUME,
    bus_schedule_run => SCHEDULE_RUN,
}
