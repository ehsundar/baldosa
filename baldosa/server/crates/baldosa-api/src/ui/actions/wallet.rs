//! `voucher.redeem {code}`: credits the voucher's amount to the signed-in member
//! (`docs/05-coins-and-rentals.md` §4). Rate-limited per member (`limits.rate.voucher_redeem_per_user`)
//! and per client address (`limits.rate.voucher_redeem_per_ip`).
//!
//! Unknown, malformed, disabled, expired and used-up codes all get the same answer, so the action is
//! no oracle for which codes exist; the real reason is only logged.

use std::time::Duration;

use baldosa_core::{ledger::LedgerError, voucher::VoucherError};
use bui::{ActionResult, Key, Params, Tone};
use futures::future::BoxFuture;

use crate::{
    coins::{self, CoinsError},
    error::ApiError,
    ratelimit::ip_key,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, text},
        screens::wallet::{CODE, redeem_form},
    },
};

/// The one answer for every code that cannot be redeemed (apart from "already redeemed by you").
pub const REFUSED: &str = "That code is not valid or can no longer be redeemed.";

fn code_error(message: &str) -> ActionResult {
    ActionResult::invalid([(CODE.to_owned(), message.to_owned())], FIX_FIELDS)
}

fn rate_limited(wait: Duration) -> ApiError {
    ApiError::RateLimited {
        retry_after_secs: wait.as_secs().max(1),
    }
}

pub fn redeem<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        if let Some(invalid) = redeem_form(ctx.config()).invalid_result(&values, FIX_FIELDS) {
            return Ok(invalid);
        }
        ctx.state
            .voucher_redeem_limit
            .check(user.user_id)
            .map_err(rate_limited)?;
        if let Some(ip) = ctx.client_ip {
            ctx.state
                .voucher_redeem_ip_limit
                .check(ip_key(ip))
                .map_err(rate_limited)?;
        }
        let code = text(&values, CODE);
        let refused = |reason: &str| {
            tracing::info!(
                user = %user.user_id,
                client_ip = ?ctx.client_ip,
                reason,
                "voucher redemption refused"
            );
            Ok(code_error(REFUSED))
        };
        match coins::redeem(&ctx.state.db, ctx.config(), user.user_id, &code, key).await {
            Ok(r) => Ok(ActionResult::ok()
                .toast(
                    format!("Redeemed {}: +{} coins.", r.code, r.amount),
                    Tone::Positive,
                )
                .invalidate([Key::wallet()])),
            Err(CoinsError::UnknownCode) => refused("unknown"),
            Err(CoinsError::Voucher(VoucherError::Disabled)) => refused("disabled"),
            Err(CoinsError::Voucher(VoucherError::Expired)) => refused("expired"),
            Err(CoinsError::Voucher(VoucherError::Exhausted)) => refused("used_up"),
            // Only a member who redeemed the code learns this, and they already know it exists.
            Err(CoinsError::AlreadyRedeemed) => {
                Ok(code_error("You have already redeemed this code."))
            }
            Err(CoinsError::Ledger(LedgerError::BalanceCap { max })) => Ok(ActionResult::error(
                "balance_cap",
                format!("A wallet can hold at most {max} coins."),
            )),
            Err(CoinsError::IdempotencyConflict) => Ok(super::reused_key()),
            Err(CoinsError::VouchersMoved) => Ok(ActionResult::error(
                "vouchers_moved",
                "Vouchers are redeemed in your wallet in the store now.",
            )),
            Err(CoinsError::Database(e)) => Err(e.into()),
            Err(e) => Err(ApiError::Internal(anyhow::anyhow!(e))),
        }
    })
}
