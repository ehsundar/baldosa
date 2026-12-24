//! Every query of the todo app, hand-written (ADR-0009). Functions take a connection so actions can
//! run them in one transaction; every read and write is scoped to the user.

use sqlx::{PgConnection, types::Json};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// A label as shown on a task.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct LabelRef {
    pub id: i64,
    pub name: String,
    pub colour: String,
}

/// A task with what its rows show.
#[derive(Debug, Clone)]
pub struct Task {
    pub id: i64,
    pub project_id: i64,
    pub section_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub position: i32,
    pub content: String,
    pub description: String,
    /// The description's CMS document (ADR-0029), once it is there.
    pub body_document: Option<Uuid>,
    /// The description was edited here and is not in the CMS yet.
    pub body_pending: bool,
    pub priority: i16,
    pub completed_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub project_name: String,
    pub project_colour: String,
    pub is_inbox: bool,
    pub section_name: Option<String>,
    pub labels: Json<Vec<LabelRef>>,
    pub subtasks_done: i64,
    pub subtasks_total: i64,
    pub due_on: Option<Date>,
    /// Seconds of work on it, ever and on [`TaskQuery::day`].
    pub focus_seconds: i64,
    pub focus_today: i64,
    /// Voice memos.
    pub memos: i64,
}

impl Task {
    /// On `day`'s page: due by then, or worked on that day.
    pub fn belongs_to(&self, day: Date) -> bool {
        self.due_on.is_some_and(|d| d <= day) || self.focus_today > 0
    }
}

/// Which tasks to list (all conditions together). Archived projects and sections are always left out.
#[derive(Debug, Clone, Default)]
pub struct TaskQuery {
    pub id: Option<i64>,
    pub project: Option<i64>,
    pub parent: Option<i64>,
    pub label: Option<i64>,
    /// `ILIKE` pattern on content or description.
    pub search: Option<String>,
    pub state: TaskState,
    pub priority: Option<i16>,
    pub without_labels: bool,
    /// Whose `focus_today` to count.
    pub day: Option<Date>,
    /// Only what belongs on `day`'s page ([`Task::belongs_to`]).
    pub only_day: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TaskState {
    #[default]
    Any,
    Open,
    Completed,
    /// Completed in the last 7 days.
    RecentlyCompleted,
}

impl TaskState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Open => "open",
            Self::Completed => "completed",
            Self::RecentlyCompleted => "recent",
        }
    }
}

pub async fn tasks(c: &mut PgConnection, user: Uuid, q: &TaskQuery) -> sqlx::Result<Vec<Task>> {
    sqlx::query_as!(
        Task,
        r#"SELECT t.id, t.project_id, t.section_id, t.parent_id, t.position, t.content, t.description,
                  t.body_document, t.body_pending, t.priority, t.completed_at, t.created_at,
                  p.name AS project_name, p.colour AS project_colour, p.is_inbox,
                  s.name AS "section_name?",
                  coalesce((SELECT json_agg(json_build_object('id', l.id, 'name', l.name, 'colour', l.colour)
                                            ORDER BY l.position, l.name)
                            FROM task_labels tl JOIN labels l ON l.id = tl.label_id
                            WHERE tl.task_id = t.id), '[]'::json) AS "labels!: Json<Vec<LabelRef>>",
                  (SELECT count(*) FROM tasks c WHERE c.parent_id = t.id AND c.completed_at IS NOT NULL)
                    AS "subtasks_done!",
                  (SELECT count(*) FROM tasks c WHERE c.parent_id = t.id) AS "subtasks_total!",
                  t.due_on, f.total AS "focus_seconds!", f.today AS "focus_today!",
                  (SELECT count(*) FROM task_memos WHERE task_id = t.id) AS "memos!"
           FROM tasks t
           CROSS JOIN LATERAL (SELECT coalesce(sum(seconds), 0) AS total,
                                      coalesce(sum(seconds) FILTER (WHERE day = $10::date), 0) AS today
                               FROM task_focus WHERE task_id = t.id) f
           JOIN projects p ON p.id = t.project_id AND NOT p.is_archived
           LEFT JOIN sections s ON s.id = t.section_id
           WHERE t.user_id = $1 AND (s.id IS NULL OR NOT s.is_archived)
             AND ($2::bigint IS NULL OR t.id = $2)
             AND ($3::bigint IS NULL OR t.project_id = $3)
             AND ($4::bigint IS NULL OR t.parent_id = $4)
             AND ($5::bigint IS NULL
                  OR EXISTS (SELECT 1 FROM task_labels tl WHERE tl.task_id = t.id AND tl.label_id = $5))
             AND ($6::text IS NULL OR t.content ILIKE $6 OR t.description ILIKE $6)
             AND CASE $7::text
                   WHEN 'open' THEN t.completed_at IS NULL
                   WHEN 'completed' THEN t.completed_at IS NOT NULL
                   WHEN 'recent' THEN t.completed_at > now() - interval '7 days'
                   ELSE true END
             AND ($8::smallint IS NULL OR t.priority = $8)
             AND (NOT $9::bool OR NOT EXISTS (SELECT 1 FROM task_labels tl WHERE tl.task_id = t.id))
             AND (NOT $11::bool OR t.due_on <= $10::date OR f.today > 0)
           ORDER BY t.position, t.id"#,
        user,
        q.id,
        q.project,
        q.parent,
        q.label,
        q.search,
        q.state.as_str(),
        q.priority,
        q.without_labels,
        q.day,
        q.only_day
    )
    .fetch_all(c)
    .await
}

