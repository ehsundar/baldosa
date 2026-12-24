//! Every write of the todo app, as BUI actions. Each runs in one transaction, checks that what it
//! touches is the user's (404 otherwise, the same answer for "missing" and "someone else's"), and
//! answers with a toast and the `todos` invalidation; `close` in the values also dismisses the sheet
//! the action came from.

use bui::{ActionResult, Params, Presentation, Tone, build::*};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    error::{ActionError, ApiError, invalid},
    todos::{
        self, COLOURS, FILTERS, SORTS, day, found, id, opt_choice, opt_id, opt_text,
        quick_add::{self, SectionPick},
        repo, text,
    },
    ui::Ctx,
};

const ACTIONS: [&str; 26] = [
    "todos.quick_add",
    "todos.task.update",
    "todos.task.due",
    "todos.memo.delete",
    "todos.task.label",
    "todos.task.complete",
    "todos.task.reopen",
    "todos.task.move",
    "todos.task.delete",
    "todos.project.add",
    "todos.project.update",
    "todos.project.move",
    "todos.project.archive",
    "todos.project.unarchive",
    "todos.project.delete",
    "todos.section.add",
    "todos.section.update",
    "todos.section.move",
    "todos.section.archive",
    "todos.section.delete",
    "todos.label.add",
    "todos.label.update",
    "todos.label.delete",
    "todos.filter.pin",
    "todos.filter.unpin",
    "todos.search",
];

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    if action_id == "todos.search" {
        return search(ctx, &p);
    }
    let user = ctx.user();
    let mut tx = ctx.db().begin().await?;
    let c: &mut PgConnection = &mut tx;
    let result = match action_id {
        "todos.quick_add" => quick_add(ctx, c, &p).await?,
        "todos.task.update" => task_update(ctx, c, &p).await?,
        "todos.task.due" => {
            let t = found(repo::task_ref(c, user, id(&p, "id")?).await?)?;
            let due = due(ctx, &p)?;
            repo::set_due(c, t.id, due).await?;
            done(&p, Some("Saved"))
        }
        "todos.memo.delete" => {
            let memo = text(&p, "id", 36, true)?;
            let memo = memo.parse().map_err(|_| invalid("id", "Choose one."))?;
            if !repo::delete_memo(c, user, memo).await? {
                return Err(ActionError::Api(ApiError::NotFound));
            }
            done(&p, Some("Deleted"))
        }
        "todos.task.label" => {
            let t = found(repo::task_ref(c, user, id(&p, "id")?).await?)?;
            let l = found(repo::label(c, user, id(&p, "label")?).await?)?;
            repo::toggle_task_label(c, t.id, l.id).await?;
            done(&p, None)
        }
        "todos.task.complete" => {
            let t = found(repo::task_ref(c, user, id(&p, "id")?).await?)?;
            let (ids, _) = repo::task_subtree(c, t.id).await?;
            repo::complete_tasks(c, &ids).await?;
            done(&p, Some("Task completed"))
        }
        "todos.task.reopen" => {
            let t = found(repo::task_ref(c, user, id(&p, "id")?).await?)?;
            repo::reopen_task(c, t.id).await?;
            done(&p, Some("Reopened"))
        }
        "todos.task.move" => task_move(ctx, c, &p).await?,
        "todos.task.delete" => {
            let t = found(repo::task_ref(c, user, id(&p, "id")?).await?)?;
            let before = crate::bodies::bodies_of(c, user).await?;
            repo::delete_task(c, t.id).await?;
            forget_bodies(ctx, c, &before).await?;
            // From the task's own page: back to where it was.
            changed(Some("Deleted")).then(Action::dismiss())
        }
        "todos.project.add" => project_add(ctx, c, &p).await?,
        "todos.project.update" => project_update(ctx, c, &p).await?,
        "todos.project.move" => project_move(ctx, c, &p).await?,
        "todos.project.archive" | "todos.project.unarchive" => {
            let archived = action_id == "todos.project.archive";
            let project = editable_project(c, user, &p).await?;
            let (ids, _) = repo::project_subtree(c, project.id).await?;
            repo::set_projects_archived(c, &ids, archived).await?;
            if archived {
                changed(Some("Archived"))
                    .then(Action::navigate_as("/todos/browse", Presentation::Root))
            } else {
                done(&p, Some("Restored"))
            }
        }
        "todos.project.delete" => {
            let project = editable_project(c, user, &p).await?;
            let before = crate::bodies::bodies_of(c, user).await?;
            repo::delete_project(c, project.id).await?;
            forget_bodies(ctx, c, &before).await?;
            changed(Some("Deleted")).then(Action::navigate_as("/todos/browse", Presentation::Root))
        }
        "todos.section.add" => {
            let name = text(&p, "name", ctx.config().limits.text.section_name, true)?;
            let project = found(repo::project(c, user, id(&p, "project")?).await?)?;
            add_section(ctx, c, user, project.id, &name).await?;
            done(&p, Some("Section added"))
        }
        "todos.section.update" => {
            let name = text(&p, "name", ctx.config().limits.text.section_name, true)?;
            let s = found(repo::section(c, user, id(&p, "id")?).await?)?;
            repo::rename_section(c, s.id, &name).await?;
            done(&p, Some("Saved"))
        }
        "todos.section.move" => {
            let s = found(repo::section(c, user, id(&p, "id")?).await?)?;
            let project = found(repo::project(c, user, id(&p, "project")?).await?)?;
            repo::move_section(c, s.id, project.id).await?;
            done(&p, Some("Moved"))
        }
        "todos.section.archive" => {
            let s = found(repo::section(c, user, id(&p, "id")?).await?)?;
            repo::archive_section(c, s.id).await?;
            done(&p, Some("Archived"))
        }
        "todos.section.delete" => {
            let s = found(repo::section(c, user, id(&p, "id")?).await?)?;
            let before = crate::bodies::bodies_of(c, user).await?;
            repo::delete_section(c, s.id).await?;
            forget_bodies(ctx, c, &before).await?;
            done(&p, Some("Deleted"))
        }
        "todos.label.add" => label_add(ctx, c, &p).await?,
        "todos.label.update" => label_update(ctx, c, &p).await?,
        "todos.label.delete" => {
            let l = found(repo::label(c, user, id(&p, "id")?).await?)?;
            repo::delete_label(c, l.id).await?;
            changed(Some("Deleted")).then(Action::navigate_as(
                "/todos/filters-labels",
                Presentation::Root,
            ))
        }
        "todos.filter.pin" | "todos.filter.unpin" => {
            let slug = opt_choice(&p, "slug", FILTERS.iter().map(|(s, _)| *s))?
                .ok_or_else(|| invalid("slug", "Choose a filter."))?;
            if action_id == "todos.filter.pin" {
                repo::pin_filter(c, user, slug).await?;
                done(&p, Some("Pinned to Browse"))
            } else {
                repo::unpin_filter(c, user, slug).await?;
                done(&p, Some("Unpinned"))
            }
        }
        _ => return Err(ActionError::Api(ApiError::NotFound)),
    };
    tx.commit().await?;
    Ok(result)
}

