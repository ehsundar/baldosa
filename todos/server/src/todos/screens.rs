//! The todo screens, as BUI documents (todos/docs/todos.md §3).
//!
//! Pages: the Inbox and projects (tasks by section, quick add in the footer), a task, Completed,
//! Browse (projects, favourites, search), Filters & labels, a label, a filter. Choices and small
//! forms are sheets; their actions carry `close` so they dismiss the sheet when done.

use std::collections::BTreeMap;

use bui::{
    Presentation, Screen,
    build::*,
    islands::{AudioProps, Island},
};
use sqlx::PgConnection;
use time::{Date, Weekday};

use crate::{
    error::ApiError,
    todos::{self, COLOURS, FILTERS, SORTS, day, repo, repo::TaskQuery, repo::TaskState},
    ui::Ctx,
};

type Query = BTreeMap<String, String>;

/// Days with work listed on a task.
const FOCUS_DAYS: i64 = 14;

const HINT: &str = "Type # for a project or label, / for a section, @ for a day, p1 for priority.";

/// Builds the screen for `path` (no query), or 404.
pub async fn build(ctx: &Ctx, path: &str, query: &Query) -> Result<Screen, ApiError> {
    let mut c = ctx.db().acquire().await?;
    let c = &mut *c;
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let num = |s: &str| s.parse::<i64>().map_err(|_| ApiError::NotFound);
    let q = |k: &str| query.get(k).map(String::as_str);
    let screen = match segments.as_slice() {
        [""] | ["todos"] => {
            let inbox = repo::inbox_id(c, ctx.user()).await?;
            project_page(ctx, c, inbox).await?
        }
        ["todos", "today"] => today_page(ctx, c).await?,
        ["todos", "add"] => quick_add_sheet(ctx, query),
        ["todos", "browse"] => browse(ctx, c, q("q").unwrap_or("")).await?,
        ["todos", "filters-labels"] => filters_labels(ctx, c).await?,
        ["todos", "projects", "new"] => new_project_sheet(ctx, q("parent")),
        ["todos", "projects", id] => project_page(ctx, c, num(id)?).await?,
        ["todos", "projects", id, "completed"] => completed(ctx, c, num(id)?).await?,
        ["todos", "projects", id, "rename"] => {
            let p = project(ctx, c, num(id)?).await?;
            if p.is_inbox {
                return Err(ApiError::NotFound);
            }
            name_sheet(
                ctx,
                &format!("/todos/projects/{}/rename", p.id),
                "Rename project",
                "todos.project.update",
                &[("id", p.id.to_string())],
                &p.name,
                ctx.config().limits.text.project_name,
            )
        }
        ["todos", "projects", id, "colour"] => {
            let p = project(ctx, c, num(id)?).await?;
            colour_sheet(
                &format!("/todos/projects/{}/colour", p.id),
                "todos.project.update",
                p.id,
                &p.colour,
            )
        }
        ["todos", "projects", id, "sort"] => sort_sheet(&project(ctx, c, num(id)?).await?),
        ["todos", "projects", id, "move"] => {
            let p = project(ctx, c, num(id)?).await?;
            project_move_sheet(ctx, c, &p).await?
        }
        ["todos", "projects", id, "sections", "new"] => {
            let p = project(ctx, c, num(id)?).await?;
            name_sheet(
                ctx,
                &format!("/todos/projects/{}/sections/new", p.id),
                "New section",
                "todos.section.add",
                &[("project", p.id.to_string())],
                "",
                ctx.config().limits.text.section_name,
            )
        }
        ["todos", "sections", id, "rename"] => {
            let s = section(ctx, c, num(id)?).await?;
            name_sheet(
                ctx,
                &format!("/todos/sections/{}/rename", s.id),
                "Rename section",
                "todos.section.update",
                &[("id", s.id.to_string())],
                &s.name,
                ctx.config().limits.text.section_name,
            )
        }
        ["todos", "sections", id, "move"] => {
            let s = section(ctx, c, num(id)?).await?;
            section_move_sheet(ctx, c, &s).await?
        }
        ["todos", "tasks", id] => task_page(ctx, c, num(id)?).await?,
        ["todos", "tasks", id, sheet] => task_sheet(ctx, c, num(id)?, sheet).await?,
        ["todos", "labels", "new"] => name_sheet(
            ctx,
            "/todos/labels/new",
            "New label",
            "todos.label.add",
            &[],
            "",
            ctx.config().limits.text.label_name,
        ),
        ["todos", "labels", id] => label_page(ctx, c, num(id)?).await?,
        ["todos", "labels", id, "rename"] => {
            let l = label(ctx, c, num(id)?).await?;
            name_sheet(
                ctx,
                &format!("/todos/labels/{}/rename", l.id),
                "Rename label",
                "todos.label.update",
                &[("id", l.id.to_string())],
                &l.name,
                ctx.config().limits.text.label_name,
            )
        }
        ["todos", "labels", id, "colour"] => {
            let l = label(ctx, c, num(id)?).await?;
            colour_sheet(
                &format!("/todos/labels/{}/colour", l.id),
                "todos.label.update",
                l.id,
                &l.colour,
            )
        }
        ["todos", "filters", slug] => filter_page(ctx, c, slug).await?,
        _ => return Err(ApiError::NotFound),
    };
    Ok(screen.refresh_on([todos::key()]).refresh_on_appear())
}

