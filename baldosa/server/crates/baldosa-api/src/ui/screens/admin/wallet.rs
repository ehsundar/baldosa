//! `/admin/wallet`: the platform wallet as Baldosa sees it (ADR-0026, `docs/19-admin.md`): which
//! ledger is in use, holds by state, and the **attention list**: holds of rentals that could not be
//! captured (released by the store first, unknown to it, or out of attempts). Each needs a decision
//! (charge again, grant, cancel the rental) and is then resolved with `admin.wallet.resolve`.

use bui::{Screen, build::*};
use futures::future::BoxFuture;

use crate::{
    config::WalletMode,
    error::ApiError,
    repo::wallet::{self as repo, AttentionRow},
    ui::{RouteParams, UiCtx, screens::short_date},
};

use super::area_key;

/// The `admin.wallet.resolve` parameter.
pub const ATTENTION_ID: &str = "attention_id";

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let db = &ctx.state.db;
        let limit = i64::from(ctx.config().limits.api.list_page_size);
        let open = repo::open_attention(db, limit).await?;
        let counts = repo::counts(db).await?;
        Ok(screen(
            ctx.config().store.wallet,
            &counts,
            &open,
            &config_problems(ctx.config()),
        ))
    })
}

/// What the admin should see about the store's settings: the link's problems once a secret is set
/// (an empty one just means "off"), and the wallet's in `store` mode.
pub fn config_problems(config: &crate::config::Config) -> Vec<String> {
    let mut out = Vec::new();
    if config.store.enabled() {
        out.extend(config.store_problems().link);
    }
    for p in config.wallet_problems() {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn reason_text(reason: &str) -> &'static str {
    match reason {
        "hold_released" => "The store released the hold before Baldosa captured it",
        "hold_unknown" => "The store does not know the hold",
        _ => "Every capture attempt failed",
    }
}

fn attention_card(a: &AttentionRow) -> Component {
    let what = if a.purpose == "rent" {
        "Rental"
    } else {
        "Renewal"
    };
    let mut detail = format!(
        "{} · {} · user {} · rental {}",
        short_date(a.created_at),
        reason_text(&a.reason),
        a.user_id,
        a.rental_id
    );
    if !a.detail.is_empty() {
        detail.push_str(&format!(" · {}", a.detail));
    }
    card(ui![
        text(format!("{what} · {} coins not collected", a.amount)).style(TextStyle::Headline),
        caption(detail),
        button(
            "Resolve",
            Action::call("admin.wallet.resolve").param(ATTENTION_ID, a.id.to_string()),
        )
        .icon(Icon::Check)
        .confirm(confirm("Mark as resolved?", "Resolve", "Cancel").message(
            "Do this after deciding: charge the member again, grant, or cancel the rental.",
        ),),
    ])
    .into()
}

/// The wallet overview (pure: snapshot-tested).
pub fn screen(
    mode: WalletMode,
    counts: &[(String, i64)],
    open: &[AttentionRow],
    problems: &[String],
) -> Screen {
    let mode_text = match mode {
        WalletMode::Local => "Baldosa's own ledger (local)",
        WalletMode::Store => "The platform wallet in the store",
    };
    let count = |s: &str| counts.iter().find(|(k, _)| k == s).map_or(0, |(_, n)| *n);
    let attention: Vec<Component> = if open.is_empty() {
        ui![empty_state("Nothing needs attention")
            .icon(Icon::Check)
            .message("Every rental paid from the wallet was collected.")]
    } else {
        open.iter().map(attention_card).collect()
    };
    let mut body: Vec<Component> = Vec::new();
    if !problems.is_empty() {
        body.push(
            section(
                "Configuration problems",
                problems.iter().map(|p| caption(p.clone()).into()).collect(),
            )
            .footer(
                "Baldosa keeps running; only what needs these settings fails until they are fixed \
                 and Baldosa restarts.",
            )
            .into(),
        );
    }
    Screen::push("admin_wallet", "/admin/wallet")
        .title("Wallet")
        .refresh_on([area_key("wallet")])
        .body(body.into_iter().chain(ui![
            key_value([
                ("Coins are paid from".to_owned(), DisplayValue::text(mode_text)),
                (
                    "Holds awaiting capture".to_owned(),
                    DisplayValue::text(count("held").to_string()),
                ),
                (
                    "Holds captured".to_owned(),
                    DisplayValue::text(count("captured").to_string()),
                ),
                (
                    "Holds lost".to_owned(),
                    DisplayValue::text(count("lost").to_string()),
                ),
            ]),
            section("Needs attention", attention)
            .footer(
                "A rental whose coins could not be collected stays on the wall. Its capture is also \
                 a dead letter in the bus screens.",
            ),
        ]).collect::<Vec<_>>())
}