/// A change: a toast (if any) and the `todos` invalidation, so every screen on show refetches.
fn changed(toast: Option<&str>) -> ActionResult {
    let r = ActionResult::ok().invalidate([todos::key()]);
    match toast {
        Some(t) => r.toast(t, Tone::Neutral),
        None => r,
    }
}

/// [`changed`], closing the sheet the action came from when its values say `close`.
fn done(p: &Params, toast: Option<&str>) -> ActionResult {
    let r = changed(toast);
    if todos::flag(p, "close") {
        r.then(Action::dismiss())
    } else {
        r
    }
}

fn search(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let q = text(p, "q", ctx.config().limits.text.search, false)?;
    let route = if q.is_empty() {
        "/todos/browse".to_owned()
    } else {
        format!("/todos/browse?q={}", encode(&q))
    };
    Ok(ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace)))
}

/// Percent-encodes a query value (unreserved characters stay).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn priority(p: &Params) -> Result<Option<i16>, ActionError> {
    let Some(v) = opt_text(p, "priority", 2, true)? else {
        return Ok(None);
    };
    match v.trim_start_matches(['p', 'P']).parse::<i16>() {
        Ok(n @ 1..=4) => Ok(Some(n)),
        _ => Err(invalid("priority", "Choose a priority from 1 to 4.")),
    }
}

