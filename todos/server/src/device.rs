//! What a paired device calls (todos/docs/todos.md §8): the open tasks in one answer, and what was done on the
//! device since. Small on purpose: tasks are written on the web. The gateway lets a device's token in with
//! `todos.device.*` only (ADR-0059).

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::{MaybeViewer, Viewer},
    config::DeviceLimits,
    error::ApiError,
    todos::{
        day,
        repo::{self, TaskQuery, TaskState},
    },
};

#[derive(Serialize)]
struct Named {
    id: i64,
    name: String,
}

#[derive(Serialize)]
struct BoardTask {
    id: i64,
    title: String,
    project: i64,
    priority: i16,
    /// `2026-12-24`, or null.
    due: Option<String>,
    labels: Vec<i64>,
    /// Belongs on today's page: due by now, or worked on today.
    today: bool,
    seconds: i64,
    seconds_today: i64,
    /// Voice memos on it.
    memos: i64,
}

#[derive(Serialize)]
struct Board {
    day: String,
    /// Today's first, each part by urgency.
    tasks: Vec<BoardTask>,
    projects: Vec<Named>,
    labels: Vec<Named>,
    /// Open tasks that did not fit.
    left_out: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnDay {
    /// The device's own calendar day.
    #[serde(default)]
    day: String,
}

/// One thing done on the device. Each sets a state, so sending it twice does no harm; the last one wins.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Done {
        task: i64,
        done: bool,
    },
    Priority {
        task: i64,
        priority: i16,
    },
    Label {
        task: i64,
        label: i64,
        on: bool,
    },
    /// Empty: no day.
    Due {
        task: i64,
        due: String,
    },
    Focus {
        id: Uuid,
        task: i64,
        /// Seconds since 1970.
        started_at: i64,
        seconds: i32,
        day: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    day: String,
    changes: Vec<Change>,
}

pub fn allowed(viewer: Option<Viewer>, action: &str) -> Result<Viewer, ApiError> {
    let viewer = viewer.ok_or(ApiError::Unauthenticated)?;
    if viewer.can(&format!("{}.device.{action}", crate::auth::APP)) {
        Ok(viewer)
    } else {
        Err(ApiError::Forbidden)
    }
}

fn read_day(text: &str) -> Date {
    day::plausible(day::iso(text), OffsetDateTime::now_utc().date())
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        text.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
}

async fn board(
    c: &mut PgConnection,
    user: Uuid,
    today: Date,
    limits: &DeviceLimits,
) -> Result<Response, ApiError> {
    let query = TaskQuery {
        state: TaskState::Open,
        day: Some(today),
        ..TaskQuery::default()
    };
    let mut tasks: Vec<(bool, repo::Task)> = repo::tasks(c, user, &query)
        .await?
        .into_iter()
        .map(|t| (t.belongs_to(today), t))
        .collect();
    tasks.sort_by_key(|(on_today, t)| {
        (
            !on_today,
            t.priority,
            t.due_on.is_none(),
            t.due_on,
            !t.is_inbox,
            t.project_id,
            t.position,
            t.id,
        )
    });
    let left_out = tasks.len().saturating_sub(limits.tasks);
    tasks.truncate(limits.tasks);
    let projects = repo::projects(c, user)
        .await?
        .into_iter()
        .filter(|p| tasks.iter().any(|(_, t)| t.project_id == p.id))
        .map(|p| Named {
            id: p.id,
            name: cut(&p.name, limits.name_chars),
        })
        .collect();
    let labels = repo::labels(c, user)
        .await?
        .into_iter()
        .take(limits.labels)
        .map(|l| Named {
            id: l.id,
            name: cut(&l.name, limits.name_chars),
        })
        .collect();
    let answer = Board {
        day: today.to_string(),
        tasks: tasks
            .into_iter()
            .map(|(on_today, t)| BoardTask {
                id: t.id,
                title: cut(&t.content, limits.title_chars),
                project: t.project_id,
                priority: t.priority,
                due: t.due_on.map(|d| d.to_string()),
                labels: t.labels.0.iter().map(|l| l.id).collect(),
                today: on_today,
                seconds: t.focus_seconds,
                seconds_today: t.focus_today,
                memos: t.memos,
            })
            .collect(),
        projects,
        labels,
        left_out,
    };
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(answer),
    )
        .into_response())
}

/// `GET /v1/device/board?day=2026-12-24`.
pub async fn get_board(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Query(q): Query<OnDay>,
) -> Result<Response, ApiError> {
    let viewer = allowed(viewer, "read")?;
    let mut c = state.db.acquire().await?;
    board(
        &mut c,
        viewer.user_id,
        read_day(&q.day),
        &state.config.limits.device,
    )
    .await
}

/// What is about a task that is gone, or never was this person's, is left out: the device cannot do anything about it.
async fn apply(c: &mut PgConnection, user: Uuid, change: &Change) -> Result<(), ApiError> {
    let id = match change {
        Change::Done { task, .. }
        | Change::Priority { task, .. }
        | Change::Label { task, .. }
        | Change::Due { task, .. }
        | Change::Focus { task, .. } => *task,
    };
    let Some(task) = repo::task_ref(c, user, id).await? else {
        tracing::info!(task = id, "a device changed a task that is gone");
        return Ok(());
    };
    match change {
        Change::Done { done: true, .. } => {
            let (ids, _) = repo::task_subtree(c, task.id).await?;
            repo::complete_tasks(c, &ids).await?;
        }
        Change::Done { done: false, .. } => repo::reopen_task(c, task.id).await?,
        Change::Priority { priority, .. } => {
            if !(1..=4).contains(priority) {
                return Err(ApiError::InvalidRequest("priority is 1 to 4".into()));
            }
            repo::update_task(c, task.id, None, None, Some(*priority)).await?;
        }
        Change::Label { label, on, .. } => {
            if *on {
                repo::add_task_labels(c, user, task.id, &[*label]).await?;
            } else {
                repo::remove_task_label(c, task.id, *label).await?;
            }
        }
        Change::Due { due, .. } => {
            let date = match due.as_str() {
                "" => None,
                text => Some(
                    day::iso(text)
                        .ok_or_else(|| ApiError::InvalidRequest("due is a date".into()))?,
                ),
            };
            repo::set_due(c, task.id, date).await?;
        }
        Change::Focus {
            id,
            started_at,
            seconds,
            day,
            ..
        } => {
            let (Ok(started), Some(day), 1..=86_400) = (
                OffsetDateTime::from_unix_timestamp(*started_at),
                day::iso(day),
                *seconds,
            ) else {
                return Err(ApiError::InvalidRequest("not a stretch of work".into()));
            };
            repo::add_focus(c, *id, user, task.id, day, started, *seconds).await?;
        }
    }
    Ok(())
}

/// `POST /v1/device/changes`: all or nothing, in order. Answers with the board as it is then.
pub async fn post_changes(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Json(body): Json<Changes>,
) -> Result<Response, ApiError> {
    let viewer = allowed(viewer, "write")?;
    let limits = &state.config.limits.device;
    if body.changes.len() > limits.changes {
        return Err(ApiError::InvalidRequest(format!(
            "at most {} changes at once",
            limits.changes
        )));
    }
    let mut tx = state.db.begin().await?;
    for change in &body.changes {
        apply(&mut tx, viewer.user_id, change).await?;
    }
    tx.commit().await?;
    let mut c = state.db.acquire().await?;
    board(&mut c, viewer.user_id, read_day(&body.day), limits).await
}
