# CMS (content)

**Summary.** The CMS is the platform's content service ([ADR-0021](../../docs/adr/0021-cms-content-service-mounts-and-embeds.md)):
the site's pages and blog at `https://baldosa.app/c/`, and pages and snippets that other apps show as
their own. Content lives in **spaces** (`site`, `tiles`, `todos`); a page is Markdown and BUI blocks,
edited as a draft and published as immutable revisions. Apps show a CMS page at their own path through a
**gateway mount** (`/tiles/pages/listing/features`) and a piece of one inside their screens with the BUI
1.2 **`embed`** component. Admin screens and actions are BUI on the same API, for people with the
permissions: every action needs `cms.<action id>` and the admin screens `cms.admin.view`
([ADR-0023](../../docs/adr/0023-permissions-per-action.md); the role `cms.editor` grants `cms.admin.*`). The admin site's own look
comes later; its screens work in any BUI client (`/c/admin`) and in the admin site's CMS section
([Admin site](../../admin/docs/admin.md)).

> **Built (ADR-0029):** templates (repo files in `cms/server/templates/`), people's documents, generated forms,
> picture uploads (the `media` crate, on the CMS's bus) and signed events to apps, an internal API on
> `127.0.0.1:8087`, and the `/content/` mount every app gets — [Templates and documents](content-templates.md),
> [ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md).

## 1. Pieces

```mermaid
flowchart LR
    b[Browser] --> gw[Caddy]
    gw -- /c/* --> web[/srv/www/cms: static build/]
    gw -- /c/api/* → forward_auth --> srv[cms :8084]
    gw -- /tiles/api/v1/ui/screens/pages/* → forward_auth --> srv
    gw -- /todos/api/v1/ui/screens/pages/* --> srv
    srv -- socket, peer --> pg[(PostgreSQL cms)]
```

| Piece | Where | What |
|---|---|---|
| Server | `cms/server` (crate `cms`) → the `baldosa` binary, `baldosa.service`, `127.0.0.1:8084` | BUI screens and actions, migrations at start-up, `baldosa cms seed`, health `/healthz` |
| Web app | `cms/web` → `/srv/www/cms` | `createApp({ appId: 'cms', nav: Home, Blog })`; a Vite static build |
| Sign-in | identity, app id `cms`, path `/c` | Editors, and readers of restricted pages; other content is public |
| Mounts | `import cms_pages /<app> <app> …` in the Caddyfiles | `/<app>/api/v1/ui/screens/pages/*` → `/v1/ui/screens/mounts/<app>/pages/*` |
| Data | host PostgreSQL, database `cms` | `migrations/`; no users table: the caller comes from the gateway headers and person columns are plain platform ids ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)) |

## 2. Showing content

| Where | Route the client asks for | CMS route | The screen's `route` |
|---|---|---|---|
| CMS home | `/c/` → `/` | `/` (the `site` page `home`) | `/` |
| Blog | `/c/blog` | `/blog[?page=N]` | `/blog` |
| A site page or post | `/c/about`, `/c/blog/hello-world` | `/{path}` | `/{path}` |
| A page in an app | `/tiles/pages/listing/features` | `/mounts/tiles/pages/listing/features` | `/pages/listing/features` |
| Any space, standalone | `/c/spaces/tiles/listing/features` | `/spaces/{space}/{path}` | the same |

- **Whole pages in an app.** Every app that mounts the CMS reserves `/pages/` (it must not define its own
  screens there). The host's server needs no code; its client shows the screen like its own, with its own
  theme and chrome, and `navigate` links in it resolve in the host's routes.
- **Pieces inside a screen.** The host's server adds
  `embed("/pages/blocks/listing-tips", link("What a listing gets you", navigate("/pages/listing/features")))`.
  A BUI 1.2 client fetches that route from the host's API (so through the mount) and draws its body in place;
  1.0/1.1 clients, or a failed fetch, get the fallback. Baldosa uses `ui::screens::cms_content` for this:
  the buy screen of a free tile embeds `blocks/why-a-tile`, the listing editor `blocks/listing-tips`.