async fn project(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<repo::Project, ApiError> {
    repo::project(c, ctx.user(), id)
        .await?
        .ok_or(ApiError::NotFound)
}

async fn section(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<repo::Section, ApiError> {
    repo::section(c, ctx.user(), id)
        .await?
        .ok_or(ApiError::NotFound)
}

async fn label(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<repo::Label, ApiError> {
    repo::label(c, ctx.user(), id)
        .await?
        .ok_or(ApiError::NotFound)
}

fn cap(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// A muted heading over a list (or whatever it groups).
fn group(heading: &str, content: impl Into<Component>) -> StackBuilder {
    vstack(vec![
        text(heading)
            .style(TextStyle::Callout)
            .tone(TextTone::Secondary)
            .into(),
        content.into(),
    ])
    .spacing(Spacing::S)
}

fn hiddens(values: &[(&str, String)]) -> Vec<Component> {
    values
        .iter()
        .map(|(k, v)| hidden(*k, v.clone()).into())
        .collect()
}

/// The quick add form: one line, with the place it adds to in hidden inputs.
fn quick_add_form(ctx: &Ctx, id: &str, label: &str, place: &[(&str, String)], close: bool) -> Form {
    let mut children: Vec<Component> = vec![
        text_field("text", label)
            .placeholder("e.g. Pay rent #Home p1")
            .help(HINT)
            .required()
            .max_len(cap(ctx.config().limits.text.quick_add))
            .into(),
    ];
    children.extend(hiddens(place));
    if close {
        children.push(hidden("close", true).into());
    }
    children.push(
        button("Add task", Action::submit("todos.quick_add"))
            .primary()
            .into(),
    );
    form(id, children).on_submit(Action::submit("todos.quick_add"))
}

/// Sorts a project's tasks as the project asks; the manual order is the stored position.
fn sort_tasks(tasks: &mut [repo::Task], sort: &str) {
    match sort {
        "priority" => tasks.sort_by_key(|t| (t.priority, t.position, t.id)),
        "name" => tasks.sort_by_key(|t| (t.content.to_lowercase(), t.position, t.id)),
        "added" => tasks.sort_by_key(|t| (t.created_at, t.id)),
        _ => tasks.sort_by_key(|t| (t.position, t.id)),
    }
}

/// Tasks grouped under their project, the Inbox first, open before completed.
fn by_project(mut tasks: Vec<repo::Task>, today: Date) -> Vec<Component> {
    tasks.sort_by(|a, b| {
        (
            !a.is_inbox,
            a.project_name.to_lowercase(),
            a.completed_at.is_some(),
            a.position,
            a.id,
        )
            .cmp(&(
                !b.is_inbox,
                b.project_name.to_lowercase(),
                b.completed_at.is_some(),
                b.position,
                b.id,
            ))
    });
    let mut out: Vec<Component> = Vec::new();
    let mut i = 0;
    while i < tasks.len() {
        let pid = tasks[i].project_id;
        let rows: Vec<Row> = tasks[i..]
            .iter()
            .take_while(|t| t.project_id == pid)
            .map(|t| todos::task_row(t, 0, today))
            .collect();
        let n = rows.len();
        out.push(group(&tasks[i].project_name, list(rows)).into());
        i += n;
    }
    out
}

fn nothing(message: &str, icon: Icon) -> EmptyState {
    empty_state(message).icon(icon)
}

/// Copy editors own (ADR-0021): the CMS fragment `blocks/{name}` (Finexito's space, through the gateway's
/// `/pages/` mount) drawn in place; `fallback` shows on older clients or when the CMS cannot answer.
fn cms_copy(name: &str, fallback: impl Into<Component>) -> Component {
    embed(format!("/pages/blocks/{name}"), fallback)
        .id(format!("cms-blocks-{name}"))
        .into()
}

// --- Projects --------------------------------------------------------------------------------------

async fn project_page(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<Screen, ApiError> {
    let p = project(ctx, c, id).await?;
    if p.is_archived {
        return Err(ApiError::NotFound);
    }
    let sections = repo::sections(c, p.id).await?;
    let mut tasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            project: Some(p.id),
            state: TaskState::Open,
            ..TaskQuery::default()
        },
    )
    .await?;
    sort_tasks(&mut tasks, &p.sort);
    let pid = p.id.to_string();
    let mut body: Vec<Component> = Vec::new();
    let loose: Vec<repo::Task> = tasks
        .iter()
        .filter(|t| t.section_id.is_none())
        .cloned()
        .collect();
    if tasks.is_empty() && sections.is_empty() {
        body.push(
            nothing("Nothing here yet", Icon::Inbox)
                .message("Add a task below.")
                .into(),
        );
        body.push(cms_copy(
            "quick-add-tip",
            caption("Quick add understands #projects, #labels, /sections, @days and p1–p4."),
        ));
    } else if !loose.is_empty() {
        body.push(list(todos::tree(&loose, None, 0, ctx.day())).into());
    }
    for s in &sections {
        let in_section: Vec<repo::Task> = tasks
            .iter()
            .filter(|t| t.section_id == Some(s.id))
            .cloned()
            .collect();
        let sid = s.id.to_string();
        let menu = menu(
            format!("{} menu", s.name),
            vec![
                menu_item(
                    "Add task here",
                    Action::navigate(format!("/todos/add?project={pid}&section={sid}")),
                )
                .icon(Icon::Add),
                menu_item(
                    "Rename",
                    Action::navigate(format!("/todos/sections/{sid}/rename")),
                )
                .icon(Icon::Edit),
                menu_item(
                    "Move to…",
                    Action::navigate(format!("/todos/sections/{sid}/move")),
                )
                .icon(Icon::Folder),
                menu_item(
                    "Archive",
                    Action::call("todos.section.archive").param("id", sid.clone()),
                )
                .icon(Icon::Archive),
                menu_item(
                    "Delete",
                    Action::call("todos.section.delete").param("id", sid.clone()),
                )
                .icon(Icon::Delete)
                .destructive()
                .confirm(
                    confirm(format!("Delete “{}”?", s.name), "Delete", "Cancel")
                        .message("Its tasks are deleted too.")
                        .destructive(),
                ),
            ],
        )
        .id(format!("section-{sid}-menu"));
        let rows = todos::tree(&in_section, None, 0, ctx.day());
        body.push(
            vstack(ui![
                hstack(ui![headline(&s.name), spacer(), menu])
                    .align(Align::Centre)
                    .spacing(Spacing::S),
                list(rows).empty(text("No tasks").tone(TextTone::Secondary)),
            ])
            .spacing(Spacing::S)
            .into(),
        );
    }
    let mut items = vec![
        menu_item(
            "Completed tasks",
            Action::navigate(format!("/todos/projects/{pid}/completed")),
        )
        .icon(Icon::Check),
        menu_item(
            "Add section",
            Action::navigate(format!("/todos/projects/{pid}/sections/new")),
        )
        .icon(Icon::Add),
        menu_item(
            "Sort by…",
            Action::navigate(format!("/todos/projects/{pid}/sort")),
        )
        .icon(Icon::Filter),
    ];
    if !p.is_inbox {
        items.extend([
            menu_item(
                "Rename",
                Action::navigate(format!("/todos/projects/{pid}/rename")),
            )
            .icon(Icon::Edit),
            menu_item(
                "Colour…",
                Action::navigate(format!("/todos/projects/{pid}/colour")),
            )
            .icon(Icon::Colour),
            menu_item(
                "Move to…",
                Action::navigate(format!("/todos/projects/{pid}/move")),
            )
            .icon(Icon::Folder),
            menu_item(
                if p.is_favourite {
                    "Remove from favourites"
                } else {
                    "Add to favourites"
                },
                Action::call("todos.project.update")
                    .param("id", pid.clone())
                    .param("is_favourite", !p.is_favourite),
            )
            .icon(Icon::Star),
            menu_item(
                "Archive",
                Action::call("todos.project.archive").param("id", pid.clone()),
            )
            .icon(Icon::Archive),
            menu_item(
                "Delete",
                Action::call("todos.project.delete").param("id", pid.clone()),
            )
            .icon(Icon::Delete)
            .destructive()
            .confirm(
                confirm(format!("Delete “{}”?", p.name), "Delete", "Cancel")
                    .message("Its sub-projects, sections and tasks are deleted too.")
                    .destructive(),
            ),
        ]);
    }
    let (screen, title) = if p.is_inbox {
        (Screen::root("inbox", "/todos"), "Inbox".to_owned())
    } else {
        (
            Screen::push("project", format!("/todos/projects/{pid}")),
            p.name.clone(),
        )
    };
    Ok(screen
        .title(title.clone())
        .toolbar(ui![menu(format!("{title} menu"), items).id("project-menu")])
        .body(body)
        .footer(ui![quick_add_form(
            ctx,
            "quick-add",
            "Add a task",
            &[("project", pid)],
            false
        )]))
}

async fn completed(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<Screen, ApiError> {
    let p = project(ctx, c, id).await?;
    let mut tasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            project: Some(p.id),
            state: TaskState::Completed,
            ..TaskQuery::default()
        },
    )
    .await?;
    tasks.sort_by_key(|t| std::cmp::Reverse(t.completed_at));
    let today = ctx.day();
    let rows: Vec<Row> = tasks.iter().map(|t| todos::task_row(t, 0, today)).collect();
    Ok(
        Screen::push("completed", format!("/todos/projects/{}/completed", p.id))
            .title(format!("Completed in {}", p.name))
            .body(ui![
                list(rows).empty(nothing("Nothing completed yet", Icon::Check))
            ]),
    )
}

fn sheet_form(
    id: &str,
    route: &str,
    title: &str,
    action: &str,
    fields: Vec<Component>,
    submit_label: &str,
) -> Screen {
    let mut children = fields;
    children.push(hidden("close", true).into());
    children.push(
        button(submit_label, Action::submit(action))
            .primary()
            .into(),
    );
    Screen::sheet(id, route).title(title).body(ui![
        form("sheet-form", children).on_submit(Action::submit(action))
    ])
}

/// A one-field form for a name (rename, new section, new label).
fn name_sheet(
    _ctx: &Ctx,
    route: &str,
    title: &str,
    action: &str,
    hidden_values: &[(&str, String)],
    current: &str,
    max: usize,
) -> Screen {
    let mut fields: Vec<Component> = vec![
        text_field("name", "Name")
            .value(current)
            .required()
            .max_len(cap(max))
            .into(),
    ];
    fields.extend(hiddens(hidden_values));
    sheet_form("name", route, title, action, fields, "Save")
}

fn new_project_sheet(ctx: &Ctx, parent: Option<&str>) -> Screen {
    let parent: Vec<(&str, String)> = parent
        .filter(|p| p.parse::<i64>().is_ok())
        .map(|p| ("parent", p.to_owned()))
        .into_iter()
        .collect();
    name_sheet(
        ctx,
        "/todos/projects/new",
        "New project",
        "todos.project.add",
        &parent,
        "",
        ctx.config().limits.text.project_name,
    )
}

fn quick_add_sheet(ctx: &Ctx, query: &Query) -> Screen {
    let place: Vec<(&str, String)> = ["project", "section", "parent", "label"]
        .into_iter()
        .filter_map(|k| {
            query
                .get(k)
                .filter(|v| v.parse::<i64>().is_ok())
                .map(|v| (k, v.clone()))
        })
        .collect();
    Screen::sheet("quick-add", "/todos/add")
        .title("Add a task")
        .body(ui![quick_add_form(
            ctx,
            "quick-add",
            "Add a task",
            &place,
            true
        )])
}

/// A row that sets a choice and closes the sheet; the current one is marked.
fn choice_row(title: &str, current: bool, action: Action) -> Row {
    let r = row(title).action(action.param("close", true));
    if current {
        r.trailing_text("Current")
    } else {
        r
    }
}

fn colour_sheet(route: &str, action: &str, id: i64, current: &str) -> Screen {
    let rows = COLOURS
        .iter()
        .map(|(tone, name, _)| {
            choice_row(
                name,
                *tone == current,
                Action::call(action)
                    .param("id", id.to_string())
                    .param("colour", *tone),
            )
            .leading(RowLeading::Colour {
                colour: todos::colour_swatch(tone),
            })
        })
        .collect();
    Screen::sheet("colour", route)
        .title("Colour")
        .body(ui![list(rows)])
}

fn sort_sheet(p: &repo::Project) -> Screen {
    let rows = SORTS
        .iter()
        .map(|(value, name)| {
            choice_row(
                name,
                *value == p.sort,
                Action::call("todos.project.update")
                    .param("id", p.id.to_string())
                    .param("sort", *value),
            )
        })
        .collect();
    Screen::sheet("sort", format!("/todos/projects/{}/sort", p.id))
        .title("Sort by")
        .body(ui![list(rows)])
}

async fn project_move_sheet(
    ctx: &Ctx,
    c: &mut PgConnection,
    p: &repo::Project,
) -> Result<Screen, ApiError> {
    let id = p.id.to_string();
    let mut rows = vec![choice_row(
        "Top level",
        p.parent_id.is_none(),
        Action::call("todos.project.move")
            .param("id", id.clone())
            .param("parent", ""),
    )];
    for o in repo::projects(c, ctx.user()).await? {
        if o.id == p.id || o.is_inbox || o.is_archived {
            continue;
        }
        rows.push(
            choice_row(
                &o.name,
                p.parent_id == Some(o.id),
                Action::call("todos.project.move")
                    .param("id", id.clone())
                    .param("parent", o.id.to_string()),
            )
            .leading(RowLeading::Colour {
                colour: todos::colour_swatch(&o.colour),
            }),
        );
    }
    Ok(Screen::sheet("move", format!("/todos/projects/{id}/move"))
        .title("Move to")
        .body(ui![list(rows)]))
}

async fn section_move_sheet(
    ctx: &Ctx,
    c: &mut PgConnection,
    s: &repo::Section,
) -> Result<Screen, ApiError> {
    let rows = repo::projects(c, ctx.user())
        .await?
        .into_iter()
        .filter(|p| !p.is_archived)
        .map(|p| {
            choice_row(
                &p.name,
                p.id == s.project_id,
                Action::call("todos.section.move")
                    .param("id", s.id.to_string())
                    .param("project", p.id.to_string()),
            )
            .leading(RowLeading::Colour {
                colour: todos::colour_swatch(&p.colour),
            })
        })
        .collect();
    Ok(
        Screen::sheet("move", format!("/todos/sections/{}/move", s.id))
            .title("Move section to")
            .body(ui![list(rows)]),
    )
}

// --- A task ----------------------------------------------------------------------------------------

async fn task(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<repo::Task, ApiError> {
    repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            id: Some(id),
            ..TaskQuery::default()
        },
    )
    .await?
    .into_iter()
    .next()
    .ok_or(ApiError::NotFound)
}

fn first_line(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_owned()
    }
}

