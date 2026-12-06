//! `/rent/{x}/{y}`: buy an empty tile, or extend one's own (`docs/06-api.md` §3.1,
//! `docs/05-coins-and-rentals.md` §5–6). Prices per duration come from `[pricing]`; the balance from the
//! wallet; durations a renewal cannot buy (paid-ahead cap) are left out.
//!
//! | Tile | Viewer sees |
//! |---|---|
//! | free | durations with their reset date and price, an optional archived listing to show at once, balance, "Buy" |
//! | the viewer's, paid | reset date, listing, extensions still allowed ("Extended period: N coins"), "Extend" |
//! | the viewer's, in its grace window | a notice with the last day to extend, then as above |
//! | someone else's (paid or in grace) | "taken" / "held for its previous owner" |
//!
//! User-facing copy says "buy", "resets on" and "extend", never "rent" (decision log 2026-12-02).

use baldosa_core::{
    pricing::rental_price,
    rentals::{self as rules, Availability, Blocking, Phase},
};
use bui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    rentals::{caps, pricing},
    repo::{
        ledger,
        listings::{self, OwnListing},
        rentals::{self, Rental},
        world,
    },
    ui::{RouteParams, UiCtx},
};

use super::{my_tiles::my_tiles_key, rfc3339, short_date};

/// Form ids and input names shared with `rental.create` / `rental.renew`.
pub const RENT_FORM: &str = "rent";
pub const RENEW_FORM: &str = "renew";
pub const DAYS: &str = "days";
pub const X: &str = "x";
pub const Y: &str = "y";
pub const LISTING_ID: &str = "listing_id";
pub const RENTAL_ID: &str = "rental_id";

/// Everything the rent screen shows (gathered by [`build`], rendered by [`screen`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RentView {
    pub x: i32,
    pub y: i32,
    pub availability: Availability,
    /// The viewer's rental of this tile (when `availability` is `Yours`).
    pub rental: Option<Rental>,
    /// Title of the listing on the viewer's rental.
    pub listing_title: Option<String>,
    pub balance: i64,
    /// Archived listings the viewer may show on a new rental.
    pub archived: Vec<OwnListing>,
    pub now: OffsetDateTime,
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let db = &ctx.state.db;
        let (x, y) = (p.int("x")?, p.int("y")?);
        let w = world::get(db)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .ok_or(ApiError::NotFound)?;
        let (x, y) = w.bounds.canonical(x.into(), y.into());
        let now = crate::rentals::truncate(OffsetDateTime::now_utc());
        let blocking = rentals::blocking(db, x, y, now).await?;
        let availability = rules::availability(
            blocking
                .as_ref()
                .map(|r| Blocking {
                    renter: r.renter_id,
                    end: r.end.unix_timestamp(),
                    blocked_until: r.blocked_until.unix_timestamp(),
                })
                .as_ref(),
            Some(&user.user_id),
            now.unix_timestamp(),
        );
        let rental = blocking.filter(|r| r.renter_id == user.user_id);
        let listing_title = match rental.as_ref().and_then(|r| r.listing_id) {
            Some(l) => listings::get(db, l).await?.map(|l| l.title),
            None => None,
        };
        let archived = if availability == Availability::Free {
            let page = i64::from(ctx.config().limits.api.list_page_size);
            listings::archived_of(db, user.user_id, now, page).await?
        } else {
            Vec::new()
        };
        Ok(screen(
            ctx.config(),
            &RentView {
                x,
                y,
                availability,
                rental,
                listing_title,
                balance: ledger::balance_of(db, user.user_id).await?,
                archived,
                now,
            },
        ))
    })
}

fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// When a duration bought now would reset the tile (`None` when unknown, e.g. in action validation).
pub type ResetsOn<'a> = &'a dyn Fn(u32) -> Option<OffsetDateTime>;

fn day_count(d: u32) -> String {
    if d == 1 {
        "1 day".to_owned()
    } else {
        format!("{d} days")
    }
}

fn coin_count(c: i64) -> String {
    if c == 1 {
        "1 coin".to_owned()
    } else {
        format!("{c} coins")
    }
}

