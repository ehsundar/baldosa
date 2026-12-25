//! Domain events on Baldosa's bus (ADR-0029, `bus/docs/bus.md`): every change Baldosa makes to rentals,
//! listings' moderation and reports is published in the transaction that makes it, so a message exists if and only if the
//! change committed. The exception is `admin samples` (`crate::samples`), whose thousands of rentals are nobody's.
//! Nothing subscribes yet; the messages are history (the admin site's Bus section) and the hook for
//! later consumers (another app is reached through a subscription that calls it). Ads themselves change
//! in the CMS; their events arrive as `cms.document.*` (`crate::ads`).
//!
//! | Topic | Key | Payload |
//! |---|---|---|
//! | `listing.hidden`, `listing.unhidden` | listing id | `listing_id`, `owner_id`, `by` (the admin) |
//! | `listing.reported` | listing id | `listing_id`, `report_id`, `reporter_id` |
//! | `report.resolved` | listing id | `listing_id`, `report_id`, `by` |
//! | `rental.started` | renter id | `rental_id`, `renter_id`, `x`, `y`, `listing_id`, `until`, `paid_with` (`coins` / `pass`) |
//! | `rental.renewed` | renter id | `rental_id`, `renter_id`, `x`, `y`, `until`, `paid_with` |
//! | `rental.listing_changed` | renter id | `rental_id`, `renter_id`, `x`, `y`, `listing_id` (or `null`) |
//! | `rental.ended` | renter id | `rental_id`, `renter_id`, `x`, `y`, `listing_id`, `status` (`grace`: the paid period is over; `expired`: the grace window too) |

use serde_json::Value;
use sqlx::PgConnection;

pub const LISTING_HIDDEN: &str = "tiles.listing.hidden";
pub const LISTING_UNHIDDEN: &str = "tiles.listing.unhidden";
pub const LISTING_REPORTED: &str = "tiles.listing.reported";
pub const REPORT_RESOLVED: &str = "tiles.report.resolved";
pub const RENTAL_STARTED: &str = "tiles.rental.started";
pub const RENTAL_RENEWED: &str = "tiles.rental.renewed";
pub const RENTAL_LISTING_CHANGED: &str = "tiles.rental.listing_changed";
pub const RENTAL_ENDED: &str = "tiles.rental.ended";

/// Publishes `topic` with `payload` in the caller's transaction; messages with the same `key` are
/// delivered in order to each future subscriber.
pub async fn publish(
    conn: &mut PgConnection,
    limits: &bus::Limits,
    topic: &str,
    key: impl Into<String>,
    payload: Value,
) -> Result<(), sqlx::Error> {
    bus::Publisher::new(crate::db::SCHEMA, limits.clone())
        .publish(conn, bus::Message::new(topic, payload).key(key.into()))
        .await
        .map(|_| ())
        .map_err(|e| match e {
            bus::Error::Database(d) => d,
            other => sqlx::Error::Protocol(other.to_string()),
        })
}
