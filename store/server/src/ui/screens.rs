//! The store's screens (store/docs/store.md §8).
//!
//! | Route | Who | Shows |
//! |---|---|---|
//! | `/` | everyone | plans, each with its headline products |
//! | `/plans/{slug}` | everyone | the plan's products |
//! | `/products/{sku}` | everyone | one product: what it grants, prices; **Pay** (web only) |
//! | `/orders`, `/orders/{id}` | member | order history; one order with its grants and invoices |
//! | `/invoices/{id}` | member (own) or admin | a printable invoice |
//! | `/wallet` | member | balance, coin history, redeem a voucher |
//! | `/checkout/dev/{order}` | member, dev provider only | Pay / Fail |
//!
//! Plan and product links may carry `?return=/<app path>`: the store passes it to the order, whose page
//! then offers a way back.

use std::collections::BTreeMap;

use bui::{
    Action, ChoiceStyle, Component, DisplayValue, Icon, Screen, TextStyle, TextTone, Tone,
    build::*, ui,
};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Ctx, orders_key, origin, rfc3339, wallet_key, when};
use crate::{
    catalogue::repo::{self, Product},
    config::ProviderKind,
    currency::{self, COIN},
    error::ApiError,
    shop::{self, Line, Order, check_return_path, invoices, provider::dev_route},
    subscribers::Registry,
    wallet::{self, ledger},
};

pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let uuid = |s: &str| s.parse::<Uuid>().map_err(|_| ApiError::NotFound);
    let back = return_path(ctx, query);
    match segments.as_slice() {
        [""] => home(ctx, back.as_deref()).await,
        ["plans", slug] => plan(ctx, slug, back.as_deref()).await,
        ["products", sku] => product(ctx, sku, query, back.as_deref()).await,
        ["orders"] => orders(ctx).await,
        ["orders", id] => order(ctx, uuid(id)?).await,
        ["invoices", id] => invoice(ctx, uuid(id)?).await,
        ["wallet"] => wallet(ctx).await,
        ["checkout", "dev", id] => dev_checkout(ctx, uuid(id)?).await,
        _ => Err(ApiError::NotFound),
    }
}

/// The `return` query parameter when it is one of our paths (anything else is ignored).
fn return_path(ctx: &Ctx, query: &BTreeMap<String, String>) -> Option<String> {
    check_return_path(
        query.get("return").map(String::as_str),
        ctx.config().limits.shop.return_path_chars,
    )
    .ok()
    .flatten()
}

fn with_return(route: String, back: Option<&str>) -> String {
    match back {
        Some(b) => format!("{route}?return={b}"),
        None => route,
    }
}

/// The order's state for people.
pub fn order_badge(status: &str) -> bui::Badge {
    match status {
        "pending" => badge("Awaiting payment", Tone::Info),
        "paid" => badge("Paid", Tone::Info),
        "fulfilled" => badge("Delivered", Tone::Positive),
        "attention" => badge("Needs attention", Tone::Warning),
        "failed" => badge("Payment failed", Tone::Danger),
        "expired" => badge("Expired", Tone::Neutral),
        "refunded" => badge("Refunded", Tone::Neutral),
        "partly_refunded" => badge("Partly refunded", Tone::Neutral),
        other => badge(other, Tone::Neutral),
    }
}

/// A grant line's state for people.
pub fn line_badge(status: &str) -> bui::Badge {
    match status {
        "pending" => badge("On its way", Tone::Info),
        "applied" => badge("Delivered", Tone::Positive),
        "rejected" => badge("Refused", Tone::Danger),
        "dead" => badge("Stuck", Tone::Warning),
        "revoking" => badge("Taking back", Tone::Info),
        "revoked" => badge("Taken back", Tone::Neutral),
        "not_revocable" => badge("Already used", Tone::Neutral),
        other => badge(other, Tone::Neutral),
    }
}

