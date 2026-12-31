//! What scribe says on the bus (scribe/docs/scribe.md §5). Never a word that was said, and no sound: the bus keeps its
//! messages for weeks (ADR-0074).

use bus::Message;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// Somebody has started listening, and the first sound has come.
pub const SESSION_STARTED: &str = "scribe.session.started";
/// A session is over, with everything that was said written down.
pub const SESSION_ENDED: &str = "scribe.session.ended";
/// Are there sessions that nobody stopped?
pub const SESSIONS_LOOK: &str = "scribe.sessions.look";
/// A part of a recording is finished and goes to the bucket.
pub const RECORDING_FINISHED: &str = "scribe.recording.finished";
/// A session with sound was deleted, and its files go too.
pub const RECORDINGS_DELETED: &str = "scribe.recordings.deleted";

/// Why a session is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Somebody stopped it on the device.
    Stopped,
    /// Nothing was heard for a long time.
    Quiet,
    /// The person started another one.
    Replaced,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Recording {
    pub recording_id: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Recordings {
    pub user_id: Uuid,
    pub session_id: i64,
}

pub fn recording_finished(recording_id: i64) -> Message {
    Message::new(RECORDING_FINISHED, json!(Recording { recording_id }))
        .dedup(format!("recording.finished:{recording_id}"))
}

pub fn recordings_deleted(user_id: Uuid, session_id: i64) -> Message {
    let what = Recordings {
        user_id,
        session_id,
    };
    Message::new(RECORDINGS_DELETED, json!(what)).dedup(format!("recordings.deleted:{session_id}"))
}
