# 18 · CRM (content)

**Summary.** The CRM is the platform's content service ([ADR-0021](adr/0021-crm-content-service-mounts-and-embeds.md)):
the site's pages and blog at `https://ehsandar.dev/crm/`, and pages and snippets that other apps show as
their own. Content lives in **spaces** (`site`, `baldosa`, `finexito`); a page is Markdown and BUI blocks,
edited as a draft and published as immutable revisions. Apps show a CRM page at their own path through a
**gateway mount** (`/baldosa/pages/listing/features`) and a piece of one inside their screens with the BUI
1.2 **`embed`** component. Admin screens and actions are BUI on the same API, for people with the
permissions: every action needs `crm.<action id>` and the admin screens `crm.admin.view`
([ADR-0023](adr/0023-permissions-per-action.md); the role `crm.editor` grants `crm.admin.*`). The admin site's own look
comes later; its screens already work in any BUI client (`/crm/admin`).

## 1. Pieces

```mermaid
flowchart LR
    b[Browser] --> gw[Caddy]
    gw -- /crm/* --> web[/srv/www/crm: static build/]
    gw -- /crm/api/* → forward_auth --> srv[crm :8084]
    gw -- /baldosa/api/v1/ui/screens/pages/* → forward_auth --> srv
    gw -- /finexito/api/v1/ui/screens/pages/* --> srv
    srv -- socket, peer --> pg[(PostgreSQL crm)]
```

| Piece | Where | What |
|---|---|---|
| Server | `crm/server` → `/opt/crm`, `crm.service`, `127.0.0.1:8084` | BUI screens and actions, migrations at start-up, `crm seed`, health `/healthz` |
| Web app | `crm/web` → `/srv/www/crm` | `createApp({ appId: 'crm', nav: Home, Blog })`; a Vite static build |
| Sign-in | identity, app id `crm`, path `/crm` | Only editors need it; content is public |
| Mounts | `import crm_pages /<app> <app> …` in the Caddyfiles | `/<app>/api/v1/ui/screens/pages/*` → `/v1/ui/screens/mounts/<app>/pages/*` |
| Data | host PostgreSQL, database `crm` | `migrations/`; editors are platform users, created on first sight |

## 2. Showing content

| Where | Route the client asks for | CRM route | The screen's `route` |
|---|---|---|---|
| CRM home | `/crm/` → `/` | `/` (the `site` page `home`) | `/` |
| Blog | `/crm/blog` | `/blog[?page=N]` | `/blog` |
| A site page or post | `/crm/about`, `/crm/blog/hello-world` | `/{path}` | `/{path}` |
| A page in an app | `/baldosa/pages/listing/features` | `/mounts/baldosa/pages/listing/features` | `/pages/listing/features` |
| Any space, standalone | `/crm/spaces/baldosa/listing/features` | `/spaces/{space}/{path}` | the same |

- **Whole pages in an app.** Every app that mounts the CRM reserves `/pages/` (it must not define its own
  screens there). The host's server needs no code; its client shows the screen like its own, with its own
  theme and chrome, and `navigate` links in it resolve in the host's routes.
- **Pieces inside a screen.** The host's server adds
  `embed("/pages/blocks/listing-tips", link("What a listing gets you", navigate("/pages/listing/features")))`.
  A BUI 1.2 client fetches that route from the host's API (so through the mount) and draws its body in place;
  1.0/1.1 clients, or a failed fetch, get the fallback. Baldosa uses `ui::screens::crm_content` for this:
  the buy screen of a free tile embeds `blocks/why-a-tile`, the listing editor `blocks/listing-tips`.
- The CRM's own home embeds `/blog`, so an `embed` also works within one app.
- Only published revisions are shown; anything else (or a malformed path) is a 404. Screens list the key
  `page:<id>` so open screens refresh when an editor publishes.

## 3. Content model

