# ehsandar.dev monorepo — instructions for Claude

This repository holds everything served on `ehsandar.dev` (ADR-0019): **Baldosa** (`baldosa/`: a wrapping,
zoomable wall of square tiles that people rent with internal coins), the platform sign-in service
(`identity/`), **Finexito** (`finexito/`: a task manager, `docs/17-finexito.md`), the **CMS** (`cms/`: pages, the
blog and content other apps mount or embed, `docs/18-cms.md`), the **store** (`store/`: products sold as
grants to apps, Stripe, invoices, refunds, and the platform coin wallet, `docs/20-store.md`; its wire contract
with apps is `docs/20-store-contract.md`), the shared server-driven
UI **BUI** (`bui/`), the shared **bus** (`bus/`: pub/sub, retries and schedules on each app's Postgres,
`docs/21-bus.md`), the VM's configuration (`platform/`) and the landing page (`landing/`). `docs/` is the
source of truth. Read `docs/README.md` first,
then the docs relevant to your task. The decisions below are Baldosa's unless they say otherwise.

## Non-negotiable decisions (see `docs/adr/`)

- **Server:** Rust, `axum`, `tokio`, PostgreSQL 17. Modular monolith: `baldosa-core` (pure domain, no I/O),
  `baldosa-api` (binary), and the shared `bui` crate (`bui/rust`, the BUI protocol). — ADR-0002, ADR-0020
- **SQL only. No ORM, no query builder** (no Diesel, SeaORM, SeaQuery, `sqlx::QueryBuilder`). Use `sqlx`
  `query!`/`query_as!`/`query_file_as!` with hand-written SQL, bound parameters only, schema only via
  SQL migrations. — ADR-0009
- **Web (every app): React + Vite + Tailwind v4 + shadcn/ui, static builds only.** Shared pieces live in BUI
  (`bui/`: the `bui` crate and the `@ehsandar/bui` web package); apps add only what is specific to them.
  **Never** Next.js or any server rendering / Node process in production, and never React Native, Expo,
  Flutter, Capacitor, Compose Multiplatform or PixiJS. Baldosa's grid stays hand-written WebGL2; iOS is
  Swift 6 + SwiftUI + Metal. — ADR-0007, ADR-0020
- **Server-driven UI (BUI)** for every screen around the grid; grid, sign-in, image upload, colour picker,
  tile preview are native islands. Data only — no scripts or expressions in BUI. — ADR-0008, `docs/12-server-driven-ui.md`
- **Process on write, read from the bucket.** Public reads (world, chunks, tile docs, images) come from the
  public bucket; Postgres is the source of truth; a publisher writes the projection via an outbox. — ADR-0011
- **Uploads** go directly to the private bucket via presigned `PUT`; clients send a square crop; the image
  worker publishes variants. First image of a listing = tile. — ADR-0012
- **Every action needs a permission**, `<app>.<action id>` (admin screens `<app>.admin.view`), checked in the
  app's action dispatcher against `X-Auth-Permissions`. Roles are sets of permission patterns in identity's
  config (`[roles.*]`); people get roles; everyone gets `member`. A new action needs its permission added to a
  role. Admin APIs are BUI like everything else. — ADR-0022, ADR-0023
- **Content belongs to the CMS.** Apps show it at `/<app>/pages/…` (gateway mount, so `/pages/` is reserved in
  every app) and inside screens with BUI's `embed`; never hard-code marketing or help copy that should change
  without a release. — ADR-0021
- **Coins** are a closed-loop, double-entry ledger with integer amounts and idempotency keys. No real payments. — ADR-0004
- **All caps** live in the `[limits]` config, per `docs/14-limits.md`. No magic numbers in code.
- **Hosting (all apps):** Cloudflare → tunnel → one native Caddy (`platform/caddy/Caddyfile`); each path goes
  to a process on `127.0.0.1` or a static directory. Rust services are systemd units (`platform/systemd/`),
  web builds are static releases, **containers only for Python**; no nginx, no images of our own code. One host
  PostgreSQL; native services use the Unix socket with `peer` auth. Deploys are releases via
  `platform/deploy.sh`. — ADR-0019, `docs/09-infrastructure.md`

## Engineering rules

- British English in docs, comments and UI copy.
- Rust: `cargo fmt`, `cargo clippy -- -D warnings`, no `unwrap()`/`expect()` outside tests and start-up,
  `thiserror` for domain errors, integers for money.
- Grid maths must pass `baldosa/contracts/grid_vectors.json` on every platform. BUI renderers must pass
  `bui/contracts/bui-fixtures/`. Contracts are generated from the Rust code and committed (`just gen`).
- Tests: domain → unit tests; repositories, screens, actions → integration tests against real Postgres
  (`sqlx::test`). Web → Vitest (+ Playwright where useful). iOS → XCTest / Swift Testing.
- Local infra: `baldosa/infra/docker-compose.dev.yml` (Postgres + MinIO as the R2 stand-in). Never use real
  Cloudflare, Hetzner or Google credentials in code, tests or commits.
- Keep docs in step with code: if behaviour differs from a doc, fix the doc in the same commit. Significant,
  hard-to-reverse decisions get a new ADR in `docs/adr/` (next free number) and a row in `docs/README.md`.

## Git

- Conventional Commits (`feat(grid): …`, `fix(ledger): …`, `docs: …`).
- **Never** mention Claude, Anthropic or Claude Code in commit messages, and no `Co-Authored-By` trailers.
- Never commit secrets (`.env`, keys, tokens). Never push unless the user explicitly asks. Never rewrite
  published history.

## Commands (once the skeleton exists)

`just dev` · `just test` · `just check` · `just gen` · `just migrate` · `just seed` — see `docs/10-development.md`.
