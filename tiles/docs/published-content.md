# Published content (bucket-first reads)

**Summary.** Everything a visitor needs to browse the wall is **pre-computed when it changes** and
**published as static, immutable files** to the public R2 bucket, served at
`https://cdn.baldosa.app`. The client reads `world.json`, then chunk files, then tile-detail
files and images — all from the bucket, never from the API. PostgreSQL remains the source of truth; a
publisher on the bus turns database changes into bucket objects. Decisions:
[ADR-0011](../../docs/adr/0011-bucket-first-public-reads.md), [ADR-0041](../../docs/adr/0041-every-queue-is-the-bus.md).

> **Built (ADR-0029):** the tile sheet comes from the CMS (`/content/documents/{listing}`, the ad document); the
> `l/…` documents below are still published and are the clients' fallback. Chunks stay `schema: 1`: a listing's
> id is its ad's document id. [Templates and documents §0, §9](../../cms/docs/content-templates.md#9-baldosa),
> [ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md).

---

## 1. Read path vs write path

```mermaid
flowchart LR
    subgraph write[Write path · rare]
        c1[Client] -- action / upload --> api[API]
        api -- one transaction:<br/>data + tiles.publish.* --> db[(PostgreSQL + bus)]
        pub[tiles.publisher<br/>bus subscription] -- deliveries --> db
        pub -- PUT objects,<br/>then world.json --> r2[(R2 baldosa-public)]
    end

    subgraph read[Read path · almost all traffic]
        c2[Client] -- GET --> cdn[Cloudflare cache<br/>cdn.baldosa.app]
        cdn -- miss --> r2
    end
```

| Read | Source | Cache |
|---|---|---|
| World outline + chunk versions | `world.json` (bucket) | 10 s |
| Chunk contents | `c/{cx}_{cy}/v{n}.json` (bucket) | 1 year, immutable |
| Tile detail (public) | `l/{listing_id}/r{rev}.json` + BUI screen (bucket) | 1 year, immutable |
| Pictures | `i/{image_id}/{64,256,1024}.webp` (bucket) | 1 year, immutable |
| Wallet, own rentals, owner/admin buttons, rent flow | API | private |

## 2. Bucket layout (`baldosa-public`, folder `tiles/`)

The bucket is the platform's; Baldosa's objects live under its folder `tiles/` (`storage.key_prefix`,
[ADR-0039](../../docs/adr/0039-platform-buckets-with-a-folder-per-app.md)). The keys below are relative to
it, and so is the `cdn_base_url` clients get from `/v1/config` (`{public.cdn_base_url}/tiles`).

| Key | Content | Mutable? | `Cache-Control` |
|---|---|---|---|
| `world.json` | Manifest: bounds, world version, chunk versions, BUI baseline version, publish time | yes | `public, max-age=10` |
| `c/{cx}_{cy}/v{n}.json` | Occupied tiles of a chunk (§3.2) | no | `public, max-age=31536000, immutable` |
| `l/{listing_id}/r{rev}.json` | Public tile detail data (§3.3) | no | immutable |
| `l/{listing_id}/r{rev}.bui-{major}.json` | Pre-built public BUI screen for the tile sheet (§4) | no | immutable |
| `i/{image_id}/64.webp` · `256.webp` · `1024.webp` | Image variants | no | immutable |

A version or revision number in every key means the content behind a URL **never changes**, so there is
nothing to invalidate except `world.json`, which expires in seconds.

## 3. Documents

Document shapes are generated from the server as JSON Schemas in `tiles/contracts/public/`
(`world.schema.json`, `chunk.schema.json`, `listing.schema.json`). Ids are UUIDs in their standard
hyphenated form (the shortened `01JD8Q…` below is illustrative). Accent colours are upper-case `#RRGGBB`.

### 3.1 `world.json`

```json
{
  "schema": 1,
  "world_version": 17,
  "bounds": { "min_x": -8, "max_x": 7, "min_y": -8, "max_y": 7 },
  "chunks": { "0,-1": 42, "-1,-1": 7, "0,0": 19 },
  "bui_baseline": "1.0",
  "published_at": "2026-12-03T10:15:22Z"
}
```

`chunks` lists only chunks with at least one occupied or taken tile (§3.2); a chunk missing from it is empty.

### 3.2 Chunk `c/0_-1/v42.json`

Everything the renderer needs for every zoom level, so no further request is needed until a tile is tapped:

```json
{
  "schema": 1, "cx": 0, "cy": -1, "version": 42,
  "tiles": [
    { "x": 3, "y": -30, "accent": "#3B82F6", "image": "01JD8Q…",
      "title": "Ehsan's bakery", "listing": "01JD8P…", "rev": 5 }
  ],
  "taken": [{ "x": 4, "y": -30 }]
}
```

