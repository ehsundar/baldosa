//! `/rent/{x}/{y}`: put a picture on a free tile, or keep one's own up longer (`tiles/docs/api.md` §3.1,
//! `tiles/docs/coins-and-rentals.md` §5–6). A coin is a day (`[pricing]`), so the lengths on offer follow
//! from the member's coins and from how far ahead a tile may be paid: two usual ones and as many days as
//! possible ([`rules::offers`], ADR-0065).
//!
//! | Tile | Viewer sees |
//! |---|---|
//! | free | "Put up a picture": their saved pictures, a new one, three lengths, one button |
//! | free, and the viewer never had a tile | their first tile: a picture, then a fixed length ([`first_tile`]) |
//! | the viewer's, paid | "Keep it up longer": the days left and the days added as squares, three lengths |
//! | the viewer's, held for them | "Light it again": the same, from now |
//! | someone else's (paid or held) | until when |
//!
//! `/rent/{x}/{y}/with/{listing_id}` is a free tile with the picture chosen already ([`first_tile::confirm`]).
//!
//! A viewer holding passes from the store (`tiles/docs/coins-and-rentals.md` §8) also sees "Use a tile
//! pass" on a free tile and "Use a renewal pass" on their own: a second form that submits the same
//! action with `pay_with = "pass"` and a pass length as `days`.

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
    rentals::caps,
    repo::{
        listings::{self, OwnListing},
        rentals::{self, Rental},
        world,
    },
    ui::{RouteParams, UiCtx},
};

use super::{first_tile, long_day, my_tiles::my_tiles_key, short_date, tile::SheetUrls};