/// `due`: a day as people write it; empty is none.
fn due(ctx: &Ctx, p: &Params) -> Result<Option<time::Date>, ActionError> {
    let value = text(p, "due", 20, false)?;
    if value.is_empty() {
        return Ok(None);
    }
    day::parse(&value, ctx.day())
        .map(Some)
        .ok_or_else(|| invalid("due", "Write a weekday, 31 Dec or 2027-01-31."))
}

// --- Tasks ---------------------------------------------------------------------------------------

/// Adds a task under `parent` (taking its place), or in `project` (default: the Inbox) and `section`.
#[allow(clippy::too_many_arguments)]
async fn add_task(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    content: &str,
    mut project: Option<i64>,
    mut section: Option<i64>,
    parent: Option<i64>,
    priority: i16,
    labels: &[i64],
) -> Result<i64, ActionError> {
    let limits = &ctx.config().limits.todos;
    if let Some(parent_id) = parent {
        let parent = found(repo::task_ref(c, user, parent_id).await?)?;
        if repo::task_depth(c, parent.id).await? >= limits.max_task_depth {
            return Err(invalid(
                "text",
                format!("Tasks nest at most {} levels.", limits.max_task_depth),
            ));
        }
        project = Some(parent.project_id);
        section = parent.section_id;
    }
    let project = match project {
        Some(id) => found(repo::project(c, user, id).await?)?.id,
        None => repo::inbox_id(c, user).await?,
    };
    if let Some(s) = section {
        let s = found(repo::section(c, user, s).await?)?;
        if s.project_id != project {
            return Err(invalid("section", "That section is in another project."));
        }
    }
    if repo::open_task_count(c, project).await? >= limits.max_open_tasks_per_project {
        return Err(invalid("text", "This project has too many open tasks."));
    }
    let position = repo::next_task_position(c, project, section, parent).await?;
    let task = repo::insert_task(
        c, user, project, section, parent, position, content, priority,
    )
    .await?;
    repo::add_task_labels(c, user, task, labels).await?;
    Ok(task)
}

async fn add_section(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    project: i64,
    name: &str,
) -> Result<i64, ActionError> {
    if repo::section_count(c, project).await? >= ctx.config().limits.todos.max_sections_per_project
    {
        return Err(invalid("name", "This project has too many sections."));
    }
    Ok(repo::insert_section(c, user, project, name).await?)
}

async fn add_label(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    field: &str,
    name: &str,
    colour: &str,
) -> Result<i64, ActionError> {
    if !todos::is_label_name(name) {
        return Err(invalid(field, "Use letters, digits, _ and - only."));
    }
    if name.chars().count() > ctx.config().limits.text.label_name {
        return Err(invalid(field, "That label name is too long."));
    }
    if repo::label_count(c, user).await? >= ctx.config().limits.todos.max_labels {
        return Err(invalid(field, "You have too many labels."));
    }
    if repo::label_name_taken(c, user, name, None).await? {
        return Err(invalid(field, "You already have a label with this name."));
    }
    Ok(repo::insert_label(c, user, name, colour).await?)
}

/// One line in, one task out (`todos::quick_add` has the grammar). Creates the labels and section it
/// names but does not find; the place it was opened from (project, section, parent task, label) is the
/// default.
async fn quick_add(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let line = text(p, "text", ctx.config().limits.text.quick_add, true)?;
    let words: Vec<&str> = line.split_whitespace().collect();
    let projects: quick_add::Names = repo::projects(c, user)
        .await?
        .into_iter()
        .filter(|p| !p.is_archived)
        .map(|p| (p.name.to_lowercase(), p.id))
        .collect();
    let label_names: quick_add::Names = repo::labels(c, user)
        .await?
        .into_iter()
        .map(|l| (l.name.to_lowercase(), l.id))
        .collect();
    let mut parsed = quick_add::parse(&words, &projects, &label_names, ctx.day());

    let mut project = opt_id(p, "project")?;
    let mut section = opt_id(p, "section")?;
    let parent = opt_id(p, "parent")?;
    let mut labels: Vec<i64> = opt_id(p, "label")?.into_iter().collect();
    labels.extend(&parsed.labels);
    if let Some(named) = parsed.project {
        project = Some(named);
        section = None;
    }
    if let Some(at) = parsed.section_at {
        let in_project = match project {
            Some(id) => id,
            None => repo::inbox_id(c, user).await?,
        };
        project = Some(in_project);
        let names: quick_add::Names = repo::sections(c, in_project)
            .await?
            .into_iter()
            .map(|s| (s.name.to_lowercase(), s.id))
            .collect();
        section = Some(
            match quick_add::pick_section(&words, at, &mut parsed.content, &names) {
                SectionPick::Existing(id) => id,
                SectionPick::New(name) => add_section(ctx, c, user, in_project, &name).await?,
            },
        );
    }
    let content: String = parsed
        .content
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(ctx.config().limits.text.task_content)
        .collect();
    if content.is_empty() {
        return Err(invalid("text", "Say what the task is."));
    }
    for name in &parsed.new_labels {
        labels.push(add_label(ctx, c, user, "text", name, COLOURS[0].0).await?);
    }
    let priority = parsed.priority.unwrap_or(4);
    let task = add_task(
        ctx, c, user, &content, project, section, parent, priority, &labels,
    )
    .await?;
    if let Some(due) = parsed.due.or(due(ctx, p)?) {
        repo::set_due(c, task, Some(due)).await?;
    }
    Ok(done(p, Some("Added")))
}