`taken` lists the tiles that show nothing but are not free: no ad yet, a hidden one, or the grace window after a
rental. It is left out when empty, and clients that do not know it draw those tiles as free, as before.

### 3.3 Tile detail `l/01JD8P…/r5.json`

```json
{
  "schema": 1, "listing": "01JD8P…", "rev": 5,
  "tile": { "x": 3, "y": -30 },
  "title": "Ehsan's bakery",
  "description": "Sourdough every Saturday…",
  "link_url": "https://example.com",
  "contact": "@ehsan",
  "accent": "#3B82F6",
  "images": ["01JD8Q…", "01JD8R…", "01JD8S…"],
  "owner": { "display_name": "Ehsan", "avatar": null },
  "rented_until": "2026-12-28T00:00:00Z"
}
```

`images[0]` is the tile image; the rest are detail images. `link_url`, `contact`, `owner.avatar` and
`rented_until` may be `null` (`rented_until` is `null` for seed data, which has no rental). `accent`, image ids and variants are all computed
when the image is processed ([Media pipeline](../../media/docs/media-pipeline.md));
readers only ever fetch results.

## 4. Server-driven UI on static files

The tile sheet is a BUI screen ([Server-driven UI](../../bui/docs/server-driven-ui.md)). To keep anonymous reads on the
bucket, the publisher **pre-builds the public part** of the screen:

- Built for the **baseline capability set** (BUI core components only, which every client implements), once per
  supported BUI major version: `r{rev}.bui-1.json`.
- Contains only viewer-independent content: picture(s), title, description, link, contact, owner, share button.
- **Viewer-specific parts** (Rent / Renew / Edit / Report / admin Hide) come from a small API call made only
  when the user is signed in:

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant CDN as baldosa-cdn (R2)
    participant A as API

    C->>CDN: GET l/{listing}/r{rev}.bui-1.json
    CDN-->>C: public tile screen (immutable)
    C->>C: render sheet immediately
    opt signed in
        C->>A: GET /v1/ui/screens/tile/{x}/{y}/actions
        A-->>C: footer + toolbar components for this viewer
        C->>C: merge into the sheet
    end
