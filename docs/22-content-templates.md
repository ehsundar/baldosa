# 22 · Templates and documents (content from the CMS)

> **Status: proposed (2026-12-13), not built.** Decision: [ADR-0029](adr/0029-cms-templates-and-documents.md).
> Until it is built, [CMS](18-cms.md), [Published content](13-published-content.md),
> [Media pipeline](08-media-pipeline.md) and [Finexito](17-finexito.md) describe what runs.

**Summary.** Every piece of content on the platform becomes a **CMS document** made from a **template**.
A template is a file in the repository that says which **fields** a document has, how each is
**validated**, how the document is **shown** and how its **form** looks; the CMS generates the BUI screens
and answers the actions, so apps write no content code. People own their documents (a Baldosa ad, a
Finexito task's body); apps show them through **gateway mounts** (`/content/…`, `content.*`,
`/v1/content/media/…`) and `embed`, and learn what changed through **events** carrying a small
**projection** (an ad's title, tile picture and accent for the wall). Images belong to the CMS through a
shared **`media/` crate** extracted from Baldosa's pipeline. **Every event and background step runs on the
bus**: processing an upload, telling apps about documents, Baldosa rendering its tile sizes, Baldosa's
publisher. A service that is down or failing only delays work, which retries, or dead-letters it for an
admin to replay. Baldosa stops storing and serving listings: a rental points at an ad, and the tile sheet is
the ad's CMS screen. Existing listings and descriptions are not migrated.

---

## 1. Pieces

```mermaid
flowchart LR
    subgraph clients[Clients]
        bw[Baldosa web]
        fw[Finexito web]
    end
    bw -- /baldosa/api/v1/ui/screens/content/* · actions content.* · /v1/content/media/* --> gw[Caddy]
    fw -- /finexito/api/… the same three --> gw
    bw -- other routes --> gw
    gw -- cms_content mount, forward_auth --> cms[cms :8084]
    gw -- authed_api --> bal[baldosa :8080]
    gw -- authed_api --> fin[finexito :8083]
    cms -- socket --> cdb[(PostgreSQL cms: documents, media, bus)]
    cms -- variants --> cpub[(R2 cms-public → cms-cdn)]
    clients -- presigned PUT --> cpriv[(R2 cms-private)]
    cms -- cms bus: signed POST /internal/cms/events --> bal_i[baldosa internal :8090]
    cms -- cms bus: signed POST /internal/cms/events --> fin_i[finexito internal :8091]
    bal_i -- re-publish --> bbus[(baldosa bus)]
    bbus -- tile-images.render: GET master --> cms_i
    bbus -- tile sizes --> bpub[(R2 baldosa-public → baldosa-cdn)]
    fin_i -- re-publish --> fbus[(finexito bus)]
    fbus -- signed DELETE /internal/documents/{id} --> cms_i[cms internal :8087]
    fin -- signed POST /internal/documents --> cms_i
```

| Piece | What changes |
|---|---|
| `cms/server/templates/*.toml` | New: the templates, compiled in (`include_str!`), loaded and checked at start-up and in tests |
| CMS | Documents, revisions, generated screens and actions, the `media` crate, a bus, an internal listener on `127.0.0.1:8087`, remote subscriptions that deliver to apps |
| `media/` | New shared crate: Baldosa's `media` module (uploads, processing, variants, accent, cleanup, routes) without Baldosa, its processing as bus handlers |
| Gateway | New snippet `cms_content` per app (§6) |
| BUI 1.3 | `image_upload.endpoint` (§6.2) |
| Baldosa | `ads` projection and its own tile pictures, both from bus subscriptions; rentals point at ads; publisher on the bus; chunk `schema: 2`; listings, uploads and `l/` documents retired (§9) |
| Finexito | A bus, `tasks.body_document`, an internal listener for events, the description shown with `embed` (§10) |

## 2. Templates

A template is one TOML file, `cms/server/templates/<id>.toml`, where `<id>` is `<space>.<name>` (lower-case
words joined by `-`). Every template in the directory is in the binary; a test loads them all, checks every
rule against `[limits.content]`, renders a sample document and its form, and validates the resulting BUI.

### 2.1 Example: a Baldosa ad

```toml
id = "baldosa.ad"
space = "baldosa"
name = "Ad"                 # shown to people: "New ad", "Your ads"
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
preview = { island = "tile_preview", image = "images", title = "title", accent = "accent" }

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

### 2.2 Example: a Finexito task body

```toml
id = "finexito.task-body"
space = "finexito"
name = "Description"

[policy]
create = "app"              # Finexito creates it for a task (§10)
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

A free-form template for tasks later is another file (say `finexito.task-rich`, one field of type `blocks`:
the page block model of [CMS §3](18-cms.md#3-content-model) with images); Finexito only changes which template
it asks for.

### 2.3 Field types and rules

| Type | Value | Rules | BUI input | Notes |
|---|---|---|---|---|
| `text` | string, one line | `required`, `min_len`, `max_len`, `pattern` + `pattern_message` | `text_field` | Trimmed; control characters refused |
| `long_text` | string, plain paragraphs | as `text` | `text_area` (`lines`) | Shown as paragraphs, no markup |
| `markdown` | string | as `text` | `text_area` | Converted on the server like a page's Markdown block; links follow the same rules |
| `url` | `https://…` | `required` | `text_field` keyboard `url`, pattern `^https://` | Opened untrusted unless on `public_origin` |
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
| `link` | `url` | `button` with `open_url` (untrusted unless our own host), `label` from the node |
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
  template      text NOT NULL,                       -- 'baldosa.ad'
  space         text NOT NULL REFERENCES spaces (name),
  owner_id      uuid REFERENCES users (id),          -- null: editor content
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
  created_by  uuid REFERENCES users (id),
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
- **Users.** The CMS's `users` gain `display_name` and `avatar`, refreshed from the gateway headers on every
  signed-in request (the `owner` node needs them).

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
`/cms/content/…` (the "standalone" view, not linked from apps).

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

Permissions ([ADR-0023](adr/0023-permissions-per-action.md)): `cms.content.document.<verb>`; the `member` role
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
| `/baldosa/api/v1/ui/screens/content/documents/{id}` | `/v1/mounts/baldosa/v1/ui/screens/content/documents/{id}` |
| `/baldosa/api/v1/ui/actions/content.document.save` | `/v1/mounts/baldosa/v1/ui/actions/content.document.save` |
| `/baldosa/api/v1/content/media/uploads` | `/v1/mounts/baldosa/v1/content/media/uploads` |

A mounted request only reaches documents and templates of the app's own space; the screen's `route` is the
host's (`/content/…`), so links, history and refresh keys stay in the host app. `/content/`, `content.*` and
`/v1/content/` are reserved in every app that imports `cms_content`. The existing `cms_pages` snippet stays.

### 6.2 Uploads through a mount (BUI 1.3)

The `image_upload` island gains `endpoint` (a path on the same API, default `/v1/media`). Generated forms set
`/v1/content/media`, so a form inside Baldosa uploads through Baldosa's mount to the CMS. Clients older than
1.3 get the field's fallback ("Update the app to add pictures") and the rest of the form.

## 7. Media

The crate `media/` is Baldosa's pipeline ([Media pipeline](08-media-pipeline.md)) made app-agnostic:
tables `uploads` and `images` in schema `media` of the using app's database (`media::migrate`), the upload
routes, processing, the accent colour, cleanup, and a `Storage` trait over the S3 API. What it does not know:
listings, documents, publishing. The app tells it when an image is in use (`media::references`); it tells the
app what happened through bus messages. It also exports the pure parts (decode, orient, crop, resize, encode,
accent) for apps that render their own sizes from a master (Baldosa, §9.2).

| | Today (Baldosa) | Proposed (CMS) |
|---|---|---|
| Private bucket | `baldosa-private` | `cms-private`: `incoming/`, `originals/`, and `masters/{id}.webp` (the cropped square, lossless, at most 2048 px) |
| Public bucket / CDN | `baldosa-public` / `baldosa-cdn.ehsandar.dev` | `cms-public` / `cms-cdn.ehsandar.dev`, for the CMS's own screens |
| Variants | `i/{id}/{64,256,1024}.webp` | the same keys |
| Caps | `[limits.images]` | the same section, in the CMS's config |

### 7.1 Processing on the bus

The worker's claim loop and `status = 'processing'` polling are replaced by messages on the CMS's bus. Each
step is idempotent (fixed keys, state checks), so a retry or a replay is always safe.

| Step | Message | Subscription (local unless noted) | Does |
|---|---|---|---|
| Upload completed | `media.image.submitted` `{image_id}`, dedup `submitted:{image_id}`, published in the `complete` request's transaction | `media.process` | Validate, orient, crop, write the master and the variants, accent; mark `ready` and publish `media.image.ready` in the same transaction. A bad file is `Fatal` (no retry): mark `failed`, publish `media.image.failed`. A storage error is `Retry` |
| Image settled | `media.image.ready` · `media.image.failed` | `documents.image-settled` | Republish each document whose live revision uses the image (§8.1) |
| Daily cleanup | schedule `media-cleanup` | `media.cleanup` | Abandoned uploads, unused images, superseded variants ([Media §6](08-media-pipeline.md#6-cleanup)) |
| Moderation | `media.image.withdraw` | `media.withdraw` | Delete an image's public objects (hidden or deleted document) |

Processing does its storage work before the database writes of the same delivery, and a delivery must finish
within `[bus] handler_timeout_secs` (set above the slowest image, about 30 s). The `image_upload` island's
polling (`GET …/media/images/{id}`) is unchanged; it reads the row the handler
writes. A document may be saved while a picture is still processing; the view shows the accent placeholder
until it is ready. A failed main image keeps the document live without a tile picture (Baldosa keeps the tile
off the wall, as today).

## 8. Events and the internal API

### 8.1 Events (CMS → apps)

On every change the CMS publishes a `document.*` message on its bus in the same transaction (key = document
id, so each document's events stay in order). Each app in `[subscribers.<app>] templates = ["baldosa.ad"]` has
a remote subscription, `deliver.<app>`, that skips other templates and POSTs the message, signed, to
`{internal_url}/events` with `Idempotency-Key` = the message id, retrying with back-off (5 s up to 1 h, 30
attempts) before it is dead. The signing is the store's ([20a](20-store-contract.md#signing-both-directions))
with headers `Cms-App` and `Cms-Signature`; the HMAC code moves to a small shared module both use.

**Receiving.** An app's `/internal/cms/events` checks the signature, publishes the message unchanged on **its
own bus** as `cms.<topic>` (`cms.document.published`), dedup `cms:<message id>`, and answers `200`. It does
nothing else, so it cannot fail half-way; all the work is local subscriptions with their own retries.

| Topic | When |
|---|---|
| `document.published` | A new live revision, or an image of it became ready / failed |
| `document.hidden` · `document.unhidden` | Moderation |
| `document.deleted` | Deleted by anyone |

```json
{ "message_id": "uuid", "topic": "document.published",
  "payload": { "document_id": "uuid", "template": "baldosa.ad", "owner_id": "uuid", "rev": 4,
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
| `POST /internal/documents` `{template, owner_id, external_ref}` | A Finexito action (synchronous: the person waits for the form) | For `create = app` templates of the app's space: creates an empty draft, idempotent on `(template, external_ref)`; returns `{id}` |
| `GET /internal/documents/{id}` | A Baldosa action (synchronous read) | State and projection (when an event has not arrived yet) |
| `GET /internal/media/images/{id}/master` | Baldosa's `tile-images.render` (bus) | The cropped square master (WebP, lossless), for images used by a document of a template the app subscribes to |
| `DELETE /internal/documents/{id}` | Finexito's `cms.delete-body` (bus, remote) | For documents the app created; a missing document is `200` |

Writes from apps to the CMS go through the app's bus (a remote subscription), except a create the person is
waiting for, which is idempotent and simply retried by the person.

### 8.3 Failures and recovery

| What fails | What happens | Recovery |
|---|---|---|
| Baldosa or Finexito is down or answers 5xx | `deliver.<app>` retries with back-off; documents keep being saved | Automatic when it is back; after 30 attempts the delivery is dead: replay it in the CMS's `/admin/bus` |
| The CMS is down | Mounted screens fail (embeds show their fallback, the tile sheet shows the native sheet from the chunk); `tile-images.render` and `cms.delete-body` retry | Automatic |
| A bucket is unreachable | `media.process`, `tile-images.render` or a `publish.*` delivery retries | Automatic |
| A bad image | `media.process` fails it at once (`Fatal`): image `failed`, the form says why | The owner uploads another |
| A handler bug | Deliveries go dead after their attempts; others keep flowing (ordering is per document) | Fix, deploy, replay the dead deliveries |
| Lost state in an app (restore from backup) | — | `cms admin resend --app <app> [--template t]` publishes `document.published` again for every live document (new messages, so apps re-apply them); Baldosa then re-renders missing tile pictures and `baldosa admin publish --all` |

Config: CMS `[apps.<id>] secret = "…"` (env `CMS_APPS__FINEXITO__SECRET`) and `[subscribers.<id>]
internal_url, templates`; apps `[cms] internal_url = "http://127.0.0.1:8087"`, `secret`. Local dev secrets
`dev-<app>-cms-secret`.

## 9. Baldosa

### 9.1 Data

```sql
CREATE TABLE ads (                 -- projection of baldosa.ad documents, written only by bus handlers
  document_id   uuid PRIMARY KEY,
  owner_id      uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  rev           int  NOT NULL,
  title         text NOT NULL,
  tile_image_id uuid,              -- the CMS image id of the main picture; null when it has none
  accent_color  text CHECK (accent_color ~ '^#[0-9A-F]{6}$'),   -- the owner's override, if any
  visible       boolean NOT NULL,
  updated_at    timestamptz NOT NULL
);
CREATE TABLE tile_images (         -- Baldosa's own sizes of a CMS image, in baldosa-public i/{image_id}/
  image_id     uuid PRIMARY KEY,   -- the CMS image id (one rendering, however many ads use it)
  status       text NOT NULL CHECK (status IN ('pending', 'ready', 'failed')),
  accent_color text CHECK (accent_color ~ '^#[0-9A-F]{6}$'),
  sha256       text,               -- of the master it was rendered from
  failure      text,
  updated_at   timestamptz NOT NULL DEFAULT now()
);
-- rentals.listing_id → rentals.ad_id uuid REFERENCES ads (document_id) ON DELETE SET NULL
```

Retired (fresh start): `listings`, `listing_images`, `images`, `uploads`, the upload routes and the image
worker's loop, the listing editor (`/listing/edit`) and `listing.*` actions, published `l/…` documents,
`baldosa-private`, and `publish_jobs` (§9.2). `public_tiles` becomes: active rentals whose ad is visible and
whose tile image is `ready`, and whose owner is not suspended.

### 9.2 Events and tile pictures (Baldosa's bus)

| Message | Subscription | Does |
|---|---|---|
| `cms.document.published` · `hidden` · `unhidden` · `deleted` (from the internal listener, §8.1) | `ads.project` | Upserts or deletes the `ads` row (newer `rev` only); if the main picture changed and the CMS says it is ready, upserts `tile_images` as `pending` and publishes `tile-image.render {image_id}` (dedup `render:{image_id}:{sha256 from the projection}`); publishes `publish.ad {document_id}` |
| `tile-image.render` | `tile-images.render` | `GET /internal/media/images/{id}/master` from the CMS, then with the `media` crate's code: 64, 256 and 1024 px WebP and the accent colour; `PUT` to `baldosa-public/i/{image_id}/…` (immutable keys, so a retry rewrites the same bytes); marks `ready` and publishes `publish.ad` for every ad using it, in one transaction. A master that does not decode is `Fatal` (`failed`, the tile stays off the wall); the CMS or the bucket unreachable is `Retry` |
| `publish.ad` | `publish.ad` | The outbox rule "listing edited" of [Published content §5.1](13-published-content.md#51-outbox), now "an ad changed": bump and publish `publish.chunk` for every chunk the ad is placed in |
| `publish.chunk {cx, cy, version}` | `publish.chunk` | Write `c/{cx}_{cy}/v{n}.json` unless that version is already published; publish `publish.world` |
| `publish.world` (dedup per second) | `publish.world` | Build and write `world.json` under the advisory lock, from what is published |
| `publish.withdraw {image_id}` | `publish.withdraw` | Delete `i/{image_id}/` (moderation, an ad deleted and the image used nowhere else) |

The rest of the outbox (rentals, world growth, suspensions) publishes the same `publish.*` messages instead of
`publish_jobs` rows, in the same transactions as today, so the order rules of
[Published content §5.2](13-published-content.md#52-loop) still hold: pictures before the chunk that
references them (a chunk lists only `ready` tile images), chunks before `world.json`.

### 9.3 The wall

Chunk documents move to `schema: 2`: `{x, y, accent, image, title, ad, rev}` where `image` is the tile image
id (variants on `baldosa-cdn`, as today), `accent` the owner's override or the rendered accent, and
`ad`/`rev` the document and its revision. `baldosa admin publish --all` once after the switch.

### 9.4 Flows

- **Create an ad.** *Your ads* (Baldosa's nav) opens `/content/mine/baldosa.ad`; **+** opens the generated
  form (pictures with crop, title, description, website, contact, tile colour, live tile preview). Saving
  publishes; the event reaches Baldosa in about a second and the tile picture is rendered a moment later.
- **Attach to a tile.** On a tile the member rents, the actions part offers *Show an ad* →
  `/content/pick/baldosa.ad?then=rental.attach_ad`; choosing runs Baldosa's `rental.attach_ad`
  `{x, y, document}`: checks the rental and that `ads.owner_id` is the caller (if the row is missing it asks
  `GET /internal/documents/{id}` once), sets `rentals.ad_id`, queues the chunk. *Change ad* and *Remove ad*
  the same way. One ad may show on several tiles.
- **Tap a tile.** The chunk entry gives `ad`; the client shows the screen `/content/documents/{ad}` from
  Baldosa's API (so the mount) as the sheet and merges `/tile/{x}/{y}/actions` (Rent, Renew, Show an ad,
  Report, Share, admin Hide) as today. The CMS answers with a strong `ETag` per revision. A tile whose
  rental has no ad shows the native "rented, no ad yet" state.
- **Edit.** From the sheet, the owner's *Edit ad* (in the actions part) navigates to
  `/content/documents/{ad}/edit`; the wall updates when the event arrives.

### 9.5 Read-your-own-writes

The CMS action result invalidates `document:{id}`; the open sheet refreshes from the CMS at once. The wall
follows when Baldosa's bus has rendered the picture and written the new chunk (typically < 5 s for a new
picture, < 3 s for text); `rental.attach_ad` returns `published` versions as today.

### 9.6 Moderation

Reports stay in Baldosa (they are about a tile). Baldosa's admin *Hide* takes the tile off the wall
(Baldosa's own `rentals.hidden`), and links to the document in the CMS admin, where an editor hides the ad
everywhere. A hidden or deleted ad's event takes every tile showing it off the wall, and `publish.withdraw`
deletes its tile picture from Baldosa's bucket.

## 10. Finexito

- `tasks.description` is replaced by `tasks.body_document uuid` (null until written) and `tasks.body_text`
  (the projection's plain text, for search only, capped).
- **Write.** The task screen's *Description* row: if the task has no document, Finexito's action
  `todos.task.description` calls `POST /internal/documents {template: "finexito.task-body", owner_id,
  external_ref: "task:<id>"}`, stores the id and answers `then: navigate /content/documents/{id}/edit`; else it
  navigates there straight away.
- **Show.** The task screen embeds `/content/documents/{id}` (fallback: "Description unavailable") and lists
  `document:{id}` in its refresh keys.
- **Delete.** Deleting tasks publishes `task.deleted {document_id}` on Finexito's bus (new for Finexito,
  `bus::migrate` at start-up) in the same transaction; the remote subscription `cms.delete-body` calls
  `DELETE /internal/documents/{id}` until it succeeds.
- **Search** matches `body_text`: Finexito's internal listener (`127.0.0.1:8091`) re-publishes CMS events as
  `cms.document.*`, and the local subscription `tasks.body-text` writes the projection's text (newer `rev`
  only).

## 11. Limits (`[limits.content]`, new)

| Key | Default | Caps |
|---|---|---|
| `documents_per_owner` | 200 | Per template, across a person's documents (a template's `max_per_owner` may lower it) |
| `field_text_chars` | 2 000 | Default `max_len` of `text` / `long_text` |
| `field_markdown_chars` | 20 000 | Upper bound of a `markdown` field |
| `field_items` | 20 | Upper bound of `max_items` |
| `fields_per_template` | 30 | |
| `document_bytes` | 64 000 | Serialised fields of one document |
| `revisions_kept` | 50 | Older revisions of member documents are pruned |
| `projection_text_chars` | 2 000 | `plain(…)` projections |

`[limits.images]` moves with the media crate; the `[limits]` doc ([14](14-limits.md)) gets both when built.

## 12. Build order

1. **`media/` crate** out of Baldosa with processing on the bus (`media.image.submitted` → `media.process`)
   and cleanup as a bus schedule; Baldosa uses it unchanged otherwise (tests stay green).
2. **Baldosa's publisher on the bus** (`publish.*` instead of `publish_jobs`), same documents and order.
3. **CMS documents:** templates, validation, generated screens and actions, mounts (`cms_content`, BUI 1.3
   `endpoint`), media in the CMS with its buckets and masters, internal API, the bus with `deliver.<app>`
   subscriptions, `cms admin resend`, admin documents. Templates `baldosa.ad` and `finexito.task-body`.
4. **Finexito:** its bus, body documents, internal listener, search projection, `cms.delete-body`.
5. **Baldosa:** internal listener for CMS events, `ads.project`, `tile-images.render`, the attach flow, chunk
   `schema: 2`, the tile sheet from the mount; retire listings and uploads; `publish --all`.
6. **Production:** buckets and CDN host, secrets, gateway, deploy order (CMS before the apps), runbook.

## 13. Open questions

- Publishing public documents to a bucket (`cms-public/d/{id}/r{rev}.bui-1.json`) so tile taps stay on the
  CDN, like [ADR-0011](adr/0011-bucket-first-public-reads.md). Proposed: after the switch, if traffic needs it.
- Should hiding a tile in Baldosa's admin also hide the ad everywhere (one click, an internal call), or stay
  two steps (proposed)?
- A person suspended by Baldosa keeps their CMS documents (only their tiles go); should identity-level
  suspension hide everything they wrote?
- Templates edited in the admin later: the file format is the storage format, so the step is versioning and
  an editor, not a new model.
- Moving pages and fragments onto templates (`cms.page`, `cms.post` with a `blocks` field) to have one model.