/// The duration choice: one option per offered duration in `days`, with its reset date and price.
/// An extension's price reads "Extended period: N coins".
fn days_choice(config: &Config, days: &[u32], resets_on: ResetsOn<'_>, extend: bool) -> Choice {
    let options = days
        .iter()
        .map(|d| {
            let price = rental_price(*d, config.pricing.coins_per_day).unwrap_or_default();
            let label = match resets_on(*d) {
                Some(t) => format!("{} · resets on {}", day_count(*d), short_date(t)),
                None => day_count(*d),
            };
            let detail = if extend {
                format!("Extended period: {}", coin_count(price))
            } else {
                coin_count(price)
            };
            option(d.to_string(), label).detail(detail)
        })
        .collect();
    let mut c = choice(DAYS, if extend { "Extend by" } else { "How long" }, options).required();
    if let Some(first) = days.first() {
        c = c.value(first.to_string());
    }
    c
}

/// The rent form for a free tile; `rental.create` checks submissions with it.
pub fn rent_form(
    config: &Config,
    x: i32,
    y: i32,
    archived: &[OwnListing],
    resets_on: ResetsOn<'_>,
) -> Form {
    let mut children: Vec<Component> = vec![
        days_choice(config, &config.pricing.durations_days, resets_on, false).into(),
        hidden(X, x).into(),
        hidden(Y, y).into(),
    ];
    if !archived.is_empty() {
        let mut options = vec![option("", "A new listing").detail("Set it up after buying")];
        options.extend(archived.iter().map(|l| {
            let o = option(l.id.to_string(), l.title.clone());
            if l.moderation == "hidden" {
                o.detail("Hidden by a moderator")
            } else {
                o
            }
        }));
        children.push(
            choice(LISTING_ID, "Show on the tile", options)
                .style(ChoiceStyle::Menu)
                .value("")
                .into(),
        );
    }
    form(RENT_FORM, children).on_submit(Action::submit("rental.create"))
}

/// The extension form: only the durations the paid-ahead cap still allows.
pub fn renew_form(config: &Config, rental: Uuid, days: &[u32], resets_on: ResetsOn<'_>) -> Form {
    form(
        RENEW_FORM,
        ui![
            days_choice(config, days, resets_on, true),
            hidden(RENTAL_ID, rental.to_string())
        ],
    )
    .on_submit(Action::submit("rental.renew"))
}

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, v: &RentView) -> Screen {
    let route = format!("/rent/{}/{}", v.x, v.y);
    let s = Screen::push("rent", route)
        .title(format!("Tile {}, {}", v.x, v.y))
        .refresh_on([Key::tile(v.x, v.y), Key::wallet(), my_tiles_key()]);
    let grace_days = config.pricing.grace_days;
    match (&v.availability, &v.rental) {
        (Availability::Free, _) => free(config, v, s),
        (Availability::Yours(phase), Some(r)) => yours(config, v, r, *phase, s),
        (Availability::Taken { .. }, _) | (Availability::Yours(_), None) => {
            let until = match v.availability {
                Availability::Taken { until } => until,
                _ => v.now.unix_timestamp(),
            };
            s.body(ui![empty_state("This tile is taken")
                .icon(Icon::Lock)
                .message(format!(
                    "It resets on {}. After that its owner has {grace_days} days to extend \
                         before anyone else can buy it.",
                    short_date(at(until))
                )),])
        }
        (Availability::Reserved { until }, _) => {
            s.body(ui![empty_state("Held for its previous owner")
                .icon(Icon::Clock)
                .message(format!(
                    "It has reset, but its previous owner can extend it until {}. If they do \
                     not, anyone can buy it after that.",
                    short_date(at(*until))
                )),])
        }
    }
}

