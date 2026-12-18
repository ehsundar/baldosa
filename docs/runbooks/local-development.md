# Runbook · Local development

The same steps hold on the laptop and on the VM (`/root/code/baldosa`, where Claude Code runs with Remote
Control). Databases are not local: every app uses its schema in `baldosa_dev` on the VM's PostgreSQL over the
WireGuard VPN ([ADR-0032](../adr/0032-dev-databases-on-the-vm.md), [ADR-0034](../adr/0034-one-database-schema-per-app.md)). One branch, `main`; `git pull --ff-only`
before starting.

> Status: server side is real as of M0. Web client commands work once `tiles/clients/web` exists; iOS from M5.

## Prerequisites (macOS)

1. The WireGuard VPN connected (`platform/vpn/README.md`); on the VM itself nothing is needed. Docker
   (Docker Desktop or OrbStack) for MinIO and the gateway only. `psql` / `pg_isready` (`brew install libpq`).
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

## First run

1. Copy the example environment (optional: every value has a working local default):
   ```bash
   cp .env.example .env
   ```
2. Check the dev databases answer, then start MinIO (the local R2 stand-in) and the gateway:
   ```bash
   just db-check
   ```
   ```bash
   just infra-up
   ```
3. Apply migrations (and, from M1, seed data):
   ```bash
   just migrate
   ```
   ```bash
   just seed
   ```
4. Run the identity service, the API and the web client:
   ```bash
   just dev
   ```
   Or run them separately: `just identity`, `just api` and `just web` in three terminals.
5. Open http://localhost:8000/baldosa/ (through the gateway, as in production). Sign in with the dev form on
   the platform sign-in page; list that email in `tiles.auth.admin_emails` (`.env`) to be admin.
   Load the CMS's showcase content once with `just cms-seed`; make yourself an editor with
   `just grant you@example.com cms.editor` (after your first dev sign-in).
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

The compose project is named `baldosa`. PostgreSQL is not in it: see the dev databases below.

| Service | URL | Credentials (local only) |
|---|---|---|
| Gateway (Caddy) | http://localhost:8000 → `/auth`, `/baldosa/api`, `/baldosa/` | — |
| API (direct; no identity headers, so everyone is a visitor) | http://localhost:8080 | — |
| Identity service | http://localhost:8081 (public), :8082 (internal) | — |
| Web client (Vite) | http://localhost:5173/baldosa/ | — |
| Store | http://localhost:8000/store/; server :8085 (public), :8086 (internal); Vite :5177 | — |
| Postgres 17 (on the VM, over the VPN) | `postgres://<app>_dev:<app>_dev@db.vpn.internal:5432/baldosa_dev` for identity, tiles, finexito, cms, store, bus, messaging | role = password (not secrets, ADR-0032); each role owns its schema |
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
| `just db-check` | Do the dev databases answer? (No: connect the VPN.) |
| `just owner-role [--rotate]` | The owner's `owner` login for pgAdmin: every database incl. production, full rights, VPN only, host `db.vpn.internal`; password: `ssh hetzner grep owner: /root/platform-db-credentials` (ADR-0032 §6) |
| `just dev-dbs` | Create or re-assert `baldosa_dev`, its schemas and every `<app>_dev` role on the VM (root SSH; safe to repeat). A new app: add its name to `platform/postgres/dev-dbs.sh` first |
| `just cms` / `just cms-seed` | Run only the CMS (:8084, web :5175) / load and publish its showcase content |
| `just store` / `just store-seed` | Run only the store (:8085/:8086, web :5177) / load its demo catalogue (store/docs/store.md §13) |
| `just grant <email> <role>` | Grant a role (`admin`, `cms.editor`, `baldosa.admin`, `store.admin`, `member`) in the local identity service; `just run identity admin roles` lists them |
| `just infra-up` / `just infra-down` | Start / stop MinIO and the gateway (volumes are kept) |
| `just migrate` | Apply pending migrations to every app's dev database |
| `just migration-add <name>` | New sequential SQL migration in `tiles/server/migrations/` |
| `just db-reset` | Drop Baldosa's schema (`tiles` in `baldosa_dev`), migrate and seed it |
| `just seed` | Seed a demo world and publish it to MinIO (`just seed --reset` recreates it), see [Development §6](../development.md#6-seed-data) |
| `just test` | Rust unit + integration tests against the dev databases (`sqlx::test` makes and drops a database per test), plus web tests when present. The MinIO end-to-end test uses a throw-away bucket and is skipped with a note when MinIO is down; `REQUIRE_MINIO_TESTS=1` makes that a failure |
| `just check` | fmt + clippy (whole workspace) + every app's sqlx cache check + contracts diff + web typecheck/lint (same as CI) |
| `just gen` | Regenerate `tiles/contracts/` from the server, then client types when `tiles/clients/web` exists |
| `just gen-check` | Fail if committed `tiles/contracts/` differ from the generated ones |
| `just sqlx-prepare [app…]` | Refresh each app's `.sqlx/` offline cache after changing a query (commit the result); `--check` only compares |
| `just caddy-check` | Validate the production and local Caddyfiles |
| `just ci` | Everything the GitHub check workflows run (check, test with MinIO required, web builds); run before pushing |
| `just release <tag>` / `just deploy <tag>` / `just deploy-config` | Tag `main` and deploy it to production / re-run the deploy of a `v*` tag / push only `platform/` and `landing/` to the VM ([deploy](../../platform/docs/runbooks/deploy.md)) |
| `just vm-status` / `just rollback <release>` | What runs on the VM / point `baldosa` (every app) or a web build back at its previous release |
| `just backup-rehearse [key]` | Backup → MinIO → restore into a throwaway Postgres, compare row counts ([backup & restore](../../platform/docs/runbooks/backup-restore.md#restore-rehearsal-local)) |

The `baldosa` binary itself: `baldosa [serve]`, `baldosa tiles migrate`, `baldosa tiles gen-contracts [--check]`,
`baldosa tiles admin …` (stubs until M1/M3).

## Troubleshooting

- **A `query!` macro fails to compile:** the dev database must answer and be migrated (`just db-check && just migrate`),
  or build offline from the committed cache with `SQLX_OFFLINE=true`.
- **`just check` fails at `sqlx prepare --check`:** run `just sqlx-prepare` and commit `tiles/server/.sqlx/`.
- **Port already in use:** the shared containers may already run; `just infra-up` reuses them.
- **`just db-check` fails:** the VPN is down (laptop), or `wg0` is down (VM: `wg show`). Never work around it
  by pointing at `localhost:5432` on the VM: that is production.
