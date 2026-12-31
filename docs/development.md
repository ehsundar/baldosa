# Development

**Summary.** A monorepo: Baldosa (a Rust workspace in `tiles/server/` and one native client per platform
in `tiles/clients/`), the platform identity service, the VM's configuration (`platform/`) and the
landing page. The server owns every contract: the data API (OpenAPI) and the Baldosa UI protocol (JSON
Schema). Clients generate their types from those contracts and prove conformance against shared
fixtures. Every app has its own schema in one database (ADR-0034); in development that is `baldosa_dev` in
a local PostgreSQL container (ADR-0036); Docker runs only that, MinIO (the R2 stand-in) and the gateway, and
the apps run natively. A `justfile`
at the root wraps common commands.

---

## 1. Repository layout

One repository for everything on `baldosa.app` ([ADR-0019](adr/0019-native-processes-one-caddy-monorepo.md)).

```
./
├── README.md  CLAUDE.md
├── Cargo.toml  Cargo.lock           # one Cargo workspace for every Rust crate (ADR-0033)
├── rust-toolchain.toml  clippy.toml  .cargo/config.toml   # toolchain, lints, each app's dev database for sqlx
├── cli/                             # crate `baldosa`: the one binary; routes commands, config tree, logging, serve
├── kit/                             # crate `kit`: the App trait every app implements, shutdown, bind (kit/docs/app-template.md)
├── config/                          # dev.toml (committed), secrets.toml (yours, ignored), secrets.example.toml
├── justfile                         # task runner: just dev, just test, just gen, just release …
├── package.json  pnpm-workspace.yaml  pnpm-lock.yaml   # web workspace: bui/web and the apps on it
├── .env.example                     # local env (cp to .env, git-ignored)
├── docs/                            # index of every doc, status, board, history, ADRs, cross-module docs (this folder)
├── scripts/                         # behind `just check-changed`, `worktree`, `tidy` and `state`, with their tests
├── .claude/                         # skills (how work is done here), the reviewer agent, the commit guard, preview servers
├── <module>/docs/                   # each module's own design docs, runbooks in <module>/docs/runbooks/
├── bui/                             # BUI, shared by every app (ADR-0020)
│   ├── rust/                        # crate `bui`: protocol types, builders, capabilities, validation, schema, fixtures
│   ├── server/                      # crate `bui-server`: headers, ETags, document checks, idempotent actions (axum), Markdown → BUI
│   ├── web/                         # @ehsandar/bui: shadcn/ui components, BUI renderer, app shell (React, Vite)
│   └── contracts/                   # generated, committed: bui.schema.json, bui-fixtures/ (one JSON per component/action/state)
├── bus/                             # crate `bus`: pub/sub, retries, schedules in schema `bus` of the one database (ADR-0027, ADR-0034)
│   └── server/                      # crate `bus-app`: the bus app, the admin site's one Bus section and the bus's upkeep (`just bus`)
├── tiles/                           # Baldosa's code (the brand stays Baldosa; ADR-0033)
│   ├── contracts/                   # generated, committed, diffed in PRs
│   │   ├── openapi.json             # data API
│   │   └── grid_vectors.json        # wrap / chunk / LOD / zoom-limit test vectors
│   ├── core/                        # crate `tiles-core`: grid maths, pricing, rental rules (no I/O)
│   ├── server/                      # crate `tiles`: axum app, screens, actions, repositories, R2, jobs, `tiles::cli`
│   │   ├── config/default.toml      # config defaults incl. [limits] (compiled in)
│   │   ├── src/db/queries/          # hand-written .sql files
│   │   ├── migrations/              # sqlx SQL migrations
│   │   ├── sqlx.toml                # the macros read TILES_DATABASE_URL
│   │   └── .sqlx/                   # sqlx offline query cache (checked in)
│   ├── clients/
│   │   ├── web/                     # TypeScript + Vite + WebGL2 wall, React + @ehsandar/bui (served under /tiles/)
│   │   │   └── src/                 # shell/ grid/ bui/ islands/ gen/ (generated, do not edit)
│   │   └── ios/                     # Swift + SwiftUI + Metal
│   └── infra/
│       ├── docker-compose.dev.yml   # local: PostgreSQL, MinIO, gateway (Caddy on :8000), project `baldosa`
│       └── minio/init.sh            # creates baldosa-public (anonymous read) and baldosa-private
├── todos/                           # the task manager (todos/docs/todos.md)
│   ├── server/                      # crate `todos`: axum, hand-written SQL, BUI screens and actions
│   └── web/                         # createApp from @ehsandar/bui (served under /todos/)
├── cms/                             # content: pages, blog, mounts and embeds (cms/docs/cms.md)
│   ├── server/                      # crate `cms`: axum, hand-written SQL, templates and documents, admin screens
│   │   └── seed/                    # showcase content (`just cms-seed`)
│   └── web/                         # createApp from @ehsandar/bui (served under /c/)
├── store/                           # the store and the platform wallet (store/docs/store.md)
│   ├── server/                      # crate `store`: axum, hand-written SQL, BUI screens, Stripe, the bus (`just store-seed`)
│   └── web/                         # createApp from @ehsandar/bui (served under /store/)
├── messaging/                       # messages to people: inbox, email, connectors (messaging/docs/messaging.md)
│   ├── server/                      # crate `messaging`: axum, hand-written SQL, the bus, BUI admin and inbox (`just messaging`)
│   └── client/                      # crate `messaging-client`: what apps use to ask for a message (request types, the `<app>.messaging.request` message)
├── identity/                        # crate `identity`: the platform identity service (identity/docs/identity.md)
│   ├── config/default.toml          # defaults incl. [limits] and [apps.*] (compiled in)
│   └── migrations/  src/  .sqlx/
├── platform/                        # what runs the VM (platform/docs/infrastructure.md)
│   ├── caddy/                       # Caddyfile (production gateway), Caddyfile.dev, snippets.caddy
│   ├── cloudflared/config.yml       # tunnel ingress
│   ├── systemd/                     # baldosa.service (every app, ADR-0040), cloudflared, platform-backup (+ timer)
│   ├── config/                      # production.toml (/etc/baldosa/), secrets.example.toml
│   ├── env/                         # templates of cloudflared's and the backup's secret files
│   ├── postgres/setup-host.sh       # PostgreSQL 17 on the VM: roles, databases, pg_hba, ufw
│   ├── postgres/peer-map.sh         # the peer map: OS user baldosa as each app's role (ADR-0040)
│   ├── r2/                          # buckets.json (every R2 bucket and its rules) + apply.sh (just r2-apply)
│   ├── backup/                      # nightly pg_dump → R2, retention, restore, local rehearsal
│   ├── vpn/                         # personal WireGuard VPN (ADR-0014)
│   ├── setup.sh                     # idempotent host setup
│   └── deploy.sh                    # config, releases, rollback, run, smoke, status (`platform` on the VM)
├── admin/web/                       # the admin site at /admin/ (admin/docs/admin.md): createAdminApp, nothing app-specific
├── mosaic/                          # the device and its server (mosaic/docs/platform.md, ADR-0047)
│   ├── server/                      # crate `mosaic`: devices, pairing, the app store (mosaic/docs/pairing.md, apps.md)
│   ├── apps/, contracts/            # the device's apps as BUI packages; what its system offers them
│   ├── web/                         # createApp from @ehsandar/bui (served under /mosaic/)
│   └── device/                      # own toolchain, not part of just check. ESP-IDF firmware: os/, components/, apps/ and ./dev (`just device …`)
├── scribe/{server,web,tinyasr}      # crate `scribe`: sound in, text out (scribe/docs/scribe.md)
├── stats/server/                    # crate `stats`: events in, counts out (stats/docs/stats.md)
├── landing/                         # the landing page (static)
└── .github/workflows/
    ├── rust.yml  bui.yml            # checks of the Rust workspace and of BUI (also called by deploy.yml)
    ├── web.yml  todos.yml  cms.yml  store.yml   # each web app's checks
    └── deploy.yml                   # a v* tag checks, builds and releases production (ADR-0052)
```