async fn task_page(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<Screen, ApiError> {
    let t = task(ctx, c, id).await?;
    let tid = t.id.to_string();
    let mut subtasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            parent: Some(t.id),
            ..TaskQuery::default()
        },
    )
    .await?;
    subtasks.sort_by_key(|s| (s.completed_at.is_some(), s.position, s.id));
    let done = t.completed_at.is_some();
    let place = match &t.section_name {
        Some(s) => format!("{} / {s}", t.project_name),
        None => t.project_name.clone(),
    };
    let label_names = t
        .labels
        .0
        .iter()
        .map(|l| format!("#{}", l.name))
        .collect::<Vec<_>>()
        .join(", ");
    let details = list(vec![
        row("Project")
            .subtitle(place)
            .leading(RowLeading::Colour {
                colour: todos::colour_swatch(&t.project_colour),
            })
            .action(Action::navigate(format!("/todos/tasks/{tid}/move"))),
        row("Priority")
            .subtitle(format!("Priority {}", t.priority))
            .icon(Icon::Flag)
            .action(Action::navigate(format!("/todos/tasks/{tid}/priority"))),
        row("Day")
            .subtitle(match t.due_on {
                Some(d) => day::show(d, ctx.day()),
                None => "None".to_owned(),
            })
            .icon(Icon::Calendar)
            .action(Action::navigate(format!("/todos/tasks/{tid}/due"))),
        row("Labels")
            .subtitle(if label_names.is_empty() {
                "None".to_owned()
            } else {
                label_names
            })
            .icon(Icon::Tag)
            .action(Action::navigate(format!("/todos/tasks/{tid}/labels"))),
        row("Description")
            .subtitle(if t.description.is_empty() {
                "None".to_owned()
            } else {
                first_line(&t.description, 120)
            })
            .icon(Icon::Edit)
            .action(Action::navigate(format!("/todos/tasks/{tid}/description"))),
    ]);
    let mut body: Vec<Component> = Vec::new();
    if done {
        body.push(badge("Completed", Tone::Positive).into());
    }
    if !t.description.is_empty() {
        // The description is a CMS document (ADR-0029): its view comes from the CMS (the gateway's
        // `cms_content` mount); the text kept here is the fallback, and what shows while an edit is
        // on its way there.
        match t.body_document.filter(|_| !t.body_pending) {
            Some(doc) => {
                body.push(embed(format!("/content/documents/{doc}"), text(&t.description)).into())
            }
            None => body.push(text(&t.description).into()),
        }
    }
    body.push(details.into());
    let sub_rows: Vec<Row> = subtasks
        .iter()
        .map(|s| todos::task_row(s, 0, ctx.day()))
        .collect();
    body.push(
        group(
            "Sub-tasks",
            list(sub_rows).empty(text("No sub-tasks").tone(TextTone::Secondary)),
        )
        .into(),
    );
    let memos = repo::memos(c, t.id).await?;
    if !memos.is_empty() {
        let players = memos
            .iter()
            .map(|m| {
                let label = format!("{}, {} s", day::show(m.day, ctx.day()), m.seconds);
                hstack(ui![
                    native(
                        Island::Audio(AudioProps {
                            src: format!("/v1/memos/{}", m.id),
                            label: label.clone(),
                        }),
                        text(&label),
                    )
                    .id(format!("memo-{}", m.id)),
                    spacer(),
                    icon_button(
                        Icon::Delete,
                        "Delete the memo",
                        Action::call("todos.memo.delete").param("id", m.id.to_string()),
                    )
                    .confirm(confirm("Delete this memo?", "Delete", "Cancel").destructive()),
                ])
                .align(Align::Centre)
                .into()
            })
            .collect::<Vec<Component>>();
        body.push(group("Voice memos", vstack(players)).into());
    }
    let worked = repo::focus_days(c, t.id, FOCUS_DAYS).await?;
    if !worked.is_empty() {
        let rows = worked
            .iter()
            .map(|w| {
                row(day::show(w.day, ctx.day())).subtitle(match w.times {
                    1 => day::length(w.seconds),
                    n => format!("{}, {n} times", day::length(w.seconds)),
                })
            })
            .collect();
        let title = format!("Time: {}", day::length(t.focus_seconds));
        body.push(group(&title, list(rows)).into());
    }
    let toggle = if done {
        menu_item(
            "Reopen",
            Action::call("todos.task.reopen").param("id", tid.clone()),
        )
        .icon(Icon::Undo)
    } else {
        menu_item(
            "Complete",
            Action::call("todos.task.complete").param("id", tid.clone()),
        )
        .icon(Icon::Check)
    };
    let items = vec![
        menu_item(
            "Rename",
            Action::navigate(format!("/todos/tasks/{tid}/rename")),
        )
        .icon(Icon::Edit),
        toggle,
        menu_item(
            "Delete",
            Action::call("todos.task.delete").param("id", tid.clone()),
        )
        .icon(Icon::Delete)
        .destructive()
        .confirm(
            confirm(
                format!("Delete “{}”?", first_line(&t.content, 60)),
                "Delete",
                "Cancel",
            )
            .message("Its sub-tasks are deleted too.")
            .destructive(),
        ),
    ];
    let mut screen = Screen::push("task", format!("/todos/tasks/{tid}"))
        .title(t.content.clone())
        .toolbar(ui![menu("Task menu", items).id("task-menu")])
        .body(body);
    if !done {
        screen = screen.footer(ui![quick_add_form(
            ctx,
            "quick-add",
            "Add a sub-task",
            &[("parent", tid)],
            false
        )]);
    }
    Ok(screen)
}