/// [`line_badge`] on an order in `order_status`: nothing is on its way before it is paid for, nor after the
/// payment failed or ran out.
pub fn order_line_badge(order_status: &str, line_status: &str) -> Option<bui::Badge> {
    let unpaid = matches!(order_status, "pending" | "failed" | "expired");
    (!(unpaid && line_status == "pending")).then(|| line_badge(line_status))
}

/// Why `p` cannot be bought now, if it cannot.
pub fn unavailable(p: &Product, registry: &Registry, now: OffsetDateTime) -> Option<String> {
    if p.archived {
        return Some("This product is no longer sold.".into());
    }
    if !p.plan_visible {
        return Some("Its plan is hidden.".into());
    }
    if !p.revision.on_sale_at(now) {
        return Some("This product is not on sale right now.".into());
    }
    registry
        .all_sellable(p.revision.grants.iter().map(|g| g.kind.as_str()))
        .err()
        .map(|_| "This product is not available right now. Please try again later.".into())
}

/// The prices people can pay in money: the product's, in `[payments] currencies`, in the admin's order.
fn money_prices<'a>(ctx: &Ctx, p: &'a Product) -> Vec<&'a crate::catalogue::Price> {
    let allowed = &ctx.config().payments.currencies;
    p.revision
        .prices
        .iter()
        .filter(|pr| currency::is_money(&pr.currency) && allowed.contains(&pr.currency))
        .collect()
}