// --- Projects ------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Project {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub colour: String,
    pub is_inbox: bool,
    pub is_favourite: bool,
    pub is_archived: bool,
    pub sort: String,
    /// Open tasks in the project.
    pub open: i64,
}

/// The user's Inbox, created the first time it is needed.
pub async fn inbox_id(c: &mut PgConnection, user: Uuid) -> sqlx::Result<i64> {
    sqlx::query!(
        "INSERT INTO projects (user_id, name, is_inbox) VALUES ($1, 'Inbox', true)
         ON CONFLICT (user_id) WHERE is_inbox DO NOTHING",
        user
    )
    .execute(&mut *c)
    .await?;
    sqlx::query_scalar!(
        "SELECT id FROM projects WHERE user_id = $1 AND is_inbox",
        user
    )
    .fetch_one(c)
    .await
}

pub async fn projects(c: &mut PgConnection, user: Uuid) -> sqlx::Result<Vec<Project>> {
    sqlx::query_as!(
        Project,
        r#"SELECT p.id, p.parent_id, p.name, p.colour, p.is_inbox, p.is_favourite, p.is_archived, p.sort,
                  (SELECT count(*) FROM tasks t WHERE t.project_id = p.id AND t.completed_at IS NULL)
                    AS "open!"
           FROM projects p WHERE p.user_id = $1 ORDER BY p.is_inbox DESC, p.position, p.id"#,
        user
    )
    .fetch_all(c)
    .await
}

pub async fn project(c: &mut PgConnection, user: Uuid, id: i64) -> sqlx::Result<Option<Project>> {
    sqlx::query_as!(
        Project,
        r#"SELECT p.id, p.parent_id, p.name, p.colour, p.is_inbox, p.is_favourite, p.is_archived, p.sort,
                  (SELECT count(*) FROM tasks t WHERE t.project_id = p.id AND t.completed_at IS NULL)
                    AS "open!"
           FROM projects p WHERE p.id = $1 AND p.user_id = $2"#,
        id,
        user
    )
    .fetch_optional(c)
    .await
}

pub async fn project_count(c: &mut PgConnection, user: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM projects WHERE user_id = $1"#,
        user
    )
    .fetch_one(c)
    .await
}

/// How deep a project sits: 1 at the top.
pub async fn project_depth(c: &mut PgConnection, id: i64) -> sqlx::Result<i32> {
    sqlx::query_scalar!(
        r#"WITH RECURSIVE up AS (SELECT id, parent_id, 1 AS d FROM projects WHERE id = $1
             UNION ALL SELECT p.id, p.parent_id, up.d + 1 FROM projects p JOIN up ON p.id = up.parent_id)
           SELECT coalesce(max(d), 0) AS "d!" FROM up"#,
        id
    )
    .fetch_one(c)
    .await
}