async fn task_sheet(
    ctx: &Ctx,
    c: &mut PgConnection,
    id: i64,
    sheet: &str,
) -> Result<Screen, ApiError> {
    let t = task(ctx, c, id).await?;
    let tid = t.id.to_string();
    let route = format!("/todos/tasks/{tid}/{sheet}");
    let limits = &ctx.config().limits.text;
    Ok(match sheet {
        "rename" => sheet_form(
            "rename",
            &route,
            "Rename task",
            "todos.task.update",
            vec![
                text_field("content", "Task")
                    .value(&t.content)
                    .required()
                    .max_len(cap(limits.task_content))
                    .into(),
                hidden("id", tid).into(),
            ],
            "Save",
        ),
        "description" => sheet_form(
            "description",
            &route,
            "Description",
            "todos.task.update",
            vec![
                text_area("description", "Description")
                    .value(&t.description)
                    .lines(8)
                    .max_len(cap(limits.task_description))
                    .into(),
                hidden("id", tid).into(),
            ],
            "Save",
        ),
        "priority" => {
            let rows = (1..=4_i16)
                .map(|n| {
                    choice_row(
                        &format!("Priority {n}"),
                        n == t.priority,
                        Action::call("todos.task.update")
                            .param("id", tid.clone())
                            .param("priority", n.to_string()),
                    )
                    .icon(Icon::Flag)
                })
                .collect();
            Screen::sheet("priority", route)
                .title("Priority")
                .body(ui![list(rows)])
        }
        "due" => due_sheet(route, &t, ctx.day()),
        "labels" => {
            let mine: Vec<i64> = t.labels.0.iter().map(|l| l.id).collect();
            let rows: Vec<Row> = repo::labels(c, ctx.user())
                .await?
                .into_iter()
                .map(|l| {
                    row(format!("#{}", l.name)).check(
                        mine.contains(&l.id),
                        Action::call("todos.task.label")
                            .param("id", tid.clone())
                            .param("label", l.id.to_string()),
                    )
                })
                .collect();
            let add = form(
                "new-label",
                ui![
                    text_field("name", "New label")
                        .placeholder("errands")
                        .help("Letters, digits, _ and - only. It is added to this task.")
                        .required()
                        .max_len(cap(limits.label_name)),
                    hidden("task", tid),
                    button("Add label", Action::submit("todos.label.add")),
                ],
            )
            .on_submit(Action::submit("todos.label.add"));
            Screen::sheet("labels", route)
                .title("Labels")
                .body(ui![
                    list(rows).empty(text("No labels yet").tone(TextTone::Secondary)),
                    add,
                ])
                .footer(ui![button("Done", Action::dismiss()).primary()])
        }
        "move" => {
            let projects = repo::projects(c, ctx.user()).await?;
            let sections = repo::all_sections(c, ctx.user()).await?;
            let mut rows = Vec::new();
            for p in projects.iter().filter(|p| !p.is_archived) {
                rows.push(
                    choice_row(
                        &p.name,
                        p.id == t.project_id && t.section_id.is_none(),
                        Action::call("todos.task.move")
                            .param("id", tid.clone())
                            .param("project", p.id.to_string()),
                    )
                    .leading(RowLeading::Colour {
                        colour: todos::colour_swatch(&p.colour),
                    }),
                );
                for s in sections.iter().filter(|s| s.project_id == p.id) {
                    rows.push(
                        choice_row(
                            &s.name,
                            t.section_id == Some(s.id),
                            Action::call("todos.task.move")
                                .param("id", tid.clone())
                                .param("project", p.id.to_string())
                                .param("section", s.id.to_string()),
                        )
                        .indent(1),
                    );
                }
            }
            Screen::sheet("move", route)
                .title("Move to")
                .body(ui![list(rows)])
        }
        _ => return Err(ApiError::NotFound),
    })
}