```

**Finding the sheet.** A client needs nothing beyond what it already reads: the chunk tile gives `listing`
and `rev`, and `world.json`'s `bui_baseline` gives the major version (`"1.0"` → `1`), so the sheet is at
`l/{listing}/r{rev}.bui-{major}.json`, next to `l/{listing}/r{rev}.json`. The publisher writes both in the
listing stage (before the chunk that references them), validates the sheet against the BUI rules, and
unpublishing removes both with the `l/{listing}/` prefix. The sheet (`id: "tile"`, route `/tile/{x}/{y}`,
refresh keys `tile:{x}:{y}` and `listing:{id}`) holds the 1024 px picture with the accent as placeholder, title,
description, website (`open_url`, untrusted), contact (`mailto:` when it is an email), owner, "Resets on",
detail pictures (256 px) and — when `public.web_base_url` is `https` — a Share button for `/@x,y`. Listings
published before the sheet existed get one on their next revision or with `baldosa tiles admin publish --all`
(run it once after deploying M2, [Deploy runbook](../../platform/docs/runbooks/deploy.md)). Until then a client that gets `404`
for the sheet shows a minimal native sheet built from the chunk tile (picture with the accent as
placeholder, title) plus the actions part.

Empty tiles have no published document; the client shows a native "empty tile" state with a
"Put your picture here" action that routes to the API-driven buy flow (`/tile/{x}/{y}/actions` returns that button,
or "Add your picture" for visitors and people who never had a tile).

## 5. Publisher

### 5.1 Queueing on the bus

Every write that changes public content bumps versions and publishes `tiles.publish.*` messages on the
bus **in the same transaction** ([ADR-0041](../../docs/adr/0041-every-queue-is-the-bus.md)), so the message
exists if and only if the change committed.
Writers do not spell this out themselves: after writing the change they call the matching helper in
`tiles::outbox`, which bumps, queues and returns the new versions (for §5.3). "Republish" below
means: bump `listings.rev` (a key never used before) and queue `listing(id)`; bump every chunk the
listing is placed in (`listing_tiles` view, whatever its visibility) and queue `chunk(cx,cy)`, since
chunk entries carry the `rev`; a listing that ends up off the wall but still has a published revision
also gets `unpublish(id)`. "Withdraw" means: queue `unpublish(id)`; bump the chunks it is placed in and
queue `chunk(cx,cy)`.

| Change | Rule | Helper (`outbox::`) |
|---|---|---|
| Listing created / edited (text, link, contact, images): since ADR-0029 an ad saved in the CMS (its `document.saved` event, projected by Baldosa's `ads-project` subscription) or attached to a rental (`rental.attach_ad`) | republish the listing | `listing_edited` |
| Accent colour override changed | republish the listing (colour is in the chunk entry and the tile detail) | `accent_changed` |
| Listing hidden | withdraw the listing | `listing_hidden` |
| Listing unhidden | republish the listing (new `rev`, so a pending unpublish never deletes it) | `listing_unhidden` |
| Owner renamed / avatar changed | republish every listing of the owner | `owner_profile_changed` |
| User suspended | withdraw every listing of the user | `user_suspended` |
| User reinstated | republish every listing of the user | `user_reinstated` |
| User deleted | withdraw every listing of the user, **before** the cascading delete | `user_deleting` |
| Image ready (worker) | republish every listing showing it (a tile may appear, a detail image is added) | `image_ready` |
| Picture withdrawn (moderation, user deletion) | delete `i/{image}/` from the bucket | `purge-image`, queued by `listing_hidden`, `user_suspended`, `user_deleting` |
| Image failed (worker) | republish every listing showing it (a detail image drops out; a failed tile image takes the tile off the wall and its objects are removed) | `image_failed` |
| Rental starts / renews / moves / expires / cancelled | republish the listing; bump and queue the old and the new tile's chunk (an ended rental's listing is archived, never withdrawn) | `rental_changed` |
| World grown | `world` | `repo::world::grow` |

| Topic | Payload | Ordering key | Writes |
|---|---|---|---|
| `tiles.publish.listing` | `{"listing": id}` | `listing:<id>` | `l/{id}/r{rev}.json` and its sheet, when on the wall |
| `tiles.publish.unpublish` | `{"listing": id}` | `listing:<id>` | deletes the listing's objects (§5.4) |
| `tiles.publish.chunk` | `{"chunk": "cx,cy"}` | `chunk:<cx,cy>` | `c/{cx}_{cy}/v{n}.json` (after the listing documents it references), then asks for `world.json` |
| `tiles.publish.purge-image` | `{"image": id}` | `image:<id>` | deletes `i/{image}/` |
| `tiles.publish.world` | `{}` | `world` | `world.json` |

`world.json` lists chunk versions, so every chunk write asks for it, not only world growth. Because `tile` and `rented_until` are part of `l/{id}/r{rev}.json`, a rental that starts,
renews or moves a listing (M4) must also bump `listings.rev` and queue `listing(id)`.

What is already in the bucket is recorded in the database — `chunks.published_version` /
`published_tiles` and `listings.published_rev` — which makes publishing idempotent (a message whose version is
already published writes nothing, so duplicates cost one read) and lets `world.json` reference only chunk versions that exist.
Which tiles are occupied comes from one SQL view, `public_tiles`: active rentals whose paid period contains
`now()` (seed placements until M4).

### 5.2 The publisher (`tiles.publisher`)

1. The bus delivers each message to the `tiles.publisher` subscription (`tiles::publisher`); deliveries
   with the same key run in order, so one listing's or one chunk's writes never overtake each other. Ten
   edits in one chunk are ten messages: the first writes the latest version, the other nine find it
   written.
2. Build documents from the database (plain SQL; a chunk's version and tiles come from one repeatable-read
   snapshot), serialise, `PUT` to R2 with `Content-Type: application/json` and the `Cache-Control` from §2.
3. Order matters: **listing files → chunk files → `world.json` last.** A chunk writes any listing file it
   references that is not yet published before itself, then asks for `world.json`; a `world.json` request
   waits `[publisher] world_debounce_secs` and supersedes the requests still waiting
   (`bus::Message::supersede`), so a burst of chunk writes is followed by one `world.json`. A reader can never follow a
   reference to a missing object — with one deliberate exception: unpublishing removes a hidden
   listing's objects **before** the chunk that still references it is republished (hidden content must go
   at once, §5.4). Until the new chunk and `world.json` are out (seconds), a client following the old
   chunk gets a 404 for that tile's detail and shows the tile as unavailable.
4. Failures are the bus's: a storage or database error retries with back-off
   (`min(retry_base_secs × 2^(attempt − 1), retry_max_secs)`, up to `max_attempts`, `[publisher]`), then
   the delivery is dead and the Bus admin section replays it. A document that cannot be built (a chunk
   over `limits.api.chunk_document_bytes`, an invalid tile sheet, an unreadable message) dies at once.
   A dead delivery holds back the later ones of its key until it is replayed or skipped.
5. Old versions are deleted after a grace period (24 h) so clients holding an older `world.json` still resolve.
   The daily media cleanup ([Media §6](../../media/docs/media-pipeline.md#6-cleanup)) deletes a chunk version or tile document
   revision once its successor was written more than `[media] superseded_grace_secs` ago. It never deletes the
   chunk versions the current `world.json` lists, a listing's `published_rev`, or any listing revision that a
   retained chunk version (one it does not delete) still points at, since a client holding that chunk opens that
   revision. It deletes nothing when it cannot read `world.json`, and no listing revision when a retained chunk
   cannot be read.

Latency is the bus's (woken by `NOTIFY` at commit): typically < 2 s, plus the `world.json` debounce. The
subscription runs in tiles' bus role (`[publisher] enabled`); several processes may run it at once, and
`world.json` is built and written under a transaction-scoped advisory lock, built only after the lock is
taken, so a slower writer can never replace a newer `world.json` with one listing older chunk versions.

### 5.3 Read-your-own-writes

The person who just rented or edited a tile should see the change at once, not after the next `world.json` refresh:

1. The action handler already knows the new versions it queued (e.g. chunk `0,-1` → `v43`, listing `r6`)
   and returns them in the `ActionResult` (`published: { "chunk:0,-1": 43, "listing:01JD8P…": 6 }`).
2. The client fetches exactly those versioned keys, retrying on 404 until the publisher has written them (usually well under 1 s): after 250 ms, then twice as long each time, up to 5 s.
3. The cache rule must **not cache 404s** on `baldosa-cdn` (status-code TTL: 404 → no-store), so a retry is never served a stale miss.

### 5.4 Unpublishing (moderation, deletion)

Immutable URLs stay valid in caches, so hiding must actively remove content:

1. Delete `l/{listing}/…` objects, and the images no listing on the wall still shows (`purge-image`,
   [Media §6.1](../../media/docs/media-pipeline.md#61-moderation)). An `unpublish` message can run after the
   listing came back (hide → failed unpublish → unhide → retry). The publisher therefore checks whether
   the listing is on the wall now: if it is, it deletes only revisions other than the current `rev` and
   `published_rev` and leaves `published_rev` alone; if not, it deletes revisions up to the current `rev`
   (a newer one belongs to a listing that came back meanwhile) and clears `published_rev`.
2. Purge those URLs from Cloudflare's cache (Cloudflare API, purge by URL). *(M4, with production
   moderation.)*
3. Republish the chunk and `world.json` so the tile no longer references the listing.

### 5.5 Rebuild

`baldosa tiles admin publish --all` regenerates every object from the database **under new keys**: in one
transaction it bumps every chunk version and every listing revision — to at least one more than the
highest chunk version and listing revision found under `c/` and `l/` in the bucket, so a database
restored from an older dump never reuses a key written after that dump — queues every chunk that ever
held content, with the listing documents they reference, then `world.json` last, directly (not through
the bus) with the same code as the subscription. Rebuilt content
may differ from what was published before (a renderer change, a new `schema`), so it must never reuse an
immutable key; `world.json` keeps pointing at the old versions until the new ones are written. Used after
a schema change of the published documents (bump `schema`), a new BUI major version, or a database
restore.

`baldosa tiles admin publish --restore-missing` is for bucket accidents: it bumps nothing and, for every chunk's
current version and every tile detail it references, `HEAD`s the key and writes it only if it is
missing (from the same database state that defined that version), then rewrites `world.json`. Existing
keys are never rewritten.

Image variants are not regenerated by either (they come from originals, M4). What is queued, failing or
dead is in the Bus admin section (subscription `tiles.publisher`).

## 6. Bucket settings

- **Public access** only through the custom domain `cdn.baldosa.app` (not the `r2.dev` URL).
- **CORS**: `GET`/`HEAD` from `https://baldosa.app`, `http://localhost:8000` and `http://localhost:5173`. Required for `fetch` of JSON
  and for using images as WebGL textures.
- **Cache rule**: "Cache everything" on `cdn.baldosa.app`, respecting object `Cache-Control`; 404 responses are not cached.
- Write access only via the API's scoped R2 token.

## 7. Costs and limits

| Item | Free tier | Our expected use |
|---|---|---|
| R2 storage | 10 GB / month | ≈ 180 KB per listing image set + a few KB of JSON |
| Class A ops (writes) | 1 M / month | Hundreds per day |
| Class B ops (reads) | 10 M / month | Mostly absorbed by Cloudflare cache |
| Egress | Free | — |

## 8. Open questions

- Should `world.json` be pushed to clients (SSE) instead of polled every ~10 s while the app is open? Default: poll on focus + every 60 s.
