//! Scribe's SQL. Every query is about one person's own conversations.

use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::{listening::from_ms, recogniser::Said};

/// How far before a new start words are looked for that were written down already.
const BACK_SECS: f64 = 600.0;

/// Until when what a device heard is written down, for a start at `at`: a device sends some of it again.
/// Milliseconds since 1970, long ago if there is nothing.
pub async fn said_until(db: &PgPool, user: Uuid, at: OffsetDateTime) -> Result<i64, sqlx::Error> {
    let last = sqlx::query_scalar!(
        "SELECT max(ended_at) FROM conversations
         WHERE user_id = $1 AND ended_at BETWEEN $2 AND $2 + make_interval(secs => $3)",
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

/// Adds lines to the last conversation, or starts one after a silence of `gap_secs`.
pub async fn write_down(
    db: &PgPool,
    user: Uuid,
    day: Date,
    gap_secs: i64,
    lines: &[Said],
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    for l in lines {
        let (from, to) = (from_ms(l.started_at), from_ms(l.ended_at));
        let going_on = sqlx::query_scalar!(
            "UPDATE conversations SET ended_at = greatest(ended_at, $3)
             WHERE id = (SELECT id FROM conversations
                         WHERE user_id = $1 AND started_at <= $2
                           AND ended_at >= $2 - make_interval(secs => $4::bigint)
                         ORDER BY ended_at DESC LIMIT 1)
             RETURNING id",
            user,
            from,
            to,
            gap_secs
        )
        .fetch_optional(&mut *tx)
        .await?;
        let conversation = match going_on {
            Some(id) => id,
            None => {
                sqlx::query_scalar!(
                    "INSERT INTO conversations (user_id, day, started_at, ended_at)
                     VALUES ($1, $2, $3, $4) RETURNING id",
                    user,
                    day,
                    from,
                    to
                )
                .fetch_one(&mut *tx)
                .await?
            }
        };
        sqlx::query!(
            "INSERT INTO lines (conversation_id, user_id, started_at, ended_at, lang, text)
             VALUES ($1, $2, $3, $4, $5, $6)",
            conversation,
            user,
            from,
            to,
            l.lang,
            l.text
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[derive(Debug, Clone)]
pub struct Conversation {
    pub id: i64,
    pub day: Date,
    pub started_at: OffsetDateTime,
    pub ended_at: OffsetDateTime,
    /// The first words.
    pub preview: String,
}

/// The conversations of the last `days` days that have any, before `before`: the newest day first, in each day the
/// earliest conversation first. At most `limit` conversations, and only whole days.
pub async fn days(
    db: &PgPool,
    user: Uuid,
    before: Option<Date>,
    days: i64,
    limit: i64,
    preview: i32,
) -> Result<Vec<Conversation>, sqlx::Error> {
    let mut found = sqlx::query_as!(
        Conversation,
        r#"SELECT c.id, c.day, c.started_at, c.ended_at,
                  coalesce((SELECT left(l.text, $4) FROM lines l WHERE l.conversation_id = c.id
                            ORDER BY l.id LIMIT 1), '') AS "preview!"
           FROM conversations c
           WHERE c.user_id = $1 AND c.day IN
             (SELECT DISTINCT day FROM conversations
              WHERE user_id = $1 AND ($2::date IS NULL OR day < $2) ORDER BY day DESC LIMIT $3)
           ORDER BY c.day DESC, c.started_at LIMIT $5"#,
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
        r#"SELECT EXISTS (SELECT 1 FROM conversations WHERE user_id = $1 AND day < $2) AS "any!""#,
        user,
        day
    )
    .fetch_one(db)
    .await
}

pub async fn conversation(
    db: &PgPool,
    user: Uuid,
    id: i64,
) -> Result<Option<Conversation>, sqlx::Error> {
    sqlx::query_as!(
        Conversation,
        r#"SELECT id, day, started_at, ended_at, '' AS "preview!"
           FROM conversations WHERE user_id = $1 AND id = $2"#,
        user,
        id
    )
    .fetch_optional(db)
    .await
}

#[derive(Debug, Clone)]
pub struct Line {
    pub id: i64,
    pub conversation_id: i64,
    pub started_at: OffsetDateTime,
    pub text: String,
}

/// The lines after line `after`, at most `limit`.
pub async fn lines(
    db: &PgPool,
    conversation: i64,
    after: i64,
    limit: i64,
) -> Result<Vec<Line>, sqlx::Error> {
    sqlx::query_as!(
        Line,
        "SELECT id, conversation_id, started_at, text FROM lines
         WHERE conversation_id = $1 AND id > $2 ORDER BY id LIMIT $3",
        conversation,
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
        "SELECT id, conversation_id, started_at, text FROM lines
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

pub async fn delete_conversation(db: &PgPool, user: Uuid, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM conversations WHERE user_id = $1 AND id = $2",
        user,
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_day(db: &PgPool, user: Uuid, day: Date) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "DELETE FROM conversations WHERE user_id = $1 AND day = $2",
        user,
        day
    )
    .execute(db)
    .await?;
    Ok(())
}
