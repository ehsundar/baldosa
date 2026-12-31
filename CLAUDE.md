# baldosa.app monorepo — instructions for Claude

This repository holds everything served on `baldosa.app` (ADR-0019): **Baldosa** (`tiles/`, its code name: a wrapping,
zoomable wall of square tiles that people rent with internal coins), the platform sign-in service
(`identity/`), **Tasks** (`todos/`: a task manager, `todos/docs/todos.md`), the **CMS** (`cms/`: pages, the
blog and content other apps mount or embed, `cms/docs/cms.md`), the **store** (`store/`: products sold as
grants to apps, Stripe, invoices, refunds, and the platform coin wallet, `store/docs/store.md`; its wire contract
with apps is `store/docs/store-contract.md`), the shared server-driven
UI **BUI** (`bui/`), **stats** (`stats/`: what happened in the apps, counted from the bus,
`stats/docs/stats.md`), **Scribe** (`scribe/`: what is said near a device, as text, and as sound only if somebody records it,
`scribe/docs/scribe.md`), the shared **bus** (`bus/`: pub/sub, retries and schedules on each app's Postgres,
`bus/docs/bus.md`), the one binary `baldosa` that runs every app (`cli/`, on `kit/`; `kit/docs/app-template.md`), the
VM's configuration (`platform/`), the landing page (`landing/`) and **mosaic** (`mosaic/`: the platform on an ESP32-S3
touchscreen box, firmware in C with its own toolchain and rules, `mosaic/CLAUDE.md`, ADR-0047). The docs are the source of truth: each
module's live in its own `<module>/docs/` (runbooks in `<module>/docs/runbooks/`), and `docs/` keeps only what
spans modules (development guide, ADRs, decision log, status, board, history, local-development runbook). Read
`docs/README.md` (the index of every doc) first, then the docs relevant to your task. The decisions below are Baldosa's unless they say otherwise.

## Non-negotiable decisions (see `docs/adr/`)

