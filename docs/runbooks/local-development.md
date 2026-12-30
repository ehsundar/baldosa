# Runbook · Local development

The same steps hold on the laptop and on the VM (`/root/code/baldosa`, where Claude Code runs with Remote
Control). The apps run natively; Docker runs only PostgreSQL (`baldosa_dev`, a schema per app, on
127.0.0.1:55432), MinIO and the gateway ([ADR-0036](../adr/0036-local-dev-database-in-docker.md),
[ADR-0034](../adr/0034-one-database-schema-per-app.md)). Each machine has its own data. One branch, `main`;
`git pull --ff-only` before starting.

> Status: server side is real as of M0. Web client commands work once `tiles/clients/web` exists; iOS from M5.

## Prerequisites (macOS)

1. Docker (Docker Desktop or OrbStack) for PostgreSQL, MinIO and the gateway. `psql` / `pg_isready`
   (`brew install libpq`). No VPN: it is only for the VM and production.
2. Rust via `rustup` (`tiles/server/rust-toolchain.toml` pins the stable channel).
3. Node LTS + `pnpm` (`corepack enable`).
4. Tools:
   ```bash
   cargo install sqlx-cli --version 0.9.1 --no-default-features --features postgres,rustls --locked
   ```
   ```bash
   brew install just
   ```
5. For iOS (M5): Xcode (latest stable) + iOS Simulator; `brew install swiftlint`.
6. gitleaks, for the pre-commit secret scan (`brew install gitleaks`). Without it the hook warns and lets
   the commit through.

## First run

1. Copy the example environment (optional: every value has a working local default):
   ```bash
   cp .env.example .env
   ```
2. Set everything up: the Git hooks, the web dependencies, PostgreSQL (its roles and schemas are made on
   its first start), MinIO and the gateway, every app's migrations, and the CMS's showcase content:
   ```bash
   just setup
   ```
3. Seed Baldosa's demo world (optional):
   ```bash
   just seed
   ```
4. Run every app and web dev server:
   ```bash
   just dev
   ```
   Or only what you need, for example the CMS: `just serve identity cms` and `pnpm -C cms/web dev`
   (identity is needed to sign in). `just infra-up` must have run (it is idempotent).
