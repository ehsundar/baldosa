//! What a device calls while it listens (scribe/docs/scribe.md §2): `POST /v1/device/sound/{session}` with a second of
//! sound, again and again. The answer has the newest words and says which pieces the device can forget. Until then it
//! keeps them, so that a break in the network or a deploy loses nothing. `…/end` says that somebody stopped listening.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use time::{
    Date, OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description,
};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{APP, MaybeViewer, Viewer},
    config::ListeningLimits,
    error::ApiError,
    recogniser::{Engine, Heard, Job, Piece, Said},
    repo,
    sessions::{self, Taken},
    sound,
};

/// A device whose clock is further off than this is not believed.
const CLOCK_MS: i64 = 60 * 60 * 1_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    /// 1, 2, 3… in one session.
    seq: u64,
    /// When the piece begins, in milliseconds since 1970. A device that does not know the time counts from anything:
    /// see [`Live::ahead`].
    at: i64,
    /// The calendar day where the device is: `2026-12-31`.
    day: String,
    /// The first piece, or the first of those the device still has after `start_again`.
    #[serde(default)]
    fresh: bool,
    /// Silence follows, which is not sent.
    #[serde(default)]
    end: bool,
    /// The person chose to keep the sound as well.
    #[serde(default)]
    record: bool,
}

#[derive(Debug, Clone, Serialize)]
struct Line {
    at: String,
    text: String,
    lang: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    lines: Vec<Line>,
    /// Words after the lines that may still change.
    open: String,
    lang: String,
    /// The device can forget this piece and those before it.
    kept: u64,
    /// The sound of this piece was wanted, but cannot be kept.
    no_room: bool,
}

/// One device in one session.
struct Live {
    session: Uuid,
    jobs: mpsc::Sender<Job>,
    /// The last piece and its answer: the device sends it again if the answer was lost.
    last: Option<(u64, Heard)>,
    /// Said, and not in the database yet: that failed, and the device sends the piece again.
    unsaved: Vec<Said>,
    /// How far the server's clock is ahead of the device's, in milliseconds. 0 unless the device does not know the
    /// time. One for the whole session: pieces belong together by their times.
    ahead: i64,
    used: Instant,
}

type Slot = Arc<tokio::sync::Mutex<Option<Live>>>;

/// The devices that are listened to now. One for each person: the last one that started. An older one is refused until
/// that has been silent for a while.
pub struct Listeners {
    engine: Arc<dyn Engine>,
    limits: ListeningLimits,
    slots: Mutex<HashMap<Uuid, Slot>>,
    /// One for each running thread.
    seats: Arc<tokio::sync::Semaphore>,
}

impl Listeners {
    pub fn new(engine: Arc<dyn Engine>, limits: ListeningLimits) -> Self {
        Self {
            engine,
            limits,
            slots: Mutex::default(),
            seats: Arc::new(tokio::sync::Semaphore::new(limits.at_once)),
        }
    }

    fn slot(&self, user: Uuid) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.entry(user).or_default().clone()
    }

    /// Starts a thread that ends by itself once nothing comes any more.
    fn start(&self) -> Result<mpsc::Sender<Job>, ApiError> {
        if !self.engine.ready() {
            tracing::error!("the speech models are missing: `baldosa scribe models` fetches them");
            return Err(ApiError::CannotListen("The server is not ready to listen."));
        }
        let seat = self
            .seats
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::CannotListen("The server is listening to somebody else."))?;
        let (jobs, inbox) = mpsc::channel();
        let engine = self.engine.clone();
        std::thread::Builder::new()
            .name("scribe".into())
            .spawn(move || {
                // Given back however the thread ends, a panic included
                let _seat = seat;
                if let Err(e) = engine.run(inbox) {
                    tracing::error!(error = %e, "listening stopped");
                }
            })
            .map_err(|e| ApiError::Internal(e.into()))?;
        Ok(jobs)
    }
}

fn day(text: &str) -> Date {
    let today = OffsetDateTime::now_utc().date();
    Date::parse(text, format_description!("[year]-[month]-[day]"))
        .ok()
        .filter(|d| (*d - today).whole_days().abs() <= 1)
        .unwrap_or(today)
}

