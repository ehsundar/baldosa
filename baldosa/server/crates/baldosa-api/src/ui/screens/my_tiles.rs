//! `/me/tiles` ("My tiles", linked from `/me`): the member's live rentals and archived listings.

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;

use uuid::Uuid;

use crate::{
    error::ApiError,
    repo::{
        listings::{self, OwnListing},
        rentals::{self, MyTile},
    },
    ui::{RouteParams, UiCtx},
};

use super::{short_date, tile::SheetUrls};

/// The row's leading thumbnail: the tile picture, else the tile colour, else `fallback`.
fn thumbnail(
    urls: &SheetUrls,
    title: &str,
    image: Option<Uuid>,
    accent: Option<&str>,
    fallback: Icon,
) -> RowLeading {
    if let Some(id) = image {
        return RowLeading::Image {
            url: format!("{}/i/{id}/{}.webp", urls.cdn_base_url, urls.detail_px),
            alt: title.to_owned(),
        };
    }
    match accent.and_then(Colour::parse) {
        Some(colour) => RowLeading::Colour { colour },
        None => RowLeading::Icon { icon: fallback },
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
        Ok(screen(
            &SheetUrls::from(ctx.config()),
            &tiles,
            &archived,
            now,
        ))
    })
}

/// The screen (pure: snapshot-tested).
pub fn screen(
    urls: &SheetUrls,
    tiles: &[MyTile],
    archived: &[OwnListing],
    now: OffsetDateTime,
) -> Screen {
    let tile_rows: Vec<Row> = tiles
        .iter()
        .map(|t| {
            let title = t
                .title
                .clone()
                .unwrap_or_else(|| "No listing yet".to_owned());
            let subtitle = if t.end > now {
                format!("Tile {}, {} · until {}", t.x, t.y, short_date(t.end))
            } else {
                format!(
                    "Tile {}, {} · reset, extend by {}",
                    t.x,
                    t.y,
                    short_date(t.blocked_until)
                )
            };
            let leading = thumbnail(
                urls,
                &title,
                t.tile_image_id,
                t.accent.as_deref(),
                Icon::Grid,
            );
            let r = row(title)
                .leading(leading)
                .subtitle(subtitle)
                .action(Action::navigate(format!("/rent/{}/{}", t.x, t.y)));
            if t.end > now {
                r
            } else {
                r.trailing(RowTrailing::Badge {
                    text: "Reset".into(),
                    tone: Tone::Warning,
                })
            }
        })
        .collect();
    let archived_rows: Vec<Row> = archived
        .iter()
        .map(|l| {
            let r = row(l.title.clone())
                .leading(thumbnail(
                    urls,
                    &l.title,
                    l.tile_image_id,
                    l.accent.as_deref(),
                    Icon::Image,
                ))
                .action(Action::navigate(format!(
                    "/content/documents/{}/edit",
                    l.id
                )));
            if l.moderation == "hidden" {
                r.subtitle("Hidden by a moderator")
            } else {
                r.subtitle("Not on the wall: pick it when you buy a tile")
            }
        })
        .collect();
    Screen::push("my_tiles", "/me/tiles")
        .title("My tiles")
        .refresh_on([my_tiles_key()])
        .body(ui![
            section(
                "On the wall",
                ui![list(tile_rows).empty(
                    empty_state("No tiles yet")
                        .icon(Icon::Grid)
                        .message("Pick an empty tile on the wall and buy it.")
                )]
            ),
            section(
                "Archived ads",
                ui![list(archived_rows).empty(
                    empty_state("Nothing archived")
                        .icon(Icon::Image)
                        .message("Ads of tiles that have reset wait here to be used again.")
                )]
            ),
        ])
        .footer(ui![button(
            "My ads",
            Action::navigate("/content/mine/baldosa.ad")
        )
        .icon(Icon::Image)])
}
