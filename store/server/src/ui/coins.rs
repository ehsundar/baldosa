//! A member's coins inside an app (ADR-0066, store/docs/store.md §7): the balance, where the coins went, a code,
//! and asking for coins. The gateway mounts these in Baldosa (`coins_screens`, platform/caddy/snippets.caddy):
//! `/tiles/api/v1/ui/screens/coins…` and `…/ui/actions/coins.*` arrive as `/v1/mounts/tiles/…`. The routes in
//! the screens are the app's own, so `/new` and `/me/tiles` are Baldosa's.
//!
//! | Route | Shows |
//! |---|---|
//! | `/coins` | the balance, the two ways to more, and the history |
//! | `/coins/code[?code=]` | one field; a link fills it in |
//! | `/coins/added?code=` | what a code gave, for whoever redeemed it |
//! | `/coins/ask` | what it is for; or that a request is open |
//! | `/coins/asked` | thanks |
//!
//! | Action | Params | Does |
//! |---|---|---|
//! | `coins.redeem` | `code` | coins from a voucher |
//! | `coins.ask` | `reason` | a request a person answers ([`crate::wallet::requests`]) |

use std::collections::BTreeMap;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
};
use bui::{
    Action, ActionResult, Icon, Params, Presentation, Screen, TextStyle, TextTone, build::*, ui,
};
use time::OffsetDateTime;

use super::{Ctx, actions, text as param, wallet_key};
use crate::{
    app::AppState,
    auth::{MaybeViewer, Viewer},
    error::{ActionError, ApiError, invalid, refused},
    wallet::{
        self, WalletError,
        ledger::TransferKind,
        requests::{self, RequestError},
        vouchers::{self, VoucherError},
    },
};

/// The app these screens are shown in.
pub const HOST: &str = "tiles";
const ACTIONS: [&str; 2] = ["coins.redeem", "coins.ask"];
/// Squares in a full month, for "More days of light".
const MONTH: u32 = 30;
/// Baldosa's own places the screens lead to.
const NEW_TILE_ROUTE: &str = "/new";
const MY_TILES_ROUTE: &str = "/me/tiles";

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
}

/// The host app's permission: `tiles.coins.redeem`.
pub fn permission(action_id: &str) -> String {
    bui_server::permissions::for_action(HOST, action_id)
}

/// `GET /v1/mounts/tiles/ui/screens/coins`.
pub async fn get_home(
    state: State<AppState>,
    viewer: MaybeViewer,
    query: Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, viewer, Path(String::new()), query, headers).await
}

/// `GET /v1/mounts/tiles/ui/screens/coins/{*rest}`.
pub async fn get_screen(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(rest): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let ctx = Ctx {
        state,
        viewer,
        caps: caps.clone(),
        country: None,
        key: None,
        client_ip: None,
    };
    let code = query.get("code").map_or("", String::as_str);
    let screen = match rest.trim_matches('/') {
        "" => home(&ctx).await?,
        "code" => {
            ctx.signed_in()?;
            code_form(&ctx, code)
        }
        "added" => added(&ctx, code).await?,
        "ask" => ask_form(&ctx).await?,
        "asked" => {
            ctx.signed_in()?;
            asked()
        }
        _ => return Err(ApiError::NotFound),
    }
    .for_client(&caps);
    super::send_screen(&ctx, &headers, &screen)
}

