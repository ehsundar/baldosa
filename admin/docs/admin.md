# Admin site

One admin site at `https://baldosa.app/admin/` for every app on the platform
([ADR-0024](../../docs/adr/0024-admin-site-assembled-from-app-sections.md)). It is assembled at run time from a
**section** each app declares next to its own admin screens, plus the platform's section (people, roles,
sign-ins) served by the identity service. The site itself names no app: an app that is stopped shows as
offline, and an app that is removed from the identity service's registry disappears from it.

## 1. Pieces

| Piece | Where | What it does |
|---|---|---|
| Admin kit (server) | `bui/server/src/admin.rs` (`bui_server::admin`) | `Section` (name, icon, entries), `respond` for `GET /v1/admin`, `view_permission`, `is_admin_route` |
| Admin kit (web) | `bui/web/src/admin/`, `bui/web/src/shell/mounts.ts` | `createAdminApp`: registry → sections → mounts and a grouped navigation; mounts in the shared shell |
| Admin site | `admin/web/` | A static build of `createAdminApp`, served by Caddy at `/admin/` |
| App registry | identity `GET /auth/admin/apps` | Every `[apps.<id>]`: id, name, path and API (`api`, default `<path_prefix>/api`) |
| Platform section | identity `/auth/admin` ([Identity §13](../../identity/docs/identity.md#13-the-platform-admin-section)) | People, roles, sign-ins, admin audit |
| App sections | each app's `GET /v1/admin` | Baldosa, the CMS, Tasks, the store, messaging, the bus (below) |

```mermaid
sequenceDiagram
    participant B as Browser (/admin/)
    participant I as identity (/auth/admin)
    participant A as an app (/<app>/api)
    B->>I: GET /auth/admin/apps
    I-->>B: [{id, name, path, api}, …]
    par every app
        B->>A: GET {api}/v1/admin
        A-->>B: 200 section · 401/403/404 none · else offline
    end
    B->>A: GET {api}/v1/ui/screens/admin/… (the app's own BUI)
    B->>A: POST {api}/v1/ui/actions/… (the app checks the permission)
```

## 2. Routes

The site shows an app's route `/admin/<rest>` at `/admin/<app id>/<rest>`: Baldosa's `/admin/users/7` is
`/admin/tiles/users/7`. Screens never know they are mounted; the shell translates their routes both ways,
sends their actions to their own API and keeps their invalidation keys to themselves. A link from an admin
screen to a route outside `/admin` (a tile on the wall, a page) opens in the app itself, in a new tab. `/`
opens the first section the person may see (the platform's overview for admins).

`/admin/~<app id>/<rest>` in a screen means another app's `/admin/<rest>`, to link to or to `embed`
([ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)); write it with `bui_server::admin::elsewhere`. That app is asked, with its own
permissions. Baldosa's "Today" shows this way who asked for coins (`/admin/waiting` of the store), who wrote to us (`/admin/waiting` of messaging) and
the week (`/admin/week` of stats); the store's request shows what that person has on the wall (`/admin/people/{id}/so-far` of Baldosa).

## 3. The sections today

| App | Section | Entries | Permission to see it |
|---|---|---|---|
| Platform (identity) | Platform | Overview, People, Roles, Sign-ins | `platform.admin.view` |
| Baldosa | Baldosa | Today (what waits for an answer, new on the wall, the week), Users, Wallet (holds and attention), Reports, World, Audit log | `tiles.admin.view` |
| CMS | CMS | Content | `cms.admin.view` |
| Tasks | Tasks | Overview, People (counts only) | `todos.admin.view` |
| Store (proposed, [Store §10](../../store/docs/store.md#10-admin)) | Store | Overview, Plans, Products (JSON editor, revisions), Orders (refund, replay a grant), Invoices | `store.admin.view` |
| Messaging | Messaging | Overview, Messages, Templates, Campaigns, Suppressions (search by address, lift with a note), Outbox | `messaging.admin.view` |
| mosaic ([Apps §8](../../mosaic/docs/apps.md#8-versions-and-publishing)) | mosaic | Apps: every version, publish, take out of the store | `mosaic.admin.view` |
| Stats ([Stats §4](../../stats/docs/stats.md#4-screens)) | Stats | How it's going: who stayed, this week, tiles going up, how full the wall is | `stats.admin.view` |
| Bus (the `bus` app, [Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)) | Bus | Overview, Messages, Dead letters, Schedules, Admin log: every app's part of the one bus, filterable by app; timelines across apps | `bus.admin.view` |
| Store (proposed) | Wallet | Overview (issued, held, spent; ledger check), Accounts (grant coins), Asked for coins, Codes, Holds | `store.admin.view` |

Roles (identity's configuration): `admin` (everything), `platform.admin`, `tiles.admin`, `cms.editor`,
`todos.admin`, `store.admin`, `messaging.admin`, `mosaic.admin`, `stats.admin`, `bus.admin`. No app has bus screens of its own: the
bus is one (ADR-0034), so it has one section. Someone with only `cms.editor` sees only the CMS; someone with no admin role sees
"Nothing to administer". The kit serves one section per app (`GET /v1/admin`), so until it can serve two the
store's Wallet entries sit in its Store section.

## 4. Adding admin to an app (the kit)

1. Build the screens under `/admin…` as usual, each checking `<app>.admin.view`, and the actions with
   their own permissions (ADR-0023).
2. Declare the section next to them and route it:

   ```rust
   pub fn admin_section() -> bui_server::admin::Section {
       bui_server::admin::Section::new("todos", "Tasks")
           .icon(Icon::Check)
           .entry("Overview", "/admin", Icon::Admin)
           .entry("People", "/admin/people", Icon::User)
   }

   // router: .route(bui_server::admin::ROUTE, get(get_admin_section))
   pub async fn get_admin_section(MaybeViewer(v): MaybeViewer) -> Response {
       bui_server::admin::respond(&admin_section(), v.as_ref().map(|v| &v.permissions))
   }
   ```

   `entry_needing(label, route, icon, permission)` shows an entry only to people with that permission
   too. A unit test calls `admin_section().check()` (routes under `/admin`, no duplicates, the app's own
   permissions).
3. Give the permissions to a role in `identity/config/default.toml` (`[roles."<app>.admin"]`).

Nothing changes in `admin/web` or the gateway: the app is already registered, and its API already goes
through `authed_api`.

## 5. Shutting down or removing an app

| You do | The admin site |
|---|---|
| Stop the app's service | Shows the app's group with **Offline**; its screens say "Couldn’t load this" |
| Remove the app's admin screens and section route | Its group disappears (404 = no section) |
| Remove the app (its `[apps.<id>]` block, Caddy rules, release) | Its group disappears; no other change |

## 6. Running it locally

`just dev` runs every service and the admin shell on :5176; open `http://localhost:8000/admin/`, sign in
with the dev form, then grant yourself a role: `just grant you@example.com admin` (apps see it within
`verify_cache_secs`; the Platform section at once). `just admin` runs only the shell.

## 7. Open questions

- Paging and filters for long lists in the Platform section (today: the newest `admin_page_size`, and
  search).
- A dashboard across apps (each section's headline numbers on the home page).
- Editing role definitions from the site (they are reviewed configuration today, ADR-0023).
