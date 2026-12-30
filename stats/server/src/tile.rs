//! `/stats/tiles/{listing}` inside Baldosa: how often somebody opened a tile and followed its link, for whoever
//! put it up and for nobody else. Baldosa's tile sheet embeds it.

use bui::{Screen, build::*};
use uuid::Uuid;

use crate::numbers::Tile;

pub fn screen(listing: Uuid, t: Tile) -> Screen {
    let people = |n: i64, one: &str, many: &str| {
        if n == 1 {
            one.to_owned()
        } else {
            many.to_owned()
        }
    };
    Screen::sheet("stats_tile", format!("/stats/tiles/{listing}")).body(ui![stats([
        stat(
            t.opened,
            people(t.opened, "person opened it", "people opened it")
        ),
        stat(
            t.followed,
            people(
                t.followed,
                "person tapped your link",
                "people tapped your link"
            )
        ),
    ])])
}