- **Copy editors own.** Short help and policy text in app screens is a fragment too, embedded with
  `cms_copy("<name>", <fallback>)` (Baldosa's `ui::screens`, Tasks' `todos::screens`), which embeds
  `/pages/blocks/<name>` and falls back to the text as first written, so a CMS that cannot answer changes
  nothing for readers. Baldosa: `signing-in` (sign-in screen), `about-coins` (wallet, under the balance),
  `report-policy` (report form). Tasks: `quick-add-tip` (an empty project or Inbox). Labels, buttons,
  confirmations and text built from configuration stay in code. A new fragment needs its seed file
  (§5) and `platform run cms seed` in production, or an editor to create it, before readers see the CMS
  version.
- The CMS's own home embeds `/blog`, so an `embed` also works within one app.
- **Restricted pages** ([Shared pages and print layout](shared-pages-and-print.md) §1): a page or post whose
  visibility is `restricted` is shown only to editors and the people it is shared with: signed out it is a
  401 (the shell signs in and comes back), to anyone else a 404. It is sent `Cache-Control: private,
  no-store`, never listed (the blog shows public posts only), and works the same through a mount.
- Only published revisions are shown; anything else (or a malformed path) is a 404. Screens list the key
  `page:<id>` so open screens refresh when an editor publishes.

## 3. Content model