| Table | Holds |
|---|---|
| `spaces` | `site`, `baldosa`, `finexito`: name, the app's web path (`base_path`), `mounted` |
| `pages` | `(space, path)` unique; `kind` `page` · `post` · `fragment`; the draft (title, summary, blocks) and its `version`; the live revision; `first_published_at` (a post's date) |
| `page_revisions` | Immutable published copies, numbered per page |
| `audit_log` | Who did what (the admin home's "Recent changes") |
| `users`, `action_idempotency` | Editors (foreign key only) and replayable action results |

**Paths** are lower-case words joined by `-`, segments by `/` (`listing/features`), within
`limits.content.path_chars` / `path_segments`. In `site`, `admin`, `mounts` and `spaces` are reserved and
`blog` alone is the post list (`blog/<name>` is fine).

**Blocks** (JSON, checked on every write):

| Block | Becomes |
|---|---|
| `{"type": "markdown", "text": "…"}` | BUI, converted on the server: `#` → title, `##`+ → headline, paragraphs → `rich_text` (bold, italic, links), lists → a tight `vstack` of `rich_text` (`•`, `◦`, `1.`), quotes → `card`, code → `mono` text, `![alt](https://…)` → `image`, `---` → `divider`. Raw HTML is dropped. Links: `/route` navigates in the app showing the page; `https://` opens (trusted on `public_origin`'s host); `mailto:` opens mail; anything else stays text |
| `{"type": "bui", "component": {…}}` | That component, as it is. It must validate on its own and hold no form or input; at most `bui_block_bytes` |
| `{"type": "fragment", "path": "blocks/x"}` | The published blocks of that fragment of the same space, in place; one level (fragments inside it are skipped), skipped while unpublished |

Posts show their summary and published date above the blocks; pages and posts get a share button
(`public_origin` + the space's `base_path` + route). `public_origin` is `https://ehsandar.dev` in every
environment because BUI links must be `https`.

## 4. Admin (BUI, editors only)

Screens under `/admin` need `crm.admin.view` (401 signed out, 403 without it):

| Route | Presentation | Shows |
|---|---|---|
| `/admin` | root | Spaces with page counts; recent changes |
| `/admin/spaces/{space}` | push | Pages with Draft / Changed / Live badges; **+** new page |
| `/admin/spaces/{space}/new` | sheet | Kind, path, title, summary |
| `/admin/pages/{id}` | push | State, facts, blocks, add a block; menu: details, preview, revisions, unpublish, delete; **Publish** |
| `/admin/pages/{id}/details` | sheet | Kind, path, title, summary |
| `/admin/pages/{id}/blocks/{n}`, `/admin/pages/{id}/blocks/new?type=` | sheet | One block (Markdown, BUI JSON or fragment path); menu: move up/down, delete |
| `/admin/pages/{id}/preview` | push | The draft as readers would see it |
| `/admin/pages/{id}/revisions`, `/admin/revisions/{id}` | push | Revisions; one revision with **Restore to the draft** |

Actions each need `crm.<action id>` (`crm.admin.page.publish`…; without it an `error` with code
`forbidden`), so a role can allow editing without publishing. Draft writes carry the `version` the editor saw, and another version is an
`error` with code `stale` that reloads the editor):

| Action | Params | Does |
|---|---|---|
| `admin.page.create` | `space`, `kind`, `path`, `title`, `summary` | A draft; opens its editor |
| `admin.page.update` | `id`, `version`, `kind`, `path`, `title`, `summary` | Edits the draft's details |
| `admin.block.save` | `id`, `version`, `index` (−1 = add), `type`, `text` / `json` / `path` | Adds or replaces a block |
| `admin.block.move` | `id`, `version`, `index`, `direction` (`up`/`down`) | Moves a block |
| `admin.block.delete` | `id`, `version`, `index` | Removes a block |
| `admin.page.publish` | `id`, `version` | A new revision becomes live |
| `admin.page.unpublish` | `id` | Readers get 404; revisions are kept |
| `admin.page.delete` | `id` | Deletes the page and its revisions |
| `admin.revision.restore` | `revision`, `version` | Copies a revision into the draft |

Input the editor can fix is an `invalid` result naming the field (`path`, `title`, `text`, `json`).

## 5. Showcase content and operations

`crm seed` (`just crm-seed`) loads `crm/server/seed/<space>/<path>.md` and publishes it; existing pages are
left alone unless `--overwrite`. A seed file is TOML front matter between `+++` lines (`kind`, `title`,
`summary`) and a Markdown body in which ```` ```bui ```` fences (one component as JSON) and
```` ```fragment ```` fences (a path) become blocks of their own; `{{origin}}` is the public origin. It
holds the site's home, about page and four posts, Baldosa's *What a listing gets you* and its two
fragments, and Finexito's quick add help and tip. In production: `platform run crm-api seed`.

To make someone an editor: `identity grant <email> crm.editor` (locally `just grant <email> crm.editor`).

Every cap is under `[limits.content]` and `[limits.api]` in `crm/server/config/default.toml`
([Limits](14-limits.md)).

## 6. Running it

`just dev` runs everything; `just crm` only the server (:8084) and the web app (:5175). Through the local
gateway: `http://localhost:8000/crm/`, and every app's `/pages/…`. An existing dev volume needs
`just dev-dbs` once. Tests: `cd crm/server && cargo test` (Postgres through `sqlx::test`).

## 7. Open questions

- Publishing content to the public bucket ([ADR-0011](adr/0011-bucket-first-public-reads.md)) once traffic
  needs it; today every view reaches the CRM (with strong `ETag`s).
- The admin site's shell (`/admin`, mounting each app's admin screens) and a screen to grant roles.
- Images: uploads through the media pipeline instead of `https` links.
- Rich editing (a Markdown preview island) and scheduled publishing.
