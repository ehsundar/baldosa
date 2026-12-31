//! What was said, as BUI screens (scribe/docs/scribe.md §5): the days with their sessions, one session, and a search.

use std::collections::BTreeMap;

use bui::{
    DateStyle, DisplayValue, Key, Screen,
    build::*,
    islands::{AudioProps, Island},
};
use time::{Date, macros::format_description};

use crate::{error::ApiError, repo, sessions::instant, sound, ui::Ctx};

type Query = BTreeMap<String, String>;

/// Everything a person sees depends on this.
pub fn key() -> Key {
    Key("scribe".to_owned())
}

pub fn iso(text: &str) -> Option<Date> {
    Date::parse(text, format_description!("[year]-[month]-[day]")).ok()
}

/// Builds the screen for `path` (no query), or 404.
pub async fn build(ctx: &Ctx, path: &str, query: &Query) -> Result<Screen, ApiError> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let screen = match segments.as_slice() {
        [""] | ["scribe"] => days(ctx, None).await?,
        ["scribe", "before", day] => days(ctx, Some(iso(day).ok_or(ApiError::NotFound)?)).await?,
        ["scribe", "search"] => search(ctx, query.get("q").map_or("", String::as_str)).await?,
        ["scribe", "sessions", id] => {
            let id = id.parse().map_err(|_| ApiError::NotFound)?;
            let after = query.get("after").and_then(|a| a.parse().ok()).unwrap_or(0);
            session(ctx, id, after).await?
        }
        _ => return Err(ApiError::NotFound),
    };
    Ok(screen.refresh_on([key()]).refresh_on_appear())
}

fn search_form(ctx: &Ctx, q: &str) -> Component {
    let most = u32::try_from(ctx.state.config.limits.screens.search_chars).unwrap_or(u32::MAX);
    form(
        "search",
        ui![text_field("q", "Search")
            .placeholder("Words that were said")
            .value(q)
            .max_len(most)],
    )
    .on_submit(Action::submit("search"))
    .into()
}

/// "Today", "Yesterday", "Monday 28 December".
fn day_name(day: Date, today: Date) -> String {
    match (today - day).whole_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let year = if day.year() == today.year() {
                String::new()
            } else {
                format!(" {}", day.year())
            };
            format!("{} {} {}{year}", day.weekday(), day.day(), day.month())
        }
    }
}

fn length(minutes: i64) -> String {
    match minutes {
        ..=0 => "Less than a minute".into(),
        1 => "1 minute".into(),
        n if n < 60 => format!("{n} minutes"),
        n => format!("{} h {} min", n / 60, n % 60),
    }
}

fn session_length(s: &repo::Session) -> String {
    length((s.heard_until - s.started_at).whole_minutes())
}

fn session_row(s: &repo::Session) -> Row {
    let title = match s.preview.as_str() {
        "" => "No words",
        words => words,
    };
    let mut r = row(title)
        .subtitle(session_length(s))
        .trailing_value(DisplayValue::datetime(
            instant(s.started_at),
            DateStyle::Time,
        ))
        .action(Action::navigate(format!("/scribe/sessions/{}", s.id)));
    if s.going_on {
        r = r.badge(badge("Listening", Tone::Positive));
    }
    if s.with_sound {
        r = r.badge(badge("With sound", Tone::Neutral));
    }
    r
}

fn delete(title: &str, message: &str) -> bui::Confirm {
    confirm(title, "Delete", "Keep")
        .message(message)
        .destructive()
}

async fn days(ctx: &Ctx, before: Option<Date>) -> Result<Screen, ApiError> {
    let (db, user) = (&ctx.state.db, ctx.viewer.user_id);
    let limits = ctx.state.config.limits.screens;
    let preview = i32::try_from(limits.preview_chars).unwrap_or(i32::MAX);
    let all = repo::days(db, user, before, limits.days, limits.sessions, preview).await?;
    let mut body = Vec::new();
    if before.is_none() && !all.is_empty() {
        body.push(search_form(ctx, ""));
    }
    if all.is_empty() {
        body.push(
            empty_state("Nothing was said yet")
                .message("Open Scribe on your mosaic and start listening. Every time you do is a session, and what is said appears in it as text. The sound is only kept if you choose to record it.")
                .into(),
        );
    }
    for of_day in all.chunk_by(|a, b| a.day == b.day) {
        let day = of_day[0].day;
        let rows = of_day.iter().map(session_row).collect();
        let name = day_name(day, ctx.today);
        body.push(section(&name, ui![list(rows)]).into());
        body.push(
            button(
                "Delete this day",
                Action::call("day.delete").param("day", day.to_string()),
            )
            .style(ButtonStyle::Plain)
            .confirm(delete(
                &format!(
                    "Delete {}?",
                    if (ctx.today - day).whole_days() < 2 {
                        name.to_lowercase()
                    } else {
                        name
                    }
                ),
                "Every session of that day goes. This cannot be undone.",
            ))
            .into(),
        );
    }
    if let Some(last) = all.last()
        && repo::any_before(db, user, last.day).await?
    {
        body.push(
            button(
                "Earlier days",
                Action::navigate(format!("/scribe/before/{}", last.day)),
            )
            .style(ButtonStyle::Secondary)
            .into(),
        );
    }
    let route = before.map_or_else(|| "/scribe".to_owned(), |d| format!("/scribe/before/{d}"));
    let screen = if before.is_none() {
        Screen::root("days", route).title("Sessions")
    } else {
        Screen::push("days", route).title("Earlier")
    };
    Ok(screen.body(body))
}

