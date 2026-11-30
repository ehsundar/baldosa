//! Admin actions (`docs/06-api.md` §3.2): `admin.grant`, `admin.voucher.create`,
//! `admin.voucher.disable`, `admin.user.suspend`, `admin.user.reactivate` and `admin.user.search`.
//! Access is checked by the registry (admin only); each handler validates with the form its screen
//! renders, then calls the same services as the CLI (`coins`, `admin`), which write the audit log.

use baldosa_core::{ledger::LedgerError, voucher::VoucherError};
use baldosa_ui::{Action, ActionResult, Key, Params, Presentation, Tone};
use futures::future::BoxFuture;
use time::{Date, macros::format_description};

use crate::{
    admin::{self, AdminError},
    coins::{self, Actor, CoinsError, VoucherInput},
    error::ApiError,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, integer, reused_key, text, uuid},
        screens::{
            admin::{
                area_key, item_key,
                users::{AMOUNT, MEMO, QUERY, USER_ID, grant_form, search_form},
                vouchers::{CODE, EXPIRES_ON, MAX_REDEMPTIONS, NOTE, VOUCHER_ID, new_form},
            },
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
        match coins::grant(&ctx.state.db, ctx.config(), actor, user, amount, &memo, key).await {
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
        match coins::disable_voucher(&ctx.state.db, Actor::Admin(admin.user_id), id).await {
            Ok(true) => Ok(ActionResult::ok()
                .toast("Voucher disabled.", Tone::Neutral)
                .invalidate(keys)),
            Ok(false) => Ok(ActionResult::ok()
                .toast("Voucher was already disabled.", Tone::Neutral)
                .invalidate(keys)),
            Err(CoinsError::NoSuchVoucher) => Ok(not_found("voucher")),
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
    ctx.state.sessions.evict_user(user);
    let toast = match (change.changed, active) {
        (true, true) => "Reactivated.",
        (true, false) => "Suspended and signed out everywhere.",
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
