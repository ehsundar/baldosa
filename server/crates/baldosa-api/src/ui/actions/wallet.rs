//! `voucher.redeem {code}`: credits the voucher's amount to the signed-in member
//! (`docs/05-coins-and-rentals.md` §4). Rate-limited per member (`limits.rate.voucher_redeem_per_user`).

use baldosa_core::{ledger::LedgerError, voucher::VoucherError};
use baldosa_ui::{ActionResult, Key, Params, Tone};
use futures::future::BoxFuture;

use crate::{
    coins::{self, CoinsError},
    error::ApiError,
    ui::{
        UiCtx,
        actions::{FIX_FIELDS, text},
        screens::wallet::{CODE, redeem_form},
    },
};

fn code_error(message: &str) -> ActionResult {
    ActionResult::invalid([(CODE.to_owned(), message.to_owned())], FIX_FIELDS)
}

pub fn redeem<'a>(ctx: &'a UiCtx, values: Params) -> BoxFuture<'a, Result<ActionResult, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let key = ctx.require_idempotency_key()?;
        if let Some(invalid) = redeem_form(ctx.config()).invalid_result(&values, FIX_FIELDS) {
            return Ok(invalid);
        }
        if let Err(wait) = ctx.state.voucher_redeem_limit.check(user.user_id) {
            return Err(ApiError::RateLimited {
                retry_after_secs: wait.as_secs().max(1),
            });
        }
        let code = text(&values, CODE);
        match coins::redeem(&ctx.state.db, ctx.config(), user.user_id, &code, key).await {
            Ok(r) => Ok(ActionResult::ok()
                .toast(
                    format!("Redeemed {}: +{} coins.", r.code, r.amount),
                    Tone::Positive,
                )
                .invalidate([Key::wallet()])),
            Err(CoinsError::UnknownCode) => Ok(code_error("That code is not valid.")),
            Err(CoinsError::AlreadyRedeemed) => {
                Ok(code_error("You have already redeemed this code."))
            }
            Err(CoinsError::Voucher(VoucherError::Disabled)) => {
                Ok(code_error("This code is no longer active."))
            }
            Err(CoinsError::Voucher(VoucherError::Expired)) => {
                Ok(code_error("This code has expired."))
            }
            Err(CoinsError::Voucher(VoucherError::Exhausted)) => {
                Ok(code_error("This code has been used up."))
            }
            Err(CoinsError::Ledger(LedgerError::BalanceCap { max })) => Ok(ActionResult::error(
                "balance_cap",
                format!("A wallet can hold at most {max} coins."),
            )),
            Err(CoinsError::IdempotencyConflict) => Ok(super::reused_key()),
            Err(CoinsError::Database(e)) => Err(e.into()),
            Err(e) => Err(ApiError::Internal(anyhow::anyhow!(e))),
        }
    })
}
