//! `/rent/{x}/{y}`: rent an empty tile, or renew one's own (`docs/06-api.md` §3.1,
//! `docs/05-coins-and-rentals.md` §5–6). Prices per duration come from `[pricing]`; the balance from the
//! wallet; durations a renewal cannot buy (paid-ahead cap) are left out.
//!
//! | Tile | Viewer sees |
//! |---|---|
//! | free | durations with prices, an optional archived listing to show at once, balance, "Rent" |
//! | the viewer's, paid | paid-until date, listing, durations still allowed, "Renew" |
//! | the viewer's, in its grace window | a warning with the last day to renew, then as above |
//! | someone else's (paid or in grace) | "taken" / "reserved for its previous renter" |

use baldosa_core::{
    pricing::rental_price,
    rentals::{self as rules, Availability, Blocking, Phase},
};
use baldosa_ui::{Screen, build::*};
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

/// The duration choice: one option per offered duration in `days`, with its price.
fn days_choice(config: &Config, days: &[u32]) -> Choice {
    let options = days
        .iter()
        .map(|d| {
            let price = rental_price(*d, config.pricing.coins_per_day).unwrap_or_default();
            option(d.to_string(), format!("{d} days")).detail(format!("{price} coins"))
        })
        .collect();
    let mut c = choice(DAYS, "How long", options).required();
    if let Some(first) = days.first() {
        c = c.value(first.to_string());
    }
    c
}

/// The rent form for a free tile; `rental.create` checks submissions with it.
pub fn rent_form(config: &Config, x: i32, y: i32, archived: &[OwnListing]) -> Form {
    let mut children: Vec<Component> = vec![
        days_choice(config, &config.pricing.durations_days).into(),
        hidden(X, x).into(),
        hidden(Y, y).into(),
    ];
    if !archived.is_empty() {
        let mut options = vec![option("", "A new listing").detail("Set it up after renting")];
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

/// The renewal form: only the durations the paid-ahead cap still allows.
pub fn renew_form(config: &Config, rental: Uuid, days: &[u32]) -> Form {
    form(
        RENEW_FORM,
        ui![
            days_choice(config, days),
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
                    "It is rented until {}. After that its renter has {grace_days} days to \
                         renew before anyone else can rent it.",
                    short_date(at(until))
                )),])
        }
        (Availability::Reserved { until }, _) => {
            s.body(ui![empty_state("Reserved for its previous renter")
                .icon(Icon::Clock)
                .message(format!(
                    "Its rental has ended, but the previous renter can renew it until {}. If they \
                     do not, anyone can rent it after that.",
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
                    "You have {} coins; the shortest rental costs {cheapest}. Redeem a voucher in \
                     your wallet to get more.",
                    v.balance
                ),
            )
            .button(button("Open wallet", Action::navigate("/wallet")).icon(Icon::Wallet))
            .into(),
        );
    }
    body.push(section("Rent", ui![rent_form(config, v.x, v.y, &v.archived)]).into());
    body.push(
        caption(format!(
            "You pay now and the tile is yours at once. When the rental ends you have {} days to \
             renew before anyone else can rent the tile. Coins are not refunded.",
            config.pricing.grace_days
        ))
        .into(),
    );
    s.body(body).footer(ui![button(
        "Rent",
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
                    "Your rental ended on {} and the tile is off the wall. Renew by {} to keep it; \
                     until then nobody else can rent it.",
                    short_date(r.end),
                    short_date(r.blocked_until)
                ),
            )
            .title("Expiring")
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
                "Paid until".to_owned(),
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
                "This tile is already paid for as far ahead as allowed ({} days).",
                config.limits.rentals.max_paid_ahead_days
            ))
            .into(),
        );
        return s.body(body);
    }
    body.push(
        section(
            "Renew",
            ui![
                renew_form(config, r.id, &allowed),
                caption(if phase == Phase::Grace {
                    "Renewing now puts the tile back on the wall from today."
                } else {
                    "Renewing adds the days after the current end date."
                }),
            ],
        )
        .into(),
    );
    s.body(body).footer(ui![button(
        "Renew",
        Action::submit_form("rental.renew", RENEW_FORM)
    )
    .primary()
    .icon(Icon::Refresh)])
}
