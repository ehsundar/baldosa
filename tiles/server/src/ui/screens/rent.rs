//! `/rent/{x}/{y}`: buy an empty tile, or extend one's own (`tiles/docs/api.md` §3.1,
//! `tiles/docs/coins-and-rentals.md` §5–6). Prices per duration come from `[pricing]`; the balance from the
//! wallet; durations a renewal cannot buy (paid-ahead cap) are left out.
//!
//! | Tile | Viewer sees |
//! |---|---|
//! | free | durations with their reset date and price, an optional ad (not on a tile) to show at once, balance, "Buy" |
//! | free, and the viewer never had a tile | their first tile: a picture, then a fixed length ([`first_tile`]) |
//! | the viewer's, paid | reset date, listing, extensions still allowed ("Extended period: N coins"), "Extend" |
//! | the viewer's, in its grace window | a notice with the last day to extend, then as above |
//! | someone else's (paid or in grace) | "taken" / "held for its previous owner" |
//!
//! A viewer holding passes from the store (`tiles/docs/coins-and-rentals.md` §8) also sees "Use a tile
//! pass" on a free tile and "Use a renewal pass" on their own: a second form that submits the same
//! action with `pay_with = "pass"` and a pass length as `days`.
//!
//! User-facing copy says "buy", "resets on" and "extend", never "rent" (decision log 2026-12-02).

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use tiles_core::{
    passes::{PassKind, day_count},
    pricing::rental_price,
    rentals::{self as rules, Availability, Blocking, Phase},
};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    passes::{self, PassBalance},
    rentals::{caps, pricing},
    repo::{
        listings::{self, OwnListing},
        rentals::{self, Rental},
        world,
    },
    ui::{RouteParams, UiCtx},
};

use super::{first_tile, my_tiles::my_tiles_key, rfc3339, short_date};

/// Form ids and input names shared with `rental.create` / `rental.renew`.
pub const RENT_FORM: &str = "rent";
pub const RENEW_FORM: &str = "renew";
pub const DAYS: &str = "days";
pub const X: &str = "x";
pub const Y: &str = "y";
pub const LISTING_ID: &str = "listing_id";
pub const RENTAL_ID: &str = "rental_id";
/// Forms that pay with a pass, and the input saying so (`coins` when absent).
pub const RENT_PASS_FORM: &str = "rent_pass";
pub const RENEW_PASS_FORM: &str = "renew_pass";
pub const PAY_WITH: &str = "pay_with";
pub const PAY_WITH_PASS: &str = "pass";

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
    /// The member's coins; `None` when the wallet cannot be read right now (`store` mode with the store
    /// unreachable): prices and passes are still offered, the hold is the real check.
    pub balance: Option<i64>,
    /// Archived listings the viewer may show on a new rental.
    pub archived: Vec<OwnListing>,
    /// The one they came with (`/rent/{x}/{y}/with/{listing_id}`), chosen already in the menu.
    pub chosen: Option<Uuid>,
    /// The viewer's unused passes (all kinds).
    pub passes: Vec<PassBalance>,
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
        let balance = match ctx.state.wallet.balance(user.user_id).await {
            Ok(b) => Some(b),
            Err(e) => {
                tracing::warn!(error = %e, "wallet balance unavailable");
                None
            }
        };
        let passes = passes::balances(db, user.user_id).await?;
        if availability == Availability::Free
            && is_first_tile(db, ctx.config(), user.user_id, &passes).await?
        {
            let v = first_tile::FirstTile {
                x,
                y,
                balance,
                ads: archived,
                now,
            };
            return Ok(match p.path("listing_id") {
                Err(_) => first_tile::start(ctx.config(), &v),
                Ok(id) => {
                    let ad = v
                        .ads
                        .iter()
                        .find(|a| a.id.to_string() == id && a.moderation != "hidden")
                        .ok_or(ApiError::NotFound)?;
                    let from = |k: &str| p.query(k).and_then(|v| v.parse().ok());
                    let from = from("from_x").zip(from("from_y"));
                    first_tile::confirm(ctx.config(), &v, ad, &user.display_name, from)
                }
            });
        }
        Ok(screen(
            ctx.config(),
            &RentView {
                x,
                y,
                availability,
                rental,
                listing_title,
                balance,
                archived,
                chosen: p.path("listing_id").ok().and_then(|id| id.parse().ok()),
                passes,
                now,
            },
        ))
    })
}

/// Whether `user` buys their next tile on the first-tile path: they never had one, and hold no tile pass
/// (`passes`), which would need the ordinary buy screen. The screen and `rental.create` both ask here.
pub async fn is_first_tile(
    db: &sqlx::PgPool,
    config: &Config,
    user: Uuid,
    passes: &[PassBalance],
) -> Result<bool, sqlx::Error> {
    Ok(config.pricing.first_tile_days != 0
        && passes::of_kind(passes, PassKind::Tile).is_empty()
        && !rentals::had_any(db, user).await?)
}

