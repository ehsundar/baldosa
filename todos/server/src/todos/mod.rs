//! A personal task manager: Inbox, projects, sections, tasks and sub-tasks, priorities, labels,
//! built-in filters and search, with one-line quick add (todos/docs/todos.md).
//!
//! Every write invalidates the one key `todos`, which every screen lists, so whatever is on screen
//! refetches after a change.

pub mod actions;
pub mod day;
pub mod quick_add;
pub mod repo;
pub mod screens;

use time::Date;

use bui::{FormValue, Key, Params, Tone, build::*};

use crate::error::{ActionError, ApiError, invalid};

/// The invalidation key every todo screen depends on.
pub fn key() -> Key {
    Key("todos".to_owned())
}

/// Colours a project or label can have: BUI tone names (so they follow the theme), a name, and the
/// swatch drawn for it.
pub const COLOURS: [(&str, &str, &str); 5] = [
    ("neutral", "Grey", "#A9AC9C"),
    ("info", "Blue", "#9FB8C0"),
    ("positive", "Gold", "#E3C47E"),
    ("warning", "Orange", "#E0A24F"),
    ("danger", "Rose", "#D99C8E"),
];

pub fn colour_tone(colour: &str) -> Tone {
    match colour {
        "info" => Tone::Info,
        "positive" => Tone::Positive,
        "warning" => Tone::Warning,
        "danger" => Tone::Danger,
        _ => Tone::Neutral,
    }
}

pub fn colour_swatch(colour: &str) -> Colour {
    let hex = COLOURS
        .iter()
        .find(|(name, ..)| *name == colour)
        .map_or(COLOURS[0].2, |c| c.2);
    Colour(hex.to_owned())
}

pub fn colour_name(colour: &str) -> &'static str {
    COLOURS
        .iter()
        .find(|(name, ..)| *name == colour)
        .map_or(COLOURS[0].1, |c| c.1)
}

/// Priority 1 (most urgent) to 4 (none): the checkbox's tone.
pub fn priority_tone(priority: i16) -> Tone {
    match priority {
        1 => Tone::Danger,
        2 => Tone::Warning,
        3 => Tone::Info,
        _ => Tone::Neutral,
    }
}

/// How a project's tasks are listed.
pub const SORTS: [(&str, &str); 4] = [
    ("manual", "Manual"),
    ("priority", "Priority"),
    ("name", "Name"),
    ("added", "Date added"),
];

/// Built-in filters: slug and name. Adding one is a line here and a case in [`filter_query`].
pub const FILTERS: [(&str, &str); 4] = [
    ("priority-1", "Priority 1"),
    ("priority-2", "Priority 2"),
    ("no-labels", "No labels"),
    ("recently-completed", "Recently completed"),
];

pub fn filter_name(slug: &str) -> Option<&'static str> {
    FILTERS.iter().find(|(s, _)| *s == slug).map(|(_, n)| *n)
}

pub fn filter_query(slug: &str) -> Option<repo::TaskQuery> {
    use repo::{TaskQuery, TaskState};
    let open = TaskQuery {
        state: TaskState::Open,
        ..TaskQuery::default()
    };
    Some(match slug {
        "priority-1" => TaskQuery {
            priority: Some(1),
            ..open
        },
        "priority-2" => TaskQuery {
            priority: Some(2),
            ..open
        },
        "no-labels" => TaskQuery {
            without_labels: true,
            ..open
        },
        "recently-completed" => TaskQuery {
            state: TaskState::RecentlyCompleted,
            ..TaskQuery::default()
        },
        _ => return None,
    })
}

/// One task as a row: a checkbox in the priority's tone that completes or reopens it, its labels as
/// badges, the sub-task count and the time spent, its day, nested `depth` levels.
pub fn task_row(t: &repo::Task, depth: u8, today: Date) -> Row {
    let done = t.completed_at.is_some();
    let toggle = if done {
        "todos.task.reopen"
    } else {
        "todos.task.complete"
    };
    let mut r = row(&t.content)
        .check(done, Action::call(toggle).param("id", t.id.to_string()))
        .check_tone(priority_tone(t.priority))
        .action(Action::navigate(format!("/todos/tasks/{}", t.id)))
        .indent(depth);
    let mut about = Vec::new();
    if t.subtasks_total > 0 {
        about.push(format!(
            "{}/{} sub-tasks",
            t.subtasks_done, t.subtasks_total
        ));
    }
    if t.focus_seconds > 0 {
        about.push(day::length(t.focus_seconds));
    }
    if !about.is_empty() {
        r = r.subtitle(about.join(" · "));
    }
    if let Some(due) = t.due_on.filter(|_| !done) {
        r = r.badge(badge(day::show(due, today), due_tone(due, today)));
    }
    for l in &t.labels.0 {
        r = r.badge(badge(&l.name, colour_tone(&l.colour)));
    }
    r
}