fn free(config: &Config, v: &RentView, s: Screen) -> Screen {
    let cheapest = config.pricing.durations_days.first().map_or(0, |d| {
        rental_price(*d, config.pricing.coins_per_day).unwrap_or_default()
    });
    let mut body: Vec<Component> = vec![
        key_value([
            (
                "Tile".to_owned(),
                DisplayValue::text(format!("{}, {}", v.x, v.y)),
            ),
            ("Your balance".to_owned(), DisplayValue::coins(v.balance)),
        ])
        .into(),
    ];
    if v.balance < cheapest {
        body.push(
            banner(
                Tone::Warning,
                format!(
                    "You have {}; the shortest period costs {}.",
                    coin_count(v.balance),
                    coin_count(cheapest)
                ),
            )
            .button(button("Open wallet", Action::navigate("/wallet")).icon(Icon::Wallet))
            .into(),
        );
    }
    let now = v.now;
    let resets_on = move |d: u32| {
        rules::new_period(now.unix_timestamp(), d)
            .ok()
            .map(|(_, end)| at(end))
    };
    body.push(
        section(
            "Buy",
            ui![rent_form(config, v.x, v.y, &v.archived, &resets_on)],
        )
        .into(),
    );
    body.push(
        caption(format!(
            "You pay now and the tile is yours at once. On its reset date it leaves the wall; you \
             then have {} days to extend before anyone else can buy it. Coins are not refunded.",
            config.pricing.grace_days
        ))
        .into(),
    );
    body.push(super::crm_content(
        "blocks/why-a-tile",
        "What a listing gets you",
        super::LISTING_FEATURES,
    ));
    s.body(body).footer(ui![button(
        "Buy",
        Action::submit_form("rental.create", RENT_FORM)
    )
    .primary()
    .icon(Icon::Coin)])
}

fn yours(config: &Config, v: &RentView, r: &Rental, phase: Phase, s: Screen) -> Screen {
    let mut body: Vec<Component> = Vec::new();
    if phase == Phase::Grace {
        body.push(
            banner(
                Tone::Warning,
                format!(
                    "This tile reset on {} and is off the wall. You can extend it until {}; until \
                     then nobody else can buy it.",
                    short_date(r.end),
                    short_date(r.blocked_until)
                ),
            )
            .title("Reset")
            .into(),
        );
    }
    body.push(
        key_value([
            (
                "Tile".to_owned(),
                DisplayValue::text(format!("{}, {}", v.x, v.y)),
            ),
            (
                "Resets on".to_owned(),
                DisplayValue::datetime(rfc3339(r.end), DateStyle::Date),
            ),
            (
                "Listing".to_owned(),
                DisplayValue::text(
                    v.listing_title
                        .clone()
                        .unwrap_or_else(|| "None yet".to_owned()),
                ),
            ),
            ("Your balance".to_owned(), DisplayValue::coins(v.balance)),
        ])
        .into(),
    );
    body.push(
        group(ui![row(if r.listing_id.is_some() {
            "Edit listing"
        } else {
            "Set up your listing"
        })
        .icon(Icon::Edit)
        .subtitle("Title, pictures, link and colour")
        .action(Action::navigate(format!(
            "/listing/edit?rental={}",
            r.id
        )))])
        .into(),
    );
    let pricing = pricing(config);
    let caps = caps(config);
    let grace = r.blocked_until.unix_timestamp() - r.end.unix_timestamp();
    let allowed: Vec<u32> = config
        .pricing
        .durations_days
        .iter()
        .copied()
        .filter(|d| {
            pricing.quote(*d, &caps).is_ok()
                && rules::renew(
                    r.end.unix_timestamp(),
                    grace,
                    v.now.unix_timestamp(),
                    *d,
                    &caps,
                )
                .is_ok()
        })
        .collect();
    if allowed.is_empty() {
        body.push(
            caption(format!(
                "It cannot be extended yet: a tile can reset at most {} days from today. Come back \
                 closer to its reset date.",
                config.limits.rentals.max_paid_ahead_days
            ))
            .into(),
        );
        return s.body(body);
    }
    let (end, now) = (r.end.unix_timestamp(), v.now.unix_timestamp());
    let resets_on = move |d: u32| rules::renew(end, grace, now, d, &caps).ok().map(at);
    body.push(
        section(
            "Extend",
            ui![
                renew_form(config, r.id, &allowed, &resets_on),
                caption(if phase == Phase::Grace {
                    "Extending now puts the tile back on the wall from today."
                } else {
                    "Extending adds the days after the current reset date."
                }),
            ],
        )
        .into(),
    );
    s.body(body).footer(ui![button(
        "Extend",
        Action::submit_form("rental.renew", RENEW_FORM)
    )
    .primary()
    .icon(Icon::Refresh)])
}
