//! The tile sheet (`bui/docs/server-driven-ui.md` §3, `tiles/docs/published-content.md` §4).
//!
//! - [`public_sheet`]: the viewer-independent sheet the publisher writes to
//!   `l/{listing}/r{rev}.bui-{major}.json`. Baseline only: core components, no islands.
//! - [`actions_screen`]: `/tile/{x}/{y}/actions`, the viewer-specific part. The client appends its
//!   `body` to the sheet's body and its `toolbar` to the sheet's toolbar, and replaces the sheet's `footer` with its `footer`.
//!
//! | Viewer | Empty tile | Occupied tile |
//! |---|---|---|
//! | Visitor | "Your picture here", footer: "Add your picture" (`sign_in`, then the new-ad form) | as member |
//! | Member who never had a tile | the same button: to the new-ad form when their coins pay for it, else to `/rent/{x}/{y}` ([`Newcomer`]) | nothing |
//! | Member | footer: "Put your picture here" → `/rent/{x}/{y}` | toolbar: Report → `/report/{listing}` |
//! | Owner | — | the screen `own_tile`, whose body stands in place of the sheet's: the days left as squares, how often it was opened (stats, embedded); footer: "Keep it up longer" → `/rent/{x}/{y}`, Edit → the CMS's `/content/documents/{id}/edit`, "Take down" (`rental.take_down`, confirmed) |
//! | Admin | as member | toolbar: "Take it off the wall" → `/admin/listings/{id}/hide`, plus the owner items on own tiles; one that is off the wall: "Put it back on the wall" ([`put_back_screen`]) |
//!
//! A tile can be paid for and still show nothing: no ad yet, a hidden one, or its grace window. Its
//! part then has a `body` that says so ([`held_screen`]), which the client shows instead of its own
//! "This tile is free".

use bui::{
    Screen,
    build::*,
    validate::{UrlUse, check_url},
};
use futures::future::BoxFuture;
use tiles_core::{
    grid::format_deep_link,
    passes::day_count,
    rentals::{self as rules, Blocking},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::long_day;
use crate::{
    auth::SessionUser,
    config::Config,
    error::ApiError,
    repo::{
        chunks::PublicTile,
        rentals::{self, Rental},
        tiles::{self, Occupant},
        world,
    },
    ui::{RouteParams, UiCtx},
};

pub fn build_actions<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let (x, y) = (p.int("x")?, p.int("y")?);
        let (x, y) = match world::get(&ctx.state.db)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
        {
            Some(w) => w.bounds.canonical(x.into(), y.into()),
            None => return Err(ApiError::NotFound),
        };
        let occupant = tiles::occupant(&ctx.state.db, x, y).await?;
        let now = crate::rentals::truncate(OffsetDateTime::now_utc());
        if occupant.is_none()
            && let Some(r) = rentals::blocking(&ctx.state.db, x, y, now).await?
        {
            let viewer = ctx.viewer.as_ref().map(|v| v.user_id);
            let admin = ctx.viewer.as_ref().is_some_and(SessionUser::is_admin);
            if let Some(listing) = r.listing_id
                && (admin || viewer == Some(r.renter_id))
                && r.end > now
                && let Some(l) = crate::repo::listings::get(&ctx.state.db, listing).await?
                && l.moderation == "hidden"
            {
                return Ok(if viewer == Some(r.renter_id) {
                    taken_down_screen(&r, &l, now)
                } else {
                    put_back_screen(&r, &l)
                });
            }
            return Ok(held_screen(
                &r,
                viewer,
                now,
                ctx.config().pricing.grace_days,
            ));
        }
        let own = match (&occupant, &ctx.viewer) {
            (Some(o), Some(v)) if o.owner_id == v.user_id => {
                rentals::blocking(&ctx.state.db, x, y, now).await?
            }
            _ => None,
        };
        let config = ctx.config();
        let newcomer = match &ctx.viewer {
            Some(v) if occupant.is_none() => newcomer(ctx, v.user_id).await?,
            _ => None,
        };
        Ok(actions_screen(
            x,
            y,
            occupant,
            ctx.viewer.as_ref(),
            newcomer,
            super::first_tile::free_days(config),
            own.as_ref().map(|r| (r, now)),
        ))
    })
}

