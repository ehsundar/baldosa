//! Admin actions ([`crate::ui::permission_for`] names each one's permission; the dispatcher checks it).
//!
//! | Action | Params | Does |
//! |---|---|---|
//! | `admin.plan.save` | `slug`, `name`, `description`, `cms_fragment`, `position`, `visible` | creates or updates a plan |
//! | `admin.product.save` | `json` | validates and writes a new revision |
//! | `admin.product.archive` | `sku`, `archived` | hides or restores a product |
//! | `admin.order.replay` | `grant_id` | runs a stuck grant's dead deliveries again |
//! | `admin.order.refund` | `order_id`, `amount?`, `reason`, `revoke` | refunds a money order (all that is left when `amount` is empty) through its provider, or reverses a coin order |
//! | `admin.orders.filter`, `admin.accounts.find` | the search | navigates to the results |
//! | `admin.wallet.grant` | `user_id`, `amount`, `memo` | coins from the mint, with a memo |
//! | `admin.voucher.create` | `code?`, `amount`, `max_redemptions`, `days?`, `note` | a voucher |
//! | `admin.voucher.disable` | `id` | disables a voucher |
//! | `admin.request.give` | `id`, `amount`, `note?` | answers "Ask for coins" with coins |
//! | `admin.request.decline` | `id`, `note?` | answers it without |

use bui::{Action, ActionResult, Params, Presentation, Tone};

use super::key;
use crate::{
    catalogue::repo::{self, PlanInput, SaveError},
    currency::{self, COIN},
    error::{ActionError, ApiError, invalid, refused},
    shop::{
        flow,
        provider::RefundAsk,
        refunds::{self, RefundError, RefundRequest, Revoke},
    },
    ui::{Ctx, boolean, id, int, text},
    wallet::{
        self, WalletError, requests,
        vouchers::{self, NewVoucher, VoucherError},
    },
};

const ACTIONS: [&str; 12] = [
    "admin.order.refund",
    "admin.plan.save",
    "admin.product.save",
    "admin.product.archive",
    "admin.order.replay",
    "admin.orders.filter",
    "admin.accounts.find",
    "admin.wallet.grant",
    "admin.voucher.create",
    "admin.voucher.disable",
    "admin.request.give",
    "admin.request.decline",
];

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
}

fn done(toast: impl Into<String>) -> ActionResult {
    ActionResult::ok()
        .toast(toast, Tone::Positive)
        .invalidate([key()])
}

