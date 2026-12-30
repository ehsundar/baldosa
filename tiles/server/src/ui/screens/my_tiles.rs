//! `/me/tiles` ("My tiles"): what a member has on the wall, what is held for them, and the pictures that
//! came down. Sorted by what comes down first; a tile that comes down within `limits.rentals.warn_days` says
//! so and has its button here.

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use tiles_core::{
    passes::day_count,
    rentals::{self as rules, DAY_SECS},
};
use time::OffsetDateTime;

use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::{
        listings::{self, OwnListing},
        rentals::{self, MyTile},
    },
    ui::{RouteParams, UiCtx},
};

use super::{long_day, rent, tile::SheetUrls};

/// Where `id`'s picture is, at the size of a card.
pub(super) fn picture_url(urls: &SheetUrls, id: Uuid) -> String {
    format!("{}/i/{id}/{}.webp", urls.cdn_base_url, urls.detail_px)
}

/// The card's picture, else the tile colour, else an icon.
fn thumbnail(urls: &SheetUrls, t: &MyTile) -> RowLeading {
    // A picture that was taken off the wall is not in the public bucket either.
    if let Some(id) = t.tile_image_id.filter(|_| !t.paused) {
        return RowLeading::Image {
            url: picture_url(urls, id),
            alt: String::new(),
            large: true,
        };
    }
    match t.accent.as_deref().and_then(Colour::parse) {
        Some(colour) => RowLeading::Colour { colour },
        None => RowLeading::Icon { icon: Icon::Grid },
    }
}

/// `my_tiles`: invalidated by every rental and listing change of the viewer.
pub fn my_tiles_key() -> Key {
    Key("my_tiles".to_owned())
}

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let db = &ctx.state.db;
        let now = OffsetDateTime::now_utc();
        let page = i64::from(ctx.config().limits.api.list_page_size);
        let tiles = rentals::live_of(db, user.user_id, now).await?;
        let archived = listings::archived_of(db, user.user_id, now, page).await?;
        // Only the empty screen says how many coins there are.
        let balance = if tiles.is_empty() {
            match ctx.state.wallet.balance(user.user_id).await {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!(error = %e, "wallet balance unavailable");
                    None
                }
            }
        } else {
            None
        };
        Ok(screen(ctx.config(), &tiles, &archived, balance, now))
    })
}

/// One tile: its picture, how long it is lit as a strip of a month, and what it needs.
fn tile_card(urls: &SheetUrls, t: &MyTile, warn_days: u32, now: OffsetDateTime) -> Component {
    let (end, now) = (t.end.unix_timestamp(), now.unix_timestamp());
    let left = rules::days_left(end, now);
    let held = left == 0;
    let ending = !held && !t.paused && end - now < i64::from(warn_days) * DAY_SECS;
    let subtitle = match left {
        _ if t.paused => "We took it off the wall. Its days are paused.".to_owned(),
        0 => format!(
            "Off the wall. The tile is yours until {}.",
            long_day(t.blocked_until)
        ),
        1 if end - now < DAY_SECS && same_day(end, now) => "Comes down today".to_owned(),
        1 => "Comes down tomorrow".to_owned(),
        n => format!("{} left, until {}", day_count(n), long_day(t.end)),
    };
    let title = t
        .title
        .clone()
        .unwrap_or_else(|| "Nothing on it yet".to_owned());
    let to_keep = Action::navigate(format!("/rent/{}/{}", t.x, t.y));
    let open = match (held, t.listing_id) {
        (true, _) => to_keep.clone(),
        (false, Some(_)) => Action::navigate(format!("/tile/{}/{}", t.x, t.y)),
        (false, None) => Action::navigate(rent::ad_picker_route(t.rental_id)),
    };
    let open_paused = open.clone();
    let mut children = ui![row(title)
        .leading(thumbnail(urls, t))
        .subtitle(subtitle.clone())
        .action(open)];
    if t.paused {
        children.push(button("See why", open_paused).into());
    } else if !held {
        children.push(
            squares(subtitle, left.min(MONTH), MONTH)
                .style(SquaresStyle::Line)
                .into(),
        );
    }
    if held {
        children.push(button("Light it again", to_keep).primary().into());
    } else if ending {
        children.push(button("Keep it up", to_keep).primary().into());
    }
    let c = card(children);
    if held || ending || t.paused {
        c.tone(Tone::Danger).into()
    } else {
        c.into()
    }
}