/// The part for a tile that is paid for but shows nothing (pure): whose it is, and what its owner can do.
pub fn held_screen(
    r: &Rental,
    viewer: Option<uuid::Uuid>,
    now: OffsetDateTime,
    grace_days: u32,
) -> Screen {
    let screen = Screen::sheet("tile_actions", format!("/tile/{}/{}/actions", r.x, r.y))
        .refresh_on([Key::tile(r.x, r.y)]);
    let availability = rules::availability(
        Some(&Blocking {
            renter: r.renter_id,
            end: r.end.unix_timestamp(),
            blocked_until: r.blocked_until.unix_timestamp(),
        }),
        viewer.as_ref(),
        now.unix_timestamp(),
    );
    if viewer != Some(r.renter_id) {
        return screen.body(ui![super::rent::not_yours(
            &availability,
            r.paused_at.is_some(),
            now,
            grace_days
        )]);
    }
    let to_keep = Action::navigate(format!("/rent/{}/{}", r.x, r.y));
    let keep = |label: &str| button(label, to_keep.clone()).icon(Icon::Clock);
    let (message, footer) = if r.end <= now {
        (
            format!(
                "Off the wall. The tile is yours until {}.",
                long_day(r.blocked_until)
            ),
            ui![keep("Light it again").primary()],
        )
    } else if r.listing_id.is_none() {
        let pick = Action::navigate(super::rent::ad_picker_route(r.id));
        (
            "It shows nothing yet. Choose a picture for it.".to_owned(),
            ui![
                button("Choose a picture", pick).primary(),
                keep("Keep it longer"),
                take_down(r, now)
            ],
        )
    } else {
        (
            "Its picture is not on the wall right now.".to_owned(),
            ui![keep("Keep it up longer").primary(), take_down(r, now)],
        )
    };
    screen
        .body(ui![empty_state("This tile is yours")
            .icon(Icon::Grid)
            .message(message)])
        .footer(footer)
}

/// The part for the owner of a tile whose picture we took off the wall (pure): why, and what they can do.
pub fn taken_down_screen(
    r: &Rental,
    l: &crate::repo::listings::Listing,
    now: OffsetDateTime,
) -> Screen {
    let days = if r.paused_at.is_some() {
        "Your tile is still yours and its days are paused."
    } else {
        "Your tile is still yours."
    };
    let why = match l.hidden_reason.as_deref().filter(|r| !r.is_empty()) {
        Some(reason) => format!("{reason} {days}"),
        None => days.to_owned(),
    };
    Screen::sheet("tile_actions", format!("/tile/{}/{}/actions", r.x, r.y))
        .refresh_on([Key::tile(r.x, r.y), Key::listing(l.id)])
        .body(ui![
            title(l.title.clone()),
            banner(Tone::Warning, why).title("We took this off the wall"),
        ])
        .footer(ui![
            button(
                "Choose another picture",
                Action::navigate(super::rent::ad_picker_route(r.id))
            )
            .primary(),
            button(
                "Change this one",
                Action::navigate(format!("/content/documents/{}/edit", l.id))
            ),
            button(
                "Ask us to look again",
                Action::navigate(format!("/contact?about=/tile/{}/{}", r.x, r.y))
            )
            .style(ButtonStyle::Plain),
            take_down(r, now),
        ])
}