/// The project and everything under it, and how many levels that spans.
pub async fn project_subtree(c: &mut PgConnection, id: i64) -> sqlx::Result<(Vec<i64>, i32)> {
    let r = sqlx::query!(
        r#"WITH RECURSIVE down AS (SELECT id, 1 AS d FROM projects WHERE id = $1
             UNION ALL SELECT p.id, down.d + 1 FROM projects p JOIN down ON p.parent_id = down.id)
           SELECT coalesce(array_agg(id), '{}') AS "ids!", coalesce(max(d), 0) AS "height!" FROM down"#,
        id
    )
    .fetch_one(c)
    .await?;
    Ok((r.ids, r.height))
}

pub async fn next_project_position(
    c: &mut PgConnection,
    user: Uuid,
    parent: Option<i64>,
) -> sqlx::Result<i32> {
    sqlx::query_scalar!(
        r#"SELECT coalesce(max(position) + 1, 0) AS "p!" FROM projects
           WHERE user_id = $1 AND parent_id IS NOT DISTINCT FROM $2"#,
        user,
        parent
    )
    .fetch_one(c)
    .await
}

pub async fn insert_project(
    c: &mut PgConnection,
    user: Uuid,
    parent: Option<i64>,
    name: &str,
    colour: &str,
    position: i32,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO projects (user_id, parent_id, name, colour, position)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
        user,
        parent,
        name,
        colour,
        position
    )
    .fetch_one(c)
    .await
}

/// Sets the given fields (`None` leaves a field alone).
pub async fn update_project(
    c: &mut PgConnection,
    id: i64,
    name: Option<&str>,
    colour: Option<&str>,
    favourite: Option<bool>,
    sort: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE projects SET name = coalesce($2, name), colour = coalesce($3, colour),
                is_favourite = coalesce($4, is_favourite), sort = coalesce($5, sort), updated_at = now()
         WHERE id = $1",
        id,
        name,
        colour,
        favourite,
        sort
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn move_project(
    c: &mut PgConnection,
    id: i64,
    parent: Option<i64>,
    position: i32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE projects SET parent_id = $2, position = $3, updated_at = now() WHERE id = $1",
        id,
        parent,
        position
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn set_projects_archived(
    c: &mut PgConnection,
    ids: &[i64],
    archived: bool,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE projects SET is_archived = $2, updated_at = now() WHERE id = ANY($1)",
        ids,
        archived
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn delete_project(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM projects WHERE id = $1", id)
        .execute(c)
        .await?;
    Ok(())
}

// --- Sections ------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Section {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
}

/// The live sections of a project, in order.
pub async fn sections(c: &mut PgConnection, project: i64) -> sqlx::Result<Vec<Section>> {
    sqlx::query_as!(
        Section,
        "SELECT id, project_id, name FROM sections
         WHERE project_id = $1 AND NOT is_archived ORDER BY position, id",
        project
    )
    .fetch_all(c)
    .await
}

/// Live sections of every live project of the user (pickers).
pub async fn all_sections(c: &mut PgConnection, user: Uuid) -> sqlx::Result<Vec<Section>> {
    sqlx::query_as!(
        Section,
        "SELECT s.id, s.project_id, s.name FROM sections s JOIN projects p ON p.id = s.project_id
         WHERE s.user_id = $1 AND NOT s.is_archived AND NOT p.is_archived ORDER BY s.position, s.id",
        user
    )
    .fetch_all(c)
    .await
}

pub async fn section(c: &mut PgConnection, user: Uuid, id: i64) -> sqlx::Result<Option<Section>> {
    sqlx::query_as!(
        Section,
        "SELECT id, project_id, name FROM sections WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .fetch_optional(c)
    .await
}

pub async fn section_count(c: &mut PgConnection, project: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM sections WHERE project_id = $1"#,
        project
    )
    .fetch_one(c)
    .await
}

pub async fn insert_section(
    c: &mut PgConnection,
    user: Uuid,
    project: i64,
    name: &str,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO sections (user_id, project_id, name, position)
         VALUES ($1, $2, $3, (SELECT coalesce(max(position) + 1, 0) FROM sections WHERE project_id = $2))
         RETURNING id",
        user,
        project,
        name
    )
    .fetch_one(c)
    .await
}

pub async fn rename_section(c: &mut PgConnection, id: i64, name: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE sections SET name = $2, updated_at = now() WHERE id = $1",
        id,
        name
    )
    .execute(c)
    .await?;
    Ok(())
}

