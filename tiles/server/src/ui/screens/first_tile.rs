//! A person's first tile (`tiles/docs/coins-and-rentals.md` §6): the buy screen's place on a free tile
//! until they have had one. Their picture comes first, the coins last, and the length is fixed
//! (`pricing.first_tile_days`), so there is one thing to do on each screen.
//!
//! 1. `/rent/{x}/{y}`: what they get, and "Add your picture" (the CMS's new-ad form, or an ad they
//!    already made). The form's `then` is `rental.choose_ad`.
//! 2. `/rent/{x}/{y}/with/{listing_id}`: the ad as others will see it, what it costs, one button. It
//!    submits `rental.create`, like every other purchase.

use bui::{Screen, build::*};
use time::OffsetDateTime;
use uuid::Uuid;

use tiles_core::{passes::day_count, pricing::rental_price, rentals as rules};

use super::{my_tiles::my_tiles_key, rent, short_date};
use crate::{config::Config, repo::listings::OwnListing};

pub const FORM: &str = "first_tile";

/// Everything the two screens show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstTile {
    pub x: i32,
    pub y: i32,
    /// `None` when the wallet cannot be read right now.
    pub balance: Option<i64>,
    /// Their ads, newest first: from an attempt they did not finish.
    pub ads: Vec<OwnListing>,
    pub now: OffsetDateTime,
}

/// `/rent/{x}/{y}/with/{listing_id}`.
pub fn confirm_route(x: i32, y: i32, ad: Uuid) -> String {
    format!("/rent/{x}/{y}/with/{ad}")
}

fn choose(kind: &str, x: i32, y: i32) -> String {
    format!("/content/{kind}/tiles.ad?then=rental.choose_ad&x={x}&y={y}")
}

/// The CMS's form for a first picture, which leads to [`confirm`].
pub fn new_ad_route(x: i32, y: i32) -> String {
    choose("new", x, y)
}

/// How long a new person's welcome coins pay for a first tile: `None` when they do not.
pub fn free_days(config: &Config) -> Option<u32> {
    let days = config.pricing.first_tile_days;
    (days != 0 && config.coins.welcome_bonus >= price(config)).then_some(days)
}

pub(super) fn price(config: &Config) -> i64 {
    rental_price(config.pricing.first_tile_days, config.pricing.coins_per_day).unwrap_or_default()
}

/// "You have 0 coins; …", when they cannot pay for it.
fn too_few(config: &Config, v: &FirstTile) -> Option<Component> {
    let price = price(config);
    let balance = v.balance.filter(|b| *b < price)?;
    Some(
        banner(
            Tone::Warning,
            format!(
                "You have {}; your first tile costs {}.",
                rent::coin_count(balance),
                rent::coin_count(price)
            ),
        )
        .button(button("Open wallet", Action::navigate("/wallet")).icon(Icon::Wallet))
        .into(),
    )
}

fn base(v: &FirstTile, route: String) -> Screen {
    Screen::push("first_tile", route).refresh_on([
        Key::tile(v.x, v.y),
        Key::wallet(),
        my_tiles_key(),
    ])
}

/// Step 1.
pub fn start(config: &Config, v: &FirstTile) -> Screen {
    let days = day_count(config.pricing.first_tile_days);
    let mut body: Vec<Component> = vec![
        text(format!("Your picture here for {days}"))
            .style(TextStyle::Title)
            .into(),
    ];
    match (too_few(config, v), v.balance) {
        (Some(warning), _) => body.push(warning),
        (None, Some(balance)) => body.push(
            text(format!(
                "It costs {}. You have {balance}.",
                rent::coin_count(price(config))
            ))
            .into(),
        ),
        (None, None) => {
            body.push(text(format!("It costs {}.", rent::coin_count(price(config)))).into())
        }
    }
    let s = base(v, format!("/rent/{}/{}", v.x, v.y)).title(format!("Tile {}, {}", v.x, v.y));
    let add = Action::navigate(choose("new", v.x, v.y));
    match v.ads.iter().find(|a| a.moderation != "hidden") {
        None => s.body(body).footer(ui![button("Add your picture", add)
            .primary()
            .icon(Icon::Image)]),
        Some(ad) => {
            body.push(
                group(ui![
                    row("Add another picture").icon(Icon::Add).action(add),
                    row("Your pictures")
                        .icon(Icon::Image)
                        .action(Action::navigate(choose("pick", v.x, v.y))),
                ])
                .into(),
            );
            s.body(body).footer(ui![button(
                format!("Use \u{201c}{}\u{201d}", ad.title),
                Action::navigate(confirm_route(v.x, v.y, ad.id))
            )
            .primary()
            .icon(Icon::Image)])
        }
    }
}

/// Step 2, with `ad` (one of `v.ads`).
pub fn confirm(config: &Config, v: &FirstTile, ad: &OwnListing) -> Screen {
    let days = config.pricing.first_tile_days;
    let price = price(config);
    let until = rules::new_period(v.now.unix_timestamp(), days)
        .ok()
        .map(|(_, end)| short_date(rent::at(end)));
    let mut body = Vec::new();
    let short = too_few(config, v);
    let can_pay = short.is_none();
    body.extend(short);
    // The picture first: it is what they are deciding about.
    body.push(
        embed(
            format!("/content/documents/{}", ad.id),
            caption(ad.title.clone()),
        )
        .into(),
    );
    let mut facts = vec![(
        "On the wall".to_owned(),
        DisplayValue::text(until.map_or_else(|| day_count(days), |t| format!("until {t}"))),
    )];
    if let Some(b) = v.balance {
        facts.push(("Your coins".to_owned(), DisplayValue::coins(b)));
    }
    body.push(key_value(facts).into());
    body.push(
        caption(format!(
            "After that you have {} to keep it. Coins are not refunded.",
            day_count(config.pricing.grace_days)
        ))
        .into(),
    );
    body.push(
        form(
            FORM,
            ui![
                hidden(rent::X, v.x),
                hidden(rent::Y, v.y),
                hidden(rent::DAYS, days.to_string()),
                hidden(rent::LISTING_ID, ad.id.to_string()),
            ],
        )
        .on_submit(Action::submit("rental.create"))
        .into(),
    );
    let s = base(v, confirm_route(v.x, v.y, ad.id))
        .detents([bui::Detent::Large])
        .title(format!("Tile {}, {}", v.x, v.y))
        .body(body);
    if !can_pay {
        return s;
    }
    s.footer(ui![button(
        format!("Put it on the wall for {}", rent::coin_count(price)),
        Action::submit_form("rental.create", FORM)
    )
    .primary()
    .icon(Icon::Check)])
}