async fn task_update(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let limits = &ctx.config().limits.text;
    let t = found(repo::task_ref(c, ctx.user(), id(p, "id")?).await?)?;
    let content = opt_text(p, "content", limits.task_content, true)?;
    let description = opt_text(p, "description", limits.task_description, false)?;
    repo::update_task(
        c,
        t.id,
        content.as_deref(),
        description.as_deref(),
        priority(p)?,
    )
    .await?;
    if description.is_some() {
        // The description is a CMS document (ADR-0029): sent there on the bus.
        crate::bodies::queue(c, ctx.config(), t.id)
            .await
            .map_err(|e| ActionError::Api(crate::error::ApiError::Internal(anyhow::anyhow!(e))))?;
    }
    Ok(done(p, Some("Saved")))
}

/// To a project (and optionally one of its sections), at the top level.
async fn task_move(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let t = found(repo::task_ref(c, user, id(p, "id")?).await?)?;
    let project = found(repo::project(c, user, id(p, "project")?).await?)?;
    let section = match opt_id(p, "section")? {
        Some(s) => {
            let s = found(repo::section(c, user, s).await?)?;
            if s.project_id != project.id {
                return Err(invalid("section", "That section is in another project."));
            }
            Some(s.id)
        }
        None => None,
    };
    let (ids, _) = repo::task_subtree(c, t.id).await?;
    let position = repo::next_task_position(c, project.id, section, None).await?;
    repo::move_task(c, t.id, &ids, project.id, section, None, position).await?;
    Ok(done(p, Some("Moved")))
}

// --- Projects ------------------------------------------------------------------------------------