/// The days people mean most, and any other one by name.
fn due_sheet(route: String, t: &repo::Task, today: Date) -> Screen {
    let tid = t.id.to_string();
    let set = |title: &str, due: Option<Date>| {
        let value = due.map_or_else(String::new, |d| d.to_string());
        choice_row(
            title,
            t.due_on == due,
            Action::call("todos.task.due")
                .param("id", tid.clone())
                .param("due", value),
        )
    };
    let monday = day::next(Weekday::Monday, today);
    let mut rows = vec![set("Today", Some(today)), set("Tomorrow", today.next_day())];
    if Some(monday) != today.next_day() {
        rows.push(set("Next Monday", Some(monday)));
    }
    rows.push(set("No day", None));
    let other = form(
        "other-day",
        ui![
            text_field("due", "Another day")
                .placeholder("31 Dec")
                .help("A weekday, 31 Dec or 2027-01-31.")
                .required()
                .max_len(20),
            hidden("id", tid.clone()),
            hidden("close", true),
            button("Set", Action::submit("todos.task.due")),
        ],
    )
    .on_submit(Action::submit("todos.task.due"));
    Screen::sheet("due", route)
        .title("Day")
        .body(ui![list(rows), other])
}

/// What is due by now, and what was worked on today: the page to keep open.
async fn today_page(ctx: &Ctx, c: &mut PgConnection) -> Result<Screen, ApiError> {
    let today = ctx.day();
    let mut tasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            state: TaskState::Open,
            day: Some(today),
            only_day: true,
            ..TaskQuery::default()
        },
    )
    .await?;
    tasks.sort_by_key(|t| (t.priority, t.due_on.is_none(), t.due_on, t.position, t.id));
    let rows: Vec<Row> = tasks.iter().map(|t| todos::task_row(t, 0, today)).collect();
    let mut body: Vec<Component> = vec![
        list(rows)
            .empty(
                nothing("Nothing for today", Icon::Calendar)
                    .message("Give a task a day, or add one below."),
            )
            .into(),
    ];
    let worked = repo::focus_on(c, ctx.user(), today).await?;
    if worked > 0 {
        body.push(caption(format!("{} of focus today", day::length(worked))).into());
    }
    Ok(Screen::root("today", "/todos/today")
        .title("Today")
        .body(body)
        .footer(ui![quick_add_form(
            ctx,
            "quick-add",
            "Add a task for today",
            &[("due", today.to_string())],
            false
        )]))
}

