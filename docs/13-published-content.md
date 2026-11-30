# 13 · Published content (bucket-first reads)

**Summary.** Everything a visitor needs to browse the wall is **pre-computed when it changes** and
**published as static, immutable files** to the public R2 bucket, served at
`https://baldosa-cdn.ehsandar.dev`. The client reads `world.json`, then chunk files, then tile-detail
files and images — all from the bucket, never from the API. PostgreSQL remains the source of truth; a
publisher turns database changes into bucket objects through an outbox. Decision:
[ADR-0011](adr/0011-bucket-first-public-reads.md).

---

## 1. Read path vs write path

```mermaid
flowchart LR
    subgraph write[Write path · rare]
        c1[Client] -- action / upload --> api[API]
        api -- one transaction:<br/>data + publish_jobs --> db[(PostgreSQL)]
        pub[Publisher task] -- poll jobs --> db
        pub -- PUT objects,<br/>then world.json --> r2[(R2 baldosa-public)]
    end

    subgraph read[Read path · almost all traffic]
        c2[Client] -- GET --> cdn[Cloudflare cache<br/>baldosa-cdn.ehsandar.dev]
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

## 2. Bucket layout (`baldosa-public`)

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

Document shapes are generated from the server as JSON Schemas in `contracts/public/`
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

`chunks` lists only chunks with at least one occupied tile; a chunk missing from it is empty.

### 3.2 Chunk `c/0_-1/v42.json`

Everything the renderer needs for every zoom level, so no further request is needed until a tile is tapped:

```json
{
  "schema": 1, "cx": 0, "cy": -1, "version": 42,
  "tiles": [
    { "x": 3, "y": -30, "accent": "#3B82F6", "image": "01JD8Q…",
      "title": "Ehsan's bakery", "listing": "01JD8P…", "rev": 5 }
  ]
}
```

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
when the image is processed ([Media pipeline](08-media-pipeline.md));
readers only ever fetch results.

## 4. Server-driven UI on static files

The tile sheet is a BUI screen ([Server-driven UI](12-server-driven-ui.md)). To keep anonymous reads on the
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

Empty tiles have no published document; the client shows a native "empty tile" state with a
"Rent this tile" action that routes to the API-driven rent flow.

## 5. Publisher

### 5.1 Outbox

Every write that changes public content inserts jobs **in the same transaction**:

| Change | Jobs |
|---|---|
| Listing created / edited | `listing(id)` → new `rev`; `chunk(cx,cy)` |
| Rental starts / expires / cancelled | `chunk(cx,cy)` |
| Listing hidden / unhidden | `chunk(cx,cy)`; on hide also `unpublish_listing(id)` |
| World grown | `world` |
| User deleted | `unpublish_listing` for each of their listings; affected `chunk`s |

```sql
CREATE TABLE publish_jobs (
  id          bigserial PRIMARY KEY,
  kind        text NOT NULL,          -- world | chunk | listing | unpublish_listing
  key         text NOT NULL,          -- '' (world), '0,-1' (chunk) or listing uuid
  created_at  timestamptz NOT NULL DEFAULT now(),
  attempts    int NOT NULL DEFAULT 0,
  last_error  text,
  run_after   timestamptz NOT NULL DEFAULT now()  -- retry back-off
);
```

`world.json` lists chunk versions, so the publisher rewrites it after **any** chunk change, not only on
`world` jobs. Because `tile` and `rented_until` are part of `l/{id}/r{rev}.json`, a rental that starts,
renews or moves a listing (M4) must also bump `listings.rev` and queue `listing(id)`.

What is already in the bucket is recorded in the database — `chunks.published_version` /
`published_tiles` and `listings.published_rev` — which makes publishing idempotent (a job whose version is
already published writes nothing) and lets `world.json` reference only chunk versions that exist.
Which tiles are occupied comes from one SQL view, `public_tiles` (seed placements in M1, active rentals
from M4).

### 5.2 Loop

1. Claim due jobs (`SELECT … WHERE run_after <= now() … FOR UPDATE SKIP LOCKED`), **coalescing** duplicates (ten edits in one chunk → one chunk publish).
2. Build documents from the database (plain SQL; a chunk's version and tiles come from one repeatable-read
   snapshot), serialise, `PUT` to R2 with `Content-Type: application/json` and the `Cache-Control` from §2.
3. Order matters: **unpublished listings removed → listing files → chunk files → `world.json` last.** A chunk
   also writes any listing file it references that is not yet published. A reader can never follow a
   reference to a missing object.
4. Delete the jobs; on failure increment `attempts`, record `last_error` and back off
   (`run_after = now() + min(retry_base_secs × 2^(attempts − 1), retry_max_secs)`, `[publisher]` config).
   If `world.json` fails, the batch's chunk jobs are kept too, so it is retried.
5. Old versions are deleted after a grace period (24 h) so clients holding an older `world.json` still resolve.
   *(Not implemented yet: arrives with the daily cleanup job, M4.)*

Wake-up: `LISTEN/NOTIFY` on insert (channel `publish_jobs`) for low latency, plus a 30 s poll as a safety
net and a wake-up when the next back-off expires. Typical publish delay: < 2 s. The publisher runs inside
`baldosa serve` (`[publisher] enabled`); several instances may run at once (`SKIP LOCKED`).

### 5.3 Read-your-own-writes

The person who just rented or edited a tile should see the change at once, not after the next `world.json` refresh:

1. The action handler already knows the new versions it queued (e.g. chunk `0,-1` → `v43`, listing `r6`)
   and returns them in the `ActionResult` (`published: { "chunk:0,-1": 43, "listing:01JD8P…": 6 }`).
2. The client fetches exactly those versioned keys, retrying briefly on 404 until the publisher has written them (usually < 2 s).
3. The cache rule must **not cache 404s** on `baldosa-cdn` (status-code TTL: 404 → no-store), so a retry is never served a stale miss.

### 5.4 Unpublishing (moderation, deletion)

Immutable URLs stay valid in caches, so hiding must actively remove content:

1. Delete `l/{listing}/…` objects (and images no other listing uses). *(M1 deletes the `l/{listing}/`
   objects; image deletion comes with moderation in M4.)*
2. Purge those URLs from Cloudflare's cache (Cloudflare API, purge by URL). *(M4, with production
   moderation.)*
3. Republish the chunk and `world.json` so the tile no longer references the listing.

### 5.5 Rebuild

`baldosa admin publish --all` regenerates every object from the database (it forgets what was published,
queues every chunk that ever held content plus `world`, and drains the queue with the same code as the
running publisher). Used after a bucket accident, a schema change of the published documents (bump
`schema`), or a new BUI major version. Image variants are not regenerated (they come from originals, M4).
`baldosa admin publish` alone drains the queue; `--status` shows its depth, failures and last error.

## 6. Bucket settings

- **Public access** only through the custom domain `baldosa-cdn.ehsandar.dev` (not the `r2.dev` URL).
- **CORS**: `GET`/`HEAD` from `https://baldosa.ehsandar.dev` and `http://localhost:5173`. Required for `fetch` of JSON
  and for using images as WebGL textures.
- **Cache rule**: "Cache everything" on `baldosa-cdn.ehsandar.dev`, respecting object `Cache-Control`; 404 responses are not cached.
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
