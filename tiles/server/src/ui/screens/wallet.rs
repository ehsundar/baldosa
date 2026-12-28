//! `/wallet`: the member's balance in the platform wallet (ADR-0026), their passes from the store, and
//! a link to the store's wallet (`{store.public_path}/wallet`) for the coin history and vouchers
//! (`tiles/docs/api.md` §3.1).
//!
//! "Buy passes" and "Open wallet" link to the store and are offered to web clients only: the iOS app
//! shows no buy buttons (App Store rules on digital goods, `store/docs/store.md` §1).

use bui::{Capabilities, Platform, Screen, build::*};
use futures::future::BoxFuture;
use tiles_core::passes::{PassKind, day_count};

use crate::{
    config::Config,
    error::ApiError,
    passes::{self, PassBalance},
    ui::{RouteParams, UiCtx},
};

/// The store's page selling Baldosa's passes, returning to `return_route` (a Baldosa route such as
/// `/wallet`): `{origin}{store.public_path}/plans/{store.plan_slug}?return={web path}{return_route}`.
/// Only for web clients, and only when the web app is served over `https` (BUI opens no other URL).
pub fn buy_passes_url(config: &Config, caps: &Capabilities, return_route: &str) -> Option<String> {
    if !config.store.offer_passes || !config.store_listener_enabled() {
        return None;
    }
    let (host, web_path) = web_origin(config, caps)?;
    Some(format!(
        "https://{host}{}/plans/{}?return={web_path}{return_route}",
        config.store.public_path, config.store.plan_slug
    ))
}

/// The web app's `https` host and path, for web clients only.
fn web_origin(config: &Config, caps: &Capabilities) -> Option<(String, String)> {
    if caps.client.as_ref().map(|c| &c.platform) != Some(&Platform::Web) {
        return None;
    }
    let base = config.public.web_base_url.strip_prefix("https://")?;
    let (host, path) = base.split_once('/').unwrap_or((base, ""));
    let web_path = if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    };
    Some((host.to_owned(), web_path))
}

/// The store's wallet page (balance, history, vouchers), for web clients on an `https` origin:
/// `https://{host}{store.public_path}/wallet`.
pub fn store_wallet_url(config: &Config, caps: &Capabilities) -> Option<String> {
    if !config.store_listener_enabled() {
        return None;
    }
    let (host, _) = web_origin(config, caps)?;
    Some(format!("https://{host}{}/wallet", config.store.public_path))
}

/// "Your passes": one row per kind and length, then "Buy passes" when `buy` is given.
pub fn passes_section(passes: &[PassBalance], buy: Option<&str>) -> Option<Component> {
    if passes.is_empty() && buy.is_none() {
        return None;
    }
    let rows = passes
        .iter()
        .map(|b| {
            row(format!("{} · {}", b.kind.name(), day_count(b.days)))
                .icon(match b.kind {
                    PassKind::Tile => Icon::Grid,
                    PassKind::Renewal => Icon::Refresh,
                })
                .subtitle(b.kind.line(b.days))
                .trailing_text(format!("{} left", b.available))
        })
        .collect();
    let mut children: Vec<Component> = vec![
        list(rows)
            .empty(
                empty_state("No passes yet")
                    .icon(Icon::Ticket)
                    .message("Passes buy or extend a tile without coins."),
            )
            .into(),
    ];
    if let Some(url) = buy {
        children.push(
            button("Buy passes", Action::open_url_trusted(url))
                .icon(Icon::Ticket)
                .into(),
        );
    }
    Some(section("Your passes", children).into())
}

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let db = &ctx.state.db;
        let balance = match ctx.state.wallet.balance(user.user_id).await {
            Ok(b) => Some(b),
            Err(e) => {
                tracing::warn!(error = %e, "wallet balance unavailable");
                None
            }
        };
        let passes = passes::balances(db, user.user_id).await?;
        let buy = buy_passes_url(ctx.config(), &ctx.caps, "/wallet");
        let wallet_url = store_wallet_url(ctx.config(), &ctx.caps);
        Ok(screen(
            balance,
            &Passes {
                held: &passes,
                buy: buy.as_deref(),
            },
            wallet_url.as_deref(),
        ))
    })
}

/// The member's passes and where to buy more (web clients only).
#[derive(Debug, Clone, Copy, Default)]
pub struct Passes<'a> {
    pub held: &'a [PassBalance],
    pub buy: Option<&'a str>,
}

/// The wallet (pure: snapshot-tested): the platform wallet's balance (`None` when it cannot be read
/// right now), the member's passes, and a link to the store's wallet for the coin history and vouchers
/// (`wallet_url`, web clients only).
pub fn screen(balance: Option<i64>, passes: &Passes<'_>, wallet_url: Option<&str>) -> Screen {
    let amount: Component = match balance {
        Some(b) => coin_amount(b).style(TextStyle::Title).into(),
        None => caption("Your balance can't be shown right now. Try again shortly.").into(),
    };
    let mut body: Vec<Component> = vec![
        section(
            "Balance",
            ui![
                amount,
                super::cms_copy(
                    "about-coins",
                    caption("Coins have no cash value. They can only be spent on tiles."),
                ),
            ],
        )
        .into(),
    ];
    body.extend(passes_section(passes.held, passes.buy));
    let mut coins: Vec<Component> = Vec::new();
    match wallet_url {
        Some(url) => {
            coins.push(
                caption("Your coin history and voucher codes are in your wallet in the store.")
                    .into(),
            );
            coins.push(
                button("Open wallet", Action::open_url_trusted(url))
                    .icon(Icon::Coin)
                    .into(),
            );
        }
        None => coins.push(
            caption("Your coin history and voucher codes are in your wallet on the web.").into(),
        ),
    }
    body.push(section("History and vouchers", coins).into());
    Screen::push("wallet", "/wallet")
        .title("Wallet")
        .refresh_on([Key::wallet()])
        .body(body)
}