/// Moves a section, with its tasks, to the end of another project.
pub async fn move_section(c: &mut PgConnection, id: i64, project: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE sections SET project_id = $2, updated_at = now(),
                position = (SELECT coalesce(max(position) + 1, 0) FROM sections WHERE project_id = $2)
         WHERE id = $1",
        id,
        project
    )
    .execute(&mut *c)
    .await?;
    sqlx::query!(
        "UPDATE tasks SET project_id = $2, updated_at = now() WHERE section_id = $1",
        id,
        project
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn archive_section(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE sections SET is_archived = true, updated_at = now() WHERE id = $1",
        id
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn delete_section(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM sections WHERE id = $1", id)
        .execute(c)
        .await?;
    Ok(())
}

// --- Tasks ---------------------------------------------------------------------------------------

/// The bare task row (ownership and placement checks).
#[derive(Debug, Clone)]
pub struct TaskRef {
    pub id: i64,
    pub project_id: i64,
    pub section_id: Option<i64>,
    pub parent_id: Option<i64>,
}

pub async fn task_ref(c: &mut PgConnection, user: Uuid, id: i64) -> sqlx::Result<Option<TaskRef>> {
    sqlx::query_as!(
        TaskRef,
        "SELECT id, project_id, section_id, parent_id FROM tasks WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .fetch_optional(c)
    .await
}

/// How deep a task sits: 1 at the top.
pub async fn task_depth(c: &mut PgConnection, id: i64) -> sqlx::Result<i32> {
    sqlx::query_scalar!(
        r#"WITH RECURSIVE up AS (SELECT id, parent_id, 1 AS d FROM tasks WHERE id = $1
             UNION ALL SELECT t.id, t.parent_id, up.d + 1 FROM tasks t JOIN up ON t.id = up.parent_id)
           SELECT coalesce(max(d), 0) AS "d!" FROM up"#,
        id
    )
    .fetch_one(c)
    .await
}

/// The task and everything under it, and how many levels that spans.
pub async fn task_subtree(c: &mut PgConnection, id: i64) -> sqlx::Result<(Vec<i64>, i32)> {
    let r = sqlx::query!(
        r#"WITH RECURSIVE down AS (SELECT id, 1 AS d FROM tasks WHERE id = $1
             UNION ALL SELECT t.id, down.d + 1 FROM tasks t JOIN down ON t.parent_id = down.id)
           SELECT coalesce(array_agg(id), '{}') AS "ids!", coalesce(max(d), 0) AS "height!" FROM down"#,
        id
    )
    .fetch_one(c)
    .await?;
    Ok((r.ids, r.height))
}

pub async fn open_task_count(c: &mut PgConnection, project: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM tasks WHERE project_id = $1 AND completed_at IS NULL"#,
        project
    )
    .fetch_one(c)
    .await
}

pub async fn next_task_position(
    c: &mut PgConnection,
    project: i64,
    section: Option<i64>,
    parent: Option<i64>,
) -> sqlx::Result<i32> {
    sqlx::query_scalar!(
        r#"SELECT coalesce(max(position) + 1, 0) AS "p!" FROM tasks
           WHERE project_id = $1 AND section_id IS NOT DISTINCT FROM $2
             AND parent_id IS NOT DISTINCT FROM $3"#,
        project,
        section,
        parent
    )
    .fetch_one(c)
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_task(
    c: &mut PgConnection,
    user: Uuid,
    project: i64,
    section: Option<i64>,
    parent: Option<i64>,
    position: i32,
    content: &str,
    priority: i16,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO tasks (user_id, project_id, section_id, parent_id, position, content, priority)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        user,
        project,
        section,
        parent,
        position,
        content,
        priority
    )
    .fetch_one(c)
    .await
}