/// Squares in the strip.
const MONTH: u32 = 30;

/// Whether two instants are on one day (UTC, like every day the app names).
fn same_day(a: i64, b: i64) -> bool {
    a.div_euclid(DAY_SECS) == b.div_euclid(DAY_SECS)
}

/// The screen (pure: snapshot-tested).
pub fn screen(
    config: &Config,
    tiles: &[MyTile],
    archived: &[OwnListing],
    balance: Option<i64>,
    now: OffsetDateTime,
) -> Screen {
    let urls = SheetUrls::from(config);
    let warn = config.limits.rentals.warn_days;
    let (live, held): (Vec<&MyTile>, Vec<&MyTile>) = tiles.iter().partition(|t| t.end > now);
    let (off, up): (Vec<&MyTile>, Vec<&MyTile>) = live.into_iter().partition(|t| t.paused);
    let cards = |tiles: &[&MyTile]| -> Vec<Component> {
        tiles
            .iter()
            .map(|t| tile_card(&urls, t, warn, now))
            .collect()
    };
    let mut body: Vec<Component> = Vec::new();
    if !held.is_empty() {
        body.push(section("Held for you", cards(&held)).into());
    }
    if !off.is_empty() {
        body.push(section("Off the wall", cards(&off)).into());
    }
    if !up.is_empty() {
        body.push(section("On the wall", cards(&up)).into());
    }
    if tiles.is_empty() {
        let empty = empty_state("Nothing up yet").icon(Icon::Grid);
        let days = rent::affordable(config, balance).min(rent::usual_most(config));
        let empty = match balance {
            Some(_) if days == 0 => {
                empty.message("Your coins are used up. Here\u{2019}s how to get more.")
            }
            Some(b) => empty.message(format!(
                "You have {}. That\u{2019}s one tile for {}.",
                rent::coin_count(b),
                day_count(days)
            )),
            None => empty,
        };
        if days == 0 {
            body.push(empty.into());
            body.push(rent::more_coins());
        } else {
            let find = button("Find a free tile", Action::navigate(NEW_TILE_ROUTE)).primary();
            body.push(empty.button(find).into());
        }
    }
    let saved: Vec<Picture> = archived
        .iter()
        .filter_map(|l| {
            let image = picture_url(&urls, l.tile_image_id?);
            // A picture we took down does not go up again; its page says why.
            let action = if l.moderation == "hidden" {
                Action::navigate(format!("/content/documents/{}/edit", l.id))
            } else {
                Action::call("rental.choose_tile").param(rent::LISTING_ID, l.id.to_string())
            };
            Some(picture(image, l.title.clone(), action))
        })
        .collect();
    if !saved.is_empty() {
        body.push(
            section(
                "Saved pictures",
                ui![
                    pictures(saved),
                    button(
                        "Edit or delete pictures",
                        Action::navigate("/content/mine/tiles.ad")
                    )
                    .style(ButtonStyle::Plain),
                ],
            )
            .into(),
        );
    }
    Screen::push("my_tiles", "/me/tiles")
        .title("My tiles")
        .refresh_on([my_tiles_key(), Key::wallet()])
        .body(body)
}

/// A free tile to put a picture on. The web app finds one near where they look and starts there
/// (`NEW_TILE_ROUTE` in its shell); elsewhere it is the wall.
pub const NEW_TILE_ROUTE: &str = "/new";