fn now_ms() -> i64 {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

pub fn from_ms(ms: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Whose device this is, if it may listen.
fn listener(viewer: Option<Viewer>) -> Result<Uuid, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if !viewer.can(&format!("{APP}.device.listen")) {
        return Err(ApiError::Forbidden);
    }
    Ok(viewer.user_id)
}

/// `POST /v1/device/sound/{session}/end`: somebody stopped listening, and the device has sent everything. The same
/// again changes nothing.
pub async fn end(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(session): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let user = listener(viewer)?;
    let mut live = state.listeners.slot(user).lock_owned().await;
    if live.as_ref().is_some_and(|l| l.session == session) {
        *live = None; // its thread ends with the sender, and the next one need not wait for it
    }
    sessions::stop(&state, user, session).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/device/sound/{session}?seq=1&at=…&day=…&fresh=true`: µ-law, 22,050 samples a second (`src/sound.rs`).
pub async fn post(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(session): Path<Uuid>,
    Query(about): Query<About>,
    sound: Bytes,
) -> Result<Json<Answer>, ApiError> {
    let user = listener(viewer)?;
    if about.seq == 0 || i64::try_from(about.seq).is_err() {
        return Err(ApiError::InvalidRequest("pieces count from 1".into()));
    }
    let day = day(&about.day);
    let slot = state.listeners.slot(user);
    // One piece after the other, also when a device is impatient
    let mut live = slot.lock_owned().await;
    // To the end even if the device hangs up: the words were taken from the recognition already
    let task =
        tokio::spawn(
            async move { take(&state, &mut live, user, session, day, &about, sound).await },
        );
    task.await.map_err(|e| ApiError::Internal(e.into()))?
}

async fn take(
    state: &AppState,
    slot: &mut Option<Live>,
    user: Uuid,
    session: Uuid,
    day: Date,
    about: &About,
    sound: Bytes,
) -> Result<Json<Answer>, ApiError> {
    let same = slot.as_ref().is_some_and(|l| l.session == session);
    let last = slot
        .as_ref()
        .filter(|_| same)
        .and_then(|l| l.last.as_ref().map(|(s, _)| *s));
    let idle = Duration::from_secs(state.config.listening.idle_secs);
    let starts = about.fresh && about.seq == 1;
    if !same && !starts && slot.as_ref().is_some_and(|l| l.used.elapsed() < idle) {
        return Err(ApiError::CannotListen(
            "Another device of yours is listening.",
        ));
    }
    let again = last == Some(about.seq);
    if !again {
        if !about.fresh && last.is_none_or(|l| l + 1 != about.seq) {
            return Err(ApiError::StartAgain);
        }
        let now = now_ms();
        let ahead = match slot.as_ref().filter(|_| same) {
            Some(live) => live.ahead,
            None if (about.at - now).abs() > CLOCK_MS => now - about.at,
            None => 0,
        };
        let at = about.at.saturating_add(ahead);
        let fresh = if about.fresh {
            Some(repo::said_until(&state.db, user, from_ms(at)).await?)
        } else {
            None
        };
        let piece = Piece {
            seq: about.seq,
            at,
            sound: sound.to_vec(),
            fresh,
            end: about.end,
        };
        let heard = match ask(state, slot, session, ahead, piece).await {
            Ok(heard) => heard,
            // Nobody knows what was said, but it can still be heard
            Err(ApiError::NotUnderstood) if about.record => {
                let taken = taken(session, day, about, at, &sound);
                sessions::take_down(state, user, &taken, &[]).await?;
                return Err(ApiError::NotUnderstood);
            }
            Err(e) => return Err(e),
        };
        if let Some(live) = slot.as_mut() {
            live.unsaved.extend(heard.said.iter().cloned());
            live.last = Some((about.seq, heard));
            live.used = Instant::now();
        }
    }
    let Some(live) = slot.as_mut() else {
        return Err(ApiError::StartAgain);
    };
    let at = about.at.saturating_add(live.ahead);
    let taken = taken(session, day, about, at, &sound);
    let room = sessions::take_down(state, user, &taken, &live.unsaved).await?;
    live.unsaved.clear();
    let Some((_, heard)) = &live.last else {
        return Err(ApiError::StartAgain);
    };
    Ok(Json(Answer {
        lines: heard
            .said
            .iter()
            .map(|s| Line {
                at: from_ms(s.started_at).format(&Rfc3339).unwrap_or_default(),
                text: s.text.clone(),
                lang: s.lang.clone(),
            })
            .collect(),
        open: heard.open.clone(),
        lang: heard.lang.clone(),
        kept: heard.kept,
        no_room: !room,
    }))
}

fn taken<'p>(session: Uuid, day: Date, about: &About, at: i64, sound: &'p [u8]) -> Taken<'p> {
    let length = i64::try_from(sound.len() * 1_000 / sound::RATE).unwrap_or(0);
    Taken {
        device_session: session,
        day,
        seq: i64::try_from(about.seq).unwrap_or(i64::MAX),
        from: from_ms(at),
        until: from_ms(at.saturating_add(length)),
        sound: about.record.then_some(sound),
    }
}

/// Gives the piece to the thread, and starts one first if there is none.
async fn ask(
    state: &AppState,
    slot: &mut Option<Live>,
    session: Uuid,
    ahead: i64,
    piece: Piece,
) -> Result<Heard, ApiError> {
    let wait = Duration::from_secs(state.config.limits.listening.answer_secs);
    if slot.as_ref().is_some_and(|l| l.session != session) {
        *slot = None; // its thread ends with the sender
    }
    // The thread may have ended after a silence: then a piece that starts something gets another one
    for _ in 0..2 {
        if slot.is_none() {
            if piece.fresh.is_none() {
                return Err(ApiError::StartAgain);
            }
            *slot = Some(Live {
                session,
                jobs: start(state, wait).await?,
                last: None,
                unsaved: Vec::new(),
                ahead,
                used: Instant::now(),
            });
        }
        let Some(live) = slot.as_mut() else { break };
        let (answer, heard) = oneshot::channel();
        let job = Job {
            piece: piece.clone(),
            answer,
        };
        if live.jobs.send(job).is_ok() {
            match tokio::time::timeout(wait, heard).await {
                Ok(Ok(heard)) => return Ok(heard),
                Ok(Err(_)) => {}
                Err(_) => {
                    *slot = None;
                    return Err(ApiError::CannotListen("The server cannot keep up."));
                }
            }
        }
        *slot = None;
    }
    // Not StartAgain: the device has just done that
    Err(ApiError::NotUnderstood)
}

/// The seat of a session that has just ended is free in a moment.
async fn start(state: &AppState, wait: Duration) -> Result<mpsc::Sender<Job>, ApiError> {
    let until = tokio::time::Instant::now() + wait / 4;
    loop {
        match state.listeners.start() {
            Err(ApiError::CannotListen(_))
                if state.listeners.engine.ready() && tokio::time::Instant::now() < until =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
}

impl std::fmt::Debug for Listeners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listeners")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}