/// The project named by `id`, refusing the Inbox (which can't be renamed, moved, archived or deleted).
async fn editable_project(
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<repo::Project, ActionError> {
    let project = found(repo::project(c, user, id(p, "id")?).await?)?;
    if project.is_inbox {
        return Err(invalid("id", "The Inbox can't be changed that way."));
    }
    Ok(project)
}

/// The parent named by `parent` (empty: the top level); never the Inbox.
async fn parent_project(
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<Option<repo::Project>, ActionError> {
    let Some(parent) = opt_id(p, "parent")? else {
        return Ok(None);
    };
    let parent = found(repo::project(c, user, parent).await?)?;
    if parent.is_inbox {
        return Err(invalid("parent", "Projects can't go inside the Inbox."));
    }
    Ok(Some(parent))
}

async fn project_add(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let limits = &ctx.config().limits;
    let name = text(p, "name", limits.text.project_name, true)?;
    let colour = opt_choice(p, "colour", COLOURS.iter().map(|c| c.0))?.unwrap_or(COLOURS[0].0);
    if repo::project_count(c, user).await? >= limits.todos.max_projects {
        return Err(invalid("name", "You have too many projects."));
    }
    let parent = parent_project(c, user, p).await?;
    if let Some(parent) = &parent
        && repo::project_depth(c, parent.id).await? >= limits.todos.max_project_depth
    {
        return Err(invalid(
            "parent",
            format!(
                "Projects nest at most {} levels.",
                limits.todos.max_project_depth
            ),
        ));
    }
    let parent = parent.map(|p| p.id);
    let position = repo::next_project_position(c, user, parent).await?;
    let id = repo::insert_project(c, user, parent, &name, colour, position).await?;
    Ok(changed(Some("Project added")).then(Action::navigate_as(
        format!("/todos/projects/{id}"),
        Presentation::Root,
    )))
}

async fn project_update(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let project = found(repo::project(c, ctx.user(), id(p, "id")?).await?)?;
    let name = opt_text(p, "name", ctx.config().limits.text.project_name, true)?;
    if name.is_some() && project.is_inbox {
        return Err(invalid("name", "The Inbox can't be renamed."));
    }
    let colour = opt_choice(p, "colour", COLOURS.iter().map(|c| c.0))?;
    let sort = opt_choice(p, "sort", SORTS.iter().map(|s| s.0))?;
    let favourite = p
        .contains_key("is_favourite")
        .then(|| todos::flag(p, "is_favourite"));
    repo::update_project(c, project.id, name.as_deref(), colour, favourite, sort).await?;
    Ok(done(p, Some("Saved")))
}

async fn project_move(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let max = ctx.config().limits.todos.max_project_depth;
    let project = editable_project(c, user, p).await?;
    let (ids, height) = repo::project_subtree(c, project.id).await?;
    let parent = parent_project(c, user, p).await?;
    if let Some(parent) = &parent {
        if ids.contains(&parent.id) {
            return Err(invalid("parent", "A project can't go inside itself."));
        }
        if repo::project_depth(c, parent.id).await? + height > max {
            return Err(invalid(
                "parent",
                format!("Projects nest at most {max} levels."),
            ));
        }
    }
    let parent = parent.map(|p| p.id);
    let position = repo::next_project_position(c, user, parent).await?;
    repo::move_project(c, project.id, parent, position).await?;
    Ok(done(p, Some("Moved")))
}

// --- Labels --------------------------------------------------------------------------------------

async fn label_add(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let name = text(p, "name", ctx.config().limits.text.label_name, true)?;
    let colour = opt_choice(p, "colour", COLOURS.iter().map(|c| c.0))?.unwrap_or(COLOURS[0].0);
    let label = add_label(ctx, c, user, "name", &name, colour).await?;
    if let Some(task) = opt_id(p, "task")? {
        let task = found(repo::task_ref(c, user, task).await?)?;
        repo::add_task_labels(c, user, task.id, &[label]).await?;
    }
    Ok(done(p, Some("Label added")))
}

async fn label_update(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let user = ctx.user();
    let label = found(repo::label(c, user, id(p, "id")?).await?)?;
    let name = opt_text(p, "name", ctx.config().limits.text.label_name, true)?;
    if let Some(name) = &name {
        if !todos::is_label_name(name) {
            return Err(invalid("name", "Use letters, digits, _ and - only."));
        }
        if repo::label_name_taken(c, user, name, Some(label.id)).await? {
            return Err(invalid("name", "You already have a label with this name."));
        }
    }
    let colour = opt_choice(p, "colour", COLOURS.iter().map(|c| c.0))?;
    let favourite = p
        .contains_key("is_favourite")
        .then(|| todos::flag(p, "is_favourite"));
    repo::update_label(c, label.id, name.as_deref(), colour, favourite).await?;
    Ok(done(p, Some("Saved")))
}

/// Asks the CMS to delete the bodies of the tasks a deletion removed (ADR-0029, ADR-0041).
async fn forget_bodies(
    ctx: &Ctx,
    c: &mut PgConnection,
    before: &[(i64, Uuid)],
) -> Result<(), ActionError> {
    crate::bodies::forget_deleted(c, ctx.config(), before)
        .await
        .map(drop)
        .map_err(|e| ActionError::Api(crate::error::ApiError::Internal(anyhow::anyhow!(e))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_values_are_percent_encoded() {
        assert_eq!(encode("a b&c/ñ"), "a%20b%26c%2F%C3%B1");
    }

    #[test]
    fn every_action_is_known_once() {
        let mut seen = std::collections::BTreeSet::new();
        assert!(ACTIONS.iter().all(|a| seen.insert(*a)));
        assert!(
            ACTIONS
                .iter()
                .all(|a| bui::validate::check_action_id(a).is_ok())
        );
    }
}
