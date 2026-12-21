# Architecture

**Summary.** One Rust API server runs in Docker on a Hetzner VM, behind the platform's Caddy gateway and
identity service ([Identity & gateway](../../identity/docs/identity.md)); its database lives on the VM's own PostgreSQL. The VM
has no open inbound ports: Cloudflare Tunnel carries `https://ehsandar.dev` to the gateway, which routes
`/auth` to the identity service and `/tiles/…` to Baldosa. Pictures live in a Cloudflare
R2 bucket and are served straight from Cloudflare's edge. Each client is native to its platform: a
TypeScript + React web app (the WebGL2 wall plus the shared `@ehsandar/bui`) (static, on Cloudflare) and a Swift + SwiftUI iOS app. The grid is
hand-drawn on the GPU (WebGL2 / Metal); every screen around it (sheets, forms, wallet, admin) is
**server-driven**: the Rust server sends Baldosa UI (BUI) JSON documents that each client renders with
its own native controls.

---

## 1. System context

```mermaid
flowchart LR
    visitor([Visitor / Member<br/>web browser])
    ios([Member<br/>iOS app])
    admin([Admin])

    subgraph cf[Cloudflare]
        edge[Edge proxy + cache<br/>ehsandar.dev]
        img[R2 public bucket<br/>baldosa-cdn.ehsandar.dev<br/>world · chunks · tiles · images]
    end

    subgraph hz[Hetzner VM]
        tunnel[cloudflared]
        gw[Caddy gateway<br/>127.0.0.1:8000]
        idp[identity<br/>baldosa.service]
        web[/srv/www/tiles<br/>static · /tiles/]
        api[tiles<br/>baldosa.service · Rust / axum · /tiles/api]
        db[(host PostgreSQL<br/>identity · tiles · …)]
        backup[backup timer]
    end

    google[[Google OAuth]]

    visitor --> edge
    visitor --> img
    ios --> edge
    ios --> img
    admin --> edge

    edge <-->|Cloudflare Tunnel| tunnel
    tunnel --> gw
    gw -->|/auth| idp
    gw -->|forward_auth| idp
    gw -->|/tiles/api + X-Auth-*| api
    gw -->|/tiles| web
    api --> db
    idp --> db
    api -- S3 API --> img
    backup -- pg_dump --> db
    backup -- S3 API --> r2b[(R2 backup bucket<br/>private)]
    idp -- code exchange --> google
```

## 2. Components

| Component | Responsibility | Tech |
|---|---|---|
| **Web client** (`tiles/clients/web/`) | Native shell, grid (WebGL2), web islands; BUI renderer from `@ehsandar/bui` | TypeScript, Vite, React, shadcn/ui |
| **iOS client** (`tiles/clients/ios/`) | Native shell, grid (Metal), BUI renderer, iOS islands | Swift 6, SwiftUI, Metal |
| **API server** (`tiles/server/`) | Data API, BUI screens and actions, auth, ledger, rentals, the ad projection and tile pictures (ads are CMS documents, ADR-0029), sweeper, publisher | Rust, `axum`, `tokio`, `sqlx` (plain SQL), `utoipa`, `schemars`, `image` + `webp`, `aws-sdk-s3` |
| **Database** | All state except image bytes; database `baldosa` on the VM's PostgreSQL ([ADR-0018](../../docs/adr/0018-shared-host-postgresql.md)) | PostgreSQL 17 |
| **Identity service** (`identity/`) | Platform sign-in, sessions, tokens; tells the gateway who is calling | Rust, `axum`, `sqlx` ([Identity](../../identity/docs/identity.md)) |
| **Gateway** | One origin, path routing, `forward_auth`, identity headers, serves the web build | Caddy, native on the VM (`platform/caddy/Caddyfile`, [ADR-0019](../../docs/adr/0019-native-processes-one-caddy-monorepo.md)) |
| **Public bucket** | Published projection: `world.json`, chunk and tile documents, image variants. Serves all anonymous reads | Cloudflare R2 + custom domain `baldosa-cdn` |
| **Backup bucket** | Nightly database dumps, private | Cloudflare R2 (separate bucket) |
| **cloudflared** | Outbound-only tunnel from the VM to Cloudflare | Cloudflare Tunnel |
| **Web build** | The web client's static files under `/tiles/` | A release directory (`/srv/www/tiles/current`) served by the gateway itself; Cloudflare's CDN caches the hashed assets |

## 3. Server internals