pub(super) fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// When a duration bought now would reset the tile (`None` when unknown, e.g. in action validation).
pub type ResetsOn<'a> = &'a dyn Fn(u32) -> Option<OffsetDateTime>;

pub(super) fn coin_count(c: i64) -> String {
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

/// The pass choice: one option per pass length the viewer holds, with its reset date and how many are
/// left.
fn pass_choice(kind: PassKind, passes: &[PassBalance], resets_on: ResetsOn<'_>) -> Choice {
    let options = passes
        .iter()
        .map(|b| {
            let label = match resets_on(b.days) {
                Some(t) => format!("{} · resets on {}", day_count(b.days), short_date(t)),
                None => day_count(b.days),
            };
            option(b.days.to_string(), label).detail(format!(
                "{} ({} left)",
                kind.name(),
                b.available
            ))
        })
        .collect();
    let label = match kind {
        PassKind::Tile => "How long",
        PassKind::Renewal => "Extend by",
    };
    let mut c = choice(DAYS, label, options).required();
    if let Some(first) = passes.first() {
        c = c.value(first.days.to_string());
    }
    c
}

/// "Use a tile pass (2 left)" with one pass length, else "Use a tile pass".
pub fn use_pass_label(kind: PassKind, passes: &[PassBalance]) -> String {
    let what = match kind {
        PassKind::Tile => "Use a tile pass",
        PassKind::Renewal => "Use a renewal pass",
    };
    match passes {
        [only] => format!("{what} ({} left)", only.available),
        _ => what.to_owned(),
    }
}

/// The optional menu of the viewer's ads not on a tile, to show on a new rental.
fn listing_choice(archived: &[OwnListing], chosen: Option<Uuid>) -> Option<Component> {
    if archived.is_empty() {
        return None;
    }
    let mut options =
        vec![option("", "Choose after buying").detail("Pick an ad or make a new one")];
    options.extend(archived.iter().map(|l| {
        let o = option(l.id.to_string(), l.title.clone());
        if l.moderation == "hidden" {
            o.detail("Hidden by a moderator")
        } else {
            o
        }
    }));
    Some(
        choice(LISTING_ID, "Show on the tile", options)
            .style(ChoiceStyle::Menu)
            .value(
                chosen
                    .filter(|c| archived.iter().any(|a| a.id == *c))
                    .map_or_else(String::new, |c| c.to_string()),
            )
            .into(),
    )
}

/// The tile-pass form for a free tile (`passes`: the viewer's usable tile passes);
/// `rental.create` with `pay_with = "pass"` checks submissions with it.
pub fn rent_pass_form(
    x: i32,
    y: i32,
    passes: &[PassBalance],
    archived: &[OwnListing],
    chosen: Option<Uuid>,
    resets_on: ResetsOn<'_>,
) -> Form {
    let mut children: Vec<Component> = vec![
        pass_choice(PassKind::Tile, passes, resets_on).into(),
        hidden(X, x).into(),
        hidden(Y, y).into(),
        hidden(PAY_WITH, PAY_WITH_PASS).into(),
    ];
    children.extend(listing_choice(archived, chosen));
    form(RENT_PASS_FORM, children).on_submit(Action::submit("rental.create"))
}

/// The renewal-pass form (`passes`: the viewer's renewal passes this rental can still take).
pub fn renew_pass_form(rental: Uuid, passes: &[PassBalance], resets_on: ResetsOn<'_>) -> Form {
    form(
        RENEW_PASS_FORM,
        ui![
            pass_choice(PassKind::Renewal, passes, resets_on),
            hidden(RENTAL_ID, rental.to_string()),
            hidden(PAY_WITH, PAY_WITH_PASS),
        ],
    )
    .on_submit(Action::submit("rental.renew"))
}

/// The rent form for a free tile; `rental.create` checks submissions with it.
pub fn rent_form(
    config: &Config,
    x: i32,
    y: i32,
    archived: &[OwnListing],
    chosen: Option<Uuid>,
    resets_on: ResetsOn<'_>,
) -> Form {
    let mut children: Vec<Component> = vec![
        days_choice(config, &config.pricing.durations_days, resets_on, false).into(),
        hidden(X, x).into(),
        hidden(Y, y).into(),
    ];
    children.extend(listing_choice(archived, chosen));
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
        (a, _) => s.body(ui![not_yours(a, v.now, grace_days)]),
    }
}