/// The part for an admin of a tile whose picture was taken off the wall (pure): what its owner was told,
/// and the way back. Its report is closed by then, so this is where "look again" ends.
pub fn put_back_screen(r: &Rental, l: &crate::repo::listings::Listing) -> Screen {
    let told = l
        .hidden_reason
        .as_deref()
        .filter(|r| !r.is_empty())
        .unwrap_or("No reason was given.");
    Screen::sheet("tile_actions", format!("/tile/{}/{}/actions", r.x, r.y))
        .refresh_on([Key::tile(r.x, r.y), Key::listing(l.id)])
        .body(ui![
            title(l.title.clone()),
            banner(Tone::Warning, told).title("This is off the wall. Its owner was told:"),
        ])
        .footer(ui![
            button(
                "Put it back on the wall",
                Action::call("admin.listing.unhide").param("listing_id", l.id.to_string())
            )
            .icon(Icon::Show)
            .primary(),
            button(
                "See its owner",
                Action::navigate(format!("/admin/users/{}", l.owner_id))
            ),
        ])
}

/// "Take down", which says what it costs before it does it.
fn take_down(r: &Rental, now: OffsetDateTime) -> Button {
    let left = rules::days_left(r.light_end(now).unix_timestamp(), now.unix_timestamp());
    let picture = match r.listing_id {
        Some(_) => "Your picture goes to Saved pictures and the tile becomes free.",
        None => "The tile becomes free.",
    };
    let days = match left {
        1 => "The day left is not returned as coins.".to_owned(),
        n => format!("The {n} days left are not returned as coins."),
    };
    button(
        "Take down",
        Action::call("rental.take_down").param(super::rent::RENTAL_ID, r.id.to_string()),
    )
    .confirm(
        confirm("Take it down?", "Take it down", "Leave it up")
            .message(format!("{picture} {days}"))
            .destructive(),
    )
}

/// What the owner sees of their own tile, in place of what everybody sees.
fn own_tile(s: Screen, listing: uuid::Uuid, r: &Rental, now: OffsetDateTime) -> Screen {
    let left = rules::days_left(r.end.unix_timestamp(), now.unix_timestamp());
    let words = format!("{} left", day_count(left));
    let until = format!("until {}", long_day(r.end));
    s.body(ui![
        row(words.clone()).trailing_text(until),
        squares(words, left, super::rent::squares_for(left)),
        // Stats' numbers of this tile (stats/docs/stats.md §4), for nobody else
        embed(
            format!("/stats/tiles/{listing}"),
            caption("How often it was opened can't be shown right now."),
        ),
    ])
    .footer(ui![
        button(
            "Keep it up longer",
            Action::navigate(format!("/rent/{}/{}", r.x, r.y))
        )
        .icon(Icon::Clock)
        .primary(),
        hstack(ui![
            button(
                "Edit",
                Action::navigate(format!("/content/documents/{listing}/edit"))
            )
            .icon(Icon::Edit),
            take_down(r, now),
        ]),
    ])
}

/// Someone signed in who never had a tile, by where the free tile's button takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Newcomer {
    /// Straight to the picture: their coins pay for it.
    Picture,
    /// To `/rent/{x}/{y}`, which says what is missing, or offers the ad they made before.
    Start,
}

async fn newcomer(ctx: &UiCtx, user: uuid::Uuid) -> Result<Option<Newcomer>, ApiError> {
    let (db, config) = (&ctx.state.db, ctx.config());
    let passes = crate::passes::balances(db, user).await?;
    if !super::rent::is_first_tile(db, config, user, &passes).await? {
        return Ok(None);
    }
    let unused = crate::repo::listings::archived_of(db, user, OffsetDateTime::now_utc(), 1).await?;
    if !unused.is_empty() {
        return Ok(Some(Newcomer::Start));
    }
    // The sheet waits for this, so not for long; and a wallet that does not answer promises nothing.
    let wait = std::time::Duration::from_secs(config.limits.store.welcome_timeout_secs);
    let pays = match tokio::time::timeout(wait, ctx.state.wallet.balance(user)).await {
        Ok(Ok(balance)) => balance >= super::first_tile::price(config),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "wallet balance unavailable for a free tile");
            false
        }
        Err(_) => {
            tracing::warn!("the wallet did not answer in time for a free tile");
            false
        }
    };
    Ok(Some(if pays {
        Newcomer::Picture
    } else {
        Newcomer::Start
    }))
}