The server is a **modular monolith**: one binary, clearly separated modules. Split into crates only
when compile times or reuse demand it.

```mermaid
flowchart TB
    subgraph http[HTTP layer · axum routers]
        r_data[data API<br/>world · chunks · tiles]
        r_auth[auth<br/>gateway headers → user]
        r_media[media<br/>upload slots · complete]
        r_screens[BUI screens<br/>/v1/ui/screens/*]
        r_actions[BUI actions<br/>/v1/ui/actions/*]
    end

    subgraph ui[bui · shared protocol types + builders]
        builders[Screen builders<br/>capability filtering]
    end

    subgraph domain[Domain modules · pure Rust, no I/O]
        grid[grid<br/>coords, wrap, chunks]
        ledger[ledger<br/>postings, invariants]
        rental[rental<br/>pricing, lifecycle]
    end

    subgraph infra[Infrastructure]
        repo[repositories · hand-written SQL]
        store[object store · R2]
        oidc[identity client<br/>internal API]
        jobs[bus · schedules and handlers<br/>sweepers]
        pub[publisher task<br/>outbox → R2]
        imgw[tile pictures on the bus<br/>CMS master → public bucket]
    end

    r_screens --> builders
    r_actions --> builders
    http --> domain
    http --> infra
    jobs --> repo
    pub --> repo
    imgw --> repo
    imgw --> store
    pub --> store
    domain -.-> repo
```

Rules of thumb:

- **Domain modules contain no I/O.** Grid maths, pricing and ledger invariants are plain functions,
  unit-tested exhaustively.
- **Every money-like write is a single database transaction** (debit + rental insert + chunk version bump).
- **The database enforces invariants** that must never break: non-negative balances, no overlapping
  rentals on a tile, balanced ledger transfers. See [Data model](data-model.md).
- **SQL only, no ORM.** Repositories hold hand-written, compile-time checked queries ([ADR-0009](../../docs/adr/0009-sql-first-no-orm.md)).
- **Screens and actions share the domain services** with the data API; business rules live in one place.
- **Process on write, read from the bucket.** Derived data (image variants, accent colours, chunk and tile documents)
  is computed when it changes and published to R2 through messages on the bus, published in the change's own
  transaction ([Published content](published-content.md), ADR-0041).
