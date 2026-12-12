//! Member actions ([`super::permission_for`] names each one's permission).
//!
//! | Action | Params | Does |
//! |---|---|---|
//! | `shop.checkout` | `sku`, `currency`, `consent`, `return?` | a pending money order, then the provider's next step |
//! | `shop.buy_with_coins` | `sku`, `return?` | pays with coins in one transaction; opens the order |
//! | `checkout.dev.pay` / `checkout.dev.fail` | `order_id` | the dev provider's result |
//! | `wallet.voucher.redeem` | `code` | coins from a voucher |
//!
//! The buy actions refuse clients that are not on the web (App Store rules for digital goods).

use bui::{Action, ActionResult, Params, Tone};
use uuid::Uuid;

use super::{Ctx, boolean, id, orders_key, text, wallet_key};
use crate::{
    currency::{self, COIN},
    error::{ActionError, ApiError, invalid, refused},
    shop::{
        self, BuyError,
        provider::{Checkout, DevError, dev_result},
    },
    wallet::{
        WalletError,
        vouchers::{self, VoucherError},
    },
};

const ACTIONS: [&str; 5] = [
    "shop.checkout",
    "shop.buy_with_coins",
    "checkout.dev.pay",
    "checkout.dev.fail",
    "wallet.voucher.redeem",
];

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    match action_id {
        "shop.checkout" => checkout(ctx, &p).await,
        "shop.buy_with_coins" => buy_with_coins(ctx, &p).await,
        "checkout.dev.pay" => dev(ctx, &p, true).await,
        "checkout.dev.fail" => dev(ctx, &p, false).await,
        "wallet.voucher.redeem" => redeem(ctx, &p).await,
        _ => Err(ApiError::NotFound.into()),
    }
}

/// A purchase refusal as the buyer sees it.
pub fn buy_error(e: BuyError) -> ActionError {
    match e {
        BuyError::NotFound => ApiError::NotFound.into(),
        BuyError::NotOnSale(why) => refused(
            "not_on_sale",
            format!("This product is not on sale right now ({why})."),
        ),
        BuyError::NoPrice(c) => invalid("currency", format!("This product has no {c} price.")),
        BuyError::CapReached(n) => refused(
            "limit_reached",
            format!("You can buy this at most {n} times."),
        ),
        BuyError::TooManyPending(n) => refused(
            "too_many_pending",
            format!("You have {n} unfinished checkouts. Finish one, or wait for them to expire."),
        ),
        BuyError::InsufficientFunds { price, balance } => refused(
            "insufficient_funds",
            format!(
                "Not enough coins: this costs {}, you have {}.",
                currency::format(COIN, price),
                currency::format(COIN, balance)
            ),
        ),
        BuyError::Consent => invalid("consent", "Please confirm immediate delivery to continue."),
        BuyError::ReturnPath => {
            ApiError::InvalidRequest("that return path is not one of ours".into()).into()
        }
        BuyError::Wallet(WalletError::Ledger(e)) => refused("wallet", e.to_string()),
        BuyError::Wallet(e) => ApiError::Internal(e.into()).into(),
        BuyError::Database(e) => e.into(),
        BuyError::Bus(e) => e.into(),
    }
}

fn web_only(ctx: &Ctx) -> Result<(), ActionError> {
    if ctx.can_buy() {
        Ok(())
    } else {
        Err(refused(
            "web_only",
            "Buying is available on the web, at ehsandar.dev/store.",
        ))
    }
}

fn optional(p: &Params, name: &str) -> Option<String> {
    Some(text(p, name)).filter(|s| !s.trim().is_empty())
}

async fn checkout(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    web_only(ctx)?;
    let v = ctx.signed_in()?;
    if !ctx.config().payments_available() {
        return Err(refused(
            "payments_unavailable",
            "Paying with money is unavailable right now. Please try again later.",
        ));
    }
    let currency = text(p, "currency").trim().to_lowercase();
    if !ctx.config().payments.currencies.contains(&currency) {
        return Err(invalid("currency", "Choose one of the prices shown."));
    }
    let id = shop::checkout(
        ctx.db(),
        ctx.config(),
        v.user_id,
        &text(p, "sku"),
        &currency,
        boolean(p, "consent"),
        ctx.key.as_deref(),
        optional(p, "return").as_deref(),
    )
    .await
    .map_err(buy_error)?;
    let o = shop::order(ctx.db(), id).await?.ok_or(ApiError::NotFound)?;
    let next = ctx
        .state
        .provider
        .start(
            ctx.db(),
            &Checkout {
                order_id: o.id,
                currency: o.currency.clone(),
                amount: o.amount,
                title: o.product_name.clone(),
                email: Some(o.email.clone()),
            },
        )
        .await
        .map_err(|e| refused("provider_unavailable", e.to_string()))?;
    Ok(ActionResult::ok().invalidate([orders_key()]).then(next))
}

