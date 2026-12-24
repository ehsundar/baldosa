//! What mosaic publishes on the bus (bus/docs/bus.md §7), each in the transaction of the change. The key
//! is the device or the app (`firmware` for the system), so what happens to one of them is handled in order.
//!
//! | Topic | Payload | When |
//! |---|---|---|
//! | `mosaic.device.registered` | `{device_id, hardware_id, again}` | New hardware; `again`: it was erased and starts over |
//! | `mosaic.device.paired` | `{device_id, user_id}` | It has an owner |
//! | `mosaic.device.released` | `{device_id, user_id, reason}` | It has none any more: `removed`, or `session_ended` |
//! | `mosaic.device.renamed` | `{device_id, user_id, name}` | |
//! | `mosaic.app.published` | `{app_id, version, system}` | A new version is in the store |
//! | `mosaic.app.withdrawn` | `{app_id}` | It is out of the store |
//! | `mosaic.app.installed` | `{device_id, user_id, app_id, version}` | Someone got it in the store |
//! | `mosaic.app.uninstalled` | `{device_id, user_id, app_id, reason}` | `removed`, `withdrawn`, or `new_owner` |
//! | `mosaic.app.updated` | `{device_id, app_id, from, to}` | The device runs another version; `from` is null the first time |
//! | `mosaic.firmware.published` | `{version}` | Devices are offered a new version of their system |
//! | `mosaic.firmware.withdrawn` | `{version}` | They are not offered this one any more |

use bus::Message;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

pub const APP_PUBLISHED: &str = "mosaic.app.published";
pub const APP_WITHDRAWN: &str = "mosaic.app.withdrawn";
pub const FIRMWARE: &str = "mosaic.firmware.*";

async fn publish(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    topic: &str,
    key: &str,
    payload: Value,
) -> Result<(), bus::Error> {
    bus.publish(tx, Message::new(topic, payload).key(key))
        .await?;
    Ok(())
}

/// Something about a device: `mosaic.device.<event>`.
pub async fn device(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    event: &str,
    device: Uuid,
    mut payload: Value,
) -> Result<(), bus::Error> {
    payload["device_id"] = json!(device);
    publish(
        bus,
        tx,
        &format!("mosaic.device.{event}"),
        &device.to_string(),
        payload,
    )
    .await
}

/// Something about an app on a device: `mosaic.app.<event>`, in order with the device's other events.
pub async fn install(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    event: &str,
    device: Uuid,
    app: &str,
    mut payload: Value,
) -> Result<(), bus::Error> {
    payload["device_id"] = json!(device);
    payload["app_id"] = json!(app);
    publish(
        bus,
        tx,
        &format!("mosaic.app.{event}"),
        &device.to_string(),
        payload,
    )
    .await
}

pub async fn published(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    app: &str,
    version: i32,
    system: bool,
) -> Result<(), bus::Error> {
    let payload = json!({ "app_id": app, "version": version, "system": system });
    publish(bus, tx, APP_PUBLISHED, app, payload).await
}

pub async fn withdrawn(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    app: &str,
) -> Result<(), bus::Error> {
    publish(bus, tx, APP_WITHDRAWN, app, json!({ "app_id": app })).await
}

/// Something about the device's system: `mosaic.firmware.<event>`.
pub async fn firmware(
    bus: &bus::Publisher,
    tx: &mut PgConnection,
    event: &str,
    version: i32,
) -> Result<(), bus::Error> {
    let topic = format!("mosaic.firmware.{event}");
    publish(bus, tx, &topic, "firmware", json!({ "version": version })).await
}