/// What a free tile says to someone new: `days`, when their welcome coins pay for them.
fn free_here(days: Option<u32>) -> EmptyState {
    let s = empty_state("Your picture here").icon(Icon::Image);
    match days {
        // True for everyone who reads it, also a member who is signed out.
        Some(d) => s.message(format!(
            "Your first tile is free for {}.",
            tiles_core::passes::day_count(d)
        )),
        None => s,
    }
}

/// The viewer-specific part of the sheet for canonical tile `(x, y)` (pure: snapshot-tested). `first_days`:
/// how long the welcome coins pay for one, if they do. `own`: the viewer's rental of it, and now.
pub fn actions_screen(
    x: i32,
    y: i32,
    occupant: Option<Occupant>,
    viewer: Option<&SessionUser>,
    newcomer: Option<Newcomer>,
    first_days: Option<u32>,
    own: Option<(&Rental, OffsetDateTime)>,
) -> Screen {
    let rent = format!("/rent/{x}/{y}");
    let id = if own.is_some() {
        OWN_TILE
    } else {
        "tile_actions"
    };
    let screen = Screen::sheet(id, format!("/tile/{x}/{y}/actions")).refresh_on([Key::tile(x, y)]);
    let Some(o) = occupant else {
        // Someone new goes straight to their picture; the coins come after it (`first_tile`).
        let add = Action::navigate(super::first_tile::new_ad_route(x, y));
        let picture = |action| {
            button("Add your picture", action)
                .icon(Icon::Image)
                .primary()
        };
        return match (viewer, newcomer) {
            (None, _) => screen
                .body(ui![free_here(first_days)])
                .footer(ui![picture(Action::sign_in(Some(add)))]),
            (Some(_), Some(Newcomer::Picture)) => screen
                .body(ui![free_here(first_days)])
                .footer(ui![picture(add)]),
            (Some(_), Some(Newcomer::Start)) => screen
                .body(ui![free_here(None)])
                .footer(ui![picture(Action::navigate(rent))]),
            (Some(_), None) => screen
                .body(ui![empty_state("This tile is free").icon(Icon::Image)])
                .footer(ui![
                    button("Put your picture here", Action::navigate(rent)).primary()
                ]),
        };
    };
    let mut toolbar = Vec::new();
    let owner = viewer.is_some_and(|v| v.user_id == o.owner_id);
    if viewer.is_some_and(SessionUser::is_admin) {
        toolbar.push(
            icon_button(
                Icon::Hide,
                "Take it off the wall",
                Action::navigate(super::admin::hide::route(o.listing_id)),
            )
            .into(),
        );
    } else if !owner {
        toolbar.push(
            icon_button(
                Icon::Flag,
                "Report",
                Action::navigate(format!("/report/{}", o.listing_id)),
            )
            .into(),
        );
    }
    let screen = screen.toolbar(toolbar);
    match own {
        Some((r, now)) => own_tile(screen, o.listing_id, r, now),
        None => screen,
    }
}

/// The id of the part whose body stands in place of the sheet's (the web app's `mergePart`).
pub const OWN_TILE: &str = "own_tile";

/// Where the public sheet points: the CDN for pictures, the web app for share links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetUrls {
    /// CDN base without a trailing `/`.
    pub cdn_base_url: String,
    /// Web app origin; share links are only offered when it is `https`.
    pub web_base_url: String,
    /// Variant of the tile picture (the largest in `limits.images.variant_sizes_px`).
    pub image_px: u32,
    /// Variant of the detail pictures (the one below the largest).
    pub detail_px: u32,
}

impl From<&Config> for SheetUrls {
    fn from(c: &Config) -> Self {
        let sizes = &c.limits.images.variant_sizes_px;
        let largest = sizes.last().copied().unwrap_or_default();
        Self {
            cdn_base_url: c.public_base_url(),
            web_base_url: c.public.web_base_url.trim_end_matches('/').to_owned(),
            image_px: largest,
            detail_px: sizes
                .len()
                .checked_sub(2)
                .and_then(|i| sizes.get(i).copied())
                .unwrap_or(largest),
        }
    }
}

