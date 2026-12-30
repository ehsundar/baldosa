//! mosaic's part of the bus (bus/docs/bus.md).
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `mosaic.packages` | `mosaic.app.published` | [`write_package`] |
//! | `mosaic.packages-withdrawn` | `mosaic.app.withdrawn` | [`write_package`] |
//! | `mosaic.firmware` | `mosaic.firmware.*` | [`write_latest_firmware`] |
//! | `mosaic.notifications` | `messaging.device.notify` | [`notify_person`] |
//! | `mosaic.notifications-fan-out` | `mosaic.notification.requested` | [`notify_audience`] |
//! | `mosaic.notifications-prune` | `mosaic.notifications.prune`, a schedule | [`prune_notifications`] |
//! | `mosaic.people-forget` | `identity.user.erased` | [`forget_person`] |
//! | `mosaic.activity-prune` | `mosaic.activity.prune`, a schedule | [`prune_activity`] |

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use media::storage::{CACHE_MUTABLE, JSON, ObjectStore};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    SCHEMA, activity,
    app::AppState,
    apps::Kind,
    devices, events, firmware,
    notifications::{self, Audience, Notification},
};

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
    .subscribe("notifications", events::DEVICE_NOTIFY, notify_person)
    .subscribe(
        "notifications-fan-out",
        events::NOTIFICATION_REQUESTED,
        notify_audience,
    )
    .subscribe(
        "notifications-prune",
        events::NOTIFICATIONS_PRUNE,
        prune_notifications,
    )
    .schedule(
        "notifications-prune",
        events::NOTIFICATIONS_PRUNE,
        Every::secs(config.notifications.prune_secs),
    )
    .subscribe("people-forget", kit::people::ERASED, forget_person)
    .subscribe("activity-prune", events::ACTIVITY_PRUNE, prune_activity)
    .schedule(
        "activity-prune",
        events::ACTIVITY_PRUNE,
        Every::secs(config.activity.prune_secs),
    )
    .build()
    .await
}

#[derive(Deserialize)]
struct AboutApp {
    app_id: String,
}

fn state(ctx: &Ctx) -> Result<AppState, HandlerError> {
    ctx.state::<AppState>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without mosaic's state"))
}

fn state_with_bucket(ctx: &Ctx) -> Result<AppState, HandlerError> {
    let state = state(ctx)?;
    if !state.config.storage_on() {
        return Err(HandlerError::retry(
            "there is no bucket yet: set mosaic.storage",
        ));
    }
    Ok(state)
}

/// Somebody deleted their account (ADR-0070): their devices are nobody's again.
pub async fn forget_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let kit::people::Event::Erased { user_id } =
        kit::people::event(&msg.topic, &msg.payload).map_err(HandlerError::Fatal)?
    else {
        return Ok(Outcome::Skip("nobody was erased".into()));
    };
    let devices = devices::of_person(&state.db, user_id).await?;
    for d in &devices {
        devices::release(&state, d)
            .await
            .map_err(HandlerError::retry)?;
    }
    sqlx::query!("DELETE FROM notifications WHERE user_id = $1", user_id)
        .execute(ctx.tx())
        .await?;
    sqlx::query!("DELETE FROM pairings WHERE user_id = $1", user_id)
        .execute(ctx.tx())
        .await?;
    Ok(Outcome::done_with(json!({ "devices": devices.len() })))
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

/// Makes the bucket look like the app's row as it is now, so late and repeated messages do no harm.
/// `app.json` goes last: whoever sees the new one finds the rest.
pub async fn write_package(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state_with_bucket(ctx)?;
    let app = msg.payload_as::<AboutApp>()?.app_id;
    // The lock makes two of these for one app wait for each other: they are different subscriptions
    let row = sqlx::query!(
        "SELECT v.package, v.icon, v.version, v.kind, v.name, v.api
           FROM apps a JOIN app_versions v ON v.app_id = a.id AND v.version = a.version
          WHERE a.id = $1 FOR UPDATE OF a",
        app
    )
    .fetch_optional(ctx.tx())
    .await?;
    let Some(row) = row else {
        state
            .bucket
            .delete_prefix(&state.config.package_key(&app, ""))
            .await
            .map_err(HandlerError::retry)?;
        return Ok(Outcome::done_with("deleted"));
    };
    let mut package = row.package;
    // Devices ask for `app.json` whatever the app is written in. For C it says where the module is
    if Kind::from(row.kind) == Kind::C {
        let file = format!("{}.app", row.version);
        let about = json!({
            "id": app, "name": row.name, "version": row.version, "api": row.api,
            "module": { "file": file, "size": package.len() },
        });
        let key = state.config.package_key(&app, &file);
        // Mutable, because a version may change while developing
        state
            .bucket
            .put(&key, package, "application/octet-stream", CACHE_MUTABLE)
            .await
            .map_err(HandlerError::retry)?;
        package = serde_json::to_vec(&about).map_err(HandlerError::fatal)?;
    }
    let key = |file| state.config.package_key(&app, file);
    state
        .bucket
        .put(&key("icon.png"), row.icon, "image/png", CACHE_MUTABLE)
        .await
        .map_err(HandlerError::retry)?;
    state
        .bucket
        .put(&key("app.json"), package, JSON, CACHE_MUTABLE)
        .await
        .map_err(HandlerError::retry)?;
    Ok(Outcome::done_with(row.version))
}

impl From<notifications::Error> for HandlerError {
    fn from(e: notifications::Error) -> Self {
        match e {
            notifications::Error::Refused(r) => Self::fatal(r),
            notifications::Error::Database(e) => e.into(),
        }
    }
}

#[derive(Deserialize)]
struct NotifyPerson {
    dispatch_id: Uuid,
    user_id: Uuid,
    notification: Notification,
}

/// A message to a person, for every device they have now. The result is how many got it.
pub async fn notify_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let m = msg.payload_as::<NotifyPerson>()?;
    let to = Audience::Users(vec![m.user_id]);
    let added =
        notifications::add(ctx.tx(), &state.config, m.dispatch_id, &m.notification, &to).await?;
    Ok(Outcome::done_with(added))
}

#[derive(Deserialize)]
struct NotifyAudience {
    notification: Notification,
    to: Audience,
}

/// mosaic's own notifications, for everyone the audience has now. The result is how many devices got it.
pub async fn notify_audience(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let m = msg.payload_as::<NotifyAudience>()?;
    let added = notifications::add(
        ctx.tx(),
        &state.config,
        msg.message_id,
        &m.notification,
        &m.to,
    )
    .await?;
    Ok(Outcome::done_with(added))
}

pub async fn prune_activity(ctx: &mut Ctx, _msg: &Delivered) -> HandlerResult {
    let keep_days = state(ctx)?.config.activity.keep_days;
    let deleted = activity::prune(ctx.tx(), keep_days).await?;
    Ok(Outcome::done_with(deleted))
}

pub async fn prune_notifications(ctx: &mut Ctx, _msg: &Delivered) -> HandlerResult {
    let keep_days = state(ctx)?.config.notifications.keep_days;
    let deleted = notifications::prune(ctx.tx(), keep_days).await?;
    Ok(Outcome::done_with(deleted))
}