/// `a=b&c=d` with the values percent-encoded.
fn query(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    pairs
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={}", enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn with_query(route: &str, pairs: &[(&str, &str)]) -> String {
    let q = query(pairs);
    if q.is_empty() {
        route.to_owned()
    } else {
        format!("{route}?{q}")
    }
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    let actor = Some(user);
    if ctx.config().catalogue.from_repo
        && matches!(
            action_id,
            "admin.plan.save" | "admin.product.save" | "admin.product.archive"
        )
    {
        return Err(refused(
            "catalogue_from_repo",
            "Plans and products come from the repository (store/catalogue.json): change them there; \
             the deploy applies them.",
        ));
    }
    match action_id {
        "admin.plan.save" => {
            let input = PlanInput {
                slug: text(&p, "slug").trim().to_owned(),
                name: text(&p, "name"),
                description: text(&p, "description"),
                cms_fragment: Some(text(&p, "cms_fragment").trim().to_owned())
                    .filter(|s| !s.is_empty()),
                position: int(&p, "position")
                    .and_then(|n| i32::try_from(n).ok())
                    .unwrap_or(0),
                visible: boolean(&p, "visible"),
            };
            if let Some(e) = repo::check_plan(&input, ctx.config()).into_iter().next() {
                return Err(invalid(&e.path, e.message));
            }
            let mut tx = ctx.db().begin().await?;
            repo::save_plan(&mut tx, actor, &input).await?;
            tx.commit().await?;
            Ok(done("Plan saved.").then(Action::dismiss()))
        }
        "admin.product.save" => {
            let json = text(&p, "json");
            if json.len() > ctx.config().limits.shop.product_json_bytes {
                return Err(invalid(
                    "json",
                    format!(
                        "Up to {} bytes.",
                        ctx.config().limits.shop.product_json_bytes
                    ),
                ));
            }
            match repo::save_product(ctx.db(), &ctx.state.http, ctx.config(), actor, &json).await {
                Ok(s) if s.unchanged => {
                    Ok(ActionResult::ok().toast("Nothing changed.", Tone::Neutral))
                }
                Ok(s) => Ok(done(format!("Saved revision {} of {}.", s.n, s.sku)).then(
                    Action::navigate_as(
                        format!("/admin/products/{}", s.sku),
                        Presentation::Replace,
                    ),
                )),
                Err(SaveError::Invalid(errors)) => {
                    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
                    Err(invalid("json", lines.join("\n")))
                }
                Err(SaveError::Database(e)) => Err(e.into()),
            }
        }
        "admin.product.archive" => {
            let archived = boolean(&p, "archived");
            let changed = repo::set_archived(ctx.db(), actor, &text(&p, "sku"), archived).await?;
            if !changed {
                return Ok(ActionResult::ok().invalidate([key()]));
            }
            Ok(done(if archived {
                "Archived."
            } else {
                "Back on sale."
            }))
        }
        "admin.order.refund" => refund(ctx, user, &p).await,
        "admin.order.replay" => {
            let grant = id(&p, "grant_id")?;
            match flow::replay_line(ctx.db(), &user.to_string(), grant).await? {
                flow::Replayed::Refunded => {
                    return Err(refused(
                        "order_refunded",
                        "This order is refunded: its grants are not delivered again.",
                    ));
                }
                flow::Replayed::Ran(0) => {
                    return Err(refused(
                        "nothing_to_replay",
                        "This grant has no dead delivery to replay.",
                    ));
                }
                flow::Replayed::Ran(_) => {}
            }
            Ok(done("Replaying."))
        }
        "admin.orders.filter" => {
            let status = text(&p, "status");
            let status = if status == "any" {
                String::new()
            } else {
                status
            };
            let route = with_query(
                "/admin/orders",
                &[("status", &status), ("q", text(&p, "q").trim())],
            );
            Ok(ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace)))
        }
        "admin.accounts.find" => {
            let route = with_query("/admin/wallet/accounts", &[("q", text(&p, "q").trim())]);
            Ok(ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace)))
        }
        "admin.wallet.grant" => {
            let target = id(&p, "user_id")?;
            let amount =
                int(&p, "amount").ok_or_else(|| invalid("amount", "A whole number of coins."))?;
            let key_text = ctx
                .key
                .clone()
                .ok_or_else(|| ApiError::InvalidRequest("an Idempotency-Key is required".into()))?;
            let mut tx = ctx.db().begin().await?;
            let r = wallet::admin_grant(
                &mut tx,
                actor,
                target,
                amount,
                &text(&p, "memo"),
                &key_text,
                &ctx.config().limits.wallet,
            )
            .await;
            let c = match r {
                Ok(c) => c,
                Err(WalletError::Memo { max }) => {
                    return Err(invalid("memo", format!("1 to {max} characters.")));
                }
                Err(WalletError::Ledger(e)) => return Err(invalid("amount", e.to_string())),
                Err(WalletError::Database(e)) => return Err(e.into()),
                Err(e) => return Err(ApiError::Internal(e.into()).into()),
            };
            tx.commit().await?;
            Ok(done(format!(
                "Granted {}. New balance {}.",
                currency::format(COIN, amount),
                currency::format(COIN, c.balance_after)
            )))
        }
        "admin.voucher.create" => {
            let amount =
                int(&p, "amount").ok_or_else(|| invalid("amount", "A whole number of coins."))?;
            let max_redemptions = int(&p, "max_redemptions")
                .ok_or_else(|| invalid("max_redemptions", "A whole number."))?;
            let days = match text(&p, "days").trim() {
                "" => None,
                d => Some(
                    d.parse::<i64>()
                        .map_err(|_| invalid("days", "A whole number of days."))?,
                ),
            };
            let v = NewVoucher {
                code: Some(text(&p, "code")).filter(|c| !c.trim().is_empty()),
                amount,
                max_redemptions,
                days,
                note: text(&p, "note"),
            };
            match vouchers::create(
                ctx.db(),
                actor,
                &v,
                ctx.key.as_deref(),
                &ctx.config().limits.wallet,
            )
            .await
            {
                Ok(v) => Ok(
                    done(format!("Voucher {} created.", v.code.unwrap_or_default())).then(
                        Action::navigate_as(
                            format!("/admin/wallet/vouchers/{}", v.id),
                            Presentation::Replace,
                        ),
                    ),
                ),
                Err(VoucherError::Invalid { field, message }) => Err(invalid(field, message)),
                Err(VoucherError::CodeTaken) => {
                    Err(invalid("code", "A voucher with this code already exists."))
                }
                Err(VoucherError::Wallet(WalletError::IdempotencyConflict)) => Err(refused(
                    "idempotency_conflict",
                    "This request was already used for a different voucher.",
                )),
                Err(VoucherError::Wallet(WalletError::Database(e))) => Err(e.into()),
                Err(e) => Err(ApiError::Internal(e.into()).into()),
            }
        }
        "admin.voucher.disable" => {
            let v = id(&p, "id")?;
            vouchers::disable(ctx.db(), actor, v).await?;
            Ok(done("Voucher disabled."))
        }
        "admin.request.give" | "admin.request.decline" => {
            let amount = match action_id {
                "admin.request.give" => {
                    let offered = &ctx.config().coins.request_amounts;
                    Some(
                        int(&p, "amount")
                            .filter(|n| offered.contains(n))
                            .ok_or_else(|| invalid("amount", "Choose how many."))?,
                    )
                }
                _ => None,
            };
            requests::answer(
                ctx.db(),
                &ctx.state.publisher,
                ctx.config(),
                user,
                id(&p, "id")?,
                amount,
                &text(&p, "note"),
            )
            .await
            .map_err(crate::ui::coins::request_error)?;
            Ok(done(match amount {
                Some(n) => format!("Gave {}. They get an email.", currency::format(COIN, n)),
                None => "Answered. They get an email.".to_owned(),
            }))
        }
        _ => Err(ApiError::NotFound.into()),
    }
}

