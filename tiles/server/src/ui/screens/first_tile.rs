//! A person's first tile (`tiles/docs/coins-and-rentals.md` §6): the buy screen's place on a free tile
//! until they have had one. Their picture comes first, the coins last, and the length is fixed
//! (`pricing.first_tile_days`), so there is one thing to do on each screen.
//!
//! 1. `/rent/{x}/{y}`: what they get, and "Add your picture" (the CMS's new-ad form, or an ad they
//!    already made). The form's `then` is `rental.choose_ad`.
//! 2. `/rent/{x}/{y}/with/{listing_id}`: what it costs, as days of light, and one button. It submits
//!    `rental.create`, like every other purchase. With `?from_x=…&from_y=…` they were moved here, because
//!    the tile they had chosen was taken meanwhile.
//! 3. `/up/{x}/{y}`: it is on the wall. The app rings the tile and turns the lights back up.
//!
//! The web app comes in at step 2: it does step 1 on the device, before anyone signs in (ADR-0063).

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use tiles_core::{passes::day_count, pricing::rental_price, rentals as rules};

use super::{long_day, my_tiles::my_tiles_key, rent, week_day};
use crate::{
    config::Config,
    error::ApiError,
    repo::{
        listings::OwnListing,
        rentals::{self, Rental},
    },
    ui::{RouteParams, UiCtx},
};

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

/// Where the tile they had chosen was, seen from the one they got: "one down" or "to the nearest free one".
fn moved(v: &FirstTile, from: (i32, i32)) -> &'static str {
    match (
        i64::from(v.x) - i64::from(from.0),
        i64::from(v.y) - i64::from(from.1),
    ) {
        (0, 1) => "one down",
        (0, -1) => "one up",
        (1, 0) => "one to the right",
        (-1, 0) => "one to the left",
        _ => "to the nearest free one",
    }
}

/// Step 2, with `ad` (one of `v.ads`): what it costs, as light. The picture itself is on the wall behind it.
/// `from`: the tile that was taken while they were deciding.
pub fn confirm(
    config: &Config,
    v: &FirstTile,
    ad: &OwnListing,
    name: &str,
    from: Option<(i32, i32)>,
) -> Screen {
    let days = config.pricing.first_tile_days;
    let price = price(config);
    let coins = rent::coin_count(price);
    let free = free_days(config).is_some() && v.balance.is_none_or(|b| b >= price);
    let title = match (from, free) {
        (Some(_), _) => "Someone was faster".to_owned(),
        (None, true) if days == 30 => "Your first month\u{2019}s on us".to_owned(),
        (None, true) => format!("Your first {} are on us", day_count(days)),
        (None, false) => "Light your tile".to_owned(),
    };
    let day = match config.pricing.coins_per_day {
        1 => "One coin lights your tile for one day.".to_owned(),
        n => format!("{n} coins light your tile for one day."),
    };
    let message = match from {
        Some(from) => format!(
            "That tile has just gone, so we moved you {}. No coins were used.",
            moved(v, from)
        ),
        None if free => match name.split_whitespace().next() {
            Some(first) => format!("Here are {coins}, {first}. {day}"),
            None => format!("Here are {coins}. {day}"),
        },
        None => day,
    };
    let mut body = ui![
        text(title).style(TextStyle::Title),
        text(message).tone(TextTone::Secondary),
    ];
    let short = too_few(config, v);
    let can_pay = short.is_none();
    body.extend(short);
    if from.is_none() {
        body.push(squares(format!("{days} of {days} days, all lit"), days, days).into());
        let mut facts = Vec::new();
        if let Ok((_, end)) = rules::new_period(v.now.unix_timestamp(), days) {
            facts.push((
                "Comes down".to_owned(),
                DisplayValue::text(week_day(rent::at(end))),
            ));
        }
        if let Some(left) = v.balance.map(|b| b - price).filter(|b| *b >= 0) {
            facts.push((
                "Coins left after".to_owned(),
                DisplayValue::text(left.to_string()),
            ));
        }
        if !facts.is_empty() {
            body.push(key_value(facts).into());
        }
    }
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
    let mut s = Screen::sheet("first_tile", confirm_route(v.x, v.y, ad.id))
        .refresh_on([Key::tile(v.x, v.y), Key::wallet(), my_tiles_key()])
        .body(body);
    if can_pay {
        let it = if from.is_some() { "this one" } else { "it" };
        s = s.footer(ui![button(
            format!("Light {it} for {coins}"),
            Action::submit_form("rental.create", FORM)
        )
        .primary()]);
    }
    s
}

/// `/up/{x}/{y}`: where a picture ends that has just gone up.
pub fn up_route(x: i32, y: i32) -> String {
    format!("/up/{x}/{y}")
}

pub fn build_up<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let now = crate::rentals::truncate(OffsetDateTime::now_utc());
        let (x, y) = (p.int("x")?, p.int("y")?);
        let rental = rentals::blocking(&ctx.state.db, x, y, now)
            .await?
            .filter(|r| r.renter_id == user.user_id)
            .ok_or(ApiError::NotFound)?;
        Ok(up(ctx.config(), &rental))
    })
}

/// The screen (pure: snapshot-tested).
pub fn up(config: &Config, r: &Rental) -> Screen {
    let url = config.messaging.tile_url(r.x, r.y);
    let mut footer = Vec::new();
    // BUI opens and shares `https` links only; there is none in development.
    if url.starts_with("https://") {
        footer.push(
            button("Send it to a friend", Action::share(url, None))
                .primary()
                .icon(Icon::Share)
                .into(),
        );
    }
    if let Some(ad) = r.listing_id {
        footer.push(
            button(
                "Add a link or a few words",
                Action::navigate(format!("/content/documents/{ad}/edit")),
            )
            .into(),
        );
    }
    footer.push(
        button("Look around", Action::grid_focus(r.x, r.y, None))
            .style(ButtonStyle::Plain)
            .into(),
    );
    Screen::sheet("up", up_route(r.x, r.y))
        .refresh_on([Key::tile(r.x, r.y)])
        .body(ui![
            text("You\u{2019}re on the wall").style(TextStyle::Title),
            text(format!(
                "Anyone can see it now. It stays up until {}.",
                long_day(r.end)
            ))
            .tone(TextTone::Secondary),
        ])
        .footer(footer)
}