/// Sets the given fields (`None` leaves a field alone).
pub async fn update_task(
    c: &mut PgConnection,
    id: i64,
    content: Option<&str>,
    description: Option<&str>,
    priority: Option<i16>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tasks SET content = coalesce($2, content), description = coalesce($3, description),
                priority = coalesce($4, priority), updated_at = now()
         WHERE id = $1",
        id,
        content,
        description,
        priority
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn set_due(c: &mut PgConnection, id: i64, due: Option<Date>) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tasks SET due_on = $2, updated_at = now() WHERE id = $1",
        id,
        due
    )
    .execute(c)
    .await?;
    Ok(())
}

/// A stretch of work. The same one again changes nothing.
#[allow(clippy::too_many_arguments)]
pub async fn add_focus(
    c: &mut PgConnection,
    id: Uuid,
    user: Uuid,
    task: i64,
    day: Date,
    started_at: OffsetDateTime,
    seconds: i32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO task_focus (id, user_id, task_id, day, started_at, seconds)
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (id) DO NOTHING",
        id,
        user,
        task,
        day,
        started_at,
        seconds
    )
    .execute(c)
    .await?;
    Ok(())
}

/// Work on a task, by day.
#[derive(Debug, Clone)]
pub struct FocusDay {
    pub day: Date,
    pub seconds: i64,
    pub times: i64,
}

/// Seconds of work on anything on `day`.
pub async fn focus_on(c: &mut PgConnection, user: Uuid, day: Date) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT coalesce(sum(seconds), 0) AS "n!" FROM task_focus WHERE user_id = $1 AND day = $2"#,
        user,
        day
    )
    .fetch_one(c)
    .await
}

/// The latest `limit` days with work on the task, newest first.
pub async fn focus_days(
    c: &mut PgConnection,
    task: i64,
    limit: i64,
) -> sqlx::Result<Vec<FocusDay>> {
    sqlx::query_as!(
        FocusDay,
        r#"SELECT day, sum(seconds) AS "seconds!", count(*) AS "times!" FROM task_focus
           WHERE task_id = $1 GROUP BY day ORDER BY day DESC LIMIT $2"#,
        task,
        limit
    )
    .fetch_all(c)
    .await
}

/// A voice memo, without its sound.
#[derive(Debug, Clone)]
pub struct Memo {
    pub id: Uuid,
    pub day: Date,
    pub seconds: i32,
}

pub struct NewMemo<'a> {
    pub id: Uuid,
    pub task: i64,
    pub day: Date,
    pub recorded_at: OffsetDateTime,
    pub seconds: i32,
    pub audio: &'a [u8],
}

/// Newest first.
pub async fn memos(c: &mut PgConnection, task: i64) -> sqlx::Result<Vec<Memo>> {
    sqlx::query_as!(
        Memo,
        "SELECT id, day, seconds FROM task_memos WHERE task_id = $1 ORDER BY recorded_at DESC",
        task
    )
    .fetch_all(c)
    .await
}

pub async fn add_memo(c: &mut PgConnection, user: Uuid, m: &NewMemo<'_>) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO task_memos (id, user_id, task_id, day, recorded_at, seconds, audio)
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (id) DO NOTHING",
        m.id,
        user,
        m.task,
        m.day,
        m.recorded_at,
        m.seconds,
        m.audio
    )
    .execute(c)
    .await?;
    Ok(())
}

/// What a person's memos take up.
pub async fn memo_bytes(c: &mut PgConnection, user: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT coalesce(sum(octet_length(audio)), 0) AS "n!" FROM task_memos WHERE user_id = $1"#,
        user
    )
    .fetch_one(c)
    .await
}