/// When, how long, and the sound if it was kept.
async fn about(ctx: &Ctx, s: &repo::Session) -> Result<Vec<Component>, ApiError> {
    let time = |at| DisplayValue::datetime(instant(at), DateStyle::Time);
    let until = if s.going_on {
        DisplayValue::text("Still listening")
    } else {
        time(s.heard_until)
    };
    let mut body = ui![key_value([
        (
            "Started".to_owned(),
            DisplayValue::datetime(instant(s.started_at), DateStyle::DateTime),
        ),
        ("Until".to_owned(), until),
        ("Length".to_owned(), DisplayValue::text(session_length(s))),
    ])];
    if s.going_on {
        body.push(
            button("Show what is new", Action::refresh([key()]))
                .style(ButtonStyle::Secondary)
                .into(),
        );
    }
    if !s.with_sound {
        return Ok(body);
    }
    let parts = repo::parts(&ctx.state.db, s.id).await?;
    let second = i64::try_from(sound::RATE).unwrap_or(i64::MAX);
    let mut players = Vec::new();
    for p in parts.iter().filter(|p| p.stored) {
        let label = format!("Play, {}", length(p.bytes / second / 60).to_lowercase());
        players.push(key_value([("From".to_owned(), time(p.started_at))]).into());
        players.push(
            native(
                Island::Audio(AudioProps {
                    src: format!("/v1/recordings/{}", p.id),
                    label: label.clone(),
                }),
                text(&label),
            )
            .id(format!("recording-{}", p.id))
            .into(),
        );
    }
    if parts.iter().any(|p| !p.stored) {
        let soon = if s.going_on {
            let part = ctx.state.config.limits.recordings.part_bytes / second / 60;
            format!(
                "The newest sound can be played here after {part} minutes of it, or once the session is over."
            )
        } else {
            "The last of the sound will be here in a moment.".to_owned()
        };
        players.push(text(soon).tone(TextTone::Secondary).into());
    }
    if s.sound_missing {
        players.push(
            banner(
                Tone::Warning,
                "Some of the sound is missing: the connection was away for too long, or the server had no room for it.",
            )
            .into(),
        );
    }
    body.push(
        section("Sound", players)
            .footer("Silence is left out.")
            .into(),
    );
    Ok(body)
}

async fn session(ctx: &Ctx, id: i64, after: i64) -> Result<Screen, ApiError> {
    let db = &ctx.state.db;
    let s = repo::session(db, ctx.viewer.user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let most = ctx.state.config.limits.screens.lines;
    let mut lines = repo::lines(db, id, after, most + 1).await?;
    let more = i64::try_from(lines.len()).unwrap_or(0) > most;
    if more {
        lines.pop();
    }
    let next = lines.last().filter(|_| more).map(|l| l.id);
    let mut body = about(ctx, &s).await?;
    body.push(
        transcript(
            "What was said",
            lines.into_iter().map(|l| (instant(l.started_at), l.text)),
        )
        .empty("Nothing more was said.")
        .into(),
    );
    if let Some(next) = next {
        let route = format!("/scribe/sessions/{id}?after={next}");
        body.push(
            button("Go on reading", Action::navigate(route))
                .style(ButtonStyle::Secondary)
                .into(),
        );
    }
    body.push(
        button(
            "Delete",
            Action::call("session.delete").param("id", id.to_string()),
        )
        .destructive()
        .confirm(delete(
            "Delete this session?",
            "Every line of it goes, and its sound. This cannot be undone.",
        ))
        .into(),
    );
    Ok(Screen::push("session", format!("/scribe/sessions/{id}"))
        .title(day_name(s.day, ctx.today))
        .body(body))
}

async fn search(ctx: &Ctx, q: &str) -> Result<Screen, ApiError> {
    let limits = ctx.state.config.limits.screens;
    let q: String = q.trim().chars().take(limits.search_chars).collect();
    let words: Vec<String> = q.split_whitespace().map(str::to_owned).collect();
    let found = if words.is_empty() {
        Vec::new()
    } else {
        repo::search(&ctx.state.db, ctx.viewer.user_id, &words, limits.results).await?
    };
    let rows: Vec<Row> = found
        .iter()
        .map(|l| {
            row(&l.text)
                .trailing_value(DisplayValue::datetime(
                    instant(l.started_at),
                    DateStyle::Date,
                ))
                // Opened at the line that was found
                .action(Action::navigate(format!(
                    "/scribe/sessions/{}?after={}",
                    l.session_id,
                    l.id - 1
                )))
        })
        .collect();
    let results: Component = if rows.is_empty() {
        empty_state("Nothing found")
            .message("Every word has to be in the same sentence.")
            .into()
    } else {
        list(rows).into()
    };
    Ok(Screen::root("search", "/scribe/search")
        .title("Search")
        .body(vec![search_form(ctx, &q), results]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_have_names() {
        let today = iso("2026-12-31").unwrap();
        let name = |d: &str| day_name(iso(d).unwrap(), today);
        assert_eq!(name("2026-12-31"), "Today");
        assert_eq!(name("2026-12-30"), "Yesterday");
        assert_eq!(name("2026-12-28"), "Monday 28 December");
        assert_eq!(name("2025-12-28"), "Sunday 28 December 2025");
    }
}
