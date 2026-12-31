//! What was said, as BUI screens (scribe/docs/scribe.md §5): the days with their conversations, one conversation, and
//! a search.

use std::collections::BTreeMap;

use bui::{DateStyle, DisplayValue, Key, Screen, build::*};
use time::{
    Date, OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description,
};

use crate::{error::ApiError, repo, ui::Ctx};

type Query = BTreeMap<String, String>;

/// Everything a person sees depends on this.
pub fn key() -> Key {
    Key("scribe".to_owned())
}

pub fn iso(text: &str) -> Option<Date> {
    Date::parse(text, format_description!("[year]-[month]-[day]")).ok()
}

fn instant(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

/// Builds the screen for `path` (no query), or 404.
pub async fn build(ctx: &Ctx, path: &str, query: &Query) -> Result<Screen, ApiError> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let screen = match segments.as_slice() {
        [""] | ["scribe"] => days(ctx, None).await?,
        ["scribe", "before", day] => days(ctx, Some(iso(day).ok_or(ApiError::NotFound)?)).await?,
        ["scribe", "search"] => search(ctx, query.get("q").map_or("", String::as_str)).await?,
        ["scribe", "conversations", id] => {
            let id = id.parse().map_err(|_| ApiError::NotFound)?;
            let after = query.get("after").and_then(|a| a.parse().ok()).unwrap_or(0);
            conversation(ctx, id, after).await?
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

fn length(c: &repo::Conversation) -> String {
    match (c.ended_at - c.started_at).whole_minutes() {
        0 => "Less than a minute".into(),
        1 => "1 minute".into(),
        n if n < 60 => format!("{n} minutes"),
        n => format!("{} h {} min", n / 60, n % 60),
    }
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
    let all = repo::days(db, user, before, limits.days, limits.conversations, preview).await?;
    let mut body = Vec::new();
    if before.is_none() && !all.is_empty() {
        body.push(search_form(ctx, ""));
    }
    if all.is_empty() {
        body.push(
            empty_state("Nothing was said yet")
                .message("Open Scribe on your mosaic and start listening. What is said near it appears here as text. The sound is never kept.")
                .into(),
        );
    }
    for of_day in all.chunk_by(|a, b| a.day == b.day) {
        let day = of_day[0].day;
        let rows = of_day
            .iter()
            .map(|c| {
                row(&c.preview)
                    .subtitle(length(c))
                    .trailing_value(DisplayValue::datetime(
                        instant(c.started_at),
                        DateStyle::Time,
                    ))
                    .action(Action::navigate(format!("/scribe/conversations/{}", c.id)))
            })
            .collect();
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
                "Every conversation of that day goes. This cannot be undone.",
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
        Screen::root("days", route).title("What was said")
    } else {
        Screen::push("days", route).title("Earlier")
    };
    Ok(screen.body(body))
}

async fn conversation(ctx: &Ctx, id: i64, after: i64) -> Result<Screen, ApiError> {
    let db = &ctx.state.db;
    let c = repo::conversation(db, ctx.viewer.user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let most = ctx.state.config.limits.screens.lines;
    let mut lines = repo::lines(db, id, after, most + 1).await?;
    let more = i64::try_from(lines.len()).unwrap_or(0) > most;
    if more {
        lines.pop();
    }
    let next = lines.last().filter(|_| more).map(|l| l.id);
    let mut body = ui![
        text(length(&c)).tone(TextTone::Secondary),
        transcript(
            "What was said",
            lines.into_iter().map(|l| (instant(l.started_at), l.text)),
        )
        .empty("Nothing more was said."),
    ];
    if let Some(next) = next {
        let route = format!("/scribe/conversations/{id}?after={next}");
        body.push(
            button("Go on reading", Action::navigate(route))
                .style(ButtonStyle::Secondary)
                .into(),
        );
    }
    body.push(
        button(
            "Delete",
            Action::call("conversation.delete").param("id", id.to_string()),
        )
        .destructive()
        .confirm(delete(
            "Delete this conversation?",
            "Every line of it goes. This cannot be undone.",
        ))
        .into(),
    );
    Ok(
        Screen::push("conversation", format!("/scribe/conversations/{id}"))
            .title(day_name(c.day, ctx.today))
            .body(body),
    )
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
                    "/scribe/conversations/{}?after={}",
                    l.conversation_id,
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