## 2. Contracts flow

```mermaid
flowchart LR
    rust[Rust types<br/>bui · tiles] -- schemars --> bui[bui/contracts/bui.schema.json]
    rust -- utoipa --> oas[tiles/contracts/openapi.json]
    rust -- bui-contracts --> fx[bui/contracts/bui-fixtures/]
    core[tiles-core::grid] -- gen-contracts --> gv[tiles/contracts/grid_vectors.json]

    bui -- quicktype --> ts[web: src/gen/*.ts]
    bui -- quicktype --> sw[ios: TilesBUI/Generated/*.swift]
    oas -- openapi-typescript --> ts
    pub[tiles/contracts/public/*.schema.json] -- json-schema-to-typescript --> ts
    oas -- swift-openapi-generator --> sw

    fx --> wt[web conformance tests]
    fx --> it[iOS conformance tests]
    gv --> wt
    gv --> it
```

CI regenerates `bui/contracts/` and `tiles/contracts/` and **fails if the committed files differ**, so a
contract change is always visible in review, and clients are rebuilt against it. `just gen` / `just gen-check`
run both generators.

The shared BUI contracts come from the `bui` crate: `cargo run -p bui --bin bui-contracts -- [--check] [--out-dir DIR]`
writes `bui.schema.json` (schemars, JSON Schema 2020-12) and the conformance fixtures
`bui-fixtures/*.json` + `index.json` ([SDUI §14](../bui/docs/server-driven-ui.md#14-tooling-and-testing)); fixture
files the code no longer produces are deleted by `gen` and reported by `gen-check`. Baldosa's are a
subcommand of its server binary: `baldosa tiles gen-contracts [--check] [--out-dir DIR]` writes `openapi.json`
(utoipa), `public/*.schema.json` and `grid_vectors.json`
(cases computed by `tiles-core::grid` from fixed inputs;
format in [Grid §9](../tiles/docs/grid-and-rendering.md#9-shared-maths-and-conformance-vectors)) with object keys
sorted recursively, two-space indentation and a trailing newline, so output is byte-for-byte
deterministic (`bui::contracts::render`).
`tiles-core/tests/grid_vectors.rs` also checks the committed vectors against the code, and
`bui/rust/tests/fixtures.rs` checks the fixtures against the schema.

## 3. Tooling

| Area | Tool |
|---|---|
| Rust | stable toolchain via `rust-toolchain.toml`; `cargo fmt`, `cargo clippy -D warnings`, `cargo nextest`, `insta` snapshots |
| DB | `sqlx-cli` for migrations; `cargo sqlx prepare --check` in CI |
| Web | Node LTS, `pnpm` (one workspace at the root), TypeScript strict, Vite, React, Tailwind v4, shadcn/ui, ESLint, Prettier, Vitest + Testing Library, Playwright |
| iOS | Xcode (latest stable), Swift 6 strict concurrency, SwiftLint, XCTest / Swift Testing, swift-snapshot-testing |
| Codegen | `quicktype` (BUI → TS/Swift), `openapi-typescript`, `swift-openapi-generator` |
| Tasks | `just` |
| Containers | Docker Desktop / OrbStack; MinIO image `pgsty/minio` (MinIO no longer publishes `minio/minio`) |
| Server config | `figment`: TOML + `BALDOSA_*` env vars (§7) |
| Server CLI | `clap`: `baldosa [serve] · migrate · gen-contracts · admin …` |

## 4. Conventions

- **Commits:** Conventional Commits (`feat(grid): …`, `fix(ledger): …`, `feat(bui): …`, `docs: …`).
- **Branches:** one, `main`, always deployable; no PRs. A session that writes code while another one does uses `just worktree` (below).
- **Decisions:** anything hard to reverse gets an ADR in `docs/adr/`.
- **SQL:** plain SQL only, no ORM or query builder ([ADR-0009](adr/0009-sql-first-no-orm.md)). Queries live in
  repository modules or `.sql` files; values are always bound parameters.
- **BUI changes:** new component/action = protocol doc update + Rust type + fixture + renderer on every live
  client in the same change (or behind a capability flag with a fallback).
- **Errors (Rust):** `thiserror` for domain errors, mapped to API errors / `ActionResult` in one place.
- **No floats for money.** No `unwrap()` outside tests and start-up.
- **Tests:** domain logic → unit tests; repositories, screens and actions → integration tests against a real
  Postgres (`sqlx::test` gives each test an isolated database).
- **Clients hold no business logic.** If a client needs to decide something, the server should send it.

### How a change is made

The steps are skills in `.claude/skills/`, so that every session on every machine works the same way:

| Skill | What it does |
|---|---|
| `feature` | Idea → short design → the owner's go → build → `just check-changed` → try it on the screen → the `reviewer` agent → docs and board → commit on `main` |
| `release` | Only when the owner asks: `just ci`, version, tag, push, watch the deploy, look at the live site, what is left for the owner |
| `board` | Where the work stands (`just state`) and the pending tasks in [board.md](board.md) |
| `adr` | Writes a decision down |

- **`just check-changed`** runs the checks and tests of what changed since `origin/main` and of what depends on it. `just ci` is the full run.
- **`just worktree <name>`** makes a second folder with a branch, for a session that writes while another one does; **`just worktree-done <name>`** puts
  its commits on `main` and removes it. Only on macOS: there it costs about 0.1 GB to make, because `target/` is an APFS clone,
  and up to about 4 GB once every crate was tested in it, against 12 GB for a build from nothing.
  Two folders must never share one `target/`. The development database is shared, so a change with a migration stays in the main folder.
- **`just tidy`** gives disk space back: `target/` grows by several GB on a busy day.
- **The commit guard** (`.claude/hooks/guard-commit.py`) refuses `git add -A` and `git commit -a` in the main folder, where another session may have
  unfinished files. It and the scripts have tests: `python3 scripts/test_scripts.py`.

## 5. Local environment

See the [local development runbook](runbooks/local-development.md).

| Service | Local URL |
|---|---|
| **Gateway (use this)** | `http://localhost:8000/tiles/` (web), `/tiles/api` (API), `/auth` (identity) |
| API (direct, no identity headers) | `http://localhost:8080` |
| Identity service | `http://localhost:8081` (public), `:8082` (internal) |
| Web client (Vite, direct) | `http://localhost:5173/tiles/` |
| Store | `http://localhost:8000/store/` (gateway); server `:8085` (public), `:8086` (internal); Vite `:5177`; Baldosa's internal listener `:8090` |
| Bus | server `:8091` (the admin site's Bus section through `/bus/api`, every app's part of the bus; the upkeep: expired leases, pruning); no web app |
| Messaging | server `:8088` (public: its admin section through `/messaging/api`), `:8089` (internal: apps, the CMS, identity); no web app; each app's inbox through the gateway at `/<app>/inbox` (`messaging_inbox`). Message wording comes from the CMS: on a fresh database, `just cms-seed` then `cms resend --app messaging` |
| iOS client | Simulator → `http://localhost:8080` |
| Postgres (the local container; [ADR-0036](adr/0036-local-dev-database-in-docker.md), [ADR-0034](adr/0034-one-database-schema-per-app.md)) | `localhost:55432/baldosa_dev`, as `<app>_dev` |
| MinIO (R2 stand-in) | `http://localhost:9000` (console `:9001`) |

### Schemas and cross-schema grants

One database per environment (`baldosa`, `baldosa_staging`, `baldosa_dev`), one schema per app, owned by
that app's role, plus `bus` (ADR-0034). `platform/postgres/platform-db.sh` builds it everywhere, CI included.

- An app's SQL never names a schema: its connections set `search_path = <app>, public` (`kit::db`), its
  migrations create their schema and record themselves in `<app>._sqlx_migrations` (`sqlx.toml`).
- An app has **no rights on another app's schema**. When one is truly needed (a foreign key to
  `identity.users`, a read for a report, a trigger for consistency the bus cannot give), the owner approves
  that grant first; it is then a migration **of the owning app**, granting the least it can to the other
  app's role, with a comment naming the reason, and a row below. Prefer the bus for reacting to another
  app's changes.

| Grant (owning app → role) | What | Why | Approved |
|---|---|---|---|
| — | none yet | | |

## 6. Seed data

`just seed` creates a 64 × 64 world, an admin user, a handful of members and a few hundred listings with
generated pictures (solid colours + initials), so the renderers can be developed and profiled without
real content.

It runs `baldosa tiles seed` (migrating first), which:

1. creates `admin@baldosa.test` (role admin) and members `ana@baldosa.test`, `ben@baldosa.test`, … — seed
   users are recognised by the reserved `baldosa.test` domain;
2. renders every picture variant (64 / 256 / 1024 px, lossless WebP) in Rust and uploads it to
   `baldosa-public` as `i/{image_id}/{size}.webp`, with the accent colour stored on the image;
3. places the listings on distinct tiles, denser towards the origin, as real rentals paid through the
   ledger: each member gets a `grant` from the mint and pays one `rent` transfer per tile (7/30/60 days,
   started up to one duration ago, so end dates vary); tiles rented by real members are skipped;
4. queues a full publish and drains it, so `http://localhost:9000/baldosa-public/world.json` and every
   chunk, tile-detail and image URL it leads to resolve.

Re-running is safe: an existing seed is kept and only republished. `just seed --reset` deletes the seed
users (and everything they own, including their bucket objects) and seeds again; the world row is kept
(the world only grows), and chunk versions keep increasing — on a fresh database they start above the
highest `c/…/v{n}.json` already in the bucket — so no immutable key is ever rewritten. Other flags: `--width`, `--height`, `--members`,
`--listings`, `--rng-seed` (`cargo run -p baldosa -- tiles seed --help`). A fresh seed takes about a minute in a
debug build (WebP encoding of the 1024 px variants); re-runs take seconds. `seed` refuses to run when
`environment = "production"`.

## 7. Server configuration

Every app reads its section of one configuration tree ([Apps §4](../kit/docs/app-template.md)); for tiles, later wins:

1. `tiles/server/config/default.toml`, compiled into the binary (so it is always complete). It holds every cap
   from [Limits](../tiles/docs/limits.md) under `[limits.*]`, plus the top-level `environment` and `dev_auth` keys
   and `[server]`, `[auth]`, `[database]`, `[storage]`, `[public]`, `[grid]`, `[world]` (size of the
   world created on first start-up) and `[publisher]` (poll interval, minimum idle wait, batch size,
   concurrency, retry back-off).
2. The top-level `environment` of the tree.
3. The `[tiles]` section of each `--config FILE` (repeatable, or `BALDOSA_CONFIG=a.toml:b.toml`), in order:
   locally `config/dev.toml` and your `config/secrets.toml`.
4. Environment variables `BALDOSA_TILES__<SECTION>__<KEY>` (double underscore between levels), e.g.
   `BALDOSA_TILES__LIMITS__IMAGES__PER_LISTING=12`, `BALDOSA_TILES__DEV_AUTH=1`.

Logging is the process's, not an app's: top-level `[log]` (`format`, `filter`; `RUST_LOG` wins).

Unknown keys are rejected at start-up (typos fail fast), and cross-field rules (e.g. LOD thresholds
strictly increasing, CORS origins being bare `http(s)://host[:port]` origins) are validated. Secrets are
redacted from `Debug` output.

`environment` is `"development"` (default) or `"production"` (`platform/config/production.toml` on the VM).
Production adds a guard that refuses `dev_auth = true`, the local storage keys, and `http://` or
`localhost` / `127.0.0.1` in `public.cdn_base_url` and `server.cors_origins`
([Infrastructure §5](../platform/docs/infrastructure.md#5-configuration-and-secrets)).

`dev_auth` is off by default; `config/dev.toml` turns it on (`[tiles] dev_auth = true`; override with
`BALDOSA_TILES__DEV_AUTH=0 just dev`).