pub async fn memo_audio(
    c: &mut PgConnection,
    user: Uuid,
    id: Uuid,
) -> sqlx::Result<Option<Vec<u8>>> {
    sqlx::query_scalar!(
        "SELECT audio FROM task_memos WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .fetch_optional(c)
    .await
}

pub async fn delete_memo(c: &mut PgConnection, user: Uuid, id: Uuid) -> sqlx::Result<bool> {
    let deleted = sqlx::query!(
        "DELETE FROM task_memos WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .execute(c)
    .await?;
    Ok(deleted.rows_affected() == 1)
}

/// Completes the tasks that are still open among `ids`.
pub async fn complete_tasks(c: &mut PgConnection, ids: &[i64]) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tasks SET completed_at = now(), updated_at = now()
         WHERE id = ANY($1) AND completed_at IS NULL",
        ids
    )
    .execute(c)
    .await?;
    Ok(())
}

/// Reopens the task and any completed task above it.
pub async fn reopen_task(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "WITH RECURSIVE up AS (SELECT id, parent_id FROM tasks WHERE id = $1
           UNION ALL SELECT t.id, t.parent_id FROM tasks t JOIN up ON t.id = up.parent_id)
         UPDATE tasks SET completed_at = NULL, updated_at = now()
         WHERE id IN (SELECT id FROM up) AND completed_at IS NOT NULL",
        id
    )
    .execute(c)
    .await?;
    Ok(())
}

/// Puts the task under `parent` at `position`, and it and its sub-tasks in the project and section.
pub async fn move_task(
    c: &mut PgConnection,
    id: i64,
    subtree: &[i64],
    project: i64,
    section: Option<i64>,
    parent: Option<i64>,
    position: i32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tasks SET parent_id = $2, position = $3, updated_at = now() WHERE id = $1",
        id,
        parent,
        position
    )
    .execute(&mut *c)
    .await?;
    sqlx::query!(
        "UPDATE tasks SET project_id = $2, section_id = $3, updated_at = now() WHERE id = ANY($1)",
        subtree,
        project,
        section
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn delete_task(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM tasks WHERE id = $1", id)
        .execute(c)
        .await?;
    Ok(())
}

/// Adds the user's labels among `labels` to the task.
pub async fn add_task_labels(
    c: &mut PgConnection,
    user: Uuid,
    task: i64,
    labels: &[i64],
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO task_labels (task_id, label_id)
         SELECT $1, id FROM labels WHERE user_id = $2 AND id = ANY($3)
         ON CONFLICT DO NOTHING",
        task,
        user,
        labels
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn remove_task_label(c: &mut PgConnection, task: i64, label: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM task_labels WHERE task_id = $1 AND label_id = $2",
        task,
        label
    )
    .execute(c)
    .await?;
    Ok(())
}

/// Ticks or unticks one label on a task.
pub async fn toggle_task_label(c: &mut PgConnection, task: i64, label: i64) -> sqlx::Result<()> {
    let removed = sqlx::query!(
        "DELETE FROM task_labels WHERE task_id = $1 AND label_id = $2",
        task,
        label
    )
    .execute(&mut *c)
    .await?
    .rows_affected();
    if removed == 0 {
        sqlx::query!(
            "INSERT INTO task_labels (task_id, label_id) VALUES ($1, $2)",
            task,
            label
        )
        .execute(c)
        .await?;
    }
    Ok(())
}

// --- Labels --------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub colour: String,
    pub is_favourite: bool,
    /// Open tasks with the label.
    pub open: i64,
}

pub async fn labels(c: &mut PgConnection, user: Uuid) -> sqlx::Result<Vec<Label>> {
    sqlx::query_as!(
        Label,
        r#"SELECT l.id, l.name, l.colour, l.is_favourite,
                  (SELECT count(*) FROM task_labels tl JOIN tasks t ON t.id = tl.task_id
                   WHERE tl.label_id = l.id AND t.completed_at IS NULL) AS "open!"
           FROM labels l WHERE l.user_id = $1 ORDER BY l.position, l.name"#,
        user
    )
    .fetch_all(c)
    .await
}