/// The pre-built public tile sheet for a published listing (`tiles/docs/published-content.md` §4):
/// picture(s), title, description, link, contact, owner, rental end and share button. Only core
/// components, so every client renders it as is.
pub fn public_sheet(tile: &PublicTile, urls: &SheetUrls) -> Screen {
    let image_url = |id: uuid::Uuid, px: u32| format!("{}/i/{id}/{px}.webp", urls.cdn_base_url);
    let accent = Colour::parse(&tile.accent);
    let mut body: Vec<Component> = Vec::new();

    let mut cover = image(
        image_url(tile.tile_image_id, urls.image_px),
        tile.title.clone(),
    );
    if let Some(c) = &accent {
        cover = cover.placeholder(c.clone());
    }
    body.push(cover.into());
    body.push(title(tile.title.clone()).into());
    if !tile.description.trim().is_empty() {
        body.push(text(tile.description.clone()).into());
    }

    let mut rows: Vec<Component> = Vec::new();
    if let Some(link) = tile.link_url.as_deref().filter(|l| !l.trim().is_empty()) {
        let mut r = row("Website").icon(Icon::Link).subtitle(display_host(link));
        if check_url(link, UrlUse::External, &Default::default()).is_ok() {
            r = r.action(Action::open_published_url(link));
        }
        rows.push(r.into());
    }
    if let Some(contact) = tile
        .contact
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        let mut r = row("Contact").icon(Icon::Mail).subtitle(contact);
        let mailto = format!("mailto:{contact}");
        if contact.contains('@')
            && !contact.starts_with('@')
            && check_url(&mailto, UrlUse::External, &Default::default()).is_ok()
        {
            r = r.action(Action::open_url(mailto));
        }
        rows.push(r.into());
    }
    let avatar = tile
        .owner_avatar_url
        .clone()
        .filter(|u| u.to_ascii_lowercase().starts_with("https://"));
    rows.push(
        row(tile.owner_display_name.clone())
            .leading(RowLeading::Avatar {
                name: tile.owner_display_name.clone(),
                url: avatar,
            })
            .subtitle("Owner")
            .into(),
    );
    body.push(group(rows).into());

    if let Some(until) = tile.rented_until {
        body.push(
            key_value([(
                "Up until".to_owned(),
                DisplayValue::datetime(rfc3339(until), DateStyle::Date),
            )])
            .into(),
        );
    }

    let details: Vec<Component> = tile
        .image_ids
        .iter()
        .skip(1)
        .map(|id| {
            image(
                image_url(*id, urls.detail_px),
                format!("{} picture", tile.title),
            )
            .into()
        })
        .collect();
    if !details.is_empty() {
        body.push(section("More pictures", details).into());
    }

    let mut screen = Screen::sheet("tile", format!("/tile/{}/{}", tile.x, tile.y))
        .title(tile.title.clone())
        .refresh_on([Key::tile(tile.x, tile.y), Key::listing(tile.listing_id)])
        .body(body);
    if urls.web_base_url.starts_with("https://") {
        let url = format!(
            "{}{}",
            urls.web_base_url,
            format_deep_link(tile.x, tile.y, None)
        );
        screen = screen.toolbar(ui![icon_button(
            Icon::Share,
            "Share",
            Action::share(url, Some(tile.title.clone()))
        )]);
    }
    screen
}

fn display_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .trim_start_matches("www.")
        .to_owned()
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.replace_nanosecond(0)
        .unwrap_or(t)
        .format(&Rfc3339)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_shown_without_scheme_or_www() {
        assert_eq!(
            display_host("https://www.example.org/bakery?x=1"),
            "example.org"
        );
        assert_eq!(display_host("https://shop.example.org"), "shop.example.org");
    }
}
