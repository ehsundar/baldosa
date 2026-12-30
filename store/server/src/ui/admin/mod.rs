//! The store's admin section (store/docs/store.md §10, ADR-0024): screens under `/admin` need
//! `store.admin.view`; actions ([`actions`]) their own permission. One section, "Store", with the shop's
//! entries and the wallet's.
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin` | sales per currency, orders needing attention, dead deliveries, subscribers, recent changes |
//! | `/admin/plans`, `/admin/plans/new`, `/admin/plans/{slug}` | plans; a plan's form (sheet) |
//! | `/admin/products`, `/admin/products/new`, `/admin/products/{sku}` | products; the JSON editor |
//! | `/admin/revisions/{id}` | one revision's JSON |
//! | `/admin/orders?status&q`, `/admin/orders/{id}` | orders; one order with replay of stuck grants |
//! | `/admin/invoices` | newest invoices |
//! | `/admin/wallet` | coins issued, held, spent; the ledger check |
//! | `/admin/wallet/accounts?q`, `/admin/wallet/accounts/{user}` | find a person; their history; grant coins |
//! | `/admin/waiting` | who asked for coins and waits, for Baldosa's "Today" (ADR-0072) |
//! | `/admin/wallet/vouchers`, `…/new`, `…/{id}` | vouchers; create; disable |
//! | `/admin/wallet/requests`, `…/{id}` | "Ask for coins": open first; give coins or not |
//! | `/admin/wallet/holds?status` | apps' holds |

pub mod actions;

use std::collections::BTreeMap;

use bui::{
    Action, Component, DisplayValue, Icon, Key, Presentation, Screen, TextStyle, TextTone, Tone,
    build::*, ui,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{
    Ctx, rfc3339,
    screens::{grant_rows, order_badge, order_facts, order_line_badge, unavailable},
    when,
};
use crate::{
    audit,
    catalogue::repo,
    currency::{self, COIN},
    error::ApiError,
    shop::{self, invoices},
    subscribers::Registry,
    wallet::{self, check, holds, requests, vouchers},
};

/// The store's section of the admin site. A new admin screen gets its entry here.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new(crate::auth::APP, "Store")
        .icon(Icon::Tag)
        .entry("Overview", "/admin", Icon::Grid)
        .entry("Plans", "/admin/plans", Icon::Folder)
        .entry("Products", "/admin/products", Icon::Tag)
        .entry("Orders", "/admin/orders", Icon::Inbox)
        .entry("Invoices", "/admin/invoices", Icon::Ticket)
        .entry("Wallet", "/admin/wallet", Icon::Wallet)
        .entry("Accounts", "/admin/wallet/accounts", Icon::User)
        .entry("Asked for coins", "/admin/wallet/requests", Icon::Mail)
        .entry("Codes", "/admin/wallet/vouchers", Icon::Gift)
        .entry("Holds", "/admin/wallet/holds", Icon::Lock)
}

/// Every admin screen refreshes on this; every admin action invalidates it.
pub fn key() -> Key {
    Key("store_admin".to_owned())
}

fn bus_error(e: bus::Error) -> ApiError {
    match e {
        bus::Error::Database(e) => ApiError::Internal(e.into()),
        other => ApiError::Internal(other.into()),
    }
}

fn max(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    ctx.require(&bui_server::admin::view_permission(crate::auth::APP))?;
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let uuid = |s: &str| s.parse::<Uuid>().map_err(|_| ApiError::NotFound);
    let q = |k: &str| query.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
    match segments.as_slice() {
        ["admin"] => overview(ctx).await,
        ["admin", "plans"] => plans(ctx).await,
        // From the repository, plans and products are not edited here.
        ["admin", "plans", _] | ["admin", "products", "new"] if from_repo(ctx) => {
            Err(ApiError::NotFound)
        }
        ["admin", "plans", "new"] => plan_form(ctx, None).await,
        ["admin", "plans", slug] => plan_form(ctx, Some(slug)).await,
        ["admin", "products"] => products(ctx).await,
        ["admin", "products", "new"] => Ok(product_editor(ctx, None, TEMPLATE)),
        ["admin", "products", sku] => product(ctx, sku).await,
        ["admin", "revisions", id] => revision(ctx, uuid(id)?).await,
        ["admin", "orders"] => orders(ctx, q("status"), q("q")).await,
        ["admin", "orders", id] => order(ctx, uuid(id)?).await,
        ["admin", "invoices"] => invoice_list(ctx).await,
        ["admin", "wallet"] => wallet_overview(ctx).await,
        ["admin", "wallet", "accounts"] => accounts(ctx, q("q")).await,
        ["admin", "wallet", "accounts", id] => account(ctx, uuid(id)?).await,
        ["admin", "wallet", "vouchers"] => voucher_list(ctx).await,
        ["admin", "wallet", "vouchers", "new"] => Ok(voucher_form(ctx)),
        ["admin", "wallet", "vouchers", id] => voucher(ctx, uuid(id)?).await,
        ["admin", "waiting"] => waiting(ctx).await,
        ["admin", "wallet", "requests"] => request_list(ctx).await,
        ["admin", "wallet", "requests", id] => request(ctx, uuid(id)?).await,
        ["admin", "wallet", "holds"] => hold_list(ctx, q("status")).await,
        _ => Err(ApiError::NotFound),
    }
}

// --- Overview --------------------------------------------------------------------------------------

async fn overview(ctx: &Ctx) -> Result<Screen, ApiError> {
    let l = &ctx.config().limits.admin;
    let now = OffsetDateTime::now_utc();
    let day = now - Duration::days(1);
    let period = now - Duration::days(l.sales_days);
    let sales = sqlx::query!(
        r#"SELECT currency,
                  coalesce(sum(amount) FILTER (WHERE paid_at >= $1), 0)::bigint AS "today!",
                  count(*) FILTER (WHERE paid_at >= $1) AS "today_n!",
                  coalesce(sum(amount), 0)::bigint AS "period!",
                  count(*) AS "period_n!"
             FROM orders
            WHERE paid_at >= $2
            GROUP BY currency ORDER BY currency"#,
        day,
        period
    )
    .fetch_all(ctx.db())
    .await?;
    let settled = sqlx::query!(
        r#"SELECT settled_currency AS "currency!", coalesce(sum(settled_amount - coalesce(settled_fee, 0)), 0)::bigint AS "net!"
             FROM payments
            WHERE kind = 'charge' AND settled_currency IS NOT NULL AND created_at >= $1
            GROUP BY settled_currency ORDER BY settled_currency"#,
        period
    )
    .fetch_all(ctx.db())
    .await?;
    let attention = shop::search(ctx.db(), Some("attention"), None, l.page_size).await?;
    let dead = bus::inspect::deliveries(
        ctx.db(),
        &bus::inspect::DeliveryFilter {
            app: Some(crate::auth::APP.to_owned()),
            status: Some("dead".into()),
            ..Default::default()
        },
        l.page_size,
    )
    .await
    .map_err(bus_error)?;
    let subs = sqlx::query!(
        "SELECT id, configured, healthy, checked_at, last_error FROM subscribers ORDER BY id"
    )
    .fetch_all(ctx.db())
    .await?;
    let recent = audit::recent(ctx.db(), l.audit_entries).await?;

    let sales_rows: Vec<bui::Row> = sales
        .into_iter()
        .map(|s| {
            row(currency::format(&s.currency, s.period))
                .subtitle(format!(
                    "{} orders in {} days · today {} ({} orders)",
                    s.period_n,
                    l.sales_days,
                    currency::format(&s.currency, s.today),
                    s.today_n
                ))
                .icon(if s.currency == COIN {
                    Icon::Coin
                } else {
                    Icon::Tag
                })
        })
        .collect();
    let settled_rows: Vec<bui::Row> = settled
        .into_iter()
        .map(|s| row(currency::format(&s.currency, s.net)).subtitle("settled, after fees"))
        .collect();
    let attention_rows = attention
        .into_iter()
        .map(|o| {
            row(o.product_name.clone())
                .subtitle(format!(
                    "{} · {}",
                    o.email,
                    o.attention.clone().unwrap_or_default()
                ))
                .action(Action::navigate(format!("/admin/orders/{}", o.id)))
        })
        .collect();
    let sub_rows = subs
        .into_iter()
        .map(|s| {
            let (label, tone) = match (s.configured, s.healthy) {
                (false, _) => ("Removed", Tone::Neutral),
                (true, true) => ("Healthy", Tone::Positive),
                (true, false) => ("Not answering", Tone::Danger),
            };
            let mut r = row(s.id).badge(badge(label, tone));
            if let Some(e) = s.last_error {
                r = r.subtitle(e);
            } else if let Some(t) = s.checked_at {
                r = r.trailing_value(DisplayValue::datetime(rfc3339(t), bui::DateStyle::Relative));
            }
            r
        })
        .collect();
    let audit_rows = recent
        .into_iter()
        .map(|a| {
            row(a.action)
                .subtitle(a.actor_email.unwrap_or_else(|| "system".into()))
                .trailing_value(DisplayValue::datetime(
                    rfc3339(a.created_at),
                    bui::DateStyle::Relative,
                ))
        })
        .collect();
    // The deliveries themselves are in the admin site's Bus section (the bus app, ADR-0034).
    let dead_row = row(format!("{} dead deliveries", dead.len()))
        .subtitle("Retry or skip them in the Bus section, filtered by app store")
        .icon(if dead.is_empty() {
            Icon::Check
        } else {
            Icon::Warning
        });
    // What the configuration takes down or degrades (logged at start-up too).
    let mut body: Vec<Component> = Vec::new();
    let problems = ctx.config().problems();
    if !problems.is_empty() {
        let rows = problems
            .iter()
            .map(|p| {
                let (title, tone) = match &p.part {
                    crate::config::Part::Payments => {
                        ("Payments unavailable".to_owned(), Tone::Danger)
                    }
                    crate::config::Part::Subscriber(id) => {
                        (format!("App {id} switched off"), Tone::Danger)
                    }
                    crate::config::Part::Degraded(what) => {
                        (format!("{what} (adjusted)"), Tone::Warning)
                    }
                };
                row(title)
                    .subtitle(p.message.clone())
                    .icon(Icon::Warning)
                    .badge(badge(
                        if tone == Tone::Danger {
                            "Off"
                        } else {
                            "Adjusted"
                        },
                        tone,
                    ))
            })
            .collect();
        body.push(
            section("Configuration problems", ui![list(rows)])
                .footer(
                    "Fix the store's configuration and restart it; everything else keeps working.",
                )
                .into(),
        );
    }
    Ok(Screen::root("store_admin", "/admin")
        .title("Store")
        .refresh_on([key()])
        .body(
            body.into_iter()
                .chain(ui![
                    section(
                        "Sales (per currency charged)",
                        ui![list(sales_rows).empty(empty_state("No sales yet").icon(Icon::Tag))]
                    )
                    .footer("Amounts in different currencies are never added together."),
                    section(
                        "Settled",
                        ui![list(settled_rows).empty(empty_state("Nothing settled yet"))]
                    ),
                    section(
                        "Needs attention",
                        ui![
                            list(attention_rows)
                                .empty(empty_state("Nothing needs attention").icon(Icon::Check)),
                            list(vec![dead_row]),
                        ]
                    ),
                    section(
                        "Subscribers",
                        ui![list(sub_rows).empty(empty_state("No apps subscribed"))]
                    ),
                    section(
                        "Recent changes",
                        ui![list(audit_rows).empty(empty_state("Nothing yet").icon(Icon::History))]
                    ),
                ])
                .collect(),
        ))
}

// --- Catalogue -------------------------------------------------------------------------------------

/// Whether plans and products come from the repository (`catalogue.from_repo`).
fn from_repo(ctx: &Ctx) -> bool {
    ctx.config().catalogue.from_repo
}

/// The note on catalogue screens when the repository is the source.
fn repo_note() -> Component {
    banner(
        Tone::Info,
        "Plans and products come from the repository (store/catalogue.json); the deploy applies them. \
         Change them there.",
    )
    .into()
}

async fn plans(ctx: &Ctx) -> Result<Screen, ApiError> {
    let locked = from_repo(ctx);
    let rows = repo::plans(ctx.db(), true)
        .await?
        .into_iter()
        .map(|p| {
            let r = row(p.name).subtitle(format!("{} · position {}", p.slug, p.position));
            let r = if locked {
                r
            } else {
                r.action(Action::navigate_as(
                    format!("/admin/plans/{}", p.slug),
                    Presentation::Sheet,
                ))
            };
            if p.visible {
                r
            } else {
                r.badge(badge("Hidden", Tone::Neutral))
            }
        })
        .collect();
    let screen = Screen::push("store_admin_plans", "/admin/plans")
        .title("Plans")
        .refresh_on([key()]);
    let list: Component = list(rows)
        .empty(empty_state("No plans yet").icon(Icon::Folder))
        .into();
    Ok(if locked {
        screen.body(vec![repo_note(), list])
    } else {
        screen
            .toolbar(ui![icon_button(
                Icon::Add,
                "New plan",
                Action::navigate_as("/admin/plans/new", Presentation::Sheet)
            )])
            .body(vec![list])
    })
}

async fn plan_form(ctx: &Ctx, slug: Option<&str>) -> Result<Screen, ApiError> {
    let existing = match slug {
        Some(s) => Some(repo::plan(ctx.db(), s).await?.ok_or(ApiError::NotFound)?),
        None => None,
    };
    let l = &ctx.config().limits.shop;
    let e = existing.as_ref();
    let slug_field: Component = match e {
        Some(p) => hidden("slug", p.slug.clone()).into(),
        None => text_field("slug", "Slug")
            .placeholder("tiles-passes")
            .autocapitalise(bui::Autocapitalise::None)
            .required()
            .max_len(max(l.slug_chars))
            .into(),
    };
    let mut fields: Vec<Component> = ui![
        slug_field,
        text_field("name", "Name")
            .value(e.map(|p| p.name.clone()).unwrap_or_default())
            .required()
            .max_len(max(l.name_chars)),
        text_area("description", "Description")
            .value(e.map(|p| p.description.clone()).unwrap_or_default())
            .max_len(max(l.description_chars)),
        text_field("cms_fragment", "CMS fragment")
            .value(e.and_then(|p| p.cms_fragment.clone()).unwrap_or_default())
            .help("Optional: a CMS fragment shown on the plan's page.")
            .autocapitalise(bui::Autocapitalise::None),
        stepper(
            "position",
            "Position",
            0,
            1_000,
            i64::from(e.map_or(0, |p| p.position))
        ),
        toggle("visible", "Visible", e.is_none_or(|p| p.visible)),
    ];
    if let Some(p) = e {
        fields.insert(
            0,
            text(format!("Slug: {}", p.slug))
                .tone(TextTone::Secondary)
                .into(),
        );
    }
    let route = slug.map_or_else(
        || "/admin/plans/new".to_owned(),
        |s| format!("/admin/plans/{s}"),
    );
    Ok(Screen::sheet("store_admin_plan", route)
        .title(if e.is_some() { "Edit plan" } else { "New plan" })
        .body(ui![
            form("plan", fields).on_submit(Action::submit("admin.plan.save"))
        ])
        .footer(ui![button(
            "Save",
            Action::submit_form("admin.plan.save", "plan")
        )
        .primary()]))
}

async fn products(ctx: &Ctx) -> Result<Screen, ApiError> {
    let registry = Registry::load(ctx.db()).await?;
    let now = OffsetDateTime::now_utc();
    let rows = repo::all_products(ctx.db(), true, ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .map(|p| {
            let state = if p.archived {
                badge("Archived", Tone::Neutral)
            } else if unavailable(&p, &registry, now).is_some() {
                badge("Off sale", Tone::Warning)
            } else {
                badge("On sale", Tone::Positive)
            };
            row(p.revision.name.clone())
                .subtitle(format!(
                    "{} · {} · revision {}",
                    p.sku, p.plan_name, p.revision.n
                ))
                .badge(state)
                .action(Action::navigate(format!("/admin/products/{}", p.sku)))
        })
        .collect();
    let screen = Screen::push("store_admin_products", "/admin/products")
        .title("Products")
        .refresh_on([key()]);
    let list: Component = list(rows)
        .empty(empty_state("No products yet").icon(Icon::Tag))
        .into();
    Ok(if from_repo(ctx) {
        screen.body(vec![repo_note(), list])
    } else {
        screen
            .toolbar(ui![icon_button(
                Icon::Add,
                "New product",
                Action::navigate("/admin/products/new")
            )])
            .body(vec![list])
    })
}

const TEMPLATE: &str = r#"{
  "sku": "",
  "plan": "",
  "name": "",
  "description": "",
  "prices": { "usd": 100, "coin": "auto:usd" },
  "grants": [ { "type": "wallet.coins", "quantity": 10 } ]
}"#;

fn product_editor(ctx: &Ctx, sku: Option<&str>, source: &str) -> Screen {
    let route = sku.map_or_else(
        || "/admin/products/new".to_owned(),
        |s| format!("/admin/products/{s}/edit"),
    );
    let screen = match sku {
        Some(_) => Screen::push("store_admin_product_edit", route),
        None => Screen::push("store_admin_product_new", route),
    };
    screen
        .title(if sku.is_some() { "Edit product" } else { "New product" })
        .body(ui![
            text("Paste or edit the product's JSON (store/docs/store.md §3.1). Saving checks it, asks each app to describe its grants and writes a new revision.")
                .style(TextStyle::Callout)
                .tone(TextTone::Secondary),
            form(
                "product",
                ui![text_area("json", "Product JSON")
                    .value(source)
                    .lines(20)
                    .required()
                    .max_len(max(ctx.config().limits.shop.product_json_bytes))]
            )
            .on_submit(Action::submit("admin.product.save")),
        ])
        .footer(ui![button("Save", Action::submit_form("admin.product.save", "product")).primary()])
}

async fn product(ctx: &Ctx, sku: &str) -> Result<Screen, ApiError> {
    let p = repo::product(ctx.db(), sku)
        .await?
        .ok_or(ApiError::NotFound)?;
    let registry = Registry::load(ctx.db()).await?;
    let revisions = repo::revisions(ctx.db(), p.id).await?;
    let mut body: Vec<Component> = Vec::new();
    match unavailable(&p, &registry, OffsetDateTime::now_utc()) {
        Some(why) => body.push(banner(Tone::Warning, why).into()),
        None => body.push(banner(Tone::Positive, "On sale.").into()),
    }
    let prices = p.revision.prices.iter().map(|pr| {
        (
            pr.currency.to_uppercase(),
            DisplayValue::text(currency::format(&pr.currency, pr.amount)),
        )
    });
    body.push(
        key_value(
            [
                ("SKU".to_owned(), DisplayValue::text(p.sku.clone())),
                ("Plan".to_owned(), DisplayValue::text(p.plan_name.clone())),
                (
                    "Revision".to_owned(),
                    DisplayValue::number(i64::from(p.revision.n)),
                ),
            ]
            .into_iter()
            .chain(prices),
        )
        .into(),
    );
    body.push(section("Grants", ui![list(grant_rows(&p))]).into());
    if from_repo(ctx) {
        body.push(repo_note());
        body.push(
            section(
                "JSON",
                ui![text(p.revision.source.clone()).style(TextStyle::Mono)],
            )
            .into(),
        );
        let rev_rows = revisions
            .into_iter()
            .map(|(id, n, at, email)| {
                row(format!("Revision {n}"))
                    .subtitle(email.unwrap_or_else(|| "repository".into()))
                    .trailing_value(when(at))
                    .action(Action::navigate(format!("/admin/revisions/{id}")))
            })
            .collect();
        body.push(section("Revisions", ui![list(rev_rows)]).into());
        return Ok(
            Screen::push("store_admin_product", format!("/admin/products/{}", p.sku))
                .title(p.revision.name.clone())
                .refresh_on([key()])
                .body(body),
        );
    }
    // The JSON editor, inline: saving writes a new revision.
    body.push(
        section(
            "JSON",
            ui![
                form(
                    "product",
                    ui![text_area("json", "Product JSON")
                        .value(p.revision.source.clone())
                        .lines(16)
                        .required()
                        .max_len(max(ctx.config().limits.shop.product_json_bytes))]
                )
                .on_submit(Action::submit("admin.product.save")),
                button(
                    "Save a new revision",
                    Action::submit_form("admin.product.save", "product")
                )
                .primary(),
            ],
        )
        .into(),
    );
    let rev_rows = revisions
        .into_iter()
        .map(|(id, n, at, email)| {
            row(format!("Revision {n}"))
                .subtitle(email.unwrap_or_else(|| "seed".into()))
                .trailing_value(when(at))
                .action(Action::navigate(format!("/admin/revisions/{id}")))
        })
        .collect();
    body.push(section("Revisions", ui![list(rev_rows)]).into());
    let archive = Action::call("admin.product.archive")
        .param("sku", p.sku.clone())
        .param("archived", !p.archived);
    body.push(if p.archived {
        button("Put back on sale", archive).into()
    } else {
        button("Archive", archive)
            .destructive()
            .confirm(
                confirm("Archive this product?", "Archive", "Cancel")
                    .message("It is hidden from the store. Orders keep their history.")
                    .destructive(),
            )
            .into()
    });
    Ok(
        Screen::push("store_admin_product", format!("/admin/products/{}", p.sku))
            .title(p.revision.name.clone())
            .refresh_on([key()])
            .body(body),
    )
}

async fn revision(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let r = repo::revision(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(
        Screen::push("store_admin_revision", format!("/admin/revisions/{id}"))
            .title(format!("Revision {}", r.n))
            .body(ui![
                key_value([
                    ("Name".to_owned(), DisplayValue::text(r.name.clone())),
                    ("Saved".to_owned(), when(r.created_at)),
                ]),
                text(r.source).style(TextStyle::Mono),
            ]),
    )
}

// --- Orders ----------------------------------------------------------------------------------------

const ORDER_STATUSES: [&str; 8] = [
    "pending",
    "paid",
    "fulfilled",
    "attention",
    "failed",
    "expired",
    "refunded",
    "partly_refunded",
];

async fn orders(ctx: &Ctx, status: Option<&str>, q: Option<&str>) -> Result<Screen, ApiError> {
    let status = status.filter(|s| ORDER_STATUSES.contains(s));
    let found = shop::search(ctx.db(), status, q, ctx.config().limits.admin.page_size).await?;
    let mut options = vec![option("any", "Any state")];
    options.extend(ORDER_STATUSES.iter().map(|s| option(*s, *s)));
    let rows = found
        .into_iter()
        .map(|o| {
            row(o.product_name.clone())
                .subtitle(format!(
                    "{} · {} · {}",
                    o.email,
                    o.price(),
                    shop::short(o.id)
                ))
                .badge(order_badge(&o.status))
                .action(Action::navigate(format!("/admin/orders/{}", o.id)))
        })
        .collect();
    Ok(Screen::push("store_admin_orders", "/admin/orders")
        .title("Orders")
        .refresh_on([key()])
        .body(ui![
            form(
                "filter",
                ui![
                    text_field("q", "Email or order id")
                        .value(q.unwrap_or_default())
                        .autocapitalise(bui::Autocapitalise::None)
                        .max_len(max(ctx.config().limits.admin.search_chars)),
                    choice("status", "State", options)
                        .style(bui::ChoiceStyle::Menu)
                        .value(status.unwrap_or("any")),
                    button("Search", Action::submit("admin.orders.filter")).icon(Icon::Search),
                ]
            )
            .on_submit(Action::submit("admin.orders.filter")),
            list(rows).empty(empty_state("No orders found").icon(Icon::Inbox)),
        ]))
}

async fn order(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let o = shop::order(ctx.db(), id).await?.ok_or(ApiError::NotFound)?;
    let lines = shop::lines(ctx.db(), id).await?;
    let docs = invoices::of_order(ctx.db(), id).await?;
    let can_replay = ctx
        .viewer
        .as_ref()
        .is_some_and(|v| v.can(&super::permission_for("admin.order.replay")));
    let line_rows = lines
        .iter()
        .map(|l| {
            let mut r = row(format!("{} × {}", l.grant_type, l.quantity)).subtitle(
                l.reason
                    .clone()
                    .or_else(|| l.summary.clone())
                    .unwrap_or_else(|| l.display.title.clone()),
            );
            if let Some(b) = order_line_badge(&o.status, &l.status) {
                r = r.badge(b);
            }
            if l.status == "dead" && can_replay {
                r = r
                    .action(Action::call("admin.order.replay").param("grant_id", l.id.to_string()));
            }
            r
        })
        .collect();
    let mut body: Vec<Component> = ui![
        hstack(ui![order_badge(&o.status)]),
        order_facts(&o),
        key_value([
            ("Buyer".to_owned(), DisplayValue::text(o.email.clone())),
            ("SKU".to_owned(), DisplayValue::text(o.sku.clone())),
            (
                "Provider".to_owned(),
                DisplayValue::text(o.provider.clone().unwrap_or_else(|| "coins".into()))
            ),
        ]),
    ];
    if let Some(a) = &o.attention {
        body.push(banner(Tone::Warning, a.clone()).into());
    }
    body.push(
        section("Grants", ui![list(line_rows)])
            .footer(
                "A stuck grant can be replayed: tap it. The app applies each grant at most once.",
            )
            .into(),
    );
    if !docs.is_empty() {
        let rows = docs
            .into_iter()
            .map(|(id, number, _)| row(number).action(Action::navigate(format!("/invoices/{id}"))))
            .collect();
        body.push(section("Invoices", ui![list(rows)]).into());
    }
    if let Some(r) = refund_section(ctx, &o).await? {
        body.push(r.into());
    }
    body.push(
        caption(format!(
            "Its story on the bus: the Bus section's timeline of correlation id {id}."
        ))
        .into(),
    );
    Ok(
        Screen::push("store_admin_order", format!("/admin/orders/{id}"))
            .title(format!("Order {}", shop::short(id)))
            .refresh_on([key()])
            .body(body),
    )
}

/// The refund form of a money order (what is left, in the currency charged) or the reversal of a coin
/// order, for admins who may refund.
async fn refund_section(ctx: &Ctx, o: &shop::Order) -> Result<Option<bui::Section>, ApiError> {
    let may = ctx
        .viewer
        .as_ref()
        .is_some_and(|v| v.can(&super::permission_for("admin.order.refund")));
    if !may {
        return Ok(None);
    }
    let reason = text_field("reason", "Reason")
        .help("On the credit note and in the audit log.")
        .max_len(max(ctx.config().limits.wallet.memo_chars));
    if o.is_coins() {
        if !["paid", "fulfilled", "attention"].contains(&o.status.as_str()) {
            return Ok(None);
        }
        return Ok(Some(section(
            "Reverse",
            ui![form(
                "refund",
                ui![
                    hidden("order_id", o.id.to_string()),
                    reason,
                    button("Reverse the order", Action::submit("admin.order.refund"))
                        .destructive()
                        .confirm(
                            confirm("Reverse this order?", "Reverse", "Cancel")
                                .message("The coins go back to the buyer and every grant is revoked as far as possible.")
                                .destructive()
                        ),
                ]
            )
            .on_submit(Action::submit("admin.order.refund"))],
        )));
    }
    let mut conn = ctx.db().acquire().await?;
    let Ok(charges) = crate::shop::refunds::refundable(&mut conn, o.id).await else {
        return Ok(None);
    };
    let Some(first) = charges.first() else {
        return Ok(None);
    };
    let mut fields: Vec<Component> = ui![hidden("order_id", o.id.to_string())];
    if charges.len() > 1 {
        // An order paid more than once (a late or mismatched payment): choose the charge.
        let options = charges
            .iter()
            .map(|c| {
                option(
                    c.id.to_string(),
                    format!(
                        "{} ({} left)",
                        currency::format(&c.currency, c.charged),
                        currency::format(&c.currency, c.left())
                    ),
                )
            })
            .collect();
        fields.push(
            choice("charge_id", "Charge", options)
                .style(bui::ChoiceStyle::List)
                .value(first.id.to_string())
                .required()
                .into(),
        );
    } else {
        fields.push(hidden("charge_id", first.id.to_string()).into());
    }
    fields.extend(ui![
        text_field(
            "amount",
            format!("Amount ({})", first.currency.to_uppercase())
        )
        .placeholder(currency::format(&first.currency, first.left()))
        .help("Empty: everything left of the charge.")
        .keyboard(bui::Keyboard::Number),
        reason,
        toggle(
            "revoke",
            "Revoke the grants even if this is a partial refund",
            false
        ),
        button("Refund", Action::submit("admin.order.refund"))
            .destructive()
            .confirm(
                confirm("Refund this order?", "Refund", "Cancel")
                    .message(
                        "The money goes back through the payment provider; a credit note is issued."
                    )
                    .destructive()
            ),
    ]);
    let footer = charges
        .iter()
        .map(|c| {
            format!(
                "Charged {}, refunded {}.",
                currency::format(&c.currency, c.charged),
                currency::format(&c.currency, c.refunded)
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    Ok(Some(
        section(
            "Refund",
            ui![form("refund", fields).on_submit(Action::submit("admin.order.refund"))],
        )
        .footer(footer),
    ))
}

async fn invoice_list(ctx: &Ctx) -> Result<Screen, ApiError> {
    let rows = invoices::recent(ctx.db(), ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .map(|(id, number, email, cur, total, at)| {
            row(number)
                .subtitle(format!("{email} · {}", currency::format(&cur, total)))
                .trailing_value(when(at))
                .action(Action::navigate(format!("/invoices/{id}")))
        })
        .collect();
    Ok(Screen::push("store_admin_invoices", "/admin/invoices")
        .title("Invoices")
        .body(ui![
            list(rows).empty(empty_state("No invoices yet").icon(Icon::Ticket))
        ]))
}

// --- Wallet ----------------------------------------------------------------------------------------

async fn wallet_overview(ctx: &Ctx) -> Result<Screen, ApiError> {
    let t = wallet::totals(ctx.db()).await?;
    let report = check::run(ctx.db()).await?;
    let state = if report.ok() {
        banner(Tone::Positive, "The ledger checks out.")
    } else {
        banner(Tone::Danger, report.to_string()).title("Ledger problems")
    };
    Ok(Screen::push("store_admin_wallet", "/admin/wallet")
        .title("Wallet")
        .refresh_on([key()])
        .body(ui![
            state,
            key_value([
                ("Issued".to_owned(), DisplayValue::coins(t.issued)),
                ("In wallets".to_owned(), DisplayValue::coins(t.in_wallets)),
                ("Held by apps".to_owned(), DisplayValue::coins(t.held)),
                ("Spent".to_owned(), DisplayValue::coins(t.spent)),
                ("Members".to_owned(), DisplayValue::number(t.members)),
            ]),
        ]))
}

async fn accounts(ctx: &Ctx, q: Option<&str>) -> Result<Screen, ApiError> {
    let like = q.map(|q| format!("%{}%", q.replace('%', "")));
    let found = match &like {
        Some(like) => {
            sqlx::query!(
                r#"SELECT coalesce(u.id, a.user_id) AS "id!",
                          coalesce(u.email, a.user_id::text) AS "email!", u.name AS "name?",
                          coalesce(a.balance, 0) AS "balance!"
                     FROM people u FULL JOIN wallet_accounts a ON a.user_id = u.id
                    WHERE u.email ILIKE $1 OR coalesce(u.id, a.user_id)::text = $2
                    ORDER BY 2 LIMIT $3"#,
                like,
                q.unwrap_or_default(),
                ctx.config().limits.admin.page_size
            )
            .fetch_all(ctx.db())
            .await?
        }
        None => Vec::new(),
    };
    let rows = found
        .into_iter()
        .map(|u| {
            row(u.email)
                .subtitle(u.name.unwrap_or_default())
                .trailing_value(DisplayValue::coins(u.balance))
                .action(Action::navigate(format!("/admin/wallet/accounts/{}", u.id)))
        })
        .collect();
    Ok(
        Screen::push("store_admin_accounts", "/admin/wallet/accounts")
            .title("Accounts")
            .body(ui![
                form(
                    "find",
                    ui![
                        text_field("q", "Email or user id")
                            .value(q.unwrap_or_default())
                            .autocapitalise(bui::Autocapitalise::None)
                            .required()
                            .max_len(max(ctx.config().limits.admin.search_chars)),
                        button("Find", Action::submit("admin.accounts.find")).icon(Icon::Search),
                    ]
                )
                .on_submit(Action::submit("admin.accounts.find")),
                list(rows).empty(
                    empty_state(if q.is_some() {
                        "Nobody found"
                    } else {
                        "Search for a person"
                    })
                    .icon(Icon::User)
                ),
            ]),
    )
}

async fn account(ctx: &Ctx, user: Uuid) -> Result<Screen, ApiError> {
    // Someone the people cache does not know yet still has an account: shown by id (ADR-0037).
    let (email, name) = sqlx::query!("SELECT email, name FROM people WHERE id = $1", user)
        .fetch_optional(ctx.db())
        .await?
        .map_or_else(|| (user.to_string(), None), |u| (u.email, u.name));
    let l = &ctx.config().limits.wallet;
    let (balance, history) =
        wallet::history(ctx.db(), user, ctx.config().limits.admin.page_size).await?;
    let rows = history
        .into_iter()
        .map(|h| {
            row(h.memo.unwrap_or_else(|| h.kind.clone()))
                .subtitle(h.kind)
                .trailing_value(DisplayValue::coins(h.amount))
        })
        .collect();
    let mut body: Vec<Component> = ui![key_value([
        ("Email".to_owned(), DisplayValue::text(email.clone())),
        ("Balance".to_owned(), DisplayValue::coins(balance)),
    ]),];
    if ctx
        .viewer
        .as_ref()
        .is_some_and(|v| v.can(&super::permission_for("admin.wallet.grant")))
    {
        body.push(
            section(
                "Grant coins",
                ui![form(
                    "grant",
                    ui![
                        hidden("user_id", user.to_string()),
                        text_field("amount", "Coins")
                            .keyboard(bui::Keyboard::Number)
                            .required(),
                        text_field("memo", "Memo")
                            .help("Shown in their wallet.")
                            .required()
                            .max_len(max(l.memo_chars)),
                        button("Grant", Action::submit("admin.wallet.grant")).icon(Icon::Coin),
                    ]
                )
                .on_submit(Action::submit("admin.wallet.grant"))],
            )
            .into(),
        );
    }
    body.push(
        section(
            "History",
            ui![list(rows).empty(empty_state("No coins yet").icon(Icon::Coin))],
        )
        .into(),
    );
    Ok(Screen::push(
        "store_admin_account",
        format!("/admin/wallet/accounts/{user}"),
    )
    .title(name.unwrap_or(email))
    .refresh_on([key()])
    .body(body))
}

async fn voucher_list(ctx: &Ctx) -> Result<Screen, ApiError> {
    let rows = vouchers::list(ctx.db(), ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .map(|v| {
            let state = if v.disabled_at.is_some() {
                badge("Stopped", Tone::Neutral)
            } else if v.expires_at.is_some_and(|e| e <= OffsetDateTime::now_utc()) {
                badge("Expired", Tone::Neutral)
            } else if v.redeemed_count >= v.max_redemptions {
                badge("Used up", Tone::Neutral)
            } else {
                badge("Active", Tone::Positive)
            };
            row(v.code.clone().unwrap_or_else(|| "(imported)".into()))
                .subtitle(format!(
                    "{} each · used by {} of {}",
                    currency::format(COIN, v.amount),
                    v.redeemed_count,
                    v.max_redemptions
                ))
                .badge(state)
                .action(Action::navigate(format!("/admin/wallet/vouchers/{}", v.id)))
        })
        .collect();
    Ok(
        Screen::push("store_admin_vouchers", "/admin/wallet/vouchers")
            .title("Codes")
            .refresh_on([key()])
            .toolbar(ui![icon_button(
                Icon::Add,
                "Make a code",
                Action::navigate_as("/admin/wallet/vouchers/new", Presentation::Sheet)
            )])
            .body(ui![
                list(rows).empty(empty_state("No codes yet").icon(Icon::Gift))
            ]),
    )
}

fn voucher_form(ctx: &Ctx) -> Screen {
    let l = &ctx.config().limits.wallet;
    let amounts = &ctx.config().coins.request_amounts;
    let options = amounts
        .iter()
        .map(|n| {
            option(n.to_string(), currency::format(COIN, *n)).shows(ui![caption(format!(
                "Each person gets one tile for {n} days."
            ))])
        })
        .collect();
    let mut amount = choice("amount", "What each person gets", options)
        .style(bui::ChoiceStyle::Segmented)
        .required();
    if let Some(n) = amounts.get(amounts.len() / 2) {
        amount = amount.value(n.to_string());
    }
    Screen::sheet("store_admin_voucher_new", "/admin/wallet/vouchers/new")
        .title("Make a code")
        .body(ui![form(
            "voucher",
            ui![
                text_field("code", "Code")
                    .help("Or leave it empty and we\u{2019}ll make one.")
                    .autocapitalise(bui::Autocapitalise::Characters)
                    .max_len(max(l.voucher_code_chars)),
                amount,
                text_field("max_redemptions", "How many people can use it")
                    .value("1")
                    .keyboard(bui::Keyboard::Number)
                    .required(),
                text_field("days", "Days until it stops working")
                    .help("Empty: it always works.")
                    .keyboard(bui::Keyboard::Number),
                text_field("note", "What it is for")
                    .help("Only you see it.")
                    .max_len(max(l.memo_chars)),
            ]
        )
        .on_submit(Action::submit("admin.voucher.create"))])
        .footer(ui![button(
            "Make it",
            Action::submit_form("admin.voucher.create", "voucher")
        )
        .primary()])
}

/// What `v` can cost at most: "At most 600 coins: 20 people, one tile each for 30 days."
fn at_most(v: &vouchers::Voucher) -> String {
    let people = match v.max_redemptions {
        1 => "one person".to_owned(),
        n => format!("{n} people"),
    };
    format!(
        "At most {}: {people}, one tile each for {}.",
        currency::format(COIN, v.amount.saturating_mul(v.max_redemptions.into())),
        match v.amount {
            1 => "1 day".to_owned(),
            n => format!("{n} days"),
        }
    )
}

/// Where somebody with the link types nothing: Baldosa's "Enter a code" with `code` filled in.
fn code_link(ctx: &Ctx, code: &str) -> String {
    format!(
        "{}/{}/coins/code?code={code}",
        super::origin(ctx.config()),
        super::coins::HOST
    )
}

async fn voucher(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let v = vouchers::get(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut kv = vec![
        (
            "Code".to_owned(),
            DisplayValue::text(
                v.code
                    .clone()
                    .unwrap_or_else(|| "(imported; only its hash is kept)".into()),
            ),
        ),
        ("Coins".to_owned(), DisplayValue::coins(v.amount)),
        (
            "Used".to_owned(),
            DisplayValue::text(format!("{} of {}", v.redeemed_count, v.max_redemptions)),
        ),
        ("Made".to_owned(), when(v.created_at)),
    ];
    if let Some(e) = v.expires_at {
        kv.push(("Works until".to_owned(), when(e)));
    }
    if let Some(d) = v.disabled_at {
        kv.push(("Stopped".to_owned(), when(d)));
    }
    let mut body: Vec<Component> = ui![key_value(kv)];
    if let Some(n) = &v.note {
        body.push(text(n.clone()).tone(TextTone::Secondary).into());
    }
    let works = v.disabled_at.is_none()
        && v.redeemed_count < v.max_redemptions
        && v.expires_at.is_none_or(|e| e > OffsetDateTime::now_utc());
    if works {
        body.push(text(at_most(&v)).into());
    }
    if let Some(code) = v.code.as_ref().filter(|_| works) {
        body.extend(ui![
            button(
                "Copy the link",
                Action::copy(code_link(ctx, code), "Link copied")
            )
            .primary()
            .icon(Icon::Copy),
            button("Copy the code", Action::copy(code.clone(), "Code copied")),
        ]);
    }
    if v.disabled_at.is_none() {
        body.push(
            button(
                "Stop it",
                Action::call("admin.voucher.disable").param("id", id.to_string()),
            )
            .destructive()
            .confirm(confirm("Stop this code?", "Stop it", "Cancel").destructive())
            .into(),
        );
    }
    Ok(Screen::push(
        "store_admin_voucher",
        format!("/admin/wallet/vouchers/{id}"),
    )
    .title("Code")
    .refresh_on([key()])
    .body(body))
}

/// Who asked: their name, else their address, else their id.
fn asker(r: &requests::CoinRequest) -> String {
    r.name
        .clone()
        .or_else(|| r.email.clone())
        .unwrap_or_else(|| r.user_id.to_string())
}

fn request_badge(r: &requests::CoinRequest) -> bui::Badge {
    match (r.status.as_str(), r.amount) {
        ("open", _) => badge("Waiting", Tone::Warning),
        (_, Some(n)) => badge(
            format!("Gave {}", currency::format(COIN, n)),
            Tone::Positive,
        ),
        _ => badge("Not this time", Tone::Neutral),
    }
}

async fn request_list(ctx: &Ctx) -> Result<Screen, ApiError> {
    let rows = requests::list(ctx.db(), ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .map(|r| {
            row(asker(&r))
                .subtitle(r.reason.clone())
                .badge(request_badge(&r))
                .action(Action::navigate(format!("/admin/wallet/requests/{}", r.id)))
        })
        .collect();
    Ok(
        Screen::push("store_admin_requests", "/admin/wallet/requests")
            .title("Asked for coins")
            .refresh_on([key()])
            .body(ui![
                list(rows).empty(empty_state("Nobody has asked yet").icon(Icon::Mail))
            ]),
    )
}

/// `/admin/waiting`: who asked for coins and waits, for another app's admin screen (ADR-0072).
async fn waiting(ctx: &Ctx) -> Result<Screen, ApiError> {
    let rows: Vec<_> = requests::list(ctx.db(), ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .filter(|r| r.status == "open")
        .map(|r| {
            let who = asker(&r);
            row(format!("{who} asks for coins"))
                .leading(bui::RowLeading::Avatar {
                    name: who,
                    url: None,
                })
                .subtitle(r.reason)
                .trailing_value(DisplayValue::datetime(
                    rfc3339(r.created_at),
                    bui::DateStyle::Relative,
                ))
                .action(Action::navigate(bui_server::admin::elsewhere(
                    crate::auth::APP,
                    &format!("/wallet/requests/{}", r.id),
                )))
        })
        .collect();
    let body = if rows.is_empty() {
        ui![caption("Nobody is asking for coins.")]
    } else {
        ui![list(rows)]
    };
    Ok(Screen::push("store_admin_waiting", "/admin/waiting")
        .title("Asked for coins")
        .refresh_on([key()])
        .body(body))
}

async fn request(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let r = requests::get(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let balance = wallet::ledger::balance_of(ctx.db(), r.user_id).await?;
    let mut body: Vec<Component> = ui![
        text(format!("\u{201c}{}\u{201d}", r.reason)),
        section(
            "Their tiles so far",
            ui![embed(
                bui_server::admin::elsewhere(&r.app, &format!("/people/{}/so-far", r.user_id)),
                caption("What they put up can\u{2019}t be shown right now."),
            )]
        ),
        key_value(vec![
            ("Asked".to_owned(), when(r.created_at)),
            ("Has now".to_owned(), DisplayValue::coins(balance)),
        ]),
        row("Their coins")
            .icon(Icon::Wallet)
            .action(Action::navigate(format!(
                "/admin/wallet/accounts/{}",
                r.user_id
            ))),
    ];
    let s = Screen::push(
        "store_admin_request",
        format!("/admin/wallet/requests/{id}"),
    )
    .title(asker(&r))
    .refresh_on([key()]);
    if r.status != "open" {
        body.push(request_badge(&r).into());
        body.extend(r.answer.map(|a| text(a).tone(TextTone::Secondary).into()));
        return Ok(s.body(body));
    }
    let amounts = &ctx.config().coins.request_amounts;
    let options = amounts
        .iter()
        .map(|n| option(n.to_string(), currency::format(COIN, *n)))
        .collect();
    let mut amount = choice("amount", "How many", options)
        .style(bui::ChoiceStyle::Segmented)
        .required();
    if let Some(n) = amounts.get(amounts.len() / 2) {
        amount = amount.value(n.to_string());
    }
    let note = text_field("note", "A line to them")
        .help("They get it by email with the answer.")
        .max_len(max(ctx.config().limits.wallet.memo_chars));
    let decline = button(
        "Not this time",
        Action::submit_form("admin.request.decline", "request"),
    );
    let id = hidden("id", id.to_string());
    // Without amounts in the configuration, "not this time" is the only answer.
    if amounts.is_empty() {
        body.push(form("request", ui![note, id]).into());
        return Ok(s.body(body).footer(ui![decline]));
    }
    body.push(form("request", ui![amount, note, id]).into());
    Ok(s.body(body).footer(ui![
        button(
            "Give the coins",
            Action::submit_form("admin.request.give", "request")
        )
        .primary(),
        decline,
    ]))
}

const HOLD_STATUSES: [&str; 3] = ["held", "captured", "released"];

async fn hold_list(ctx: &Ctx, status: Option<&str>) -> Result<Screen, ApiError> {
    let status = status.filter(|s| HOLD_STATUSES.contains(s));
    let rows = holds::list(ctx.db(), status, ctx.config().limits.admin.page_size)
        .await?
        .into_iter()
        .map(|h| {
            let tone = match h.status.as_str() {
                "held" => Tone::Info,
                "captured" => Tone::Positive,
                _ => Tone::Neutral,
            };
            row(format!(
                "{} · {}",
                currency::format(COIN, h.amount),
                h.subscriber
            ))
            .subtitle(h.memo.unwrap_or_else(|| h.user_id.to_string()))
            .badge(badge(h.status, tone))
            .trailing_value(when(h.created_at))
            .action(Action::navigate(format!(
                "/admin/wallet/accounts/{}",
                h.user_id
            )))
        })
        .collect();
    let filters = HOLD_STATUSES
        .iter()
        .map(|s| {
            button(
                *s,
                Action::navigate(format!("/admin/wallet/holds?status={s}")),
            )
            .plain()
            .into()
        })
        .collect();
    Ok(Screen::push("store_admin_holds", "/admin/wallet/holds")
        .title("Holds")
        .refresh_on([key()])
        .body(ui![
            hstack(filters),
            list(rows).empty(empty_state("No holds").icon(Icon::Lock))
        ]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
