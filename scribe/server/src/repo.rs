//! Scribe's SQL. What is read; [`crate::sessions`] writes. Every query is about one person's own sessions.

use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// How far before a new start words are looked for that were written down already.
const BACK_SECS: f64 = 600.0;

/// Until when what a device heard is written down, for a start at `at`: a device sends some of it again.
/// Milliseconds since 1970, long ago if there is nothing.
pub async fn said_until(db: &PgPool, user: Uuid, at: OffsetDateTime) -> Result<i64, sqlx::Error> {
    let last = sqlx::query_scalar!(
        "SELECT max(said_until) FROM sessions
         WHERE user_id = $1 AND said_until BETWEEN $2 AND $2 + make_interval(secs => $3)",
        user,
        at,
        BACK_SECS
    )
    .fetch_one(db)
    .await?;
    Ok(last.map_or(i64::MIN, |t| {
        i64::try_from(t.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MIN)
    }))
}

#[derive(Debug, Clone)]
pub struct Session {
    pub id: i64,
    pub day: Date,
    pub started_at: OffsetDateTime,
    /// The end of the last sound.
    pub heard_until: OffsetDateTime,
    pub with_sound: bool,
    pub sound_missing: bool,
    /// The device still listens, as far as anybody knows.
    pub going_on: bool,
    /// The first words.
    pub preview: String,
}

/// The sessions of the last `days` days that have any, before `before`: the newest day first, in each day the earliest
/// session first. At most `limit` sessions, and only whole days.
pub async fn days(
    db: &PgPool,
    user: Uuid,
    before: Option<Date>,
    days: i64,
    limit: i64,
    preview: i32,
) -> Result<Vec<Session>, sqlx::Error> {
    let mut found = sqlx::query_as!(
        Session,
        r#"SELECT s.id, s.day, s.started_at, s.heard_until, s.with_sound, s.sound_missing,
                  s.ended_at IS NULL AS "going_on!",
                  coalesce((SELECT left(l.text, $4) FROM lines l WHERE l.session_id = s.id
                            ORDER BY l.id LIMIT 1), '') AS "preview!"
           FROM sessions s
           WHERE s.user_id = $1 AND s.day IN
             (SELECT DISTINCT day FROM sessions
              WHERE user_id = $1 AND ($2::date IS NULL OR day < $2) ORDER BY day DESC LIMIT $3)
           ORDER BY s.day DESC, s.started_at LIMIT $5"#,
        user,
        before,
        days,
        preview,
        limit + 1
    )
    .fetch_all(db)
    .await?;
    if i64::try_from(found.len()).is_ok_and(|n| n > limit)
        && let (Some(first), Some(last)) = (found.first().map(|c| c.day), found.pop())
        && last.day != first
    {
        // The last day may not be whole: it is on the next page
        found.retain(|c| c.day != last.day);
    }
    Ok(found)
}

/// Is there anything before this day?
pub async fn any_before(db: &PgPool, user: Uuid, day: Date) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM sessions WHERE user_id = $1 AND day < $2) AS "any!""#,
        user,
        day
    )
    .fetch_one(db)
    .await
}

pub async fn session(db: &PgPool, user: Uuid, id: i64) -> Result<Option<Session>, sqlx::Error> {
    sqlx::query_as!(
        Session,
        r#"SELECT id, day, started_at, heard_until, with_sound, sound_missing,
                  ended_at IS NULL AS "going_on!", '' AS "preview!"
           FROM sessions WHERE user_id = $1 AND id = $2"#,
        user,
        id
    )
    .fetch_optional(db)
    .await
}

/// A part of a session's sound.
#[derive(Debug, Clone)]
pub struct Part {
    pub id: i64,
    pub started_at: OffsetDateTime,
    pub bytes: i64,
    /// In the bucket: it can be heard.
    pub stored: bool,
}

pub async fn parts(db: &PgPool, session: i64) -> Result<Vec<Part>, sqlx::Error> {
    sqlx::query_as!(
        Part,
        r#"SELECT id, started_at, bytes, stored_at IS NOT NULL AS "stored!"
           FROM recordings WHERE session_id = $1 ORDER BY id"#,
        session
    )
    .fetch_all(db)
    .await
}

#[derive(Debug, Clone)]
pub struct Line {
    pub id: i64,
    pub session_id: i64,
    pub started_at: OffsetDateTime,
    pub text: String,
}

/// The lines after line `after`, at most `limit`.
pub async fn lines(
    db: &PgPool,
    session: i64,
    after: i64,
    limit: i64,
) -> Result<Vec<Line>, sqlx::Error> {
    sqlx::query_as!(
        Line,
        "SELECT id, session_id, started_at, text FROM lines
         WHERE session_id = $1 AND id > $2 ORDER BY id LIMIT $3",
        session,
        after,
        limit
    )
    .fetch_all(db)
    .await
}

/// Lines with every one of `words` in them, the newest first. Arabic keyboards write some Persian letters in another
/// way, and a half-space inside a word may be missing: neither makes a difference.
pub async fn search(
    db: &PgPool,
    user: Uuid,
    words: &[String],
    limit: i64,
) -> Result<Vec<Line>, sqlx::Error> {
    let patterns: Vec<String> = words
        .iter()
        .map(|w| {
            let plain = w
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{plain}%")
        })
        .collect();
    sqlx::query_as!(
        Line,
        "SELECT id, session_id, started_at, text FROM lines
         WHERE user_id = $1
           AND translate(text, U&'\\064A\\0643\\200C', U&'\\06CC\\06A9') ILIKE ALL
               (SELECT translate(p, U&'\\064A\\0643\\200C', U&'\\06CC\\06A9') FROM unnest($2::text[]) p)
         ORDER BY id DESC LIMIT $3",
        user,
        &patterns,
        limit
    )
    .fetch_all(db)
    .await
}