// --- Browse, filters and labels --------------------------------------------------------------------

async fn browse(ctx: &Ctx, c: &mut PgConnection, q: &str) -> Result<Screen, ApiError> {
    let q: String = q
        .trim()
        .chars()
        .take(ctx.config().limits.text.search)
        .collect();
    let search = form(
        "search",
        ui![text_field("q", "Search")
            .placeholder("Tasks, projects, labels")
            .value(&q)
            .max_len(cap(ctx.config().limits.text.search)),],
    )
    .on_submit(Action::submit("todos.search"));
    let mut body: Vec<Component> = vec![search.into()];
    if q.is_empty() {
        body.extend(places(ctx, c).await?);
    } else {
        body.extend(results(ctx, c, &q).await?);
    }
    Ok(Screen::root("browse", "/todos/browse")
        .title("Browse")
        .body(body))
}

async fn places(ctx: &Ctx, c: &mut PgConnection) -> Result<Vec<Component>, ApiError> {
    let user = ctx.user();
    repo::inbox_id(c, user).await?;
    let projects = repo::projects(c, user).await?;
    let pins = repo::favourite_filters(c, user).await?;
    let labels = repo::labels(c, user).await?;
    let open = |n: i64| (n > 0).then(|| n.to_string());
    let inbox_open = projects.iter().find(|p| p.is_inbox).map_or(0, |p| p.open);
    let mut top = vec![
        row("Inbox")
            .icon(Icon::Inbox)
            .action(Action::navigate_as("/todos", Presentation::Root)),
    ];
    if let Some(n) = open(inbox_open) {
        top[0] = top[0].clone().trailing_text(n);
    }
    top.push(
        row("Filters & labels")
            .icon(Icon::Tag)
            .action(Action::navigate("/todos/filters-labels")),
    );
    let mut out: Vec<Component> = vec![list(top).into()];

    let live: Vec<&repo::Project> = projects
        .iter()
        .filter(|p| !p.is_archived && !p.is_inbox)
        .collect();
    let project_row = |p: &repo::Project, depth: u8| {
        let r = row(&p.name)
            .leading(RowLeading::Colour {
                colour: todos::colour_swatch(&p.colour),
            })
            .action(Action::navigate(format!("/todos/projects/{}", p.id)))
            .indent(depth);
        match open(p.open) {
            Some(n) => r.trailing_text(n),
            None => r,
        }
    };
    let mut favourites: Vec<Row> = pins
        .iter()
        .filter_map(|slug| {
            todos::filter_name(slug).map(|name| {
                row(name)
                    .icon(Icon::Filter)
                    .action(Action::navigate(format!("/todos/filters/{slug}")))
            })
        })
        .collect();
    favourites.extend(
        live.iter()
            .filter(|p| p.is_favourite)
            .map(|p| project_row(p, 0)),
    );
    favourites.extend(labels.iter().filter(|l| l.is_favourite).map(|l| {
        row(format!("#{}", l.name))
            .icon(Icon::Tag)
            .action(Action::navigate(format!("/todos/labels/{}", l.id)))
    }));
    if !favourites.is_empty() {
        out.push(group("Favourites", list(favourites)).into());
    }

    fn tree<'p>(
        live: &[&'p repo::Project],
        parent: Option<i64>,
        depth: u8,
        out: &mut Vec<(&'p repo::Project, u8)>,
    ) {
        for p in live.iter().filter(|p| p.parent_id == parent) {
            out.push((p, depth));
            tree(live, Some(p.id), depth.saturating_add(1), out);
        }
    }
    let mut ordered = Vec::new();
    tree(&live, None, 0, &mut ordered);
    let mut mine: Vec<Row> = ordered.iter().map(|(p, d)| project_row(p, *d)).collect();
    mine.push(
        row("New project")
            .icon(Icon::Add)
            .action(Action::navigate("/todos/projects/new")),
    );
    out.push(group("My projects", list(mine)).into());

    let archived: Vec<Row> = projects
        .iter()
        .filter(|p| p.is_archived && !p.is_inbox)
        .map(|p| {
            row(&p.name)
                .subtitle("Archived")
                .trailing_text("Restore")
                .action(Action::call("todos.project.unarchive").param("id", p.id.to_string()))
        })
        .collect();
    if !archived.is_empty() {
        out.push(group("Archived", list(archived)).into());
    }
    Ok(out)
}

/// `ILIKE` pattern for a search, with its wildcards escaped.
fn like(q: &str) -> String {
    let escaped = q
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

async fn results(ctx: &Ctx, c: &mut PgConnection, q: &str) -> Result<Vec<Component>, ApiError> {
    let pattern = like(q);
    let names = repo::name_matches(c, ctx.user(), &pattern).await?;
    let tasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            search: Some(pattern),
            ..TaskQuery::default()
        },
    )
    .await?;
    let mut out: Vec<Component> = Vec::new();
    if !names.is_empty() {
        let rows = names
            .into_iter()
            .map(|m| row(m.name).action(Action::navigate(m.route)))
            .collect();
        out.push(group("Places", list(rows)).into());
    }
    let none = out.is_empty() && tasks.is_empty();
    out.extend(by_project(tasks, ctx.day()));
    if none {
        out.push(nothing("No matches", Icon::Search).into());
    }
    Ok(out)
}