/// Late is rose, today orange.
pub fn due_tone(due: Date, today: Date) -> Tone {
    match due.cmp(&today) {
        std::cmp::Ordering::Less => Tone::Danger,
        std::cmp::Ordering::Equal => Tone::Warning,
        std::cmp::Ordering::Greater => Tone::Neutral,
    }
}

/// Tasks under `parent`, each followed by its sub-tasks one level deeper, in the order given.
pub fn tree(tasks: &[repo::Task], parent: Option<i64>, depth: u8, today: Date) -> Vec<Row> {
    let mut out = Vec::new();
    for t in tasks.iter().filter(|t| t.parent_id == parent) {
        out.push(task_row(t, depth, today));
        out.extend(tree(tasks, Some(t.id), depth.saturating_add(1), today));
    }
    out
}

// --- Submitted values ------------------------------------------------------------------------------

fn value<'p>(p: &'p Params, key: &str) -> Option<&'p FormValue> {
    p.get(key)
}

/// An id (sent as a string or an integer); empty or missing is `None`.
pub fn opt_id(p: &Params, key: &str) -> Result<Option<i64>, ActionError> {
    match value(p, key) {
        None => Ok(None),
        Some(FormValue::Text(s)) if s.trim().is_empty() => Ok(None),
        Some(FormValue::Text(s)) => s
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| invalid(key, "Choose one.")),
        Some(FormValue::Integer(n)) if *n > 0 => Ok(Some(*n)),
        Some(_) => Err(invalid(key, "Choose one.")),
    }
}

pub fn id(p: &Params, key: &str) -> Result<i64, ActionError> {
    opt_id(p, key)?.ok_or_else(|| invalid(key, "Choose one."))
}

/// Trimmed text of at most `limit` characters; `required` refuses empty.
pub fn text(p: &Params, key: &str, limit: usize, required: bool) -> Result<String, ActionError> {
    let s = match value(p, key) {
        Some(FormValue::Text(s)) => s.trim().to_owned(),
        None => String::new(),
        Some(_) => return Err(invalid(key, "This must be text.")),
    };
    if required && s.is_empty() {
        return Err(invalid(key, "This can't be empty."));
    }
    if s.chars().count() > limit {
        return Err(invalid(key, format!("Use at most {limit} characters.")));
    }
    Ok(s)
}

/// Text, when the key was sent at all.
pub fn opt_text(
    p: &Params,
    key: &str,
    limit: usize,
    required: bool,
) -> Result<Option<String>, ActionError> {
    if p.contains_key(key) {
        text(p, key, limit, required).map(Some)
    } else {
        Ok(None)
    }
}

pub fn flag(p: &Params, key: &str) -> bool {
    match value(p, key) {
        Some(FormValue::Bool(b)) => *b,
        Some(FormValue::Text(s)) => matches!(s.as_str(), "true" | "1"),
        Some(FormValue::Integer(n)) => *n != 0,
        _ => false,
    }
}

/// One of `choices`, when the key was sent.
pub fn opt_choice<'c>(
    p: &Params,
    key: &str,
    choices: impl IntoIterator<Item = &'c str>,
) -> Result<Option<&'c str>, ActionError> {
    match value(p, key) {
        None => Ok(None),
        Some(FormValue::Text(s)) => choices
            .into_iter()
            .find(|c| c == s)
            .map(Some)
            .ok_or_else(|| invalid(key, "Choose one from the list.")),
        Some(_) => Err(invalid(key, "Choose one from the list.")),
    }
}

/// `Some` → the row; `None` (missing, or another user's) → 404, the same answer either way.
pub fn found<T>(row: Option<T>) -> Result<T, ActionError> {
    row.ok_or(ActionError::Api(ApiError::NotFound))
}

/// A label name: letters, digits, `_` and `-`.
pub fn is_label_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_as_strings_or_integers() {
        let mut p = Params::new();
        p.insert("a".into(), FormValue::Text("12".into()));
        p.insert("b".into(), FormValue::Integer(7));
        p.insert("c".into(), FormValue::Text(String::new()));
        p.insert("d".into(), FormValue::Text("x".into()));
        assert_eq!(opt_id(&p, "a").unwrap(), Some(12));
        assert_eq!(opt_id(&p, "b").unwrap(), Some(7));
        assert_eq!(opt_id(&p, "c").unwrap(), None);
        assert_eq!(opt_id(&p, "missing").unwrap(), None);
        assert!(opt_id(&p, "d").is_err());
    }

    #[test]
    fn text_is_trimmed_and_capped_in_characters() {
        let mut p = Params::new();
        p.insert("t".into(), FormValue::Text("  ñandú  ".into()));
        assert_eq!(text(&p, "t", 5, true).unwrap(), "ñandú");
        assert!(text(&p, "t", 4, true).is_err());
        assert!(text(&p, "none", 4, true).is_err());
    }

    #[test]
    fn label_names() {
        assert!(is_label_name("home_2-b"));
        assert!(!is_label_name("two words"));
        assert!(!is_label_name(""));
    }
}
