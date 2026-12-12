//! `/wallet`: balance, voucher redemption and the paginated history (`docs/06-api.md` §3.1).
//! `/wallet?before={posting}` is the next page of the history list.

use baldosa_core::ledger::TransferKind;
use bui::{Screen, build::*};
use futures::future::BoxFuture;

use crate::{
    config::Config,
    error::ApiError,
    repo::ledger::{self, HistoryRow},
    ui::{RouteParams, UiCtx},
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
        Ok(screen(ctx.config(), &route, balance, &rows, next))
    })
}

/// The wallet for a member with `balance` and one page of history (pure: snapshot-tested).
pub fn screen(
    config: &Config,
    route: &str,
    balance: i64,
    rows: &[HistoryRow],
    next: Option<String>,
) -> Screen {
    Screen::push("wallet", route)
        .title("Wallet")
        .refresh_on([Key::wallet()])
        .body(ui![
            section(
                "Balance",
                ui![
                    coin_amount(balance).style(TextStyle::Title),
                    super::cms_copy(
                        "about-coins",
                        caption("Coins have no cash value. They can only be spent on tiles."),
                    ),
                ]
            ),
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
        ])
}