/// The currency to preselect: `wanted`, the country's, the default, or the first offered.
fn preselected(
    ctx: &Ctx,
    offered: &[&crate::catalogue::Price],
    wanted: Option<&str>,
) -> Option<String> {
    let has = |c: &str| offered.iter().any(|p| p.currency == c);
    let pay = &ctx.config().payments;
    let country = ctx
        .country
        .as_ref()
        .and_then(|c| pay.country_currency.get(c));
    [
        wanted,
        country.map(String::as_str),
        Some(pay.default_currency.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|c| has(c))
    .map(str::to_owned)
    .or_else(|| offered.first().map(|p| p.currency.clone()))
}

/// "4.00 USD · 3.80 EUR · 20 coins".
fn price_line(p: &Product) -> String {
    p.revision
        .prices
        .iter()
        .map(|pr| currency::format(&pr.currency, pr.amount))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn product_row(p: &Product, back: Option<&str>) -> bui::Row {
    row(p.revision.name.clone())
        .subtitle(price_line(p))
        .action(Action::navigate(with_return(
            format!("/products/{}", p.sku),
            back,
        )))
}

async fn home(ctx: &Ctx, back: Option<&str>) -> Result<Screen, ApiError> {
    let shown = ctx.config().limits.shop.home_products_per_plan;
    let mut body: Vec<Component> = Vec::new();
    for plan in repo::plans(ctx.db(), false).await? {
        let products = repo::products_of_plan(ctx.db(), plan.id, false).await?;
        let more = products.len() > shown;
        let mut rows: Vec<bui::Row> = products
            .iter()
            .take(shown)
            .map(|p| product_row(p, back))
            .collect();
        let route = with_return(format!("/plans/{}", plan.slug), back);
        if more || rows.is_empty() {
            rows.push(
                row("See all")
                    .icon(Icon::ChevronRight)
                    .action(Action::navigate(route.clone())),
            );
        }
        let mut s = section(plan.name.clone(), ui![list(rows)]);
        if !plan.description.is_empty() {
            s = s.footer(plan.description.clone());
        }
        body.push(s.into());
    }
    if body.is_empty() {
        body.push(
            empty_state("Nothing for sale yet")
                .icon(Icon::Tag)
                .message("Your coins and voucher codes are in your wallet.")
                .button(button("Open wallet", Action::navigate("/wallet")).icon(Icon::Wallet))
                .into(),
        );
    }
    Ok(Screen::root("store_home", "/").title("Store").body(body))
}

async fn plan(ctx: &Ctx, slug: &str, back: Option<&str>) -> Result<Screen, ApiError> {
    let plan = repo::plan(ctx.db(), slug)
        .await?
        .filter(|p| p.visible)
        .ok_or(ApiError::NotFound)?;
    let products = repo::products_of_plan(ctx.db(), plan.id, false).await?;
    let rows = products.iter().map(|p| product_row(p, back)).collect();
    let mut body: Vec<Component> = Vec::new();
    if !plan.description.is_empty() {
        body.push(
            text(plan.description.clone())
                .tone(TextTone::Secondary)
                .into(),
        );
    }
    if let Some(f) = &plan.cms_fragment {
        body.push(embed(format!("/pages/{f}"), text(plan.name.clone())).into());
    }
    body.push(
        list(rows)
            .empty(empty_state("Nothing for sale here yet").icon(Icon::Tag))
            .into(),
    );
    Ok(Screen::push(
        "store_plan",
        with_return(format!("/plans/{}", plan.slug), back),
    )
    .title(plan.name)
    .body(body))
}

/// What a revision grants, one row per grant.
pub fn grant_rows(p: &Product) -> Vec<bui::Row> {
    p.revision
        .displays
        .iter()
        .map(|d| {
            let r = row(d.title.clone()).icon(Icon::Gift);
            if d.lines.is_empty() {
                r
            } else {
                r.subtitle(d.lines.join("\n"))
            }
        })
        .collect()
}

async fn product(
    ctx: &Ctx,
    sku: &str,
    query: &BTreeMap<String, String>,
    back: Option<&str>,
) -> Result<Screen, ApiError> {
    let p = repo::product(ctx.db(), sku)
        .await?
        .filter(|p| !p.archived && p.plan_visible)
        .ok_or(ApiError::NotFound)?;
    let registry = Registry::load(ctx.db()).await?;
    let mut body: Vec<Component> = Vec::new();
    if !p.revision.description.is_empty() {
        body.push(text(p.revision.description.clone()).into());
    }
    body.push(section("What you get", ui![list(grant_rows(&p))]).into());
    let route = with_return(format!("/products/{}", p.sku), back);
    let screen = Screen::push("store_product", route).title(p.revision.name.clone());
    if let Some(why) = unavailable(&p, &registry, OffsetDateTime::now_utc()) {
        body.push(banner(Tone::Warning, why).into());
        return Ok(screen.body(body));
    }
    if !ctx.can_buy() {
        body.push(
            text(format!("Prices: {}", price_line(&p)))
                .style(TextStyle::Callout)
                .into(),
        );
        body.push(
            text("Buying is available on the web, at baldosa.app/store.")
                .tone(TextTone::Secondary)
                .into(),
        );
        return Ok(screen.body(body));
    }
    let Some(viewer) = ctx.viewer.as_ref() else {
        body.push(
            text(format!("Prices: {}", price_line(&p)))
                .style(TextStyle::Callout)
                .into(),
        );
        body.push(
            button("Sign in to buy", Action::sign_in(None))
                .primary()
                .into(),
        );
        return Ok(screen.body(body));
    };
    let money = if ctx.config().payments_available() {
        money_prices(ctx, &p)
    } else {
        if !money_prices(ctx, &p).is_empty() {
            body.push(
                banner(
                    Tone::Warning,
                    "Paying with money is unavailable right now. Please try again later.",
                )
                .into(),
            );
        }
        Vec::new()
    };
    if let Some(selected) = preselected(ctx, &money, query.get("currency").map(String::as_str)) {
        let options = money
            .iter()
            .map(|pr| {
                option(
                    pr.currency.clone(),
                    currency::format(&pr.currency, pr.amount),
                )
            })
            .collect();
        let mut fields: Vec<Component> = ui![
            hidden("sku", p.sku.clone()),
            choice("currency", "Price", options)
                .style(if money.len() > 3 {
                    ChoiceStyle::Menu
                } else {
                    ChoiceStyle::Segmented
                })
                .value(selected)
                .required(),
            toggle(
                "consent",
                "Deliver it now. I understand that I lose my right to withdraw once it is delivered.",
                false
            ),
        ];
        if let Some(b) = back {
            fields.push(hidden("return", b.to_owned()).into());
        }
        fields.push(
            button("Pay", Action::submit("shop.checkout"))
                .primary()
                .icon(Icon::Lock)
                .into(),
        );
        body.push(
            section(
                "Pay with money",
                ui![form("checkout", fields).on_submit(Action::submit("shop.checkout"))],
            )
            .into(),
        );
    }
    if let Some(coins) = p.revision.price(COIN) {
        let balance = ledger::balance_of(ctx.db(), viewer.user_id).await?;
        let mut pay = Action::call("shop.buy_with_coins").param("sku", p.sku.clone());
        if let Some(b) = back {
            pay = pay.param("return", b.to_owned());
        }
        let mut b = button(format!("Pay {}", currency::format(COIN, coins)), pay)
            .icon(Icon::Coin)
            .confirm(
                confirm(
                    format!("Pay {}?", currency::format(COIN, coins)),
                    "Pay",
                    "Cancel",
                )
                .message("It is delivered at once."),
            );
        if balance < coins {
            b = b.disabled();
        }
        body.push(
            section(
                "Pay with coins",
                ui![
                    key_value([("Your balance".to_owned(), DisplayValue::coins(balance))]),
                    b,
                ],
            )
            .into(),
        );
    }
    Ok(screen.body(body))
}

async fn orders(ctx: &Ctx) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let limit = ctx.config().limits.shop.orders_page_size;
    let rows = shop::orders_of(ctx.db(), v.user_id, limit)
        .await?
        .into_iter()
        .map(|o| {
            row(o.product_name.clone())
                .subtitle(format!("{} · {}", o.price(), shop::short(o.id)))
                .badge(order_badge(&o.status))
                .action(Action::navigate(format!("/orders/{}", o.id)))
        })
        .collect();
    Ok(Screen::root("store_orders", "/orders")
        .title("Orders")
        .refresh_on([orders_key()])
        .body(ui![list(rows).empty(
            empty_state("No orders yet")
                .icon(Icon::Inbox)
                .button(button("Browse the store", Action::navigate("/")))
        )]))
}

/// The order's facts.
pub fn order_facts(o: &Order) -> bui::KeyValue {
    let mut kv = vec![
        ("Order".to_owned(), DisplayValue::text(shop::short(o.id))),
        ("Price".to_owned(), DisplayValue::text(o.price())),
        ("Ordered".to_owned(), when(o.created_at)),
    ];
    if let Some(t) = o.paid_at {
        kv.push(("Paid".to_owned(), when(t)));
    }
    if let Some(t) = o.fulfilled_at {
        kv.push(("Delivered".to_owned(), when(t)));
    }
    key_value(kv)
}

/// One row per grant line of an order in `order_status`, with its state.
pub fn line_rows(order_status: &str, lines: &[Line]) -> Vec<bui::Row> {
    lines
        .iter()
        .map(|l| {
            let detail = l.summary.clone().or_else(|| l.reason.clone());
            let mut r = row(l.display.title.clone());
            if let Some(b) = order_line_badge(order_status, &l.status) {
                r = r.badge(b);
            }
            if let Some(d) =
                detail.or_else(|| (!l.display.lines.is_empty()).then(|| l.display.lines.join("\n")))
            {
                r = r.subtitle(d);
            }
            r
        })
        .collect()
}

async fn order(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let o = shop::order(ctx.db(), id)
        .await?
        .filter(|o| o.user_id == v.user_id)
        .ok_or(ApiError::NotFound)?;
    let lines = shop::lines(ctx.db(), id).await?;
    let docs = invoices::of_order(ctx.db(), id).await?;
    let mut body: Vec<Component> = ui![hstack(ui![order_badge(&o.status)]), order_facts(&o),];
    let payment = if o.status == "pending" && o.provider.as_deref() == Some("stripe") {
        payment_url(ctx, o.id).await?
    } else {
        None
    };
    match o.status.as_str() {
        "pending" if let Some(url) = payment => body.push(
            button("Continue to payment", Action::open_url_trusted(url))
                .primary()
                .into(),
        ),
        "pending" if o.provider.as_deref() == Some("dev") => body.push(
            button("Continue to payment", Action::navigate(dev_route(o.id)))
                .primary()
                .into(),
        ),
        "pending" => body.push(
            text("Confirming your payment…")
                .tone(TextTone::Secondary)
                .into(),
        ),
        "refunded" | "partly_refunded" => body.push(
            text("Refunds and what could be taken back are listed below.")
                .tone(TextTone::Secondary)
                .into(),
        ),
        "attention" => body.push(
            banner(
                Tone::Warning,
                "Something could not be delivered. We have been told and will sort it out.",
            )
            .into(),
        ),
        _ => {}
    }
    body.push(section("What you get", ui![list(line_rows(&o.status, &lines))]).into());
    if !docs.is_empty() {
        let rows = docs
            .into_iter()
            .map(|(id, number, series)| {
                let kind = if series == "credit_note" {
                    "Credit note"
                } else {
                    "Invoice"
                };
                row(number)
                    .subtitle(kind)
                    .icon(Icon::Ticket)
                    .action(Action::navigate(format!("/invoices/{id}")))
            })
            .collect();
        body.push(section("Invoices", ui![list(rows)]).into());
    } else if o.is_coins() && o.paid_at.is_some() {
        body.push(
            text("Paid with coins: this page is your receipt.")
                .style(TextStyle::Caption)
                .tone(TextTone::Secondary)
                .into(),
        );
    }
    if let Some(back) = &o.return_path {
        body.push(
            button(
                "Back to the app",
                Action::open_url_trusted(format!("{}{back}", origin(ctx.config()))),
            )
            .icon(Icon::Back)
            .into(),
        );
    }
    let mut screen = Screen::push("store_order", format!("/orders/{id}"))
        .title(o.product_name.clone())
        .refresh_on([orders_key()]);
    if o.status == "pending" || lines.iter().any(|l| l.status == "pending") {
        screen = screen.refresh_on_appear();
    }
    Ok(screen.body(body))
}

/// Whether the order's Checkout Session is still open.
async fn payment_url(ctx: &Ctx, order: Uuid) -> Result<Option<String>, ApiError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT checkout_url AS "url!" FROM orders
            WHERE id = $1 AND checkout_url IS NOT NULL AND checkout_expires_at > now()"#,
        order
    )
    .fetch_optional(ctx.db())
    .await?)
}

