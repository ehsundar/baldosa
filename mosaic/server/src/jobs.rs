//! mosaic's part of the bus (bus/docs/bus.md).
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `mosaic.packages` | `mosaic.app.published` | [`write_package`] |
//! | `mosaic.packages-withdrawn` | `mosaic.app.withdrawn` | [`write_package`] |
//! | `mosaic.firmware` | `mosaic.firmware.*` | [`write_latest_firmware`] |

use bus::{Bus, Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use media::storage::{CACHE_MUTABLE, JSON, ObjectStore};
use serde::Deserialize;

use crate::{SCHEMA, app::AppState, events, firmware};

/// Declares mosaic's subscriptions on the (migrated) database and returns the bus to run.
pub async fn build(state: &AppState) -> Result<Bus, bus::Error> {
    let config = &state.config;
    Bus::builder(
        state.db.clone(),
        SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(state.clone())
    .subscribe("packages", events::APP_PUBLISHED, write_package)
    .subscribe("packages-withdrawn", events::APP_WITHDRAWN, write_package)
    .subscribe("firmware", events::FIRMWARE, write_latest_firmware)
    .build()
    .await
}

#[derive(Deserialize)]
struct AboutApp {
    app_id: String,
}

fn state_with_bucket(ctx: &Ctx) -> Result<AppState, HandlerError> {
    let state = ctx
        .state::<AppState>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without mosaic's state"))?;
    if !state.config.storage_on() {
        return Err(HandlerError::retry(
            "there is no bucket yet: set mosaic.storage",
        ));
    }
    Ok(state)
}

/// Writes `latest.json` from the table as it is now, so late and repeated messages do no harm.
pub async fn write_latest_firmware(ctx: &mut Ctx, _msg: &Delivered) -> HandlerResult {
    let state = state_with_bucket(ctx)?;
    // Two at once would each write what they have read, in any order
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext('mosaic.firmware'))")
        .execute(&mut *ctx.tx())
        .await?;
    let key = state.config.latest_firmware_key();
    let Some(latest) = firmware::latest(&state.config, &mut *ctx.tx()).await? else {
        state
            .bucket
            .delete(&[key])
            .await
            .map_err(HandlerError::retry)?;
        return Ok(Outcome::done_with("deleted"));
    };
    let json = serde_json::to_vec(&latest).map_err(HandlerError::fatal)?;
    state
        .bucket
        .put(&key, json, JSON, CACHE_MUTABLE)
        .await
        .map_err(HandlerError::retry)?;
    Ok(Outcome::done_with(latest.version))
}

/// Makes the bucket look like the app's row as it is now, so late and repeated messages do no harm. The
/// icon goes first: whoever sees the new package finds it.
pub async fn write_package(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state_with_bucket(ctx)?;
    let app = msg.payload_as::<AboutApp>()?.app_id;
    // The lock makes two of these for one app wait for each other: they are different subscriptions
    let row = sqlx::query!(
        "SELECT package, icon, version FROM apps WHERE id = $1 AND withdrawn_at IS NULL FOR UPDATE",
        app
    )
    .fetch_optional(ctx.tx())
    .await?;
    let (package_key, icon_key) = (
        state.config.package_key(&app, "app.json"),
        state.config.package_key(&app, "icon.png"),
    );
    let Some(row) = row else {
        state
            .bucket
            .delete(&[package_key, icon_key])
            .await
            .map_err(HandlerError::retry)?;
        return Ok(Outcome::done_with("deleted"));
    };
    state
        .bucket
        .put(&icon_key, row.icon, "image/png", CACHE_MUTABLE)
        .await
        .map_err(HandlerError::retry)?;
    state
        .bucket
        .put(&package_key, row.package.into_bytes(), JSON, CACHE_MUTABLE)
        .await
        .map_err(HandlerError::retry)?;
    Ok(Outcome::done_with(row.version))
}