pub async fn label(c: &mut PgConnection, user: Uuid, id: i64) -> sqlx::Result<Option<Label>> {
    sqlx::query_as!(
        Label,
        r#"SELECT l.id, l.name, l.colour, l.is_favourite,
                  (SELECT count(*) FROM task_labels tl JOIN tasks t ON t.id = tl.task_id
                   WHERE tl.label_id = l.id AND t.completed_at IS NULL) AS "open!"
           FROM labels l WHERE l.id = $1 AND l.user_id = $2"#,
        id,
        user
    )
    .fetch_optional(c)
    .await
}

pub async fn label_count(c: &mut PgConnection, user: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM labels WHERE user_id = $1"#,
        user
    )
    .fetch_one(c)
    .await
}

/// Whether another of the user's labels (not `except`) has this name, case-insensitively.
pub async fn label_name_taken(
    c: &mut PgConnection,
    user: Uuid,
    name: &str,
    except: Option<i64>,
) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM labels WHERE user_id = $1 AND lower(name) = lower($2)
                          AND id IS DISTINCT FROM $3) AS "taken!""#,
        user,
        name,
        except
    )
    .fetch_one(c)
    .await
}

pub async fn insert_label(
    c: &mut PgConnection,
    user: Uuid,
    name: &str,
    colour: &str,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO labels (user_id, name, colour, position)
         VALUES ($1, $2, $3, (SELECT coalesce(max(position) + 1, 0) FROM labels WHERE user_id = $1))
         RETURNING id",
        user,
        name,
        colour
    )
    .fetch_one(c)
    .await
}

pub async fn update_label(
    c: &mut PgConnection,
    id: i64,
    name: Option<&str>,
    colour: Option<&str>,
    favourite: Option<bool>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE labels SET name = coalesce($2, name), colour = coalesce($3, colour),
                is_favourite = coalesce($4, is_favourite), updated_at = now()
         WHERE id = $1",
        id,
        name,
        colour,
        favourite
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn delete_label(c: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM labels WHERE id = $1", id)
        .execute(c)
        .await?;
    Ok(())
}

// --- Favourite filters and search ----------------------------------------------------------------

pub async fn favourite_filters(c: &mut PgConnection, user: Uuid) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar!(
        "SELECT slug FROM favourite_filters WHERE user_id = $1 ORDER BY position, slug",
        user
    )
    .fetch_all(c)
    .await
}

pub async fn pin_filter(c: &mut PgConnection, user: Uuid, slug: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO favourite_filters (user_id, slug, position)
         VALUES ($1, $2, (SELECT coalesce(max(position) + 1, 0) FROM favourite_filters WHERE user_id = $1))
         ON CONFLICT (user_id, slug) DO NOTHING",
        user,
        slug
    )
    .execute(c)
    .await?;
    Ok(())
}

pub async fn unpin_filter(c: &mut PgConnection, user: Uuid, slug: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM favourite_filters WHERE user_id = $1 AND slug = $2",
        user,
        slug
    )
    .execute(c)
    .await?;
    Ok(())
}

/// A project, section or label whose name matches a search.
#[derive(Debug, Clone)]
pub struct NameMatch {
    pub name: String,
    pub route: String,
}

pub async fn name_matches(
    c: &mut PgConnection,
    user: Uuid,
    pattern: &str,
) -> sqlx::Result<Vec<NameMatch>> {
    sqlx::query_as!(
        NameMatch,
        r#"SELECT name AS "name!", route AS "route!" FROM (
             SELECT name, '/todos/projects/' || id AS route FROM projects
             WHERE user_id = $1 AND NOT is_archived AND NOT is_inbox AND name ILIKE $2
             UNION ALL
             SELECT p.name || ' / ' || s.name,
                    CASE WHEN p.is_inbox THEN '/todos' ELSE '/todos/projects/' || p.id END
             FROM sections s JOIN projects p ON p.id = s.project_id
             WHERE s.user_id = $1 AND NOT s.is_archived AND NOT p.is_archived AND s.name ILIKE $2
             UNION ALL
             SELECT '#' || name, '/todos/labels/' || id FROM labels WHERE user_id = $1 AND name ILIKE $2
           ) m"#,
        user,
        pattern
    )
    .fetch_all(c)
    .await
}
