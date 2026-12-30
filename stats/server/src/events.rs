//! The events the web apps may send, and their topics: one topic per type (stats/docs/stats.md §2).
//!
//! A new type is a variant of [`Event`] here, a line in the web app that sends it, and a row in the document.
//! No event says who did it.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One event, as the web app sends it: `{"id": …, "type": "tiles.tile_opened", "listing_id": …}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Sent {
    /// Made by the web app, so that sending a batch again counts nothing twice.
    pub id: Uuid,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    /// Somebody came to the wall.
    #[serde(rename = "tiles.wall_opened")]
    WallOpened,
    /// Somebody opened somebody else's tile, once per visit.
    #[serde(rename = "tiles.tile_opened")]
    TileOpened { listing_id: Uuid },
    /// …and followed its link, once per visit.
    #[serde(rename = "tiles.link_followed")]
    LinkFollowed { listing_id: Uuid },
    /// Somebody chose a picture for a free tile.
    #[serde(rename = "tiles.picture_chosen")]
    PictureChosen,
}

/// Everything the web apps send; the topic is `stats.<type>`.
pub const SENT: &str = "stats.tiles.#";
/// Stats asks Baldosa to say again which tiles are up, the first time it hears of the wall.
pub const RENTALS_WANTED: &str = "stats.rentals.wanted";

pub const WALL_OPENED: &str = "tiles.wall_opened";
pub const TILE_OPENED: &str = "tiles.tile_opened";
pub const LINK_FOLLOWED: &str = "tiles.link_followed";
pub const PICTURE_CHOSEN: &str = "tiles.picture_chosen";
/// Counted from the bus: somebody signed in for the first time.
pub const NEW_PEOPLE: &str = "people.new";

impl Event {
    /// Its type, which is also the name of its count.
    pub fn name(&self) -> &'static str {
        match self {
            Self::WallOpened => WALL_OPENED,
            Self::TileOpened { .. } => TILE_OPENED,
            Self::LinkFollowed { .. } => LINK_FOLLOWED,
            Self::PictureChosen => PICTURE_CHOSEN,
        }
    }

    pub fn topic(&self) -> String {
        format!("stats.{}", self.name())
    }

    /// The tile it is about, by what hangs there.
    pub fn listing(&self) -> Option<Uuid> {
        match self {
            Self::TileOpened { listing_id } | Self::LinkFollowed { listing_id } => {
                Some(*listing_id)
            }
            Self::WallOpened | Self::PictureChosen => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_name_is_the_type_on_the_wire() {
        let listing_id = Uuid::now_v7();
        for event in [
            Event::WallOpened,
            Event::TileOpened { listing_id },
            Event::LinkFollowed { listing_id },
            Event::PictureChosen,
        ] {
            assert_eq!(json!(event)["type"], event.name());
        }
    }

    #[test]
    fn reads_what_the_web_app_sends() {
        let (id, listing_id) = (Uuid::now_v7(), Uuid::now_v7());
        let sent: Sent = serde_json::from_value(
            json!({ "id": id, "type": "tiles.tile_opened", "listing_id": listing_id }),
        )
        .unwrap();
        assert_eq!(sent.id, id);
        assert_eq!(sent.event, Event::TileOpened { listing_id });
    }
}