fn strings(v: &serde_json::Value, key: &str) -> Vec<String> {
    match v.get(key) {
        Some(serde_json::Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// A party (seller or buyer) as lines of text.
fn party(v: &serde_json::Value) -> String {
    ["name", "address", "email", "tax_id"]
        .iter()
        .flat_map(|k| strings(v, k))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn invoice(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let inv = invoices::get(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    if inv.user_id != v.user_id && !v.can(&bui_server::admin::view_permission(crate::auth::APP)) {
        return Err(ApiError::NotFound);
    }
    let title = if inv.series == "credit_note" {
        "Credit note"
    } else {
        "Invoice"
    };
    let lines = inv
        .lines
        .iter()
        .map(|l| {
            let r = row(l.title.clone()).trailing_text(format!("× {}", l.quantity));
            if l.lines.is_empty() {
                r
            } else {
                r.subtitle(l.lines.join("\n"))
            }
        })
        .collect();
    let mut body: Vec<Component> = ui![
        key_value([
            ("Number".to_owned(), DisplayValue::text(inv.number.clone())),
            (
                "Issued".to_owned(),
                DisplayValue::datetime(rfc3339(inv.issued_at), bui::DateStyle::Date)
            ),
            (
                "Order".to_owned(),
                DisplayValue::text(shop::short(inv.order_id))
            ),
            (
                "Refers to".to_owned(),
                DisplayValue::text(inv.refers_to.clone().unwrap_or_else(|| "—".into())),
            ),
        ]),
        section("From", ui![text(party(&inv.seller))]),
        section("To", ui![text(party(&inv.buyer))]),
        section("Items", ui![list(lines)]),
        key_value([(
            "Total".to_owned(),
            DisplayValue::text(currency::format(&inv.currency, inv.total))
        )]),
    ];
    if inv.taxes.as_array().is_none_or(Vec::is_empty) {
        body.push(
            text("No tax charged.")
                .style(TextStyle::Caption)
                .tone(TextTone::Secondary)
                .into(),
        );
    }
    if let Some(url) = &inv.hosted_url {
        body.push(
            button(
                "Open the payment provider's copy",
                Action::open_url(url.clone()),
            )
            .icon(Icon::External)
            .into(),
        );
    }
    Ok(Screen::push("store_invoice", format!("/invoices/{id}"))
        .title(format!("{title} {}", inv.number))
        .body(body))
}

async fn wallet(ctx: &Ctx) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    let l = &ctx.config().limits.wallet;
    let (balance, history) = wallet::history(ctx.db(), v.user_id, l.history_shown).await?;
    let rows = history
        .into_iter()
        .map(|h| {
            let label = ledger::TransferKind::parse(&h.kind)
                .map_or(h.kind.clone(), |k| k.label().to_owned());
            row(h.memo.unwrap_or(label.clone()))
                .subtitle(label)
                .trailing_value(DisplayValue::coins(h.amount))
        })
        .collect();
    let max = u32::try_from(l.voucher_code_chars).unwrap_or(u32::MAX);
    Ok(Screen::root("store_wallet", "/wallet")
        .title("Wallet")
        .refresh_on([wallet_key()])
        .body(ui![
            coin_amount(balance).style(TextStyle::Title),
            section(
                "Redeem a voucher",
                ui![form(
                    "voucher",
                    ui![
                        text_field("code", "Code")
                            .placeholder("ABCD-EFGH")
                            .autocapitalise(bui::Autocapitalise::Characters)
                            .required()
                            .max_len(max),
                        button("Redeem", Action::submit("wallet.voucher.redeem")).icon(Icon::Gift),
                    ]
                )
                .on_submit(Action::submit("wallet.voucher.redeem"))]
            ),
            section(
                "History",
                ui![list(rows).empty(empty_state("No coins yet").icon(Icon::Coin))]
            ),
        ]))
}

async fn dev_checkout(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let v = ctx.signed_in()?;
    if ctx.config().production()
        || ctx.config().payments.provider != ProviderKind::Dev
        || !ctx.config().payments_available()
    {
        return Err(ApiError::NotFound);
    }
    let o = shop::order(ctx.db(), id)
        .await?
        .filter(|o| o.user_id == v.user_id && o.provider.as_deref() == Some("dev"))
        .ok_or(ApiError::NotFound)?;
    let mut body: Vec<Component> = ui![
        banner(Tone::Info, "Development payments: no money moves.").title("Dev provider"),
        key_value([
            (
                "Product".to_owned(),
                DisplayValue::text(o.product_name.clone())
            ),
            ("Amount".to_owned(), DisplayValue::text(o.price())),
        ]),
    ];
    if o.status == "pending" {
        body.push(
            hstack(ui![
                button(
                    "Pay",
                    Action::call("checkout.dev.pay").param("order_id", id.to_string())
                )
                .primary(),
                button(
                    "Fail",
                    Action::call("checkout.dev.fail").param("order_id", id.to_string())
                )
                .destructive(),
            ])
            .into(),
        );
    } else {
        body.push(order_badge(&o.status).into());
        body.push(button("See the order", Action::navigate(format!("/orders/{id}"))).into());
    }
    Ok(Screen::push("store_dev_checkout", dev_route(id))
        .title("Pay")
        .refresh_on([orders_key()])
        .body(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_on_its_way_before_it_is_paid_for() {
        for order in ["pending", "failed", "expired"] {
            assert!(order_line_badge(order, "pending").is_none(), "{order}");
        }
        assert!(order_line_badge("paid", "pending").is_some());
        assert!(order_line_badge("refunded", "revoked").is_some());
    }
}