| Table | Holds |
|---|---|
| `spaces` | `site`, `tiles`, `todos`: name, the app's web path (`base_path`), `mounted` |
| `pages` | `(space, path)` unique; `kind` `page` · `post` · `fragment`; the draft (title, summary, blocks, `layout`) and its `version`; the live revision; `first_published_at` (a post's date); `visibility` `public` · `restricted` (live, not revisioned) |
| `page_shares` | Who a restricted page is shared with: `(page_id, user_id)`, the email as typed, who added them |
| `page_revisions` | Immutable published copies, numbered per page |
| `audit_log` | Who did what (the admin home's "Recent changes") |
| `people`, `action_idempotency` | Who people are (email, name, picture, status), a cache kept by `cms.people` from identity's events and by people's own writes, for showing owners, editors and who shared a page (ADR-0037); replayable action results |

**Paths** are lower-case words joined by `-`, segments by `/` (`listing/features`), within
`limits.content.path_chars` / `path_segments`. In `site`, `admin`, `mounts` and `spaces` are reserved and
`blog` alone is the post list (`blog/<name>` is fine).

**Blocks** (JSON, checked on every write):

| Block | Becomes |
|---|---|
| `{"type": "markdown", "text": "…"}` | BUI, converted on the server (`bui_server::markdown`, shared with messaging): `#` → title, `##`+ → headline, paragraphs → `rich_text` (bold, italic, crossed out, code, links), lists → a tight `vstack` of `rich_text` (`•`, `◦`, `1.`), quotes → `card`, code → `mono` text, `![alt](https://…)` → `image`, `---` → `divider`. Raw HTML is dropped. Links: `/route` navigates in the app showing the page; `https://` opens (trusted on `public_origin`'s host); `mailto:` opens mail; anything else stays text |
| `{"type": "bui", "component": {…}}` | That component, as it is. It must validate on its own and hold no form or input; at most `bui_block_bytes` |
| `{"type": "fragment", "path": "blocks/x"}` | The published blocks of that fragment of the same space, in place; one level (fragments inside it are skipped), skipped while unpublished |
| `{"type": "entry", "title", "org"?, "place"?, "start"?, "end"?, "body"?}` | A résumé entry: an `hstack` of the title (`headline`) over "org · place" (secondary) on the left, a `spacer`, then "start – end" (`caption`) on the right; then `body` as Markdown. Short fields ≤ `entry_field_chars`; dates are free text |
| `{"type": "tags", "label"?, "items": [...]}` | An `hstack` with `wrap`: the label (`callout`), then a `badge` per item; 1 to `tags_per_block` items of ≤ `tag_chars` |

**As one text.** The editor edits a page as a single text (`crate::content::body`): Markdown, and every other block as a fence named
after its type with its fields as JSON ([The editor §2](../../bui/docs/editor.md)). Seed files are the same text.

**Pictures** in a page are uploaded in the editor and keep their own shape, scaled to `limits.images.original_widths_px`. They are kept
while a draft, a revision or a document names them.

**Layout** (`pages.layout`, drafted, published and restored with the blocks; [Shared pages and print
layout](shared-pages-and-print.md) §2): `{"print": "a4"?, "look": "screen" | "paper", "file_name"?}`. With
`print`, the page and its draft preview carry BUI 1.3's `document` (`file_name`, else the title) and a *Print*
button; ⌘P prints only the body on A4. Fragments never print as documents; revision screens show as web pages.

Posts show their summary and published date above the blocks; pages and posts get a share button
(`public_origin` + the space's `base_path` + route). `public_origin` is `https://baldosa.app` in every
environment because BUI links must be `https`.

## 4. Admin (BUI, editors only)

Screens under `/admin` need `cms.admin.view` (401 signed out, 403 without it):

| Route | Presentation | Shows |
|---|---|---|
| `/admin` | root | Spaces with page counts; recent changes |
| `/admin/spaces/{space}` | push | Pages with Draft / Changed / Live badges; **+** new page |
| `/admin/spaces/{space}/new` | sheet | Kind, path, title, summary |
| `/admin/pages/{id}` | push | State, the page in the editor (saved while people write), facts; preview; menu: details, readers, revisions, unpublish, delete; **Publish**. Clients without the editor get the blocks as a list |
| `/admin/pages/{id}/details` | sheet | Kind, path, title, summary |
| `/admin/pages/{id}/settings` | sheet | Who can read it: everyone, or only the people it is shared with |
| `/admin/pages/{id}/people` | push | The people it is shared with: add by email, remove |
| `/admin/pages/{id}/blocks/{n}`, `/admin/pages/{id}/blocks/new?type=` | sheet | For clients without the editor: one block (Markdown, BUI JSON or fragment path); menu: move up/down, delete |
| `/admin/pages/{id}/preview` | push | The draft as readers would see it |
| `/admin/pages/{id}/revisions`, `/admin/revisions/{id}` | push | Revisions; one revision with **Restore to the draft** |

Actions each need `cms.<action id>` (`cms.admin.page.publish`…; without it an `error` with code
`forbidden`), so a role can allow editing without publishing. Draft writes carry the `version` the editor saw, and another version is an
`error` with code `stale` that reloads the editor):

| Action | Params | Does |
|---|---|---|
| `admin.page.create` | `space`, `kind`, `path`, `title`, `summary` | A draft; opens its editor |
| `admin.page.update` | `id`, `version`, `kind`, `path`, `title`, `summary`, optional `print` (`web`/`a4`), `look`, `file_name` | Edits the draft's details and layout (without `print`, the layout stays) |
| `admin.page.body` | `id`, `version`, `body` | Saves the page's text as the draft (autosave): no toast, the new `version` in `values`. One person's saves within `edit_session_secs` are one recent change |
| `admin.block.save` | `id`, `version`, `index` (−1 = add), `type`, `text` / `json` / `path`; `entry`: `title`, `org`, `place`, `start`, `end`, `body`; `tags`: `label`, `items` (one per line or comma-separated) | Adds or replaces a block |
| `admin.block.move` | `id`, `version`, `index`, `direction` (`up`/`down`) | Moves a block |
| `admin.block.delete` | `id`, `version`, `index` | Removes a block |
| `admin.page.publish` | `id`, `version`, optional `body` | Saves `body` first if it is sent; then a new revision becomes live, unless readers already see it |
| `admin.page.unpublish` | `id` | Readers get 404; revisions are kept |
| `admin.page.delete` | `id` | Deletes the page and its revisions |
| `admin.revision.restore` | `revision`, `version` | Copies a revision into the draft |
| `admin.page.settings` | `id`, `visibility` | Public or restricted, at once (no publish) |
| `admin.share.add` | `id`, `email` | Finds or creates the person through identity and shares the page with them |
| `admin.share.remove` | `id`, `user_id` | Stops sharing with them |

Input the editor can fix is an `invalid` result naming the field (`path`, `title`, `text`, `json`, `email`,
`visibility`, `file_name`, an entry's fields, `items`).

## 5. Showcase content and operations

`cms seed` (`just cms-seed`) loads `cms/server/seed/<space>/<path>.md` (built into the binary: a new file
also needs its row in `SEED` in `cms/server/src/seed.rs`, which a test checks) and publishes it; existing pages are
left alone unless `--overwrite`. A seed file is TOML front matter between `+++` lines (`kind`, `title`,
`summary`) and a Markdown body in which ```` ```bui ```` fences (one component as JSON) and
```` ```fragment ```` fences (a path) become blocks of their own; `{{origin}}` is the public origin. It
holds the site's home, about page and four posts, Baldosa's *What a listing gets you* and its two
fragments plus the `signing-in`, `about-coins` and `report-policy` copy, and Tasks' quick add help
and tip. In production: `platform run cms seed`.

The same command creates the first wording of every message ([23](../../messaging/docs/messaging.md) §5): one
`messaging.copy` document per file in `messaging/server/copy/<template id>.md` (a row in `COPY` in
`seed.rs`, which a test checks against the directory), named `message:<template id>` (`external_ref`) and
owned by nobody. Those files are front matter only, one TOML string per field. After that, editors change
the wording in the admin's **Documents** (filter *Message wording*: **+** new, **Edit** on a document); every
save is a new version that Messaging receives on its internal listener (`[apps.messaging]`).
`--overwrite` saves the files' wording again as the next version.

`cms resend [--document id] [--template t] [--app a]` publishes `document.saved` again for the chosen
documents (`--app`: the templates in `apps.<a>.templates`), for an app that lost events or was rebuilt:
`cms resend --app messaging` after Messaging's database was recreated.

To make someone an editor: `baldosa identity admin grant <email> cms.editor` (locally `just grant <email> cms.editor`).

Every cap is under `[limits.content]` and `[limits.api]` in `cms/server/config/default.toml`
([Limits](../../tiles/docs/limits.md)).

## 6. Running it

`just dev` runs everything; `just cms` only the server (:8084) and the web app (:5175). Through the local
gateway: `http://localhost:8000/c/`, and every app's `/pages/…`. Tests: `just test`, or
`DATABASE_URL=postgres://cms_dev:cms_dev@localhost:55432/baldosa_dev cargo test -p cms` (Postgres through
`sqlx::test`). To try it signed in: `just dev-user you@example.test cms.editor`, then the dev sign-in.

## 7. Page events

Every admin change of a page is published on the CMS's bus in the same transaction ([Bus](../../bus/docs/bus.md) §7):
`cms.page.created`, `cms.page.updated` (details, block edits, a restored revision), `cms.page.published`,
`cms.page.unpublished`, `cms.page.deleted`, keyed by the page id; adding someone to a restricted page is
`cms.page.shared` (the person, the page's URL, who shared it), for Messaging to tell them later. The CMS
subscribes to `identity.user.erased` (`cms.shares-forget-people`) to forget erased people: their shares and documents go, and the clean-up takes their images (ADR-0070). Documents publish their own
([Templates and documents](content-templates.md) §8).

## 8. Open questions

- Publishing content to the public bucket ([ADR-0011](../../docs/adr/0011-bucket-first-public-reads.md)) once traffic
  needs it; today every view reaches the CMS (with strong `ETag`s).
- Scheduled publishing.
- Printing on iOS, and paper sizes other than A4 ([Shared pages and print layout](shared-pages-and-print.md)).