- **Server:** Rust, `axum`, `tokio`, PostgreSQL 17. Modular monolith: `tiles-core` (pure domain, no I/O),
  `tiles` (Baldosa's app crate), and the shared `bui` crate (`bui/rust`, the BUI protocol). — ADR-0002, ADR-0020
- **One binary, one app template.** Every server app is a library crate implementing `kit::App` (config,
  start, serve, consume, its own commands in `<app>::cli`), compiled into the `baldosa` binary
  (`baldosa serve [app…]`, `baldosa <app> <command>`). One configuration tree, `[<app>]` per app; each app
  keeps its own Postgres role, named after it. Production runs every app in one process, `baldosa.service`
  (`[serve] apps` says which), as the OS user `baldosa`, which a peer map lets log in as each app's role.
  — ADR-0033, ADR-0040, `kit/docs/app-template.md`
- **Code names are fixed and apart from product labels.** Each app has one code name for everything in
  code and operations (crate, folder, schema, config, app id, URL, permissions, CMS space, templates, bus):
  the tile wall is `tiles`, the task manager `todos`. `baldosa` names only the platform (the binary, the
  databases, `BALDOSA_*`, `baldosa.service`, the BUI protocol's headers). "Baldosa" and "Tasks" are
  product labels: plain text where people read them, no brand configuration. — ADR-0038
- **One database, a schema per app** (`baldosa`; `baldosa_dev` in development): each app's role owns its
  schema (`identity`, `tiles`, `todos`, `cms`, `store`, `messaging`, `mosaic`, `stats`, `scribe`) and its SQL stays unqualified (the
  app's connections put its schema first, `kit::db`). **No reads, writes, joins or foreign keys across
  app schemas** unless the owner has approved that specific grant; it is then a migration of the owning
  app, listed in `docs/development.md` ("Cross-schema grants"). — ADR-0034
- **One bus** (schema `bus`, shared): topics are `<app>.<event>` and only that app publishes them;
  subscriptions belong to an app. Cross-app events are subscriptions to the other app's topics, never HTTP
  callbacks. Synchronous questions between apps are HTTP to the internal listener, also in one process
  (ADR-0044). **All background work is the bus:** no queue tables, polling loops, sweeps that re-queue or
  workers of an app's own; retries and dead letters are the bus's. — ADR-0034, ADR-0041, `bus/docs/bus.md`
- **SQL only. No ORM, no query builder** (no Diesel, SeaORM, SeaQuery, `sqlx::QueryBuilder`). Use `sqlx`
  `query!`/`query_as!`/`query_file_as!` with hand-written SQL, bound parameters only, schema only via
  SQL migrations. — ADR-0009
- **Web (every app): React + Vite + Tailwind v4 + shadcn/ui, static builds only.** Shared pieces live in BUI
  (`bui/`: the `bui` crate and the `@ehsandar/bui` web package); apps add only what is specific to them.
  **Never** Next.js or any server rendering / Node process in production, and never React Native, Expo,
  Flutter, Capacitor, Compose Multiplatform or PixiJS. Baldosa's grid stays hand-written WebGL2; iOS is
  Swift 6 + SwiftUI + Metal. — ADR-0007, ADR-0020
- **Server-driven UI (BUI)** for every screen around the grid; grid, sign-in, image upload, colour picker,
  tile preview are native islands. Data only — no scripts or expressions in BUI. — ADR-0008, `bui/docs/server-driven-ui.md`
- **Process on write, read from the bucket.** Public reads (world, chunks, tile docs, images) come from the
  public bucket; Postgres is the source of truth; a publisher on the bus writes the projection. — ADR-0011, ADR-0041
- **Uploads** go directly to the private bucket via presigned `PUT`; clients send a square crop; the image
  worker publishes variants. First image of a listing = tile. — ADR-0012
- **Zero cookies.** The web signs in like a native app (OAuth code with PKCE); its tokens live in localStorage and
  apps fetch with BUI's `webFetch`. Never add a cookie. A page load carries no sign-in. — ADR-0042
- **Every action needs a permission**, `<app>.<action id>` (admin screens `<app>.admin.view`), checked in the
  app's action dispatcher against `X-Auth-Permissions`. Roles are sets of permission patterns in identity's
  config (`[roles.*]`); people get roles; everyone gets `member`. A new action needs its permission added to a
  role. Admin APIs are BUI like everything else. — ADR-0022, ADR-0023
- **Content belongs to the CMS.** Apps show it at `/<app>/pages/…` (gateway mount, so `/pages/` is reserved in
  every app) and inside screens with BUI's `embed`; never hard-code marketing or help copy that should change
  without a release. — ADR-0021
- **Coins** are a closed-loop, double-entry ledger with integer amounts and idempotency keys. No real payments. — ADR-0004
- **All caps** live in the `[limits]` config, per `tiles/docs/limits.md`. No magic numbers in code.
- **Hosting (all apps):** Cloudflare → tunnel → one native Caddy (`platform/caddy/Caddyfile`); each path goes
  to a process on `127.0.0.1` or a static directory. Every app runs in one process, `baldosa.service`
  (`platform/systemd/`), each on its own loopback ports; web builds are static releases, **containers only for
  Python**; no nginx, no images of our own code. One host PostgreSQL; native services use the Unix socket with
  `peer` auth (the peer map `baldosa`: the one process as each app's role). Secrets in one file,
  `/etc/baldosa/secrets.toml`. Deploys are releases via `platform/deploy.sh`. — ADR-0019, ADR-0040,
  `platform/docs/infrastructure.md`

## Engineering rules

- British English in docs, comments and UI copy.
- Rust: `cargo fmt`, `cargo clippy -- -D warnings`, no `unwrap()`/`expect()` outside tests and start-up,
  `thiserror` for domain errors, integers for money.
- Grid maths must pass `tiles/contracts/grid_vectors.json` on every platform. BUI renderers must pass
  `bui/contracts/bui-fixtures/`. Contracts are generated from the Rust code and committed (`just gen`).
- Tests: domain → unit tests; repositories, screens, actions → integration tests against real Postgres
  (`sqlx::test`). Web → Vitest (+ Playwright where useful). iOS → XCTest / Swift Testing.
- Local infra: `tiles/infra/docker-compose.dev.yml` (PostgreSQL, MinIO as the R2 stand-in, and the gateway). Never use real Cloudflare, Hetzner or Google credentials in code, tests
  or commits.
- Keep docs in step with code: if behaviour differs from a doc, fix the doc in the same commit. Significant,
  hard-to-reverse decisions get a new ADR in `docs/adr/` (next free number) and a row in `docs/README.md`.
  A new doc goes in the `docs/` folder of the module it describes (no number in its name) and gets a row in
  `docs/README.md`; only a doc that spans modules goes in the top-level `docs/`.

## Development environment (every machine)

One developer, several machines: the laptop (macOS) and the VM `hetzner` (Ubuntu, as root, where Claude
Code runs with Remote Control). The same rules hold on each; `hostname` tells you where you are.

- **Databases: the local dev database only** (ADR-0036, ADR-0034). Every app uses its schema in `baldosa_dev`
  in the `postgres` container of `tiles/infra/docker-compose.dev.yml`, on `127.0.0.1:55432`, as its role:
  `postgres://<app>_dev:<app>_dev@localhost:55432/baldosa_dev`. The apps' defaults, the justfile and
  `.cargo/config.toml` already use it. Each machine has its own data. `just setup` prepares a new machine or
  worktree (`pnpm install`, `just infra-up`, `just migrate`, `cms seed`); `just db-check` says whether the
  database answers (if not: `just db-up`).
- Apps run natively (`just dev`, or `just serve <app…>` plus a web app's `pnpm -C <app>/web dev`); Docker runs
  only PostgreSQL, MinIO and the gateway (`just infra-up`). Open apps through the gateway,
  `http://localhost:8000/<app>/`, and sign in with the dev form; `just dev-user <email> <role>` makes a
  person with a role before their first sign-in. In the desktop app, `.claude/launch.json` has the same
  commands for the preview pane ([local development](docs/runbooks/local-development.md)).
- **Never** connect to the production (`baldosa`) or staging (`baldosa_staging`) database, nor to the VM's
  old `baldosa_dev` (ADR-0032, retired), never use the owner's `owner` login (it is the owner's own, for
  debugging), never use the `postgres` superuser of the VM or `sudo -u postgres` for development, and never point
  a dev command at `localhost:5432` on the VM (that is production's port; the local container is on 55432).
  Never open 5432 beyond the VPN.
- A new app gets its schema and dev role by adding its name to `platform/postgres/dev-local.sh` and running
  `just db-roles`.
- `DEV_PG` (host:port) points the justfile's recipes at another Postgres with the same `_dev` roles.
- **On the VM, production runs next to you.** Don't touch the live services or their files: the systemd
  units (`baldosa.service`, the old `baldosa@<app>` until they are removed, the backup), `/opt/baldosa`,
  `/opt/platform`, `/etc/baldosa` (its configuration and secrets), PostgreSQL's `pg_hba.conf` and
  `pg_ident.conf`, the Caddy and cloudflared config, `/root/platform-db-credentials`, `/root/*.env`, the firewall, WireGuard. Changes to them
  go through `platform/` in Git and a release / `just deploy-config`, when the owner says so. The VM has
  2 vCPUs and 4 GB shared with production: one cargo build at a time (one `target/` for the workspace: clean
it when the disk fills), no `just dev` (it starts every app), stop the dev containers (`just infra-down`)
  when you are done, and stop anything else you started.
- Work lives in `/root/code/baldosa` on the VM and `~/Work/ehsundar/baldosa` on the laptop.

## How work is done

- **Skills** (`.claude/skills/`): `feature` for building or changing anything, `release` when the owner asks for a release,
  `board` for "what is left?" and "is it live?", `adr` for decisions. Follow them without being told to.
- **Pending tasks are on `docs/board.md`** and nowhere else (`B-12`). `docs/STATUS.md` is one page on what exists now;
  `docs/history.md` is the record. What you leave open goes on the board before you finish.
- **A change is done** when `just check-changed` passes, it was tried on the screen, the `reviewer` agent found nothing that
  must be fixed (small changes: your own look at the diff), and docs and board are right.
- **Disk is scarce** on the laptop: never build in a worktree that `just worktree` did not make, and run `just tidy` below
  15 GiB free (`just state` shows it).

## Git

- **One branch: `main`.** No feature branches or PRs: commit straight to `main`. The one exception: when another
  session is writing in the main folder, work in `just worktree <name>` and finish with `just worktree-done <name>`
  (on the Mac; on the VM one session writes at a time).
  In the main folder add files by name (a hook refuses `git add -A` and `commit -a`), and never stash, reset or
  restore files that you did not change. Start with
  `git pull --ff-only` (the other machine may have pushed), commit in small steps once the checks for what
  changed pass, and push only when the owner asks. Pushes to `main` run no CI (`just ci` runs the same checks locally). Pushing
  a `v*` tag checks, builds and deploys production on GitHub (ADR-0052; fallback: `just release`), so never push a tag or release unless the owner asks.
- Conventional Commits (`feat(grid): …`, `fix(ledger): …`, `docs: …`).
- **Never** mention Claude, Anthropic or Claude Code in commit messages, and no `Co-Authored-By` trailers.
- Never commit secrets (`.env`, keys, tokens). Never push unless the user explicitly asks. Never rewrite
  published history.

## Commands (once the skeleton exists)

`just setup` · `just dev` · `just serve <app…>` · `just check-changed` · `just test` · `just check` · `just ci` · `just state` · `just gen` · `just migrate` ·
`just seed` · `just dev-user <email> <role>` · `just run <app> …` — see `docs/development.md` and
`docs/runbooks/local-development.md`.