/// `POST /v1/mounts/tiles/ui/actions/{action_id}`.
pub async fn post_action(
    state: State<AppState>,
    viewer: MaybeViewer,
    Path(action_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !exists(&action_id) {
        return Err(ApiError::NotFound);
    }
    let needs = permission(&action_id);
    super::perform(state.0, viewer.0, &action_id, &needs, &headers, body).await
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    let v = ctx.signed_in()?;
    match action_id {
        "coins.redeem" => redeem(ctx, v, &p).await,
        "coins.ask" => ask(ctx, v, &p).await,
        _ => Err(ApiError::NotFound.into()),
    }
}

/// "26 March".
fn long_day(t: OffsetDateTime) -> String {
    format!("{} {}", t.day(), t.month())
}

fn coin_count(n: i64) -> String {
    match n {
        1 => "1 coin".to_owned(),
        n => format!("{n} coins"),
    }
}

/// One line of "Where they went": what, when, and `+30` or `−30`.
fn history_row(h: wallet::HistoryRow) -> bui::Row {
    let kind = TransferKind::parse(&h.kind);
    let title = match (&h.voucher, &h.memo, kind) {
        (Some(code), _, _) => format!("Code {code}"),
        (None, Some(memo), _) => memo.clone(),
        (None, None, Some(TransferKind::Welcome)) => "Welcome to the wall".to_owned(),
        (None, None, Some(TransferKind::Voucher)) => "A code".to_owned(),
        (None, None, Some(TransferKind::Release)) => "Given back".to_owned(),
        (None, None, k) => k.map_or(h.kind.clone(), |k| k.label().to_owned()),
    };
    let sign = if h.amount < 0 { '\u{2212}' } else { '+' };
    row(title)
        .subtitle(long_day(h.created_at))
        .trailing_text(format!("{sign}{}", h.amount.unsigned_abs()))
}

async fn home(ctx: &Ctx) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let l = &ctx.config().limits.wallet;
    let (balance, history) = wallet::history(ctx.db(), v.user_id, l.history_shown).await?;
    let open = requests::open_of(ctx.db(), v.user_id).await?;
    let ask = match open {
        Some(r) => format!("You asked on {}", long_day(r.created_at)),
        None => "A real person reads it".to_owned(),
    };
    let rows = history.into_iter().map(history_row).collect();
    Ok(Screen::sheet("coins", "/coins")
        .title("Coins")
        .refresh_on([wallet_key()])
        .body(ui![
            coin_amount(balance).style(TextStyle::Title),
            text("One coin lights one tile for one day.").tone(TextTone::Secondary),
            group(ui![
                row("Enter a code")
                    .icon(Icon::Ticket)
                    .action(Action::navigate("/coins/code")),
                row("Ask for coins")
                    .icon(Icon::Mail)
                    .subtitle(ask)
                    .action(Action::navigate("/coins/ask")),
            ]),
            section(
                "Where they went",
                ui![list(rows).empty(empty_state("Nothing yet").icon(Icon::Coin))]
            ),
        ]))
}

const CODE_FORM: &str = "code";

fn code_form(ctx: &Ctx, code: &str) -> Screen {
    let chars = ctx.config().limits.wallet.voucher_code_chars;
    let mut field = text_field("code", "Code")
        .help("Capitals don\u{2019}t matter.")
        .autocapitalise(bui::Autocapitalise::Characters)
        .required()
        .max_len(u32::try_from(chars).unwrap_or(u32::MAX));
    // From a link: only what could be a code.
    if let Some(code) = vouchers::normalise(code, chars) {
        field = field.value(code);
    }
    Screen::sheet("coins_code", "/coins/code")
        .title("Enter a code")
        .body(ui![
            form(CODE_FORM, ui![field]).on_submit(Action::submit("coins.redeem"))
        ])
        .footer(ui![button(
            "Add coins",
            Action::submit_form("coins.redeem", CODE_FORM)
        )
        .primary()])
}

async fn redeem(ctx: &Ctx, v: &Viewer, p: &Params) -> Result<ActionResult, ActionError> {
    actions::check_redeem_limits(ctx, v.user_id)?;
    let mut tx = ctx.db().begin().await?;
    let limits = &ctx.config().limits.wallet;
    let r = match vouchers::redeem(&mut tx, v.user_id, &param(p, "code"), limits).await {
        Ok(r) => r,
        Err(e) => return Err(actions::voucher_error(e)),
    };
    tx.commit().await?;
    Ok(ActionResult::ok()
        .invalidate([wallet_key()])
        .then(Action::navigate_as(
            format!("/coins/added?code={}", r.code),
            Presentation::Replace,
        )))
}

async fn added(ctx: &Ctx, code: &str) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let chars = ctx.config().limits.wallet.voucher_code_chars;
    let code = vouchers::normalise(code, chars).ok_or(ApiError::NotFound)?;
    if !vouchers::redeemed_by(ctx.db(), &code, v.user_id).await? {
        return Err(ApiError::NotFound);
    }
    let balance = wallet::ledger::balance_of(ctx.db(), v.user_id).await?;
    let lit = u32::try_from(balance.max(0)).unwrap_or(u32::MAX).min(MONTH);
    Ok(
        Screen::sheet("coins_added", format!("/coins/added?code={code}"))
            .refresh_on([wallet_key()])
            .body(ui![
                text("More days of light").style(TextStyle::Title),
                text(format!(
                    "{code} worked. You now have {}.",
                    coin_count(balance)
                ))
                .tone(TextTone::Secondary),
                squares(coin_count(balance), 0, MONTH).added(lit),
            ])
            .footer(ui![
                button("Put up a picture", Action::navigate(NEW_TILE_ROUTE)).primary(),
                button("Keep a tile up longer", Action::navigate(MY_TILES_ROUTE)),
                button("Done", Action::dismiss()).style(bui::ButtonStyle::Plain),
            ]),
    )
}

