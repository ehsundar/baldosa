# ADR-0029 · Content is CMS documents made from templates; apps show it, never serve it

- **Status:** Accepted (built; deviations in [Templates and documents §0](../../cms/docs/content-templates.md#0-as-built))
- **Date:** 2026-12-13

## Context

Content on the platform is split today. The CMS ([ADR-0021](0021-cms-content-service-mounts-and-embeds.md))
serves editor-written pages and fragments. Everything people write themselves lives in the app that
shows it:

- A Baldosa **listing** (title, description, link, contact, pictures) is a row in Baldosa's database, edited
  with a hand-built BUI form, rendered by Baldosa's publisher into a pre-built tile sheet in the public bucket
  ([ADR-0011](0011-bucket-first-public-reads.md)), with pictures from Baldosa's own media pipeline
  ([ADR-0012](0012-direct-private-uploads-and-async-processing.md)). A listing only exists through a rental.
- A Finexito task's **description** is a text column, edited in a one-field sheet and searched with `ILIKE`.

The owner wants **every piece of content served from the CMS**: one place that creates, edits, validates,
stores, manages and displays content, used by Baldosa and Finexito alike. Specifically:

- The CMS supports **templates**. A template says what a document may hold (its fields), how each field is
  **validated**, how the document is **shown** (standalone too, though apps will not link there), and the
  CMS **generates the BUI forms** from it.
- A Baldosa **advertisement** is a document made from a template. People create ads regardless of tiles and
  **attach** an ad to a tile they rent. The tile sheet (the side panel or bottom sheet when a tile is tapped)
  is served by the CMS, shown inside Baldosa exactly as it is today.
- A Finexito task's description is a document of a **single-field "body" template**, so a richer free-form
  template for tasks can be added later without touching Finexito.
- Content supports **media**, images for now. Baldosa may keep the tile picture and its sizes, but must not
  serve content.

Decided with the owner on 2026-12-13: templates are **files in the repository**, not edited in the admin;
uploaded images belong to the CMS through a **shared media crate** extracted from Baldosa; existing listings
and descriptions are **not migrated** (a fresh start); this record and its design document come first, before
any code.

Constraints: BUI is data, never code ([ADR-0008](0008-own-sdui-protocol.md)); SQL only
([ADR-0009](0009-sql-first-no-orm.md)); apps on paths behind one Caddy ([ADR-0019](0019-native-processes-one-caddy-monorepo.md));
every action needs a permission ([ADR-0023](0023-permissions-per-action.md)); background work goes through
the bus ([ADR-0027](0027-postgres-bus.md)).

## Decision

1. **Templates are code.** A template is a TOML file under `cms/server/templates/` (`baldosa.ad.toml`,
   `finexito.task-body.toml`), compiled into the binary and checked by tests. It names its **space**, its
   **fields** (typed: `text`, `long_text`, `markdown`, `url`, `email`, `colour`, `choice`, `number`,
   `boolean`, `image`, `images`) with **rules** (required, lengths, patterns, ranges, item counts, all capped by
   `[limits.content]`), a **view** (an ordered list of display nodes that place fields, with no expressions),
   a **form** (field order, labels, help, widget hints) and a **policy** (who may create documents, who may
   read them, whether saving publishes). Templates change additively; a breaking change is a new template id.
2. **Documents are the CMS's second content model**, next to pages. A document has an id, a template, a
   space, an **owner** (a platform user) or none (editor content), a draft, immutable **revisions**, a
   moderation state and an optional **external reference** set by the app that created it (`task:<id>`).
   The CMS validates every write against the template, on the server, always; the same rules are sent to
   clients as BUI input constraints so most errors never leave the form.
3. **The CMS generates the BUI.** For each template the CMS builds the form screen (create, edit), the
   document screen (the view) and the owner's list, and answers the actions (`content.document.*`). Apps write
   no form or rendering code for content. Images use the existing `image_upload` island against the CMS's
   media endpoints.
4. **Apps reach content through gateway mounts**, as with `/pages/` today. Each app that shows content mounts
   the CMS at three places, with its own sign-in: screens under `/content/`, actions named `content.*`, and
   the media endpoints under `/v1/content/media/`. Links and refresh keys therefore resolve in the host app,
   and an `embed` of `/content/documents/{id}` works in any of the host's screens.
5. **Media moves into a shared crate, `media/`**, extracted from Baldosa's pipeline (presigned `PUT` to a
   private bucket, square crop, WebP variants, accent colour, cleanup), used like `bus/`: its tables in each
   user's own database. **Its work runs on the bus**: completing an upload publishes `media.image.submitted`,
   and processing is a bus subscription, not a claim loop. The CMS owns content images, with its own buckets.
6. **Every event goes through the bus**, in each app's own database ([ADR-0027](0027-postgres-bus.md)). The
   CMS publishes `document.*` messages on its bus; a remote subscription per app delivers them, signed and
   retried, to the app's internal listener (the store's contract, [store contract](../../store/docs/store-contract.md), reused),
   which only **re-publishes them on the app's own bus** (deduplicated by message id) and answers. All work the
   event causes is a local subscription there. Calls the other way (Finexito deleting a task's body) are
   remote subscriptions on the calling app's bus. A failure on either side is a retried, then dead, delivery
   that an admin can replay, and nothing is lost while a service is down. A template's **projection** lists
   the few values an app may keep (Baldosa: title, tile picture, accent). Apps that create documents for their
   own records (Finexito) call the CMS's internal API, which trusts the app to name the owner.
7. **Baldosa shows ads, it does not own them.** Listings, listing images, uploads and the published tile
   documents are retired. A rental points at an ad (a CMS document id); Baldosa keeps a projection of ads for
   the wall and for checking ownership on attach. When an ad's main picture is ready in the CMS, Baldosa's
   bus subscription fetches the CMS's square master and **renders its own tile sizes** (64, 256, 1024 px and
   the accent) into its own public bucket, so the wall never depends on the CMS's buckets. The tile sheet's
   public part becomes the CMS screen of the ad, fetched through Baldosa's mount; the viewer's buttons still
   come from Baldosa's `/tile/{x}/{y}/actions`. This changes [ADR-0011](0011-bucket-first-public-reads.md) for
   tile detail: chunks, `world.json` and tile pictures stay in the bucket, the sheet is read from the CMS API
   (with `ETag`s) until the CMS publishes documents to a bucket.
