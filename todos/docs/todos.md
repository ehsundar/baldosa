# Tasks

**Summary.** Tasks is a personal task manager at `https://baldosa.app/todos/`: an Inbox, projects,
sections, tasks and sub-tasks, priorities, labels, built-in filters, search, and one-line quick add. It is
the second app on BUI ([ADR-0020](../../docs/adr/0020-shared-bui-react-shadcn-static-web.md)) and the first built
on it from scratch: the server (`todos/server`, Rust, axum, hand-written SQL) describes every screen as a
BUI document; the web app (`todos/web`) is a few lines that start the shared `@ehsandar/bui` shell with
Tasks' name and nav. The app was called Finexito until 2026-12-24; its code name is `todos`. It replaces the earlier Python/A2UI Finexito, whose todo app it ports; the rest of
that codebase (its own sign-in, live updates, content, jobs) is not carried over.

> **Built (ADR-0029):** a task's description is a CMS document of the `todos.task-body` template. Tasks
> keeps the text as the fallback and for search, sends edits to the CMS through the bus (`todos.task-body.sync`), takes the
> CMS's `cms.document.*` events from the one bus (ADR-0034), and shows the CMS's view with `embed` — [Templates and documents §10](../../cms/docs/content-templates.md#10-tasks-as-built),
> [ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md).

## 1. Pieces

```mermaid
flowchart LR
    b[Browser] --> gw[Caddy /todos]
    gw -- /todos/* --> web[/srv/www/todos: static build/]
    gw -- /todos/api/* → forward_auth --> id[identity /verify]
    gw -- /v1/... + X-Auth-* --> srv[todos :8083]
    srv -- socket, peer --> pg[(PostgreSQL baldosa<br/>schema todos)]
```

| Piece | Where | What |
|---|---|---|
| Server | `todos/server` (crate `todos`) → the `baldosa` binary, `baldosa.service`, `127.0.0.1:8083` | BUI screens and actions, migrations at start-up, health `/healthz` |
| Web app | `todos/web` → `/srv/www/todos` | `createApp({ appId: 'todos', nav: Inbox, Browse })`; a Vite static build |
| Sign-in | the platform identity service ([Identity](../../identity/docs/identity.md)) | App id `todos`, path `/todos`; no service secret (Tasks never calls the internal API) |
| Data | host PostgreSQL, schema `todos` of `baldosa` (ADR-0034) | `migrations/`; no users table: the caller comes from the gateway headers, `user_id` columns are platform ids, and the admin screens name people from a `people` cache kept by `todos.people` (`identity.user.*`; ADR-0037), which on `erased` deletes everything of theirs (ADR-0070) |

## 2. API

Through the gateway at `/todos/api` (prefix stripped), the same shape as every BUI app
([BUI](../../bui/docs/server-driven-ui.md)):

| Route | What |
|---|---|
| `GET /v1/ui/screens{route}` | A screen adapted to the client (`Baldosa-UI`), with `ETag`; every screen needs sign-in (401 otherwise) |
| `POST /v1/ui/actions/{id}` | An action; needs the permission `todos.<id>` (`member` grants `todos.todos.*`, [ADR-0023](../../docs/adr/0023-permissions-per-action.md)); idempotent per `(user, action, Idempotency-Key)` |
| `GET /v1/ui/theme` | Indigo accent, 10 dp radius |
| `GET /healthz` | Database reachable |

Input the user can fix is an `invalid` result naming the field; something that is not theirs (or does not
exist) is a 404, the same answer either way.

## 3. Screens

Every screen lists the key `todos` and refreshes when it reappears; every action invalidates `todos`.

| Route | Presentation | Shows |
|---|---|---|
| `/`, `/todos` | root | The Inbox: tasks without a section, then each section with its `⋯` menu; quick add in the footer |
| `/todos/today` | root | What is due by today, late tasks included, and what was worked on today; how long that was; quick add for today |
| `/todos/projects/{id}` | push | A project, the same way; menu: completed tasks, add section, sort, rename, colour, move, favourite, archive, delete |
| `/todos/projects/{id}/completed` | push | Completed tasks, newest first |
| `/todos/tasks/{id}` | push | A task: project, priority, day, labels, description (each opens a sheet), sub-tasks, voice memos to play, time by day; quick add for a sub-task |
| `/todos/browse[?q=]` | root | Search; Inbox and Filters & labels; favourites (pinned filters, projects, labels); My projects as a tree; Archived |
| `/todos/filters-labels` | push | The built-in filters and the user's labels |
| `/todos/labels/{id}`, `/todos/filters/{slug}` | push | Open tasks with the label / matching the filter, by project; a label's menu; pin a filter to Browse |
| `/todos/add?project=&section=&parent=&label=` | sheet | Quick add for one place |
| `…/rename`, `…/colour`, `…/sort`, `…/move`, `…/sections/new`, `/todos/projects/new`, `/todos/labels/new`, `/todos/tasks/{id}/{priority,due,labels,description}` | sheet | One choice or one small form; the action closes the sheet (`close` in its values) |

Tasks are rows with a checkbox in the priority's tone (p1 red, p2 orange, p3 blue), their labels as badges
and the sub-task count; sub-tasks are indented (BUI 1.1).

## 4. Rules

From the todos PRD of the earlier Finexito, phase 1:

- **Quick add** (`todos.quick_add`): `#name` is a project (the first one only) or a label, matching the
  longest existing name case-insensitively, else a new label; `/name` a section of the chosen project (or the
  Inbox), else a new one; `p1`–`p4` the priority; `@today`, `@fri`, `@31dec` or `@2027-01-31` the day; `\word` keeps a token as text. Opened from a project,
  section, task or label, that is the default place. The grammar is pure code with unit tests
  (`todos/quick_add.rs`).
- **Projects** nest up to `limits.todos.max_project_depth` levels; the Inbox can't be renamed, moved,
  archived or deleted. Archiving archives the sub-projects; deleting deletes them with their sections and
  tasks.
- **Tasks** nest up to `limits.todos.max_task_depth` levels and live in their parent's project and section.
  Completing a task completes its open sub-tasks; reopening one reopens the tasks above it. Moving a task
  takes its sub-tasks along.
- **A day** (`tasks.due_on`) is a calendar day without a time. "Today" is the day where the person is: the web app sends it as
  `Baldosa-Day`, a device as `day`. Without it, or if it is more than a day away from UTC's, UTC's counts.
- **Time** (`task_focus`) is written down by devices: stretches of work with an id of the client's, so that sending one twice
  counts once.
- **Labels**: letters, digits, `_` and `-`, unique per user ignoring case. Deleting one keeps its tasks.
- **Filters** are code (`FILTERS`): Priority 1, Priority 2, No labels, Recently completed (7 days).
- **Search** matches task content and description, and project, section and label names (`ILIKE`, wildcards
  escaped).
- **Colours** are BUI tone names (`neutral`, `info`, `positive`, `warning`, `danger`), drawn as Grey, Blue,
  Gold, Orange, Rose.

Every cap is in `[limits]` (`todos/server/config/default.toml`): projects, sections, open tasks per
project, labels, nesting depths, text lengths, body and document sizes, idempotency windows.

## 5. Not carried over from the earlier Finexito

- Live updates over SSE: screens refresh on focus and after every action instead.
- "Undo" on the completion toast (BUI toasts have no actions yet); completed tasks can be reopened from
  Completed.
- The "show sub-task counts" setting (counts are always shown), its settings and profile screens, its own
  sign-in, content pages and jobs.
- Drag-and-drop ordering and the board view: order is the position tasks were added in (or the project's sort).

## 6. Admin

Tasks' section of the admin site ([Admin site](../../admin/docs/admin.md)) is `src/admin.rs`: `/admin` (people, tasks
open and completed, this week's activity, projects) and `/admin/people` (each person's email, when they
joined and how many tasks they have open and completed, newest first, at most `limits.admin.people_shown`).
Counts only: admins never see what anyone wrote. The screens need `todos.admin.view` (role
`todos.admin`); there are no admin actions yet.

## 7. Running it

`just dev` runs everything; `just todos` only the server (:8083) and web app (:5174). Through the local
gateway: `http://localhost:8000/todos/` (sign in with the identity service's dev sign-in). Tests: `just test`, or
`DATABASE_URL=postgres://todos_dev:todos_dev@localhost:55432/baldosa_dev cargo test -p todos`
(Postgres through `sqlx::test`).

## 8. On a device

[Tasks for mosaic](../../mosaic/device/apps/finexito) (its id in mosaic's store stays `finexito`: versions and installs hang on it) shows the owner's tasks on the desk: today's first, then all by project. There, tasks are finished, moved to another day, get
another priority or labels, are worked on with a Pomodoro timer, and get voice memos. Everything else is done on the web. It keeps working without a network and sends what was done later.

Its calls are under `/v1/device/`, the only ones a device's token opens, with `todos.device.*` ([ADR-0059](../../docs/adr/0059-devices-in-other-apps.md)):

| Route | What |
|---|---|
| `GET /v1/device/board?day=` | The open tasks, today's first and at most `limits.device.tasks`, with their projects and labels |
| `POST /v1/device/changes` | `{day, changes}`: `done`, `priority`, `label`, `due` and `focus`, in order, all or nothing. Answers with the board. What is about a task that is gone is skipped |
| `POST /v1/device/memos/{id}?task=&recorded_at=&seconds=&day=` | A voice memo, a WAV file (µ-law, 11 kHz, at most a minute) |

`GET /v1/memos/{id}` plays one on the web, for its owner. Memos are in the database (`task_memos`), at most `limits.device.memos_bytes` for each person, and deleted with their task.

## 9. Open questions

- Notifications for tasks that are due: mosaic and messaging can already show them.
- A toast action (Undo) and drag-to-reorder would be BUI 1.2 additions.
