//! Sessions (scribe/docs/scribe.md §4): from the moment somebody starts listening on a device until they stop it. What a
//! device sent is written down here in one transaction, piece by piece: the words, and the sound if they chose that.

use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    events::{self, Reason},
    listening::from_ms,
    recogniser::Said,
};

/// A piece that the recognition has had.
#[derive(Debug)]
pub struct Taken<'p> {
    /// The device's name for the session.
    pub device_session: Uuid,
    /// The calendar day where the device is.
    pub day: Date,
    pub seq: i64,
    pub from: OffsetDateTime,
    pub until: OffsetDateTime,
    /// µ-law, if the person wants to keep it.
    pub sound: Option<&'p [u8]>,
}

/// Writes down a piece and the words that are final now. The same piece again changes nothing. False if its sound was
/// wanted and there is no room for it.
pub async fn take_down(
    state: &AppState,
    user: Uuid,
    piece: &Taken<'_>,
    said: &[Said],
) -> Result<bool, bus::Error> {
    let mut tx = state.db.begin().await?;
    let open = sqlx::query!(
        "SELECT id, last_seq FROM sessions
         WHERE user_id = $1 AND device_session = $2 AND ended_at IS NULL FOR UPDATE",
        user,
        piece.device_session
    )
    .fetch_optional(&mut *tx)
    .await?;
    let (session, last_seq) = match open {
        Some(s) => (s.id, s.last_seq),
        None => begin(state, &mut tx, user, piece).await?,
    };
    let new = piece.seq > last_seq;
    let wanted = piece.sound.filter(|_| new);
    // Pieces count from 1, so one that never came leaves a gap, also before the first that did
    let gap = wanted.is_some() && piece.seq > last_seq + 1;
    let kept = match wanted {
        Some(sound) => keep_sound(state, &mut tx, user, session, piece, sound).await?,
        None => true,
    };
    sqlx::query!(
        "UPDATE sessions SET last_piece_at = now(), last_seq = greatest(last_seq, $2),
                heard_until = greatest(heard_until, $3), with_sound = with_sound OR $4, sound_missing = sound_missing OR $5
         WHERE id = $1",
        session,
        piece.seq,
        piece.until,
        piece.sound.is_some(),
        gap || !kept
    )
    .execute(&mut *tx)
    .await?;
    for l in said {
        sqlx::query!(
            "WITH s AS (UPDATE sessions SET said_until = greatest(said_until, $4) WHERE id = $1)
             INSERT INTO lines (session_id, user_id, started_at, ended_at, lang, text)
             VALUES ($1, $2, $3, $4, $5, $6)",
            session,
            user,
            from_ms(l.started_at),
            from_ms(l.ended_at),
            l.lang,
            l.text
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(kept)
}

/// Starts a session, and ends the person's others: only one device of theirs is listened to at a time.
async fn begin(
    state: &AppState,
    tx: &mut PgConnection,
    user: Uuid,
    piece: &Taken<'_>,
) -> Result<(i64, i64), bus::Error> {
    let others = sqlx::query_scalar!(
        "SELECT id FROM sessions WHERE user_id = $1 AND ended_at IS NULL ORDER BY id",
        user
    )
    .fetch_all(&mut *tx)
    .await?;
    for id in others {
        end(state, tx, id, Reason::Replaced).await?;
    }
    // After a long silence the device goes on counting, though that session is over
    let s = sqlx::query!(
        r#"INSERT INTO sessions (user_id, device_session, day, started_at, heard_until, last_seq)
           SELECT $1, $2, $3, $4, $5, coalesce(max(last_seq), 0) FROM sessions
           WHERE user_id = $1 AND device_session = $2
           RETURNING id, last_seq"#,
        user,
        piece.device_session,
        piece.day,
        piece.from,
        piece.until
    )
    .fetch_one(&mut *tx)
    .await?;
    let message = bus::Message::new(
        events::SESSION_STARTED,
        json!({
            "session_id": s.id,
            "user_id": user,
            "started_at": instant(piece.from),
            "with_sound": piece.sound.is_some(),
        }),
    )
    .key(user.to_string())
    .dedup(format!("session.started:{}", s.id));
    state.bus.publish(tx, message).await?;
    Ok((s.id, s.last_seq))
}

/// Adds the sound to the session's open part. False if there is no room for it.
async fn keep_sound(
    state: &AppState,
    tx: &mut PgConnection,
    user: Uuid,
    session: i64,
    piece: &Taken<'_>,
    sound: &[u8],
) -> Result<bool, bus::Error> {
    let limits = state.config.limits.recordings;
    let bytes = i64::try_from(sound.len()).unwrap_or(i64::MAX);
    if bytes == 0 {
        return Ok(true);
    }
    if !state.config.storage_on() {
        return Ok(false);
    }
    let open = sqlx::query!(
        "SELECT id, bytes FROM recordings WHERE session_id = $1 AND NOT finished",
        session
    )
    .fetch_optional(&mut *tx)
    .await?;
    let part = match open {
        Some(p) if p.bytes + bytes <= limits.part_bytes => p.id,
        full => {
            if full.is_some() {
                finish_part(state, tx, session).await?;
            }
            let kept = sqlx::query_scalar!(
                r#"SELECT coalesce(sum(bytes), 0)::bigint AS "bytes!" FROM recordings WHERE user_id = $1"#,
                user
            )
            .fetch_one(&mut *tx)
            .await?;
            if kept + bytes > limits.person_bytes {
                return Ok(false);
            }
            sqlx::query_scalar!(
                "INSERT INTO recordings (session_id, user_id, started_at) VALUES ($1, $2, $3) RETURNING id",
                session,
                user,
                piece.from
            )
            .fetch_one(&mut *tx)
            .await?
        }
    };
    sqlx::query!(
        "INSERT INTO recording_pieces (recording_id, seq, sound) VALUES ($1, $2, $3)",
        part,
        piece.seq,
        sound
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE recordings SET bytes = bytes + $2 WHERE id = $1",
        part,
        bytes
    )
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Nothing more is added to the open part: the bus takes it to the bucket.
async fn finish_part(
    state: &AppState,
    tx: &mut PgConnection,
    session: i64,
) -> Result<(), bus::Error> {
    let part = sqlx::query_scalar!(
        "UPDATE recordings SET finished = true WHERE session_id = $1 AND NOT finished RETURNING id",
        session
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = part {
        state
            .bus
            .publish(tx, events::recording_finished(id))
            .await?;
    }
    Ok(())
}

/// Somebody stopped the session on the device, which has sent everything. Nothing happens if it is over already, or if
/// nothing was ever heard.
pub async fn stop(state: &AppState, user: Uuid, device_session: Uuid) -> Result<(), bus::Error> {
    let mut tx = state.db.begin().await?;
    let open = sqlx::query_scalar!(
        "SELECT id FROM sessions WHERE user_id = $1 AND device_session = $2 AND ended_at IS NULL",
        user,
        device_session
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = open {
        end(state, &mut tx, id, Reason::Stopped).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Ends the sessions without sound for `quiet_secs`: the device is off or away. Returns how many.
pub async fn end_quiet(state: &AppState, tx: &mut PgConnection) -> Result<usize, bus::Error> {
    // One that gets a piece at this moment is not quiet
    let quiet = sqlx::query_scalar!(
        "SELECT id FROM sessions
         WHERE ended_at IS NULL AND last_piece_at < now() - make_interval(secs => $1::bigint)
         ORDER BY id FOR UPDATE SKIP LOCKED",
        state.config.sessions.quiet_secs
    )
    .fetch_all(&mut *tx)
    .await?;
    for id in &quiet {
        end(state, tx, *id, Reason::Quiet).await?;
    }
    Ok(quiet.len())
}

async fn end(
    state: &AppState,
    tx: &mut PgConnection,
    id: i64,
    reason: Reason,
) -> Result<(), bus::Error> {
    let Some(s) = sqlx::query!(
        r#"UPDATE sessions s SET ended_at = now() WHERE id = $1 AND ended_at IS NULL
           RETURNING user_id, day, started_at, heard_until, with_sound,
                     (SELECT count(*) FROM lines l WHERE l.session_id = s.id) AS "lines!""#,
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(());
    };
    finish_part(state, tx, id).await?;
    let message = bus::Message::new(
        events::SESSION_ENDED,
        json!({
            "session_id": id,
            "user_id": s.user_id,
            "day": s.day.to_string(),
            "started_at": instant(s.started_at),
            "ended_at": instant(s.heard_until),
            "lines": s.lines,
            "with_sound": s.with_sound,
            "reason": reason,
        }),
    )
    .key(s.user_id.to_string())
    .dedup(format!("session.ended:{id}"));
    state.bus.publish(tx, message).await?;
    // A noise, and nobody said anything: there is nothing to show
    sqlx::query!(
        "DELETE FROM sessions s WHERE id = $1
           AND NOT EXISTS (SELECT 1 FROM lines WHERE session_id = s.id)
           AND NOT EXISTS (SELECT 1 FROM recordings WHERE session_id = s.id)",
        id
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Deletes some of a person's sessions with everything in them: one, or those of a day.
pub async fn delete(
    state: &AppState,
    user: Uuid,
    session: Option<i64>,
    day: Option<Date>,
) -> Result<(), bus::Error> {
    let mut tx = state.db.begin().await?;
    let gone = sqlx::query!(
        "DELETE FROM sessions WHERE user_id = $1 AND (id = $2 OR day = $3) RETURNING id, with_sound",
        user,
        session,
        day
    )
    .fetch_all(&mut *tx)
    .await?;
    for s in gone.iter().filter(|s| s.with_sound) {
        state
            .bus
            .publish(&mut tx, events::recordings_deleted(user, s.id))
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub fn instant(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}
