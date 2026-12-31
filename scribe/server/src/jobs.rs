//! Scribe's part of the bus (bus/docs/bus.md). No sound and no words are ever published.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `scribe.sessions-look` | `scribe.sessions.look`, on a schedule | [`end_quiet_sessions`]: sessions that nobody stopped are over |
//! | `scribe.recordings-store` | `scribe.recording.finished` | [`store_recording`]: a part of the sound goes to the bucket |
//! | `scribe.recordings-delete` | `scribe.recordings.deleted` | [`delete_recordings`]: the files of a deleted session |
//! | `scribe.people-forget` | `identity.user.erased` | [`forget_person`]: everything said around their devices is deleted |
//!
//! `scribe.session.started` and `scribe.session.ended` are for others: nobody listens yet.

use bus::{Bus, Ctx, Delivered, Every, HandlerError, HandlerResult, Outcome};
use media::storage::ObjectStore;
use serde_json::json;

use crate::{
    SCHEMA,
    app::AppState,
    events::{self, Recording, Recordings},
    recordings, sessions,
};

/// Declares scribe's subscriptions on the (migrated) database and returns the bus to run.
pub async fn build(state: &AppState) -> Result<Bus, bus::Error> {
    let config = &state.config;
    Bus::builder(
        state.db.clone(),
        SCHEMA,
        config.bus.clone(),
        config.limits.bus.clone(),
    )
    .state(state.clone())
    .subscribe("sessions-look", events::SESSIONS_LOOK, end_quiet_sessions)
    .schedule(
        "sessions-look",
        events::SESSIONS_LOOK,
        Every::secs(config.sessions.look_secs),
    )
    .subscribe(
        "recordings-store",
        events::RECORDING_FINISHED,
        store_recording,
    )
    .subscribe(
        "recordings-delete",
        events::RECORDINGS_DELETED,
        delete_recordings,
    )
    .subscribe("people-forget", kit::people::ERASED, forget_person)
    .build()
    .await
}

fn state(ctx: &Ctx) -> Result<AppState, HandlerError> {
    ctx.state::<AppState>()
        .cloned()
        .ok_or_else(|| HandlerError::fatal("the bus was built without scribe's state"))
}

pub async fn end_quiet_sessions(ctx: &mut Ctx, _: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let ended = sessions::end_quiet(&state, ctx.tx()).await?;
    Ok(Outcome::done_with(json!({ "ended": ended })))
}

pub async fn store_recording(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let Recording { recording_id } = msg.payload_as()?;
    match recordings::store(&state, ctx.tx(), recording_id).await {
        Ok(true) => Ok(Outcome::done()),
        Ok(false) => Ok(Outcome::Skip("deleted, or in the bucket already".into())),
        Err(e) => Err(HandlerError::retry(e)),
    }
}

pub async fn delete_recordings(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let of: Recordings = msg.payload_as()?;
    delete_files(&state, &recordings::folder(of.user_id, Some(of.session_id))).await
}

async fn delete_files(state: &AppState, folder: &str) -> HandlerResult {
    if !state.config.storage_on() {
        return Ok(Outcome::Skip("there is no bucket".into()));
    }
    let files = state
        .bucket
        .delete_prefix(folder)
        .await
        .map_err(HandlerError::retry)?;
    Ok(Outcome::done_with(json!({ "files": files })))
}

pub async fn forget_person(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let state = state(ctx)?;
    let kit::people::Event::Erased { user_id } =
        kit::people::event(&msg.topic, &msg.payload).map_err(HandlerError::Fatal)?
    else {
        return Ok(Outcome::Skip("nobody was erased".into()));
    };
    sqlx::query!("DELETE FROM sessions WHERE user_id = $1", user_id)
        .execute(ctx.tx())
        .await?;
    delete_files(&state, &recordings::folder(user_id, None)).await
}