5. Open http://localhost:8000/c/, /tiles/, /todos/, /store/ or /admin/ (through the gateway, as in
   production). Sign in with the dev form on the platform sign-in page (no password). To have a role from
   the first sign-in, create the person first:
   ```bash
   just dev-user you@example.test cms.editor
   ```
   Roles: `admin`, `platform.admin`, `cms.editor`, and `<app>.admin` for tiles, todos, store, messaging, mosaic, stats and bus (`just run identity admin
   roles`). A role granted to someone already signed in takes effect after they sign out and in again.
   Baldosa's admin is the role `tiles.admin` (or `admin`), like every other app's (ADR-0037).
   The store (http://localhost:8000/store/) needs its demo catalogue once: `just store-seed`; its admin
   sections need `just grant you@example.com store.admin`. Payments use the dev provider (a *Pay* / *Fail*
   page at `/store/checkout/dev/{order}`); for Stripe test mode put test keys in `.env`
   (`store.stripe.secret_key`, `store.stripe.webhook_secret`, `store.payments.provider=stripe`) and run
   `stripe listen --forward-to localhost:8000/store/api/webhooks/stripe`.
   Stripe test mode, step by step: (1) `stripe login` once; (2) `stripe listen --forward-to
   localhost:8000/store/api/webhooks/stripe` prints a `whsec_…` secret, which is `store.stripe.webhook_secret`
   (it changes per `stripe listen` session unless you keep the CLI's device secret); (3) the `sk_test_…` key
   from the dashboard is `store.stripe.secret_key`; never a live key locally; (4) restart the store and buy
   with a test card (`4242 4242 4242 4242`, any future date, any CVC). The order page shows "Confirming your
   payment…" until the webhook arrives; `stripe trigger checkout.session.completed` sends a synthetic event
   (it has no store order, so the store skips it). Missed webhooks are picked up by the reconciler after
   `limits.stripe.reconcile_after_secs`; refunds are on the admin order screen (`/admin/orders/{id}`).
6. iOS (M5): open `tiles/clients/ios/Baldosa.xcodeproj`, choose the *Local* scheme (API at `http://localhost:8080`), run on a simulator.

## Local services

The compose project is named `baldosa`, shared by every worktree (`just infra-up` starts it,
`just infra-down` stops it; data volumes are kept).

| Service | URL | Credentials (local only) |
|---|---|---|
| Gateway (Caddy) | http://localhost:8000 → `/auth`, `/tiles/api`, `/tiles/` | — |
| API (direct; no identity headers, so everyone is a visitor) | http://localhost:8080 | — |
| Identity service | http://localhost:8081 (public), :8082 (internal) | — |
| Web client (Vite; signed out there, sign in through the gateway: tokens belong to one origin) | http://localhost:5173/tiles/ | — |
| Store | http://localhost:8000/store/; server :8085 (public), :8086 (internal); Vite :5177 | — |
| Postgres 17 (container `postgres`) | `postgres://<app>_dev:<app>_dev@localhost:55432/baldosa_dev` for identity, tiles, todos, cms, store, bus, messaging; superuser `postgres`/`postgres` | role = password (not secrets, ADR-0036); each role owns its schema |
| CMS | http://localhost:8000/c/; server :8084 (public), :8087 (internal); Vite :5175 | — |
| MinIO S3 API | http://localhost:9000 | `baldosa-dev` / `baldosa-dev-secret` |
| MinIO console | http://localhost:9001 | same |
| Local CDN (public bucket) | http://localhost:9000/baldosa-public | anonymous read |

Buckets: `baldosa-public` (anonymous read, same key layout as R2) and `baldosa-private` (no anonymous
access; browsers upload with presigned `PUT`, CORS allows `http://localhost:8000` and `http://localhost:5173`).

## Configuration

Every app runs from the one binary `baldosa` ([Apps](../../kit/docs/app-template.md)). Each reads its compiled-in defaults
(`<app>/config/default.toml`, already development values), then `config/dev.toml` (committed) and your
`config/secrets.toml` (ignored by Git; shape in `config/secrets.example.toml`), then environment variables
`BALDOSA_<APP>__<SECTION>__<KEY>`, e.g. `BALDOSA_TILES__LIMITS__IMAGES__PER_LISTING=12`. `just` passes both
files and loads `.env` from the repository root. The root `.cargo/config.toml` gives the sqlx macros each
app's dev database (`<APP>_DATABASE_URL`); tests read `DATABASE_URL`, which `just test` sets per crate.

## Google sign-in locally

Optional: add `http://localhost:8000/auth/google/callback` to the **Authorised redirect URIs** of a web OAuth
client and put its id and secret in `config/secrets.toml` as `identity.google.client_id` and
`identity.google.client_secret`. Without them the sign-in page offers only the dev form (`[identity]
dev_auth = true` in `config/dev.toml`).

## Everyday commands

| Command | Does |
|---|---|
| `just dev` | Infra up, migrate, `baldosa serve` (every app: identity :8081/:8082, tiles :8080, …), the web dev servers, all behind the gateway on :8000 |
| `just identity` / `just api` / `just web` | Run one part only (`just api` = `baldosa serve tiles`) |
| `just serve [app…] [--http] [--bus]` / `just run <app> <command>…` | `baldosa serve …` / one of an app's commands, with `config/dev.toml` (+ `config/secrets.toml`), e.g. `just run tiles admin world` |
| `just setup` | First run of a machine or worktree: `hooks`, `pnpm install`, `infra-up`, `migrate`, `cms seed` |
| `just hooks` | Use `.githooks`: pre-commit refuses staged secrets (gitleaks); known test values are in `.gitleaksignore` |
| `just db-up` / `just db-check` | Start only PostgreSQL / does it answer? |
| `just db-psql [app]` | `psql` as that app's role (default `tiles`) |
| `just db-roles` | Create missing `<app>_dev` roles and schemas again. A new app: add its name to `platform/postgres/dev-local.sh` first |
| `just db-recreate` | Throw the local database away and make it again, migrated and empty |
| `just dev-user <email> <role>` | Create a person in the local identity and grant a role, before their first dev sign-in |
| `just owner-role [--rotate]` | The owner's `owner` login on the VM, for debugging: every database incl. production, full rights, VPN only, host `db.vpn.internal`; password: `ssh hetzner grep owner: /root/platform-db-credentials` (ADR-0032 §6) |
| `just cms` / `just cms-seed` | Run only the CMS (:8084, web :5175) / load and publish its showcase content |
| `just store` / `just store-seed` | Run only the store (:8085/:8086, web :5177) / load its demo catalogue (store/docs/store.md §13) |
| `just grant <email> <role>` | Grant a role (`admin`, `cms.editor`, `tiles.admin`, `store.admin`, `member`) in the local identity service; `just run identity admin roles` lists them |
| `just infra-up` / `just infra-down` | Start / stop PostgreSQL, MinIO and the gateway (volumes are kept) |
| `just migrate` | Apply pending migrations to every app's dev database |
| `just migration-add <name>` | New sequential SQL migration in `tiles/server/migrations/` |
| `just db-reset` | Drop Baldosa's schema (`tiles` in `baldosa_dev`), migrate and seed it |
| `just seed` | Seed a demo world and publish it to MinIO (`just seed --reset` recreates it), see [Development §6](../development.md#6-seed-data) |
| `just test` | Rust unit + integration tests against the local dev database (`sqlx::test` makes and drops a database per test), plus web tests when present. The MinIO end-to-end test uses a throw-away bucket and is skipped with a note when MinIO is down; `REQUIRE_MINIO_TESTS=1` makes that a failure |
| `just check` | fmt + clippy (whole workspace) + every app's sqlx cache check + contracts diff + web typecheck/lint (same as CI) |
| `just check-changed [base]` | Only the checks and tests of what changed since `origin/main`, and of what depends on it (`--list` to see them) |
| `just test-device` | The device's tests that run on this computer (part of `just test`) |
| `just state` | What is not committed, pushed or released; the last deploys; disk |
| `just worktree <name>` / `just worktree-done <name>` | A second folder for a parallel session, almost free of disk space / merge it into `main` and remove it ([Development §4](../development.md#how-a-change-is-made)) |
| `just tidy` | Remove old build files from `target/` (`--all`: all of them) |
| `just gen` | Regenerate `tiles/contracts/` from the server, then client types when `tiles/clients/web` exists |
| `just gen-check` | Fail if committed `tiles/contracts/` differ from the generated ones |
| `just sqlx-prepare [app…]` | Refresh each app's `.sqlx/` offline cache after changing a query (commit the result); `--check` only compares |
| `just caddy-check` | Validate the production and local Caddyfiles |
| `just ci` | Everything the GitHub check workflows run (check, test with MinIO required, web builds); run before pushing |
| `just release` / `just deploy-config` | Check, build and deploy `main` to production from this machine / push only `platform/` and `landing/` to the VM ([deploy](../../platform/docs/runbooks/deploy.md)) |
| `just vm-status` / `just rollback <release>` | What runs on the VM / point `baldosa` (every app) or a web build back at its previous release |
| `just backup-rehearse [key]` | Backup → MinIO → restore into a throwaway Postgres, compare row counts ([backup & restore](../../platform/docs/runbooks/backup-restore.md#restore-rehearsal-local)) |

The `baldosa` binary itself: `baldosa [serve]`, `baldosa tiles migrate`, `baldosa tiles gen-contracts [--check]`,
`baldosa tiles admin …` (stubs until M1/M3).

## Troubleshooting

- **A `query!` macro fails to compile:** the dev database must answer and be migrated (`just db-up && just migrate`),
  or build offline from the committed cache with `SQLX_OFFLINE=true`.
- **`just check` fails at `sqlx prepare --check`:** run `just sqlx-prepare` and commit `tiles/server/.sqlx/`.
- **Port already in use:** the shared containers may already run; `just infra-up` reuses them.
- **`just db-check` fails:** Docker is not running, or the container is not up: `just db-up`. Never point a
  dev command at `localhost:5432` on the VM: that is production.

## Claude Code's preview

`.claude/launch.json` names the same commands for the desktop app's preview pane: `apps` (every app),
`identity-cms`, `identity-tiles`, and each web dev server (`cms-web`, `tiles-web`, `todos-web`,
`admin-web`, `store-web`). Run `just infra-up` first; open the gateway (http://localhost:8000/…), not the
Vite port, so sign-in and the API work.