8. **Finexito's description is a `finexito.task-body` document**, created through the internal API the first
   time someone writes one, readable only by its owner, embedded in the task screen and edited with the
   CMS's form.
9. **Baldosa's publisher outbox moves onto the bus** too (`publish.*` topics instead of `publish_jobs`), keeping
   its rules: versioned keys, objects before references, `world.json` last under its advisory lock, and a
   delivery whose version is already published does nothing.

Detail: [Templates and documents](../../cms/docs/content-templates.md).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep content in each app, share a "content kit" crate for forms | No new traffic to the CMS; tile sheets stay in the bucket | Every app still owns, stores, moderates and serves content; the owner explicitly wants one content service |
| Templates edited in the CMS admin (stored in the database) | Editors add templates without a release | Needs versioned templates and document migrations; a careless edit breaks live forms in two apps. Can come later on the same model |
| Templates as JSON Schema + a separate UI schema | A standard | Two documents per template; JSON Schema's expressiveness (`oneOf`, `if`) is more than BUI forms can show, and validation must match exactly on both sides |
| The host app's server fetches documents and renders them | No gateway change | Every app needs a CMS client, caching and the template renderer: content served by the app again |
| Baldosa keeps the media pipeline, the CMS references its images | Least work now | Finexito (and any later app) would depend on Baldosa for pictures; content images owned by the app that shows them |
| The wall reads tile pictures from the CMS's CDN | Nothing for Baldosa to render | The wall (the app's core) would depend on another service's bucket, sizes and cleanup |
| Direct HTTP calls between services, with their own retries | Simpler at first | Each caller re-implements retries; a failure while the other side is down is lost or invisible. The bus already gives history, dead letters and replay |
| The CMS publishes ad screens to Baldosa's bucket | Tile taps stay on the CDN | The CMS writes into another app's bucket and keys; deferred, but the document revision ids are designed so it can be added |
| Migrate existing listings and descriptions | Nobody loses content | Owner chose a fresh start; the volume is small |

## Consequences

- One content model for people's content in every app, one validation implementation, one set of generated
  forms; a new kind of content is a template file and a release, not code in the app.
- **Anonymous tile taps reach the CMS API.** Fine at today's traffic with `ETag`s; the CMS publishing
  documents to a bucket is the follow-up when it is not.
- Baldosa loses its listing editor, upload routes, `listings`, `listing_images`, `images`, `uploads`,
  `publish_jobs` and the `l/` documents;
  it keeps rendering tile pictures (with the `media` crate's variant code) from CMS masters. Chunk documents
  change shape (`schema: 2`) and need `baldosa tiles admin publish --all`.
- Everything that crosses a service, and every background step, is visible in one place per app
  (`/admin/bus`), with retries, dead letters and replay. The cost is latency of a hop or two (about a second)
  between saving an ad and the wall showing it.
  Existing listings disappear (fresh start); rentals keep running and show as "no ad yet".
- The gateway grows a `cms_content` snippet per app; `/content/`, `content.*` and `/v1/content/` are reserved in
  every app that mounts it, like `/pages/`.
- BUI 1.3 adds an `endpoint` to the `image_upload` island (which API path to upload through); older clients
  keep `/v1/media` and therefore cannot upload into CMS forms (they get the fallback text).
- The CMS gets an internal listener, a bus, the media worker and two buckets; it becomes as critical as
  Baldosa's API for the wall's detail view, so its health joins the deploy smoke test.
- Finexito's search no longer reads description text unless the body template's projection sends it a
  plain-text copy (proposed default: it does, capped).