async fn filters_labels(ctx: &Ctx, c: &mut PgConnection) -> Result<Screen, ApiError> {
    let filters = FILTERS
        .iter()
        .map(|(slug, name)| {
            row(*name)
                .icon(Icon::Filter)
                .action(Action::navigate(format!("/todos/filters/{slug}")))
        })
        .collect();
    let mut labels: Vec<Row> = repo::labels(c, ctx.user())
        .await?
        .into_iter()
        .map(|l| {
            let r = row(format!("#{}", l.name))
                .leading(RowLeading::Colour {
                    colour: todos::colour_swatch(&l.colour),
                })
                .action(Action::navigate(format!("/todos/labels/{}", l.id)));
            if l.open > 0 {
                r.trailing_text(l.open.to_string())
            } else {
                r
            }
        })
        .collect();
    labels.push(
        row("New label")
            .icon(Icon::Add)
            .action(Action::navigate("/todos/labels/new")),
    );
    Ok(Screen::push("filters-labels", "/todos/filters-labels")
        .title("Filters & labels")
        .body(ui![
            group("Filters", list(filters)),
            group("Labels", list(labels))
        ]))
}

async fn label_page(ctx: &Ctx, c: &mut PgConnection, id: i64) -> Result<Screen, ApiError> {
    let l = label(ctx, c, id).await?;
    let lid = l.id.to_string();
    let tasks = repo::tasks(
        c,
        ctx.user(),
        &TaskQuery {
            label: Some(l.id),
            state: TaskState::Open,
            ..TaskQuery::default()
        },
    )
    .await?;
    let mut body = by_project(tasks, ctx.day());
    if body.is_empty() {
        body.push(nothing("No open tasks with this label", Icon::Tag).into());
    }
    let name = format!("#{}", l.name);
    let items = vec![
        menu_item(
            "Rename",
            Action::navigate(format!("/todos/labels/{lid}/rename")),
        )
        .icon(Icon::Edit),
        menu_item(
            format!("Colour: {}", todos::colour_name(&l.colour)),
            Action::navigate(format!("/todos/labels/{lid}/colour")),
        )
        .icon(Icon::Colour),
        menu_item(
            if l.is_favourite {
                "Remove from favourites"
            } else {
                "Add to favourites"
            },
            Action::call("todos.label.update")
                .param("id", lid.clone())
                .param("is_favourite", !l.is_favourite),
        )
        .icon(Icon::Star),
        menu_item(
            "Delete",
            Action::call("todos.label.delete").param("id", lid.clone()),
        )
        .icon(Icon::Delete)
        .destructive()
        .confirm(
            confirm(format!("Delete {name}?"), "Delete", "Cancel")
                .message("Its tasks stay; they lose the label.")
                .destructive(),
        ),
    ];
    Ok(Screen::push("label", format!("/todos/labels/{lid}"))
        .title(name.clone())
        .toolbar(ui![menu(format!("{name} menu"), items).id("label-menu")])
        .body(body)
        .footer(ui![quick_add_form(
            ctx,
            "quick-add",
            "Add a task",
            &[("label", lid)],
            false
        )]))
}