/// Why someone else's tile cannot be bought now, and when it can (the buy screen and the tile's sheet).
pub fn not_yours(a: &Availability, now: OffsetDateTime, grace_days: u32) -> EmptyState {
    if let Availability::Reserved { until } = a {
        return empty_state("Held for its previous owner")
            .icon(Icon::Clock)
            .message(format!(
                "It has reset, but its previous owner can extend it until {}. If they do not, anyone \
                 can buy it after that.",
                short_date(at(*until))
            ));
    }
    let until = match a {
        Availability::Taken { until } => *until,
        _ => now.unix_timestamp(),
    };
    empty_state("This tile is taken")
        .icon(Icon::Lock)
        .message(format!(
            "It resets on {}. After that its owner has {grace_days} days to extend before anyone else \
             can buy it.",
            short_date(at(until))
        ))
}

fn balance_value(b: Option<i64>) -> DisplayValue {
    match b {
        Some(b) => DisplayValue::coins(b),
        None => DisplayValue::text("Unavailable right now"),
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
            ("Your balance".to_owned(), balance_value(v.balance)),
        ])
        .into(),
    ];
    let caps = caps(config);
    let tile_passes: Vec<PassBalance> = passes::of_kind(&v.passes, PassKind::Tile)
        .into_iter()
        .filter(|b| rules::check_pass_days(b.days, &caps).is_ok())
        .collect();
    if let Some(balance) = v.balance
        && balance < cheapest
        && tile_passes.is_empty()
    {
        body.push(
            banner(
                Tone::Warning,
                format!(
                    "You have {}; the shortest period costs {}.",
                    coin_count(balance),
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
    if !tile_passes.is_empty() {
        body.push(
            section(
                "Use a pass",
                ui![
                    rent_pass_form(v.x, v.y, &tile_passes, &v.archived, v.chosen, &resets_on),
                    button(
                        use_pass_label(PassKind::Tile, &tile_passes),
                        Action::submit_form("rental.create", RENT_PASS_FORM)
                    )
                    .icon(Icon::Ticket),
                ],
            )
            .footer("A tile pass buys the tile for exactly its days, without coins.")
            .into(),
        );
    }
    body.push(
        section(
            "Buy",
            ui![rent_form(
                config,
                v.x,
                v.y,
                &v.archived,
                v.chosen,
                &resets_on
            )],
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
    body.push(super::cms_content(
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
            ("Your balance".to_owned(), balance_value(v.balance)),
        ])
        .into(),
    );
    // Ads are CMS documents (ADR-0029): written in the CMS's screens, attached here.
    let pick = Action::navigate(ad_picker_route(r.id));
    body.push(
        group(match r.listing_id {
            Some(ad) => ui![
                row("Edit your ad")
                    .icon(Icon::Edit)
                    .subtitle("Title, picture, text, link and colour")
                    .action(Action::navigate(format!("/content/documents/{ad}/edit"))),
                row("Show another ad")
                    .icon(Icon::Image)
                    .subtitle("Pick one of your ads or make a new one")
                    .action(pick),
            ],
            None => ui![row("Choose an ad")
                .icon(Icon::Edit)
                .subtitle("Pick one of your ads or make a new one")
                .action(pick)],
        })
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
    let (end, now) = (r.end.unix_timestamp(), v.now.unix_timestamp());
    let renewal_passes: Vec<PassBalance> = passes::of_kind(&v.passes, PassKind::Renewal)
        .into_iter()
        .filter(|b| {
            rules::check_pass_days(b.days, &caps).is_ok()
                && rules::renew(end, grace, now, b.days, &caps).is_ok()
        })
        .collect();
    let resets_on = move |d: u32| rules::renew(end, grace, now, d, &caps).ok().map(at);
    if !renewal_passes.is_empty() {
        body.push(
            section(
                "Use a pass",
                ui![
                    renew_pass_form(r.id, &renewal_passes, &resets_on),
                    button(
                        use_pass_label(PassKind::Renewal, &renewal_passes),
                        Action::submit_form("rental.renew", RENEW_PASS_FORM)
                    )
                    .icon(Icon::Ticket),
                ],
            )
            .footer("A renewal pass extends the tile by exactly its days, without coins.")
            .into(),
        );
    }
    if allowed.is_empty() {
        if renewal_passes.is_empty() {
            body.push(
                caption(format!(
                    "It cannot be extended yet: a tile can reset at most {} days from today. Come \
                     back closer to its reset date.",
                    config.limits.rentals.max_paid_ahead_days
                ))
                .into(),
            );
        }
        return s.body(body);
    }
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

/// The CMS's ad picker for `rental`: picking (or making) an ad runs `rental.attach_ad`.
pub fn ad_picker_route(rental: uuid::Uuid) -> String {
    format!("/content/pick/tiles.ad?then=rental.attach_ad&rental_id={rental}")
}

/// The CMS's new-ad form for `rental`, for someone with nothing to pick.
pub fn new_ad_route(rental: uuid::Uuid) -> String {
    format!("/content/new/tiles.ad?then=rental.attach_ad&rental_id={rental}")
}
