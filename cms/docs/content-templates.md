# Templates and documents (content from the CMS)

> **Status: built (2026-12-13).** Decision: [ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md). What was
> built differs from the proposal in a few places; [§0](#0-as-built) lists them and wins where the rest of
> this document disagrees. §9 and §10 describe what runs.

**Summary.** Every piece of content on the platform becomes a **CMS document** made from a **template**.
A template is a file in the repository that says which **fields** a document has, how each is
**validated**, how the document is **shown** and how its **form** looks; the CMS generates the BUI screens
and answers the actions, so apps write no content code. People own their documents (a Baldosa ad, a
task's body in Tasks); apps show them through **gateway mounts** (`/content/…`, `content.*`,
`/v1/content/media/…`) and `embed`, and learn what changed through **events** carrying a small
**projection** (an ad's title, tile picture and accent for the wall). Images belong to the CMS through a
shared **`media/` crate** extracted from Baldosa's pipeline. **Every event and background step runs on the
bus**: processing an upload, telling apps about documents, Baldosa rendering its tile sizes, Baldosa's
publisher. A service that is down or failing only delays work, which retries, or dead-letters it for an
admin to replay. Baldosa stops storing and serving listings: a rental points at an ad, and the tile sheet is
the ad's CMS screen. Existing listings and descriptions are not migrated.

## 0. As built

The proposal below was built with these differences (each chosen to ship in one deploy with less to set up and
less to change at once):

| Proposed | Built | Why |
|---|---|---|
| New buckets `cms-public` / `cms-private` and a `cms-cdn` host | The CMS uses Baldosa's buckets under the key prefix `cms/` (`cms/incoming/…`, `cms/masters/{id}.webp`, `cms/i/{id}/{size}.webp`) with Baldosa's R2 token, served by `baldosa-cdn` | No new buckets, token or DNS; `deploy.sh` copies the storage settings ([§0.1](#01-first-deploy)) |
| BUI 1.3 `image_upload.endpoint` (§6.2) | No BUI change: the `cms_content` snippet also rewrites `/<app>/api/v1/media/*` to the CMS's `/v1/mounts/<app>/media/*`, so the island's default endpoint reaches the CMS | Baldosa's own upload routes are gone, so the path was free |
| `media/` owns tables in schema `media` | `media/` is storage and processing only (no SQL): the CMS owns `uploads` and `images` in its own schema | One owner of the rows |
| Baldosa's tables `ads` and `tile_images` | Baldosa keeps `listings` and `images` as the **projection of an ad** (listing id = CMS document id, image id = CMS image id), written only from the bus | Keeps the publisher, chunk documents (`schema: 1`) and their tests unchanged |
| Baldosa's publisher on the bus (`publish.*`, step 2) | Built later, with ADR-0041: `tiles.publish.*` and the subscription `tiles.publisher` replace `publish_jobs` and its loop | One retry, dead-letter and admin model for everything in the background ([Published content](../../tiles/docs/published-content.md)) |
| Topics `document.published` · `hidden` · `unhidden` | `document.saved` (with `hidden` in the payload) and `document.deleted` | Fewer topics; apps compare `version` |
| Tile sheet only from the CMS | The CMS's view first; when it cannot answer, the bucket sheet `l/{listing}/r{rev}…`, then the native sheet | The wall keeps working while the CMS is down |
| Editor content (`owner_id` null, `external_ref`, §3) from the start | Added with Messaging (migration `0004_messaging_copy`, [23](../../messaging/docs/messaging.md) §3): `owner_id` may be null only for `create = "editor"` templates, `external_ref` is unique per template and only editors set it (admin screens, `cms seed`); both are in `document.saved` and `document.deleted`. The first editor template is `messaging.copy` in the unmounted space `messaging` | Built when the first app needed it |
| Admin documents: moderation only | Also **+** new (`/admin/documents/new/{template}`) and **Edit** (`/admin/documents/{id}/edit`) for editor templates, with the generated form; actions `admin.document.create` · `save` | Editor content needs a place to be written |
| `cms admin resend --app <app> [--template t]` | `cms resend [--document id] [--template t] [--app a]` | The CLI has no `admin` group |
| Tasks creates an empty document and opens the CMS's form | Tasks keeps its one-field sheet; `description` is its projection, sent to the CMS through the bus (`todos.task-body.sync`); the task screen embeds the CMS's view | Writing works while the CMS is down; `create = "app"` stays |

### 0.1 First deploy

`platform/deploy.sh config` runs `cms_link_setup` on every deploy: it copies `BALDOSA_STORAGE__*` to
`/etc/baldosa/secrets/cms.toml` (since ADR-0040 `/etc/baldosa/secrets.toml`) as `CMS_STORAGE__*` and generates the shared secrets (`cms.apps.tiles.secret` =
`tiles.cms.secret`, `cms.apps.todos.secret` = `todos.cms.secret`), only where a value is
missing. Baldosa's start-up ran a one-off warm-up, `2026-12-ads-from-the-cms` (recorded in table `warmups`),
that rebuilt every chunk and `world.json` and deleted the dropped listings' documents (`l/`), tile pictures
(`i/`) and uploads; every environment has run it and it was removed with ADR-0041. Migrations drop the old
listings, pictures, uploads and task descriptions (fresh start). Delete `cms_link_setup` once every
environment has run it ([deploy runbook](../../platform/docs/runbooks/deploy.md)).

A missing or development secret never stops a service: the link is off, logged at start-up, and work queued
on the bus waits for it.

---

## 1. Pieces

```mermaid
flowchart LR
    subgraph clients[Clients]
        bw[Baldosa web]
        fw[Tasks web]
    end
    bw -- /tiles/api/v1/ui/screens/content/* · actions content.* · /v1/content/media/* --> gw[Caddy]
    fw -- /todos/api/… the same three --> gw
    bw -- other routes --> gw
    gw -- cms_content mount, forward_auth --> cms[cms :8084]
    gw -- authed_api --> bal[tiles :8080]
    gw -- authed_api --> fin[todos :8083]
    cms -- socket --> cdb[(PostgreSQL baldosa: schema cms, the one bus)]
    cms -- variants --> cpub[(R2 cms-public → cms-cdn)]
    clients -- presigned PUT --> cpriv[(R2 cms-private)]
    cms -- cms.document.* --> obus[(the one bus)]
    obus -- tiles.ads-project, tiles.tile-images-render: GET master --> cms_i
    obus -- tile sizes --> bpub[(R2 baldosa-public → baldosa-cdn)]
    obus -- todos.task-body-project; signed DELETE /internal/documents/{id} --> cms_i[cms internal :8087]
    fin -- signed POST /internal/documents --> cms_i
```

| Piece | What changes |
|---|---|
| `cms/server/templates/*.toml` | New: the templates, compiled in (`include_str!`), loaded and checked at start-up and in tests |
| CMS | Documents, revisions, generated screens and actions, the `media` crate, a bus, an internal listener on `127.0.0.1:8087`; its `cms.document.*` events on the one bus |
| `media/` | New shared crate: Baldosa's `media` module (uploads, processing, variants, accent, cleanup, routes) without Baldosa, its processing as bus handlers |
| Gateway | New snippet `cms_content` per app (§6) |
| BUI 1.3 | `image_upload.endpoint` (§6.2) |
| Baldosa | `ads` projection and its own tile pictures, both from bus subscriptions; rentals point at ads; publisher on the bus; chunk `schema: 2`; listings, uploads and `l/` documents retired (§9) |
| Tasks | Bus subscriptions, `tasks.body_document`, the description shown with `embed` (§10) |

## 2. Templates

A template is one TOML file, `cms/server/templates/<id>.toml`, where `<id>` is `<space>.<name>` (lower-case
words joined by `-`). Every template in the directory is in the binary; a test loads them all, checks every
rule against `[limits.content]`, renders a sample document and its form, and validates the resulting BUI.

### 2.1 Example: a Baldosa ad

```toml
id = "tiles.ad"
space = "tiles"
name = "Ad"                 # shown to people: "New ad", "Edit ad"
plural = "Ads"              # a plain plural: "Your ads", "No ads yet"
description = "What people see when they tap a tile you rent."

[policy]
create = "member"           # member | editor | app   (app: only through the internal API, §8.2)
read = "public"             # public | owner
publish = "on_save"         # on_save: every save is a new live revision | draft: an explicit Publish
max_per_owner = 50          # ≤ limits.content.documents_per_owner

[[fields]]
name = "title"
type = "text"
label = "Title"
required = true
max_len = 60

[[fields]]
name = "images"
type = "images"
label = "Pictures"
help = "The first picture is the tile."
required = true
min_items = 1
max_items = 10

[[fields]]
name = "description"
type = "long_text"
label = "Description"
max_len = 2000

[[fields]]
name = "link_url"
type = "url"
label = "Website"

[[fields]]
name = "contact"
type = "text"
label = "Contact"
max_len = 120

[[fields]]
name = "accent"
type = "colour"
label = "Tile colour"
help = "Leave empty to use the first picture's colour."

[form]
order = ["images", "title", "description", "link_url", "contact", "accent"]

[form.new]
fields = ["images", "title", "link_url"]
title = "Add your picture"
submit_label = "Continue"

[[view]]
node = "hero"               # images[0], 1024 px, accent as placeholder
field = "images"
[[view]]
node = "title"
field = "title"
[[view]]
node = "text"
field = "description"
[[view]]
node = "link"
field = "link_url"
label = "Website"
[[view]]
node = "contact"
field = "contact"
[[view]]
node = "gallery"            # images[1..], 256 px
field = "images"
from = 1
[[view]]
node = "owner"

[projection]                 # what subscribing apps may keep (§8.1)
title = "title"
tile_image = "images[0]"     # image id + accent colour once ready
accent = "accent"
```

`[form.new]` makes the form of a **new** document shorter than the edit form: `fields` (every required one among them),
`title` instead of "New ad" and `submit_label` instead of "Save"; it shows no tips. Baldosa's ad asks for a picture, a title and
a link, and leaves the text, the contact and the colour to *Edit*.

### 2.2 Example: a task's body

```toml
id = "todos.task-body"
space = "todos"
name = "Description"

[policy]
create = "app"              # Tasks creates it for a task (§10)
read = "owner"
publish = "on_save"

[[fields]]
name = "body"
type = "markdown"
label = "Description"
max_len = 20000

[[view]]
node = "markdown"
field = "body"

[projection]
text = "plain(body)"        # plain text, capped at limits.content.projection_text_chars, for search
```

A free-form template for tasks later is another file (say `todos.task-rich`, one field of type `blocks`:
the page block model of [CMS §3](cms.md#3-content-model) with images); Tasks only changes which template
it asks for.

### 2.3 Field types and rules

| Type | Value | Rules | BUI input | Notes |
|---|---|---|---|---|
| `text` | string, one line | `required`, `min_len`, `max_len`, `pattern` + `pattern_message` | `text_field` | Trimmed; control characters refused |
| `long_text` | string, plain paragraphs | as `text` | `text_area` (`lines`) | Shown as paragraphs, no markup |
| `markdown` | string | as `text` | the `editor` island ([The editor](../../bui/docs/editor.md)), else `text_area` | Converted on the server like a page's Markdown block; links follow the same rules |
| `url` | `https://…` | `required` | `text_field` keyboard `url`; people type `example.org`, the server stores `https://example.org` | Opened untrusted unless on `public_origin` |
| `email` | address | `required` | `text_field` keyboard `email` | Shown as `mailto:` |
| `colour` | `#RRGGBB` (upper case) | `required` | `colour_picker` island | |
| `choice` | one of `options` | `required` | `choice` (`style`) | `options = [{value, label}]` in the file |
| `number` | integer | `required`, `min`, `max`, `step` | `stepper` | Integers only (money is never a template field) |
| `boolean` | bool | — | `toggle` | |
| `image` | one image id | `required` | `image_upload` (`max = 1`) | Must be the owner's image, not failed (§7) |
| `images` | ordered image ids | `required`, `min_items`, `max_items` | `image_upload` | Order kept; first is the "main" image |
| `blocks` *(later)* | page blocks | as pages | block editor screens | For free-form templates |

Every cap a template sets must be within `[limits.content]` (a start-up error otherwise); a field without a
`max_len` gets the limit's default. Rules are data: no expressions and no rules across fields.

### 2.4 View nodes

The view is an ordered list; each node turns one field (or the document's facts) into BUI core components.
An empty optional field draws nothing.

| Node | Field types | Becomes |
|---|---|---|
| `hero` | `image`, `images` | `image` 1024 px, square, `alt` = title, placeholder = the image's accent |
| `gallery` | `images` | The items from `from`, 256 px, in a wrapping stack |
| `title` | `text` | `text` style `title` |
| `text` | `text`, `long_text` | `text` style `body` per paragraph |
| `markdown` | `markdown` | As a page's Markdown block |
| `link` | `url` | `button` with `open_url` (untrusted unless our own host; `utm_source=baldosa` is added unless the link has one), `label` from the node |
| `contact` | `text`, `email` | `mailto:` link when it is an address, else text |
| `facts` | any scalar | One `key_value` of `fields = [...]` with their labels |
| `owner` | — | The owner's `avatar` and display name |
| `fragment` | — | An editor fragment of the template's space by `path`, as in pages |
| `divider` | — | `divider` |

### 2.5 Evolving a template

Changes must keep every stored document valid: add optional fields, relax rules, reorder the form or view,
change labels. Anything else (a new required field, a tighter cap, a type change, a removed field) is a new
template id; the old one stays (create policy `none`) until its documents are gone. A test compares each
template with the copy committed in `cms/server/templates/.released/` and fails on a breaking change.

## 3. Documents

```sql
CREATE TABLE documents (
  id            uuid PRIMARY KEY,                    -- v7
  template      text NOT NULL,                       -- 'tiles.ad'
  space         text NOT NULL REFERENCES spaces (name),
  owner_id      uuid,                                -- a platform user id; null: editor content
  external_ref  text,                                -- set by the creating app: 'task:<uuid>'
  fields        jsonb NOT NULL,                      -- the draft, valid for the template
  version       int  NOT NULL DEFAULT 1,             -- optimistic concurrency, as pages
  live_revision int,                                 -- null: never published or unpublished
  moderation    text NOT NULL DEFAULT 'visible' CHECK (moderation IN ('visible', 'hidden')),
  created_at    timestamptz NOT NULL DEFAULT now(),
  updated_at    timestamptz NOT NULL DEFAULT now(),
  UNIQUE (template, external_ref)
);
CREATE TABLE document_revisions (
  document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
  rev         int  NOT NULL,
  fields      jsonb NOT NULL,
  created_by  uuid,
  created_at  timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (document_id, rev)
);
CREATE TABLE document_images (                       -- which images a document's draft or revisions use
  document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
  image_id    uuid NOT NULL,                         -- media.images
  PRIMARY KEY (document_id, image_id)
);
```

- **Life:** created (draft) → saved → live revision `n` (on save, or on Publish for `draft` templates) →
  hidden by an editor (readers get 404, the owner sees "Hidden by a moderator") → deleted (by the owner, an
  editor, or the creating app; revisions go with it, images are left to media cleanup).
- **Who reads.** `public`: anyone, live revision only. `owner`: only `X-Auth-User-Id = owner_id`. In both,
  the owner also sees the draft and its state on the edit screen. Editors with `cms.admin.view` see everything
  in the admin. Not found and not allowed are the same 404.
- **People.** The `owner` node names the owner from the CMS's `people` cache (identity's events and the
  owner's own writes; [ADR-0037](../../docs/adr/0037-no-app-users-tables.md)); the CMS keeps no users table.

## 4. Validation

One function, `templates::validate(template, input) -> Result<Fields, FieldErrors>`, used by every write
(member actions, the internal API, seeds). It trims, checks types and rules, normalises (`#rrggbb` → upper
case), and checks images: each id is a `media.images` row uploaded by the document's owner (or an editor
for editor content) and not `failed`. Errors name the field and are sentences to show as they are.

The generated form carries the same rules as BUI input constraints (`required`, `min_len`, `max_len`,
`pattern`, `image_upload.min/max`), so clients catch most mistakes; the server never relies on that.
`invalid` results use field names as input names; an image problem goes to the `images` field.

## 5. Generated screens and actions

Routes as the host app sees them (through its mount, §6); the CMS's own app shows the same screens at
`/c/content/…` (the "standalone" view, not linked from apps).

| Route | Presentation | Shows | Who |
|---|---|---|---|
| `/content/documents/{id}` | push | The view of the live revision; refresh keys `document:{id}` | `read` policy |
| `/content/documents/{id}/edit` | sheet | The form with the draft; menu: delete; for `draft` templates a Publish button and a "Changed" badge | Owner |
| `/content/new/{template}` | sheet | An empty form | `create = member` |
| `/content/mine/{template}` | push | The caller's documents of a template: title, main image, state badges; **+** new | Signed in |
| `/content/pick/{template}?then=` | sheet | The same list as choices; choosing one runs the host action named in `then` with `document` = id (§9.4) | Signed in |

| Action | Params | Does |
|---|---|---|
| `content.document.create` | `template`, the fields | Validates, creates, publishes if `on_save`; `ok` with `then: replace` the view, invalidates `content:mine:{template}` |
| `content.document.save` | `id`, `version`, the fields | Validates, new draft version (`stale` on a version mismatch), publishes if `on_save`; invalidates `document:{id}` |
| `content.document.publish` | `id`, `version` | For `draft` templates |
| `content.document.delete` | `id` | Owner only (an app-created document only through the app, §8.2) |
| `admin.document.hide` · `unhide` · `delete` | `id` | Editors (`cms.admin.document.*`), for moderation |
| `admin.document.create` | `template`, `external_ref`, the fields | Editors, `create = editor` templates: a document owned by nobody (as built, [§0](#0-as-built)) |
| `admin.document.save` | `id`, `version`, the fields | Editors, `create = editor` templates (`stale` on a version mismatch) |

Permissions ([ADR-0023](../../docs/adr/0023-permissions-per-action.md)): `cms.content.document.<verb>`; the `member` role
gains `cms.content.*`. Template policies are checked after the permission.

The admin gets **Documents**: per space and template, newest first, with state, owner and a search by title;
one document with its revisions, hide / unhide / delete; reports stay in the app that received them (§9.6).

## 6. Mounts

### 6.1 Gateway

```caddy
# A host app's content (ADR-0029): screens under /content/, actions content.*, and the media endpoints,
# answered by the CMS with the host's sign-in. Import before the app's authed_api.
#   import cms_content <app path> <app id> <identity internal> <cms upstream>
(cms_content) {
	@content path {args[0]}/api/v1/ui/screens/content/* {args[0]}/api/v1/ui/actions/content.* {args[0]}/api/v1/content/media/*
	handle @content {
		forward_auth {args[2]} { uri /verify?app={args[1]} copy_headers X-Auth-User-Id … X-Auth-Permissions }
		uri replace {args[0]}/api/ /v1/mounts/{args[1]}/ 1
		reverse_proxy {args[3]}
	}
}
```

| Host request | CMS route |
|---|---|
| `/tiles/api/v1/ui/screens/content/documents/{id}` | `/v1/mounts/tiles/v1/ui/screens/content/documents/{id}` |
| `/tiles/api/v1/ui/actions/content.document.save` | `/v1/mounts/tiles/v1/ui/actions/content.document.save` |
| `/tiles/api/v1/content/media/uploads` | `/v1/mounts/tiles/v1/content/media/uploads` |

A mounted request only reaches documents and templates of the app's own space; the screen's `route` is the
host's (`/content/…`), so links, history and refresh keys stay in the host app. `/content/`, `content.*` and
`/v1/content/` are reserved in every app that imports `cms_content`. The existing `cms_pages` snippet stays.

### 6.2 Uploads through a mount (BUI 1.3)

> **As built:** not needed; the `cms_content` snippet routes `/<app>/api/v1/media/*` to the CMS ([§0](#0-as-built)).

The `image_upload` island gains `endpoint` (a path on the same API, default `/v1/media`). Generated forms set
`/v1/content/media`, so a form inside Baldosa uploads through Baldosa's mount to the CMS. Clients older than
1.3 get the field's fallback ("Update the app to add pictures") and the rest of the form.

## 7. Media

The crate `media/` is Baldosa's pipeline ([Media pipeline](../../media/docs/media-pipeline.md)) made app-agnostic:
tables `uploads` and `images` in schema `media` of the using app's database (`media::migrate`), the upload
routes, processing, the accent colour, cleanup, and a `Storage` trait over the S3 API. What it does not know:
listings, documents, publishing. The app tells it when an image is in use (`media::references`); it tells the
app what happened through bus messages. It also exports the pure parts (decode, orient, crop, resize, encode,
accent) for apps that render their own sizes from a master (Baldosa, §9.2).

| | Today (Baldosa) | Proposed (CMS) |
|---|---|---|
| Private bucket | `baldosa-private` | `cms-private`: `incoming/`, `originals/`, and `masters/{id}.webp` (the cropped square, lossless, at most 2048 px) |
| Public bucket / CDN | `baldosa-public` / `cdn.baldosa.app` | `cms-public` / `cms-cdn.baldosa.app`, for the CMS's own screens |
| Variants | `i/{id}/{64,256,1024}.webp` | the same keys |
| Caps | `[limits.images]` | the same section, in the CMS's config |

### 7.1 Processing on the bus

The worker's claim loop and `status = 'processing'` polling are replaced by messages on the CMS's bus. Each
step is idempotent (fixed keys, state checks), so a retry or a replay is always safe.

| Step | Message | Subscription (local unless noted) | Does |
|---|---|---|---|
| Upload completed | `cms.media.image.submitted` `{image_id}`, dedup `submitted:{image_id}`, published in the `complete` request's transaction | `media.process` | Validate, orient, crop, write the master and the variants, accent; mark `ready` and publish `media.image.ready` in the same transaction. A bad file is `Fatal` (no retry): mark `failed`, publish `media.image.failed`. A storage error is `Retry` |
| Image settled | `media.image.ready` · `media.image.failed` | `documents.image-settled` | Republish each document whose live revision uses the image (§8.1) |
| Daily cleanup | schedule `media-cleanup` | `cms.media.cleanup` | Abandoned uploads, unused images, superseded variants ([Media §6](../../media/docs/media-pipeline.md#6-cleanup)) |
| Moderation | `media.image.withdraw` | `media.withdraw` | Delete an image's public objects (hidden or deleted document) |

Processing does its storage work before the database writes of the same delivery, and a delivery must finish
within `[bus] handler_timeout_secs` (set above the slowest image, about 30 s). The `image_upload` island's
polling (`GET …/media/images/{id}`) is unchanged; it reads the row the handler
writes. A document may be saved while a picture is still processing; the view shows the accent placeholder
until it is ready. A failed main image keeps the document live without a tile picture (Baldosa keeps the tile
off the wall, as today).

## 8. Events and the internal API

### 8.1 Events (CMS → apps)

On every change the CMS publishes a `cms.document.*` message on the one bus (ADR-0034) in the same
transaction (key = document id, so each document's events stay in order). An app that shows a template
subscribes to `cms.document.*` itself (Baldosa `tiles.ads-project`, Tasks `todos.task-body-project`,
messaging `messaging.copy-check`), skips other templates and does its work in the delivery's
transaction, with its own retries. The CMS knows nothing of who listens; there is no signing and no
re-publishing.

As designed (the built topics are `cms.document.saved`, with `hidden` in the payload, and
`cms.document.deleted`; §0):

| Topic | When |
|---|---|
| `document.published` | A new live revision, or an image of it became ready / failed |
| `document.hidden` · `document.unhidden` | Moderation |
| `document.deleted` | Deleted by anyone |

```json
{ "message_id": "uuid", "topic": "document.published",
  "payload": { "document_id": "uuid", "template": "tiles.ad", "owner_id": "uuid", "rev": 4,
               "external_ref": null, "visible": true,
               "projection": { "title": "Ehsan's bakery",
                               "tile_image": { "id": "uuid", "status": "ready", "sha256": "…", "accent": "#3B82F6" },
                               "accent": null } } }
```

Handlers upsert by `document_id` and ignore a payload whose `(rev, message time)` is older than what they
hold. Only the projection's values ever leave the CMS.

### 8.2 Internal API (apps → CMS, `127.0.0.1:8087`, signed)

| Request | Called from | Does |
|---|---|---|
| `POST /internal/documents` `{template, owner_id, external_ref}` | An action of Tasks (synchronous: the person waits for the form) | For `create = app` templates of the app's space: creates an empty draft, idempotent on `(template, external_ref)`; returns `{id}` |
| `GET /internal/documents/{id}` | A Baldosa action (synchronous read) | State and projection (when an event has not arrived yet) |
| `GET /internal/media/images/{id}/master` | Baldosa's `tiles.tile-images.render` (bus) | The cropped square master (WebP, lossless), for images used by a document of a template the app subscribes to |
| `DELETE /internal/documents/{id}` | Tasks' `cms.delete-body` (bus, remote) | For documents the app created; a missing document is `200` |

Writes from apps to the CMS go through the app's bus (a remote subscription), except a create the person is
waiting for, which is idempotent and simply retried by the person.

### 8.3 Failures and recovery

| What fails | What happens | Recovery |
|---|---|---|
| Baldosa or Tasks is down, or its handler fails | Its subscription's deliveries wait or retry with back-off; documents keep being saved | Automatic when it is back; after its attempts the delivery is dead: replay it in the bus admin |
| The CMS is down | Mounted screens fail (embeds show their fallback, the tile sheet shows the native sheet from the chunk); `tiles.tile-images.render` and `cms.delete-body` retry | Automatic |
| A bucket is unreachable | `media.process`, `tiles.tile-images.render` or a `publish.*` delivery retries | Automatic |
| A bad image | `media.process` fails it at once (`Fatal`): image `failed`, the form says why | The owner uploads another |
| A handler bug | Deliveries go dead after their attempts; others keep flowing (ordering is per document) | Fix, deploy, replay the dead deliveries |
| Lost state in an app (restore from backup) | — | `cms resend --app <app> [--template t]` (as built) publishes `document.saved` again for every live document (new messages, so apps re-apply them); Baldosa then re-renders missing tile pictures and `baldosa tiles admin publish --all` |

Config: CMS `[apps.<id>] secret = "…"` (env `cms.apps.todos.secret`) and `templates`; apps `[cms] internal_url = "http://127.0.0.1:8087"`, `secret`. Local dev secrets
`dev-<app>-cms-secret`.

## 9. Baldosa

### 9.1 Data (as built)

A **listing is Baldosa's projection of an ad**: `listings.id` is the CMS document id, `images.id` the CMS
image id of its tile picture (position 0 of `listing_images`). Rows are written only by bus handlers
(`tiles::ads`); nothing in Baldosa edits a listing's content. Migration `0026_ads_from_the_cms.sql`:

- drops every listing, picture and upload (fresh start); rentals stay, empty until their renter attaches an ad;
- drops `uploads`, `images.upload_id` and the image worker's trigger;
- adds `listings.cms_version` (the CMS version last applied; older events are ignored) and
  `listings.cms_hidden` (hidden by the CMS's moderators: `moderation = 'hidden'` while set);
- adds `warmups` (one-off start-up tasks, [§0.1](#01-first-deploy)).

Retired: the upload routes (`/v1/media/*` now reach the CMS), the image worker, the listing editor
(`/listing/edit`) and `listing.save`. Kept: the publisher, chunk documents (`schema: 1`), `l/` tile sheets
(now the fallback, §9.3), reports and Baldosa's own moderation.

### 9.2 Events and tile pictures (Baldosa's bus)

```text
CMS ── cms.document.* on the one bus ──▶ subscription tiles.ads-project
  cms.document.saved   ──▶ ads-project        upsert the listing (newer version, owner unchanged, tile
                                              picture ready), queue tile-images.render for a new picture,
                                              outbox: listing edited / hidden / unhidden
  cms.document.deleted ──▶ ads-project        take it off the wall, detach its rental, delete it
  tile-images.render   ──▶ tile-images-render GET /internal/media/images/{id}/master, render 64/256/1024 px
                                              with the media crate, PUT i/{id}/{size}.webp, mark ready,
                                              outbox image_ready (a CMS 404 fails the picture); asked for
                                              when a picture is new or comes back after moderation purged
                                              it, retried and dead-lettered by the bus (ADR-0041)
```

The listener accepts and publishes only, so it cannot fail half-way; the work is in subscriptions with
their own retries (the admin site's Bus section). With no `[cms] secret` (or a `dev-` one in production) the link is off:
nothing listens for events and the subscriptions are not declared.

### 9.3 The wall and the tile sheet

The wall is unchanged: chunks list a listing's title, accent and tile picture once the picture is ready. Tapping
an occupied tile, the web client loads the **ad's view from the CMS**, `GET /v1/ui/screens/content/documents/{listing}`
through Baldosa's mount, shown as the tile's sheet (`id: tile`, `route: /tile/{x}/{y}`, keys
`tile:{x}:{y}`, `listing:{id}` plus the CMS's), and merges `/tile/{x}/{y}/actions` (a part's toolbar item
going where one of the sheet's already goes is dropped, so the owner sees one *Edit ad*). When the CMS cannot
answer, the published `l/{listing}/r{rev}.bui-1.json` is shown, and when that is missing, the native sheet
from the chunk tile.

### 9.4 Flows

- **Buy a tile.** `rental.create` without a listing navigates to the CMS's picker,
  `/content/pick/tiles.ad?then=rental.attach_ad&rental_id={rental}`, which lists the member's ads and
  offers *New ad* (straight to the new-ad form when they have none); the new ad's form runs the same `then` once it is saved.
- **A first tile.** Someone who never had a tile makes the ad first: the new-ad form runs `rental.choose_ad` with the
  tile's `x` and `y`, and buying comes after ([Coins §6.2](../../tiles/docs/coins-and-rentals.md#62-the-first-tile)).
- **Attach.** `rental.attach_ad {rental_id, document_id}` (permission `tiles.rental.attach_ad`): when
  the listing is not here yet (the event is still on its way), it reads `GET /internal/documents/{id}`
  and projects it first; then `listings::attach` as the old save did (one ad on one paid tile at a time).
- **Edit.** The rent screen's *Edit your ad*, *My tiles*' archived ads and the tile sheet's *Edit ad* open
  `/content/documents/{id}/edit`; *Show another ad* opens the picker. *My tiles* links *My ads*
  (`/content/mine/tiles.ad`).

### 9.5 Read-your-own-writes

The CMS's action result refreshes its own screens at once; the wall follows when the event has been projected
and the tile picture rendered (seconds). `rental.attach_ad` returns `published` versions as the old save did.

### 9.6 Moderation

Reports stay in Baldosa. Baldosa's admin *Hide* sets `moderation`; the CMS's moderators hide a document for
every app (`cms_hidden`). Either takes the tile off the wall and purges its picture; a picture that comes back
is rendered again from the CMS's master (`tile-images.render`, queued when it comes back).

## 10. Tasks (as built)

- Migration `0002_task_bodies_in_the_cms.sql`: drops every description (fresh start); adds
  `tasks.body_document` (the CMS document, once created), `tasks.body_version` and `tasks.body_pending`
  (edited here, not in the CMS yet). Migration `0004_task_bodies_on_the_bus.sql` (ADR-0041) drops the
  `cms_deletions` queue and its trigger.
- **Write.** The *Description* sheet is unchanged. `todos.task.update` with a description keeps the text as
  the projection, sets `body_pending` and publishes `todos.task-body.sync` in the same transaction. The
  subscription `task-body-sync` creates (`POST /internal/documents`, template `todos.task-body`, owner
  the task's), updates (`PUT`) or, for an empty description, deletes the document, then clears
  `body_pending`, all while holding the task's row.
- **Show.** While the description is in the CMS, the task screen `embed`s `/content/documents/{id}` (through
  Tasks' mount), with the text as the fallback; while an edit is on its way, the text.
- **From the CMS.** Tasks' subscription `task-body-project` (`cms.document.*` on the one bus) writes the projection's `body` (newer version only, never over a pending edit) or
  clears a deleted document.
- **Delete.** Deleting a task, a section or a project publishes `todos.task-body.delete` for every body
  of a task the deletion removed (cascades included: the owner's bodies before and after are compared),
  in the same transaction; the subscription `task-body-delete` deletes the document in the CMS (a missing
  one counts as deleted).
- **Failures** are the bus's: a sync or a delete that keeps failing is dead in the Bus admin section and
  replayed there; nothing sweeps or re-queues by itself.
- **Search** keeps matching `description`.

## 11. Limits (as built: the CMS's `[limits.documents]`)

| Key | Default | Caps |
|---|---|---|
| `documents_per_owner` | 200 | Per template, across a person's documents (a template's `max_per_owner` may lower it) |
| `field_text_chars` | 5 000 | Upper bound of `text` / `long_text` |
| `field_markdown_chars` | 50 000 | Upper bound of a `markdown` field |
| `field_items` | 20 | Upper bound of `max_items` |
| `fields_per_template` | 40 | |
| `document_bytes` | 131 072 | Serialised fields of one document |
| `revisions_kept` | 20 | Older revisions are pruned |
| `projection_text_chars` | 20 000 | `plain(…)` projections |
| `list_page_size` | 50 | Rows per page of *mine* and the picker |
| `signature_tolerance_secs` | 300 | Signed internal requests |

The CMS also has `[limits.images]` (as Baldosa's were). Baldosa has `[limits.cms]` (`request_timeout_secs`,
`master_bytes`) and Tasks `[limits.cms]` (`request_timeout_secs`); see
[Limits](../../tiles/docs/limits.md).

## 12. Build order

All steps are built (step 2 with ADR-0041), and the production step is automatic ([§0.1](#01-first-deploy)). Since ADR-0034 (2026-12-18) the `deliver.<app>`
subscriptions and the apps' internal listeners for CMS events named below are gone: apps subscribe to
`cms.document.*` on the one bus.


1. **`media/` crate** out of Baldosa with processing on the bus (`cms.media.image.submitted` → `media.process`)
   and cleanup as a bus schedule; Baldosa uses it unchanged otherwise (tests stay green).
2. **Baldosa's publisher on the bus** (`publish.*` instead of `publish_jobs`), same documents and order.
3. **CMS documents:** templates, validation, generated screens and actions, mounts (`cms_content`, BUI 1.3
   `endpoint`), media in the CMS with its buckets and masters, internal API, the bus with `deliver.<app>`
   subscriptions, `cms resend`, admin documents. Templates `tiles.ad` and `todos.task-body` (and,
   with Messaging, `messaging.copy`).
4. **Tasks:** its bus, body documents, internal listener, search projection, `cms.delete-body`.
5. **Baldosa:** internal listener for CMS events, `ads.project`, `tiles.tile-images.render`, the attach flow, chunk
   `schema: 2`, the tile sheet from the mount; retire listings and uploads; `publish --all`.
6. **Production:** buckets and CDN host, secrets, gateway, deploy order (CMS before the apps), runbook.

## 13. Open questions

- Publishing public documents to a bucket (`cms-public/d/{id}/r{rev}.bui-1.json`) so tile taps stay on the
  CDN, like [ADR-0011](../../docs/adr/0011-bucket-first-public-reads.md). Proposed: after the switch, if traffic needs it.
- Should hiding a tile in Baldosa's admin also hide the ad everywhere (one click, an internal call), or stay
  two steps (proposed)?
- A person suspended by Baldosa keeps their CMS documents (only their tiles go); should identity-level
  suspension hide everything they wrote?
- Templates edited in the admin later: the file format is the storage format, so the step is versioning and
  an editor, not a new model.
- Moving pages and fragments onto templates (`cms.page`, `cms.post` with a `blocks` field) to have one model.