const ASK_FORM: &str = "ask";

async fn ask_form(ctx: &Ctx) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let s = Screen::sheet("coins_ask", "/coins/ask")
        .title("Ask for coins")
        .refresh_on([wallet_key()]);
    if let Some(r) = requests::open_of(ctx.db(), v.user_id).await? {
        return Ok(s.body(ui![
            text(format!(
                "You asked on {}. You\u{2019}ll get an email with the answer.",
                long_day(r.created_at)
            )),
            text(r.reason).tone(TextTone::Secondary),
        ]));
    }
    let chars = ctx.config().limits.wallet.request_chars;
    Ok(s.body(ui![
        text(
            "Baldosa is run by one person who likes seeing new tiles. Say what you\u{2019}d put up."
        )
        .tone(TextTone::Secondary),
        form(
            ASK_FORM,
            ui![text_area("reason", "What\u{2019}s it for?")
                .lines(4)
                .required()
                .max_len(u32::try_from(chars).unwrap_or(u32::MAX))]
        )
        .on_submit(Action::submit("coins.ask")),
    ])
    .footer(ui![button(
        "Send",
        Action::submit_form("coins.ask", ASK_FORM)
    )
    .primary()]))
}

async fn ask(ctx: &Ctx, v: &Viewer, p: &Params) -> Result<ActionResult, ActionError> {
    let r = requests::ask(
        ctx.db(),
        &ctx.state.publisher,
        ctx.config(),
        HOST,
        v.user_id,
        &param(p, "reason"),
    )
    .await;
    match r {
        Ok(_) => Ok(ActionResult::ok()
            .invalidate([wallet_key()])
            .then(Action::navigate_as("/coins/asked", Presentation::Replace))),
        Err(RequestError::Reason { max }) => Err(invalid(
            "reason",
            format!("Say what it is for, in up to {max} characters."),
        )),
        Err(RequestError::AlreadyOpen) => Err(refused(
            "already_asked",
            "You have asked already. You\u{2019}ll get an email with the answer.",
        )),
        Err(RequestError::TooMany) => Err(refused(
            "rate_limited",
            "You have asked a few times lately. Please wait a few days.",
        )),
        Err(e) => Err(request_error(e)),
    }
}

/// Failures that are nobody's typing.
pub fn request_error(e: RequestError) -> ActionError {
    match e {
        RequestError::Wallet(WalletError::Database(e)) => e.into(),
        RequestError::Bus(bus::Error::Database(e)) => e.into(),
        RequestError::NotFound => ApiError::NotFound.into(),
        RequestError::Answered => refused("answered", "This request has been answered already."),
        RequestError::Wallet(WalletError::Memo { max }) => {
            invalid("note", format!("Up to {max} characters, on one line."))
        }
        RequestError::Wallet(WalletError::Ledger(e)) => invalid("amount", e.to_string()),
        e => ApiError::Internal(e.into()).into(),
    }
}

fn asked() -> Screen {
    Screen::sheet("coins_asked", "/coins/asked")
        .body(ui![
            text("Sent, thank you").style(TextStyle::Title),
            text("You\u{2019}ll get an email with the answer, usually within a day.")
                .tone(TextTone::Secondary),
        ])
        .footer(ui![button("Back to the wall", Action::dismiss()).primary()])
}

/// For the voucher errors shown under the field.
pub fn voucher_words(e: &VoucherError) -> Option<String> {
    Some(match e {
        VoucherError::UnknownCode => {
            "We don\u{2019}t know this code. Check the spelling.".to_owned()
        }
        VoucherError::AlreadyRedeemed => "You\u{2019}ve already used this code.".to_owned(),
        VoucherError::Ended(Some(at)) => format!("This code ended on {}.", long_day(*at)),
        VoucherError::Ended(None) => "This code has ended.".to_owned(),
        VoucherError::UsedUp => "All of these have been used.".to_owned(),
        _ => return None,
    })
}