async fn refund(ctx: &Ctx, user: uuid::Uuid, p: &Params) -> Result<ActionResult, ActionError> {
    let order = id(p, "order_id")?;
    let o = crate::shop::order(ctx.db(), order)
        .await?
        .ok_or(ApiError::NotFound)?;
    let reason = Some(text(p, "reason").trim().to_owned())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "Refunded by the store".to_owned());
    if reason.chars().count() > ctx.config().limits.wallet.memo_chars {
        return Err(invalid(
            "reason",
            format!(
                "Up to {} characters.",
                ctx.config().limits.wallet.memo_chars
            ),
        ));
    }
    let publisher = &ctx.state.publisher;
    if o.is_coins() {
        let mut tx = ctx.db().begin().await?;
        let r = refunds::reverse_coins(&mut tx, publisher, ctx.config(), order, Some(user))
            .await
            .map_err(refund_error)?;
        crate::audit::record(
            &mut tx,
            Some(user),
            "order.reverse",
            serde_json::json!({ "order_id": order, "coins": r.coins, "reason": reason }),
        )
        .await?;
        tx.commit().await?;
        flow::skip_dead_issues(ctx.db(), &user.to_string(), order).await?;
        return Ok(done(format!(
            "Reversed: {} back to the buyer.",
            currency::format(COIN, r.coins)
        ))
        .invalidate([crate::ui::orders_key(), crate::ui::wallet_key()]));
    }
    let charges = {
        let mut conn = ctx.db().acquire().await?;
        refunds::refundable(&mut conn, order)
            .await
            .map_err(refund_error)?
    };
    // The charge refunded: the one named, else the first with something left.
    let charge = match text(p, "charge_id").trim() {
        "" => charges.first(),
        c => charges.iter().find(|x| x.id.to_string() == c),
    }
    .cloned()
    .ok_or_else(|| {
        invalid(
            "charge_id",
            "Choose a charge that still has something to refund.",
        )
    })?;
    let cur = charge.currency.clone();
    let left = charge.left();
    let amount = match text(p, "amount").trim() {
        "" => left,
        t => currency::parse(&cur, t)
            .filter(|a| *a >= 1)
            .ok_or_else(|| {
                invalid(
                    "amount",
                    format!("An amount in {}, like 4.50.", cur.to_uppercase()),
                )
            })?,
    };
    if amount > left {
        return Err(invalid(
            "amount",
            format!(
                "At most {} is left to refund.",
                currency::format(&cur, left)
            ),
        ));
    }
    // A refund moves money: the provider call must be idempotent, so the request needs its key.
    let client_key = ctx
        .key
        .clone()
        .ok_or_else(|| ApiError::InvalidRequest("an Idempotency-Key is required".into()))?;
    let key = format!("refund:{}:{client_key}", charge.id);
    let provider_ref = ctx
        .state
        .provider
        .refund(&RefundAsk {
            order_id: order,
            payment_ref: charge.provider_ref.as_deref(),
            amount,
            idempotency_key: &key,
        })
        .await
        .map_err(|e| refused("provider", e.to_string()))?;
    let req = RefundRequest {
        order,
        charge: Some(charge.id),
        amount: Some(amount),
        provider_ref,
        reason: reason.clone(),
        actor: Some(user),
        revoke: if boolean(p, "revoke") {
            Revoke::All
        } else {
            Revoke::IfFull
        },
    };
    let mut tx = ctx.db().begin().await?;
    let r = refunds::record(&mut tx, publisher, ctx.config(), &req)
        .await
        .map_err(refund_error)?;
    crate::audit::record(
        &mut tx,
        Some(user),
        "order.refund",
        serde_json::json!({ "order_id": order, "amount": amount, "currency": cur, "reason": reason,
                            "payment_id": r.payment_id }),
    )
    .await?;
    tx.commit().await?;
    if r.revoked_lines > 0 {
        flow::skip_dead_issues(ctx.db(), &user.to_string(), order).await?;
    }
    Ok(
        done(format!("Refunded {}.", currency::format(&cur, amount)))
            .invalidate([crate::ui::orders_key()]),
    )
}

fn refund_error(e: RefundError) -> ActionError {
    match e {
        RefundError::NotFound => ApiError::NotFound.into(),
        RefundError::TooMuch { max } => {
            invalid("amount", format!("At most {max} is left to refund."))
        }
        e @ (RefundError::NotRefundable(_) | RefundError::Nothing) => {
            refused("not_refundable", e.to_string())
        }
        RefundError::Database(e) => e.into(),
        RefundError::Bus(e) => e.into(),
    }
}
