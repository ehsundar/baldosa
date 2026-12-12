//! `/wallet`: balance, the member's passes from the store, voucher redemption and the paginated
//! history (`docs/06-api.md` §3.1). `/wallet?before={posting}` is the next page of the history list.
//!
//! "Buy passes" links to the store's plan page and is offered to web clients only: the iOS app shows
//! no buy buttons (App Store rules on digital goods, `docs/20-store.md` §1).
//!
//! With `store.wallet = "store"` (ADR-0026) the balance comes from the platform wallet, and the coin
//! history and voucher redemption live in the store's wallet (`{store.public_path}/wallet`, linked
//! for web clients): [`store_screen`].

use baldosa_core::{
    ledger::TransferKind,
    passes::{PassKind, day_count},
};
use bui::{Capabilities, Platform, Screen, build::*};
use futures::future::BoxFuture;

use crate::{
    config::Config,
    error::ApiError,
    passes::{self, PassBalance},
    repo::ledger::{self, HistoryRow},
    ui::{RouteParams, UiCtx},
    wallet::{self as coins_wallet, Wallet},
};

use super::{cursor, short_date, split_page};

/// Id of the redeem form and its input.
pub const REDEEM_FORM: &str = "redeem";
pub const CODE: &str = "code";
/// Id of the paginated history list.
pub const HISTORY_LIST: &str = "history";

/// The voucher form; `voucher.redeem` checks submissions with it (`Form::check`).
pub fn redeem_form(config: &Config) -> Form {
    form(
        REDEEM_FORM,
        ui![text_field(CODE, "Voucher code")
            .placeholder("SOL-TEJA-4821")
            .autocapitalise(Autocapitalise::Characters)
            .required()
            .max_len(config.limits.coins.voucher_code_max)],
    )
    .on_submit(Action::submit("voucher.redeem"))
}

/// The store's page selling Baldosa's passes, returning to `return_route` (a Baldosa route such as
/// `/wallet`): `{origin}{store.public_path}/plans/{store.plan_slug}?return={web path}{return_route}`.
/// Only for web clients, and only when the web app is served over `https` (BUI opens no other URL).
pub fn buy_passes_url(config: &Config, caps: &Capabilities, return_route: &str) -> Option<String> {
    if !config.store_listener_enabled() {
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

/// One history line: what happened, when, and the signed amount.
pub fn history_row(r: &HistoryRow) -> Row {
    let kind = TransferKind::parse(&r.kind);
    let (title, icon) = match kind {
        Some(TransferKind::Welcome) => ("Welcome bonus".to_owned(), Icon::Gift),
        Some(TransferKind::Grant) => ("Gift".to_owned(), Icon::Gift),
        Some(TransferKind::Voucher) => (
            r.voucher_code
                .as_ref()
                .map_or_else(|| "Voucher".to_owned(), |c| format!("Voucher {c}")),
            Icon::Ticket,
        ),
        Some(TransferKind::Rent) => ("Tile purchase".to_owned(), Icon::Grid),
        Some(TransferKind::Refund) => ("Refund".to_owned(), Icon::Refresh),
        None => ("Coins".to_owned(), Icon::Coin),
    };
    let when = short_date(r.created_at);
    let subtitle = match &r.memo {
        Some(memo) => format!("{when} · {memo}"),
        None => when,
    };
    row(title)
        .icon(icon)
        .subtitle(subtitle)
        .trailing_value(DisplayValue::coins(r.amount))
}

/// The history list with its next page.
pub fn history_list(rows: &[HistoryRow], next: Option<String>, empty_message: &str) -> List {
    let mut l = list(rows.iter().map(history_row).collect())
        .id(HISTORY_LIST)
        .empty(
            empty_state("No coins yet")
                .icon(Icon::Coin)
                .message(empty_message),
        );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    l
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        if let Wallet::Store(_) = &ctx.state.wallet {
            let db = &ctx.state.db;
            let balance = match coins_wallet::balance(db, &ctx.state.wallet, user.user_id).await {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!(error = %e, "wallet balance unavailable");
                    None
                }
            };
            let passes = passes::balances(db, user.user_id).await?;
            let buy = buy_passes_url(ctx.config(), &ctx.caps, "/wallet");
            let wallet_url = store_wallet_url(ctx.config(), &ctx.caps);
            return Ok(store_screen(
                balance,
                &Passes {
                    held: &passes,
                    buy: buy.as_deref(),
                },
                wallet_url.as_deref(),
            ));
        }
        let before = cursor::<i64>(p)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let db = &ctx.state.db;
        let (balance, rows) = match ledger::member_account(db, user.user_id).await? {
            Some((account, balance)) => (
                balance,
                ledger::history(db, account, before, page as i64 + 1).await?,
            ),
            None => (0, Vec::new()),
        };
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| {
                rows.last()
                    .map(|r| format!("/wallet?before={}", r.posting_id))
            })
            .flatten();
        let route = before.map_or_else(|| "/wallet".to_owned(), |b| format!("/wallet?before={b}"));
        let passes = passes::balances(db, user.user_id).await?;
        let buy = buy_passes_url(ctx.config(), &ctx.caps, "/wallet");
        Ok(screen(
            ctx.config(),
            &route,
            balance,
            &Passes {
                held: &passes,
                buy: buy.as_deref(),
            },
            &rows,
            next,
        ))
    })
}

/// The member's passes and where to buy more (web clients only).
#[derive(Debug, Clone, Copy, Default)]
pub struct Passes<'a> {
    pub held: &'a [PassBalance],
    pub buy: Option<&'a str>,
}

/// The wallet for a member with `balance`, their passes and one page of history (pure:
/// snapshot-tested).
pub fn screen(
    config: &Config,
    route: &str,
    balance: i64,
    passes: &Passes<'_>,
    rows: &[HistoryRow],
    next: Option<String>,
) -> Screen {
    let mut body: Vec<Component> = vec![
        section(
            "Balance",
            ui![
                coin_amount(balance).style(TextStyle::Title),
                super::cms_copy(
                    "about-coins",
                    caption("Coins have no cash value. They can only be spent on tiles."),
                ),
            ],
        )
        .into(),
    ];
    body.extend(passes_section(passes.held, passes.buy));
    body.extend(ui![
        section(
            "Redeem a voucher",
            ui![
                redeem_form(config),
                button("Redeem", Action::submit_form("voucher.redeem", REDEEM_FORM))
                    .primary()
                    .icon(Icon::Ticket),
            ]
        ),
        section(
            "History",
            ui![history_list(
                rows,
                next,
                "Redeem a voucher code to get your first coins."
            )]
        ),
    ]);
    Screen::push("wallet", route)
        .title("Wallet")
        .refresh_on([Key::wallet()])
        .body(body)
}

/// The wallet in `store` mode (pure: snapshot-tested): the platform wallet's balance (`None` when it
/// cannot be read right now), the member's passes, and a link to the store's wallet for the coin
/// history and vouchers (`wallet_url`, web clients only).
pub fn store_screen(balance: Option<i64>, passes: &Passes<'_>, wallet_url: Option<&str>) -> Screen {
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
