//! What Baldosa writes to people (messaging/docs/messaging.md §15d): each function makes one request for
//! messaging, for the caller to publish on the bus in the transaction that warrants it. The words are in the
//! CMS; what is said here are the facts.
//!
//! | Template | When | To |
//! |---|---|---|
//! | `tiles.first-up` | Somebody's first tile is lit with a picture | them |
//! | `tiles.comes-down`, `tiles.comes-down-no-coins` | The day before a tile comes down | its owner |
//! | `tiles.picture-hidden` | A picture on the wall was taken off it | its owner |
//! | `tiles.picture-back` | It is back | its owner |
//! | `tiles.reported` | Somebody reported a picture | everyone with the role `[messaging] alert_role` |

use bus::Message;
use messaging_client::MessageRequest;
use serde_json::{Map, Value, json};
use tiles_core::{passes::day_count, rentals::days_left};
use time::{OffsetDateTime, macros::format_description};
use uuid::Uuid;

use crate::config::Config;

pub const FIRST_UP: &str = "tiles.first-up";
pub const COMES_DOWN: &str = "tiles.comes-down";
pub const COMES_DOWN_NO_COINS: &str = "tiles.comes-down-no-coins";
pub const PICTURE_HIDDEN: &str = "tiles.picture-hidden";
pub const PICTURE_BACK: &str = "tiles.picture-back";
pub const REPORTED: &str = "tiles.reported";

/// The longest name of a picture the templates take.
const NAME_CHARS: usize = 60;
/// What a tile without a picture, or a picture without a name, is called.
const NAMELESS: &str = "Your tile";

/// Somebody's tile and what is on it.
#[derive(Debug, Clone, Copy)]
pub struct Tile<'a> {
    pub x: i32,
    pub y: i32,
    pub name: Option<&'a str>,
    pub picture: Option<Uuid>,
}

impl Tile<'_> {
    fn params(&self, config: &Config) -> Map<String, Value> {
        let name = self
            .name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(NAMELESS);
        let mut p = Map::new();
        p.insert(
            "name".into(),
            json!(name.chars().take(NAME_CHARS).collect::<String>()),
        );
        p.insert(
            "tile_url".into(),
            json!(config.messaging.tile_url(self.x, self.y)),
        );
        if let Some(url) = self.picture.and_then(|id| picture_url(config, id)) {
            p.insert("picture_url".into(), json!(url));
        }
        p
    }
}

/// Where an email finds the picture; none where pictures are not served over `https` (development).
fn picture_url(config: &Config, id: Uuid) -> Option<String> {
    let urls = crate::ui::screens::tile::SheetUrls::from(config);
    Some(format!(
        "{}/i/{id}/{}.webp",
        urls.cdn_base_url, urls.detail_px
    ))
    .filter(|u| u.starts_with("https://"))
}

/// A day as an email says it: `Monday 12 April` (UTC, like every day the app names).
fn day(t: OffsetDateTime) -> String {
    t.to_offset(time::UtcOffset::UTC)
        .format(format_description!(
            "[weekday] [day padding:none] [month repr:long]"
        ))
        .unwrap_or_default()
}

fn to(template: &str, user: Uuid, params: Map<String, Value>, about: Uuid) -> Message {
    messaging_client::request(
        crate::db::SCHEMA,
        &MessageRequest::new(template, vec![user], params).correlation(about),
    )
}

/// Their first tile is up. It is the way back for people who never put Baldosa on their home screen.
pub fn first_up(
    config: &Config,
    user: Uuid,
    rental: Uuid,
    tile: Tile<'_>,
    end: OffsetDateTime,
) -> Message {
    let mut p = tile.params(config);
    p.insert("ends_on".into(), json!(day(end)));
    to(FIRST_UP, user, p, rental)
}

/// It comes down soon: what happens then, and what `balance` coins can still do about it.
pub fn comes_down(
    config: &Config,
    user: Uuid,
    rental: Uuid,
    tile: Tile<'_>,
    end: OffsetDateTime,
    balance: i64,
) -> Message {
    let mut p = tile.params(config);
    p.insert("ends_on".into(), json!(day(end)));
    p.insert(
        "held_for".into(),
        json!(day_count(config.pricing.grace_days)),
    );
    let days = balance / config.pricing.coins_per_day.max(1);
    if days <= 0 {
        p.insert(
            "coins_url".into(),
            json!(format!(
                "{}/coins",
                config.messaging.links_base_url.trim_end_matches('/')
            )),
        );
        return to(COMES_DOWN_NO_COINS, user, p, rental);
    }
    p.insert(
        "coins".into(),
        json!(crate::ui::screens::rent::coin_count(balance)),
    );
    p.insert(
        "more_days".into(),
        json!(if days == 1 {
            "1 more day".to_owned()
        } else {
            format!("{days} more days")
        }),
    );
    to(COMES_DOWN, user, p, rental)
}

/// We took it off the wall, and why.
pub fn picture_hidden(
    config: &Config,
    user: Uuid,
    listing: Uuid,
    tile: Tile<'_>,
    reason: &str,
) -> Message {
    let mut p = tile.params(config);
    p.remove("picture_url");
    p.insert("reason".into(), json!(reason));
    to(PICTURE_HIDDEN, user, p, listing)
}

/// It is on the wall again, with the days it had.
pub fn picture_back(
    config: &Config,
    user: Uuid,
    listing: Uuid,
    tile: Tile<'_>,
    end: OffsetDateTime,
    now: OffsetDateTime,
) -> Message {
    let mut p = tile.params(config);
    p.insert("ends_on".into(), json!(day(end)));
    p.insert(
        "left".into(),
        json!(day_count(days_left(
            end.unix_timestamp(),
            now.unix_timestamp()
        ))),
    );
    to(PICTURE_BACK, user, p, listing)
}

/// Somebody reported a picture. Which one and why is read in the admin.
pub fn reported(config: &Config, report: Uuid) -> Message {
    let base = &config.messaging.links_base_url;
    let origin = base
        .find("://")
        .and_then(|i| base[i + 3..].find('/').map(|j| &base[..i + 3 + j]))
        .unwrap_or(base);
    let mut p = Map::new();
    p.insert(
        "report_url".into(),
        json!(format!("{origin}/admin/tiles/reports/{report}")),
    );
    messaging_client::request(
        crate::db::SCHEMA,
        &MessageRequest::to_role(REPORTED, config.messaging.alert_role.clone(), p)
            .correlation(report),
    )
}