- **One background task, the bus** ([Bus](../../bus/docs/bus.md): schedules, retries and dead letters in our own
  Postgres). Everything in the background is a subscription or a schedule on it: the *publisher*
  (`tiles.publisher`, writes bucket objects), the sweepers (every minute rentals expire and affected chunks
  are queued), the ad projection and tile-picture renders (`ads-project`, `tile-images-render`; uploads
  themselves are the CMS's since ADR-0029, [Media pipeline](../../media/docs/media-pipeline.md)) and the daily
  media cleanup (`media-cleanup`).

## 4. Client internals

Each platform has its **own native client** ([ADR-0007](../../docs/adr/0007-native-clients.md)). They share a
design, a contract and test fixtures — not code. Every client has the same four parts:

```mermaid
flowchart TB
    subgraph client[Native client · web or iOS]
        shell[Native shell<br/>chrome, router, deep links, auth state]
        subgraph gridview[Grid island]
            gestures[Gestures<br/>Pointer Events · UIKit recognisers]
            camera[Camera<br/>centre x,y + zoom]
            lod[LOD selector]
            renderer[GPU renderer<br/>WebGL2 · Metal<br/>colour layer + image layer]
        end
        chunkcache[Chunk cache<br/>LRU by cx,cy,version]
        imgcache[Texture cache<br/>LRU, per-LOD atlases]
        bui[BUI renderer<br/>React components · SwiftUI views]
        islands[Other native islands<br/>sign-in, image upload,<br/>colour picker, tile preview]
        net[API client<br/>generated types]
    end

    gestures --> camera --> lod --> renderer
    camera --> chunkcache --> net
    lod --> imgcache
    renderer -- tap → tile coords --> shell
    shell -- route /tile/x/y --> bui
    bui --> net
    bui --> islands
    bui -- invalidate chunk keys --> chunkcache
```

| Part | Web | iOS |
|---|---|---|
| Native shell | TypeScript, React, History API | SwiftUI `App`, `NavigationStack`, Universal Links |
| Grid island | WebGL2 instanced quads, Pointer Events | Metal (`MTKView`), UIKit gesture recognisers |
| BUI renderer | `@ehsandar/bui`: one React component per BUI component, on shadcn/ui | One SwiftUI `View` per BUI component |
| Other islands | Platform sign-in link, `<input type=file>` + canvas | `ASWebAuthenticationSession` (platform sign-in), PhotosPicker + ImageIO |

- The **camera** updates on every gesture event and drives the renderer directly — never through the UI
  framework's state/diffing — so panning stays at display refresh rate.
- The **chunk cache** fetches chunk data for the visible area (plus a margin) and keeps a bounded LRU.
- The **texture cache** uploads picture variants to the GPU, bounded by count and memory.
- Everything **outside the grid** is server-driven: the client asks the server for a screen by route and
  renders it natively. See [Server-driven UI](../../bui/docs/server-driven-ui.md).

Details: [Grid & rendering](grid-and-rendering.md), [Server-driven UI](../../bui/docs/server-driven-ui.md), [ADR-0007](../../docs/adr/0007-native-clients.md), [ADR-0008](../../docs/adr/0008-own-sdui-protocol.md).

## 5. Key flows

### 5.1 Opening the wall

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant CF as Cloudflare cache<br/>baldosa-cdn
    participant R2 as R2 baldosa-public

    Note over C,R2: no API or database involved
    C->>CF: GET world.json
    CF->>R2: (miss, 10 s TTL)
    R2-->>C: bounds + chunk versions
    loop each visible chunk
        C->>CF: GET c/{cx}_{cy}/v{version}.json
        alt cached at edge
            CF-->>C: chunk (immutable)
        else miss
            CF->>R2: fetch
            R2-->>C: chunk JSON
        end
    end
    Note over C: draw accent colours immediately
    loop tiles large enough to show pictures
        C->>CF: GET i/{image_id}/{size}.webp
        CF-->>C: image (immutable)
    end
    C->>CF: tap → GET l/{listing}/r{rev}.bui-1.json
    CF-->>C: public tile sheet
```

### 5.2 Renting a tile

```mermaid
sequenceDiagram
    autonumber
    participant C as Client
    participant A as API
    participant DB as PostgreSQL

    C->>A: GET /v1/ui/screens/rent/3/-4
    A-->>C: BUI screen: price and reset date per duration, balance, "Buy" button
    C->>A: POST /v1/ui/actions/rental.create {x, y, days} + Idempotency-Key
    A->>A: canonicalise (x,y), compute price
    A->>DB: BEGIN
    A->>DB: insert ledger transfer (member → revenue)
    Note over DB: CHECK balance >= 0 fails → error insufficient_funds
    A->>DB: insert rental (EXCLUDE overlap fails → error tile_taken)
    A->>DB: bump chunk version
    A->>DB: COMMIT
    A-->>C: ActionResult ok · invalidate [tile, chunk, wallet] · then navigate the CMS's ad picker
    Note over C,A: the ad is a CMS document (ADR-0029): made and edited in the CMS, its pictures uploaded there
    C->>A: POST /v1/ui/actions/rental.attach_ad {rental_id, document_id}
    A->>DB: project the ad (fetched from the CMS if new), attach it, bump chunk version
    A-->>C: ActionResult ok · invalidate [tile, chunk] · then grid_focus (x,y)
```

## 6. Quality attributes and how they are met

| Attribute | Mechanism |
|---|---|
| Ship UI without releases | Server-driven screens (BUI) with capability negotiation and fallbacks |
| Fast loading | Public reads served from the bucket via Cloudflare cache; immutable versioned keys cached forever |
| Wall survives API outages | Bucket-first reads: browsing works read-only even if the VM is down ([ADR-0011](../../docs/adr/0011-bucket-first-public-reads.md)) |
| Smooth rendering | LOD (colours when far), UI-thread gestures, bounded caches, camera drives the GPU renderer directly (no UI-framework diffing per frame) |
| Correct money | Double-entry ledger, DB-level constraints, idempotency keys, single transactions |
| Small attack surface | No open inbound ports (tunnel), images re-encoded, one gateway deciding who is calling |
| Recoverability | Nightly `pg_dump` to R2; images immutable in R2; infra in Git |
| Cheap | One VM; Cloudflare free tier for CDN, TLS, tunnel, R2 (10 GB) |

## 7. Open questions

- Should chunk payloads move from JSON to a compact binary format? Only if profiling shows JSON parsing is a cost. Start with JSON.
- Server-side chunk **atlases** (one image containing all 32 × 32 thumbnails of a chunk) would cut requests drastically when zoomed out. Planned for v1.x; see [Grid & rendering §8](grid-and-rendering.md#8-future-optimisations).