async fn buy_with_coins(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    web_only(ctx)?;
    let v = ctx.signed_in()?;
    let id = shop::buy_with_coins(
        ctx.db(),
        &ctx.state.publisher,
        ctx.config(),
        v.user_id,
        &text(p, "sku"),
        ctx.key.as_deref(),
        optional(p, "return").as_deref(),
    )
    .await
    .map_err(buy_error)?;
    Ok(ActionResult::ok()
        .toast("Paid. It's on its way.", Tone::Positive)
        .invalidate([orders_key(), wallet_key()])
        .then(Action::navigate(format!("/orders/{id}"))))
}

async fn dev(ctx: &Ctx, p: &Params, paid: bool) -> Result<ActionResult, ActionError> {
    let v = ctx.signed_in()?;
    let order: Uuid = id(p, "order_id")?;
    match dev_result(
        ctx.db(),
        &ctx.state.publisher,
        ctx.config(),
        v.user_id,
        order,
        paid,
    )
    .await
    {
        Ok(()) => {}
        Err(e) => {
            return Err(match e.downcast::<DevError>() {
                Ok(DevError::NotFound | DevError::Disabled) => ApiError::NotFound.into(),
                Ok(DevError::NotPending(s)) => {
                    refused("not_pending", format!("This order is already {s}."))
                }
                Err(e) => ApiError::Internal(e).into(),
            });
        }
    }
    let (toast, tone) = if paid {
        ("Payment accepted.", Tone::Positive)
    } else {
        ("Payment failed.", Tone::Warning)
    };
    Ok(ActionResult::ok()
        .toast(toast, tone)
        .invalidate([orders_key()])
        .then(Action::navigate(format!("/orders/{order}"))))
}

/// "Try again in N minutes" for a wait (rounded up, at least one).
fn wait_text(wait: std::time::Duration) -> String {
    let minutes = wait.as_secs().div_ceil(60).max(1);
    if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    }
}

/// Counts a redemption attempt against the per-member and per-address limits
/// (`limits.rate.voucher_redeem_*`); `rate_limited` when either is used up. Every attempt counts,
/// successful or not; a retry answered from the stored result never gets here.
fn check_redeem_limits(ctx: &Ctx, user: Uuid) -> Result<(), ActionError> {
    let state = &ctx.state;
    let limited = state.voucher_redeem_limit.check(user).err().or_else(|| {
        ctx.client_ip.and_then(|ip| {
            state
                .voucher_redeem_ip_limit
                .check(crate::ratelimit::ip_key(ip))
                .err()
        })
    });
    match limited {
        None => Ok(()),
        Some(wait) => {
            tracing::warn!(%user, client_ip = ?ctx.client_ip, "voucher redemption rate-limited");
            Err(refused(
                "rate_limited",
                format!(
                    "Too many voucher attempts. Please try again in {}.",
                    wait_text(wait)
                ),
            ))
        }
    }
}

async fn redeem(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let v = ctx.signed_in()?;
    check_redeem_limits(ctx, v.user_id)?;
    let mut tx = ctx.db().begin().await?;
    let r = vouchers::redeem(
        &mut tx,
        v.user_id,
        &text(p, "code"),
        &ctx.config().limits.wallet,
    )
    .await;
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            return Err(match e {
                VoucherError::UnknownCode => invalid("code", "That code is not valid."),
                VoucherError::NotRedeemable => invalid("code", "This voucher is no longer valid."),
                VoucherError::AlreadyRedeemed => {
                    invalid("code", "You already redeemed this voucher.")
                }
                VoucherError::Wallet(WalletError::Ledger(e)) => refused("wallet", e.to_string()),
                VoucherError::Wallet(WalletError::Database(e)) => e.into(),
                other => ApiError::Internal(other.into()).into(),
            });
        }
    };
    tx.commit().await?;
    Ok(ActionResult::ok()
        .toast(
            format!("{} added to your wallet.", currency::format(COIN, r.amount)),
            Tone::Positive,
        )
        .invalidate([wallet_key()]))
}