/// Form ids and input names shared with `rental.create` / `rental.renew`.
pub const RENT_FORM: &str = "rent";
pub const RENEW_FORM: &str = "renew";
pub const DAYS: &str = "days";
pub const X: &str = "x";
pub const Y: &str = "y";
pub const LISTING_ID: &str = "listing_id";
/// The query naming the picture to choose first.
pub const PICTURE: &str = "picture";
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
    /// Its picture was taken off the wall: the days wait, so nobody knows yet until when it is taken.
    pub paused: bool,
    /// The member's coins; `None` when the wallet cannot be read right now (`store` mode with the store
    /// unreachable): prices and passes are still offered, the hold is the real check.
    pub balance: Option<i64>,
    /// The viewer's pictures that are not on the wall, newest first.
    pub archived: Vec<OwnListing>,
    /// The one they came with (`?picture=…`), chosen already.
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
        let paused = blocking.as_ref().is_some_and(|r| r.paused_at.is_some());
        let rental = blocking.filter(|r| r.renter_id == user.user_id);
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
        if availability == Availability::Free {
            let first = is_first_tile(db, ctx.config(), user.user_id, &passes).await?;
            let v = first_tile::FirstTile {
                x,
                y,
                balance,
                ads: archived.clone(),
                now,
                first,
            };
            if let Ok(id) = p.path(LISTING_ID) {
                let ad = v
                    .ads
                    .iter()
                    .find(|a| a.id.to_string() == id && a.moderation != "hidden")
                    .ok_or(ApiError::NotFound)?;
                let from = |k: &str| p.query(k).and_then(|v| v.parse().ok());
                let from = from("from_x").zip(from("from_y"));
                let days = p.query(DAYS).and_then(|d| d.parse().ok());
                return Ok(first_tile::confirm(
                    ctx.config(),
                    &v,
                    ad,
                    &user.display_name,
                    from,
                    days,
                ));
            }
            if first {
                return Ok(first_tile::start(ctx.config(), &v));
            }
        }
        Ok(screen(
            ctx.config(),
            &RentView {
                x,
                y,
                availability,
                rental,
                paused,
                balance,
                archived,
                chosen: p.query(PICTURE).and_then(|id| id.parse().ok()),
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

/// When a tile lit for so many days would come down (`None` when unknown, e.g. in action validation).
pub type ResetsOn<'a> = &'a dyn Fn(u32) -> Option<OffsetDateTime>;

pub fn coin_count(c: i64) -> String {
    if c == 1 {
        "1 coin".to_owned()
    } else {
        format!("{c} coins")
    }
}

/// How many days `balance` pays for; without a limit while the wallet cannot say (the hold is the check).
pub(super) fn affordable(config: &Config, balance: Option<i64>) -> u32 {
    balance.map_or(u32::MAX, |b| {
        u32::try_from(b.max(0) / config.pricing.coins_per_day.max(1)).unwrap_or(u32::MAX)
    })
}

/// The lengths to choose from, when there is room for `room` days.
pub(super) fn lengths(config: &Config, balance: Option<i64>, room: u32) -> Vec<u32> {
    let most = affordable(config, balance).min(room);
    rules::offers(&config.pricing.durations_days, most)
}

/// The longest usual length: what a new picture goes up for when there are coins enough.
pub(super) fn usual_most(config: &Config) -> u32 {
    config.pricing.durations_days.last().copied().unwrap_or(1)
}

fn price(config: &Config, days: u32) -> i64 {
    rental_price(days, config.pricing.coins_per_day).unwrap_or_default()
}

/// "Comes down" and "Coins left after" for `days`.
pub(super) fn outcome(
    config: &Config,
    days: u32,
    balance: Option<i64>,
    comes_down: Option<OffsetDateTime>,
) -> Option<Component> {
    let mut facts = Vec::new();
    if let Some(end) = comes_down {
        facts.push((
            "Comes down".to_owned(),
            DisplayValue::text(super::week_day(end)),
        ));
    }
    if let Some(left) = balance.map(|b| b - price(config, days)).filter(|b| *b >= 0) {
        facts.push((
            "Coins left after".to_owned(),
            DisplayValue::text(left.to_string()),
        ));
    }
    (!facts.is_empty()).then(|| key_value(facts).into())
}

/// The lengths side by side, the longest chosen; under them what `shows` says about the chosen one.
pub(super) fn length_choice(
    config: &Config,
    days: &[u32],
    balance: Option<i64>,
    shows: &dyn Fn(u32) -> Vec<Component>,
) -> Choice {
    let options = days
        .iter()
        .map(|d| {
            let price = price(config, *d);
            let words = if balance == Some(price) {
                "all your coins".to_owned()
            } else {
                coin_count(price)
            };
            option(d.to_string(), day_count(*d))
                .detail(words)
                .shows(shows(*d))
        })
        .collect();
    let mut c = choice(DAYS, "How long", options)
        .style(ChoiceStyle::Segmented)
        .required();
    if let Some(most) = days.last() {
        c = c.value(most.to_string());
    }
    c
}

/// The two ways to more coins.
pub fn more_coins() -> Component {
    group(ui![
        row("Enter a code")
            .icon(Icon::Ticket)
            .action(Action::navigate(super::CODE_ROUTE)),
        row("Ask for coins")
            .icon(Icon::Mail)
            .subtitle("A real person reads it")
            .action(Action::navigate(super::ASK_ROUTE)),
    ])
    .into()
}

/// The pass choice: one option per pass length the viewer holds, with the day it comes down and how
/// many are left.
fn pass_choice(kind: PassKind, passes: &[PassBalance], resets_on: ResetsOn<'_>) -> Choice {
    let options = passes
        .iter()
        .map(|b| {
            let label = match resets_on(b.days) {
                Some(t) => format!("{} · until {}", day_count(b.days), short_date(t)),
                None => day_count(b.days),
            };
            option(b.days.to_string(), label).detail(format!(
                "{} ({} left)",
                kind.name(),
                b.available
            ))
        })
        .collect();
    let mut c = choice(DAYS, "How long", options).required();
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

/// The viewer's pictures to choose from: seen and shown ones only.
fn picture_choice(cdn: &SheetUrls, saved: &[&OwnListing], chosen: Option<Uuid>) -> Choice {
    let options = saved
        .iter()
        .filter_map(|l| {
            let image = super::my_tiles::picture_url(cdn, l.tile_image_id?);
            Some(option(l.id.to_string(), l.title.clone()).image(image))
        })
        .collect();
    let first = chosen
        .filter(|c| saved.iter().any(|l| l.id == *c))
        .or(saved.first().map(|l| l.id));
    let mut c = choice(LISTING_ID, "Which picture", options)
        .style(ChoiceStyle::Pictures)
        .required();
    if let Some(id) = first {
        c = c.value(id.to_string());
    }
    c
}

/// The tile-pass form for a free tile (`passes`: the viewer's usable tile passes);
/// `rental.create` with `pay_with = "pass"` checks submissions with it.
pub fn rent_pass_form(x: i32, y: i32, passes: &[PassBalance], resets_on: ResetsOn<'_>) -> Form {
    form(
        RENT_PASS_FORM,
        ui![
            pass_choice(PassKind::Tile, passes, resets_on),
            hidden(X, x),
            hidden(Y, y),
            hidden(PAY_WITH, PAY_WITH_PASS),
        ],
    )
    .on_submit(Action::submit("rental.create"))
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

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, v: &RentView) -> Screen {
    let route = format!("/rent/{}/{}", v.x, v.y);
    let s = Screen::sheet("rent", route).refresh_on([
        Key::tile(v.x, v.y),
        Key::wallet(),
        my_tiles_key(),
    ]);
    match (&v.availability, &v.rental) {
        (Availability::Free, _) => free(config, v, s),
        (Availability::Yours(phase), Some(r)) => yours(config, v, r, *phase, s),
        (a, _) => s
            .title(format!("Tile {}, {}", v.x, v.y))
            .body(ui![not_yours(
                a,
                v.paused,
                v.now,
                config.pricing.grace_days
            )]),
    }
}

/// Why someone else's tile cannot be had now, and when it can (this screen and the tile's sheet).
pub fn not_yours(
    a: &Availability,
    paused: bool,
    now: OffsetDateTime,
    grace_days: u32,
) -> EmptyState {
    if paused {
        return empty_state("This tile is taken")
            .icon(Icon::Lock)
            .message("Its picture is not on the wall right now.");
    }
    if let Availability::Reserved { until } = a {
        return empty_state("Held for the person who had it")
            .icon(Icon::Clock)
            .message(format!(
                "It is off the wall, and theirs until {}. After that anyone can have it.",
                long_day(at(*until))
            ));
    }
    let until = match a {
        Availability::Taken { until } => *until,
        _ => now.unix_timestamp(),
    };
    empty_state("This tile is taken")
        .icon(Icon::Lock)
        .message(format!(
            "It is up until {}. It is held for {} more, then anyone can have it.",
            long_day(at(until)),
            day_count(grace_days)
        ))
}

fn pass_section(kind: PassKind, passes: &[PassBalance], form: Form, action: Action) -> Component {
    section(
        "Use a pass",
        ui![
            form,
            button(use_pass_label(kind, passes), action).icon(Icon::Ticket),
        ],
    )
    .into()
}

/// "You're out of coins", with the two ways to more.
pub(super) fn out_of_coins(s: Screen, message: &str) -> Screen {
    s.body(ui![
        text("You\u{2019}re out of coins").style(TextStyle::Title),
        text(message).tone(TextTone::Secondary),
        more_coins(),
    ])
    .footer(ui![button("Back to the wall", Action::dismiss())])
}

fn free(config: &Config, v: &RentView, s: Screen) -> Screen {
    let caps = caps(config);
    let now = v.now;
    let comes_down = move |d: u32| {
        rules::new_period(now.unix_timestamp(), d)
            .ok()
            .map(|(_, end)| at(end))
    };
    let saved: Vec<&OwnListing> = v
        .archived
        .iter()
        .filter(|l| l.moderation != "hidden" && l.tile_image_id.is_some())
        .collect();
    let new_picture = Action::navigate(first_tile::new_ad_route(v.x, v.y));
    let mut body: Vec<Component> = Vec::new();
    let tile_passes: Vec<PassBalance> = passes::of_kind(&v.passes, PassKind::Tile)
        .into_iter()
        .filter(|b| rules::check_days(b.days, &caps).is_ok())
        .collect();
    if !tile_passes.is_empty() {
        body.push(pass_section(
            PassKind::Tile,
            &tile_passes,
            rent_pass_form(v.x, v.y, &tile_passes, &comes_down),
            Action::submit_form("rental.create", RENT_PASS_FORM),
        ));
    }
    let days = lengths(config, v.balance, usual_most(config));
    let s = s.title("Put up a picture");
    if saved.is_empty() {
        body.insert(
            0,
            text(match v.balance {
                Some(b) => format!("You have {}.", coin_count(b)),
                None => "Choose what to show here.".to_owned(),
            })
            .into(),
        );
        return s
            .body(body)
            .footer(ui![button("Choose a new picture", new_picture)
                .primary()
                .icon(Icon::Image)]);
    }
    let button_of = |d: u32| -> Vec<Component> {
        outcome(config, d, v.balance, comes_down(d))
            .into_iter()
            .chain(ui![button(
                format!("Light it for {}", coin_count(price(config, d))),
                Action::submit("rental.create")
            )
            .primary()])
            .collect()
    };
    let mut fields = ui![
        picture_choice(&SheetUrls::from(config), &saved, v.chosen),
        button("Choose a new picture", new_picture).icon(Icon::Image),
        hidden(X, v.x),
        hidden(Y, v.y),
    ];
    if days.is_empty() {
        body.push(form(RENT_FORM, fields).into());
        body.push(
            section(
                "You\u{2019}re out of coins",
                ui![
                    text("Your pictures stay here. Here\u{2019}s how to light one."),
                    more_coins()
                ],
            )
            .into(),
        );
        return s.body(body);
    }
    fields.push(length_choice(config, &days, v.balance, &button_of).into());
    body.insert(
        0,
        form(RENT_FORM, fields)
            .on_submit(Action::submit("rental.create"))
            .into(),
    );
    s.body(body)
}

/// Squares in a line of the days grid.
const SQUARES_IN_LINE: u32 = 15;

/// Whole lines of squares for `days`, at least two (a month).
pub(super) fn squares_for(days: u32) -> u32 {
    days.div_ceil(SQUARES_IN_LINE).max(2) * SQUARES_IN_LINE
}

fn yours(config: &Config, v: &RentView, r: &Rental, phase: Phase, s: Screen) -> Screen {
    let caps = caps(config);
    let grace = r.blocked_until.unix_timestamp() - r.end.unix_timestamp();
    let (end, now) = (r.end.unix_timestamp(), v.now.unix_timestamp());
    let comes_down = move |d: u32| rules::renew(end, grace, now, d, &caps).ok().map(at);
    let room = rules::room(end, grace, now, &caps);
    let left = rules::days_left(end, now);
    if r.paused_at.is_some() {
        let left = rules::days_left(r.light_end(v.now).unix_timestamp(), now);
        return s
            .title("Its days are paused")
            .body(ui![
                text(
                    "We took its picture off the wall. Its days wait until there is a picture again, and then you can add more."
                ),
                squares(format!("{} left", day_count(left)), left, squares_for(left)),
            ])
            .footer(ui![
                button("Choose another picture", Action::navigate(ad_picker_route(r.id)))
                    .primary()
            ]);
    }
    let mut body: Vec<Component> = Vec::new();
    let s = if phase == Phase::Grace {
        body.push(
            text(format!(
                "Off the wall. The tile is yours until {}.",
                long_day(r.blocked_until)
            ))
            .tone(TextTone::Secondary)
            .into(),
        );
        s.title("Light it again")
    } else {
        s.title("Keep it up longer")
    };
    let days = lengths(config, v.balance, room);
    if let Some(most) = days.last() {
        let total = squares_for(left.saturating_add(*most));
        let verb = if phase == Phase::Grace {
            "Light it for"
        } else {
            "Add"
        };
        let shows = |d: u32| -> Vec<Component> {
            let words = match left {
                0 => format!("{} of light", day_count(d)),
                n => format!("{} left, {d} more", day_count(n)),
            };
            let coins = coin_count(price(config, d));
            let label = match phase {
                Phase::Grace => format!("{verb} {}", coins),
                _ => format!("{verb} {} for {coins}", day_count(d)),
            };
            let mut shown = ui![squares(words, left, total).added(d)];
            shown.extend(outcome(config, d, v.balance, comes_down(d)));
            shown.push(
                button(label, Action::submit("rental.renew"))
                    .primary()
                    .into(),
            );
            shown
        };
        body.push(
            form(
                RENEW_FORM,
                ui![
                    length_choice(config, &days, v.balance, &shows),
                    hidden(RENTAL_ID, r.id.to_string())
                ],
            )
            .on_submit(Action::submit("rental.renew"))
            .into(),
        );
    } else if room == 0 {
        body.push(squares(format!("{} left", day_count(left)), left, squares_for(left)).into());
        body.push(
            text(format!(
                "It is lit for as long as it can be: {} ahead, until {}.",
                day_count(config.limits.rentals.max_paid_ahead_days),
                long_day(r.end)
            ))
            .into(),
        );
    } else {
        body.push(headline("You\u{2019}re out of coins").into());
        body.push(more_coins());
    }
    let renewal_passes: Vec<PassBalance> = passes::of_kind(&v.passes, PassKind::Renewal)
        .into_iter()
        .filter(|b| comes_down(b.days).is_some())
        .collect();
    if !renewal_passes.is_empty() {
        body.push(pass_section(
            PassKind::Renewal,
            &renewal_passes,
            renew_pass_form(r.id, &renewal_passes, &comes_down),
            Action::submit_form("rental.renew", RENEW_PASS_FORM),
        ));
    }
    s.body(body)
}

/// The CMS's ad picker for `rental`: picking (or making) an ad runs `rental.attach_ad`.
pub fn ad_picker_route(rental: uuid::Uuid) -> String {
    format!("/content/pick/tiles.ad?then=rental.attach_ad&rental_id={rental}")
}

/// The CMS's new-ad form for `rental`, for someone with nothing to pick.
pub fn new_ad_route(rental: uuid::Uuid) -> String {
    format!("/content/new/tiles.ad?then=rental.attach_ad&rental_id={rental}")
}