async fn filter_page(ctx: &Ctx, c: &mut PgConnection, slug: &str) -> Result<Screen, ApiError> {
    let (name, query) = todos::filter_name(slug)
        .zip(todos::filter_query(slug))
        .ok_or(ApiError::NotFound)?;
    let pinned = repo::favourite_filters(c, ctx.user())
        .await?
        .iter()
        .any(|s| s == slug);
    let mut body = by_project(repo::tasks(c, ctx.user(), &query).await?, ctx.day());
    if body.is_empty() {
        body.push(nothing("Nothing here", Icon::Filter).into());
    }
    let pin = if pinned {
        icon_button(
            Icon::Star,
            "Unpin from Browse",
            Action::call("todos.filter.unpin").param("slug", slug),
        )
    } else {
        icon_button(
            Icon::Star,
            "Pin to Browse",
            Action::call("todos.filter.pin").param("slug", slug),
        )
    };
    Ok(Screen::push("filter", format!("/todos/filters/{slug}"))
        .title(name)
        .toolbar(ui![pin])
        .body(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_patterns_escape_wildcards() {
        assert_eq!(like("50%_off\\"), "%50\\%\\_off\\\\%");
    }

    #[test]
    fn first_lines_are_cut() {
        assert_eq!(first_line("short\nsecond", 10), "short");
        assert_eq!(first_line("abcdef", 3), "abc…");
    }
}
