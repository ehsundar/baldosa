# Runbook · Local development

The same steps hold on the laptop and on the VM (`/root/code/baldosa`, where Claude Code runs with Remote
Control). Databases are not local: every app uses its `<app>_dev` database on the VM's PostgreSQL over the
WireGuard VPN ([ADR-0032](../adr/0032-dev-databases-on-the-vm.md)). One branch, `main`; `git pull --ff-only`
before starting.

> Status: server side is real as of M0. Web client commands work once `baldosa/clients/web` exists; iOS from M5.

## Prerequisites (macOS)

1. The WireGuard VPN connected (`platform/vpn/README.md`); on the VM itself nothing is needed. Docker
   (Docker Desktop or OrbStack) for MinIO and the gateway only. `psql` / `pg_isready` (`brew install libpq`).
2. Rust via `rustup` (`baldosa/server/rust-toolchain.toml` pins the stable channel).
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
   the platform sign-in page; list that email in `BALDOSA_AUTH__ADMIN_EMAILS` (`.env`) to be admin.
   Load the CMS's showcase content once with `just cms-seed`; make yourself an editor with
   `just grant you@example.com cms.editor` (after your first dev sign-in).
   The store (http://localhost:8000/store/) needs its demo catalogue once: `just store-seed`; its admin
   sections need `just grant you@example.com store.admin`. Payments use the dev provider (a *Pay* / *Fail*
   page at `/store/checkout/dev/{order}`); for Stripe test mode put test keys in `.env`
   (`STORE_STRIPE__SECRET_KEY`, `STORE_STRIPE__WEBHOOK_SECRET`, `STORE_PAYMENTS__PROVIDER=stripe`) and run
   `stripe listen --forward-to localhost:8000/store/api/webhooks/stripe`.
   Stripe test mode, step by step: (1) `stripe login` once; (2) `stripe listen --forward-to
   localhost:8000/store/api/webhooks/stripe` prints a `whsec_…` secret, which is `STORE_STRIPE__WEBHOOK_SECRET`
   (it changes per `stripe listen` session unless you keep the CLI's device secret); (3) the `sk_test_…` key
   from the dashboard is `STORE_STRIPE__SECRET_KEY`; never a live key locally; (4) restart the store and buy
   with a test card (`4242 4242 4242 4242`, any future date, any CVC). The order page shows "Confirming your
   payment…" until the webhook arrives; `stripe trigger checkout.session.completed` sends a synthetic event
   (it has no store order, so the store skips it). Missed webhooks are picked up by the reconciler after
   `limits.stripe.reconcile_after_secs`; refunds are on the admin order screen (`/admin/orders/{id}`).
6. iOS (M5): open `baldosa/clients/ios/Baldosa.xcodeproj`, choose the *Local* scheme (API at `http://localhost:8080`), run on a simulator.

## Local services

The compose project is named `baldosa`. PostgreSQL is not in it: see the dev databases below.

| Service | URL | Credentials (local only) |
|---|---|---|
| Gateway (Caddy) | http://localhost:8000 → `/auth`, `/baldosa/api`, `/baldosa/` | — |
| API (direct; no identity headers, so everyone is a visitor) | http://localhost:8080 | — |
| Identity service | http://localhost:8081 (public), :8082 (internal) | — |
| Web client (Vite) | http://localhost:5173/baldosa/ | — |
| Store | http://localhost:8000/store/; server :8085 (public), :8086 (internal); Vite :5177 | — |
| Postgres 17 (on the VM, over the VPN) | `postgres://<app>_dev:<app>_dev@db.vpn.internal:5432/<app>_dev` for identity, baldosa, finexito, cms, store, bus, messaging | role = password = database (not secrets, ADR-0032) |
| MinIO S3 API | http://localhost:9000 | `baldosa-dev` / `baldosa-dev-secret` |
| MinIO console | http://localhost:9001 | same |
| Local CDN (public bucket) | http://localhost:9000/baldosa-public | anonymous read |

Buckets: `baldosa-public` (anonymous read, same key layout as R2) and `baldosa-private` (no anonymous
access; browsers upload with presigned `PUT`, CORS allows `http://localhost:8000` and `http://localhost:5173`).

## Configuration

The server reads `baldosa/server/config/default.toml` (compiled in), then an optional file given by `--config FILE`
or `BALDOSA_CONFIG`, then environment variables `BALDOSA_<SECTION>__<KEY>` (double underscore between levels),
e.g. `BALDOSA_LOG__FORMAT=json`, `BALDOSA_LIMITS__IMAGES__PER_LISTING=12`, `BALDOSA_DEV_AUTH=1`.
`DATABASE_URL` is read as-is. `just` loads `.env` from the repository root; `baldosa/server/.cargo/config.toml`
supplies the local `DATABASE_URL` default to plain `cargo` commands.

## Google sign-in locally

Optional: add `http://localhost:8000/auth/google/callback` to the **Authorised redirect URIs** of a web OAuth
client and put its id and secret in `.env` as `IDENTITY_GOOGLE__CLIENT_ID` and `IDENTITY_GOOGLE__CLIENT_SECRET`.
Without them the sign-in page offers only the dev form (`IDENTITY_DEV_AUTH=true`, set by `just dev` and
`just identity`).

## Everyday commands

| Command | Does |
|---|---|
| `just dev` | Infra up, migrate, identity on :8081/:8082, API on :8080, web on :5173, all behind the gateway on :8000 |
| `just identity` / `just api` / `just web` | Run one part only |
| `just db-check` | Do the dev databases answer? (No: connect the VPN.) |
| `just owner-role [--rotate]` | The owner's `owner` login for pgAdmin: every database incl. production, full rights, VPN only, host `db.vpn.internal`; password: `ssh hetzner grep owner: /root/platform-db-credentials` (ADR-0032 §6) |
| `just dev-dbs` | Create or re-assert every `<app>_dev` role and database on the VM (root SSH; safe to repeat). A new app: add its name to `platform/postgres/dev-dbs.sh` first |
| `just cms` / `just cms-seed` | Run only the CMS (:8084, web :5175) / load and publish its showcase content |
| `just store` / `just store-seed` | Run only the store (:8085/:8086, web :5177) / load its demo catalogue (docs/20-store.md §13) |
| `just grant <email> <role>` | Grant a role (`admin`, `cms.editor`, `baldosa.admin`, `store.admin`, `member`) in the local identity service; `cd identity && cargo run -- roles` lists them |
| `just infra-up` / `just infra-down` | Start / stop MinIO and the gateway (volumes are kept) |
| `just migrate` | Apply pending migrations to every app's dev database |
| `just migration-add <name>` | New sequential SQL migration in `baldosa/server/migrations/` |
| `just db-reset` | Drop, recreate, migrate and seed `baldosa_dev` |
| `just seed` | Seed a demo world and publish it to MinIO (`just seed --reset` recreates it), see [Development §6](../10-development.md#6-seed-data) |
| `just test` | Rust unit + integration tests against the dev databases (`sqlx::test` makes and drops a database per test), plus web tests when present. The MinIO end-to-end test uses a throw-away bucket and is skipped with a note when MinIO is down; `REQUIRE_MINIO_TESTS=1` makes that a failure |
| `just check` | fmt + clippy + sqlx cache checks (server and identity) + contracts diff + web typecheck/lint (same as CI) |
| `just gen` | Regenerate `baldosa/contracts/` from the server, then client types when `baldosa/clients/web` exists |
| `just gen-check` | Fail if committed `baldosa/contracts/` differ from the generated ones |
| `just sqlx-prepare` | Refresh the `baldosa/server/.sqlx/` offline cache after changing a query (commit the result) |
| `just caddy-check` | Validate the production and local Caddyfiles |
| `just ci` | Everything the GitHub check workflows run (check, test with MinIO required, web builds); run before pushing |
| `just release <tag>` / `just deploy <tag>` / `just deploy-config` | Tag `main` and deploy it to production / re-run the deploy of a `v*` tag / push only `platform/` and `landing/` to the VM ([deploy](deploy.md)) |
| `just vm-status` / `just rollback <app>` | What runs on the VM / point an app back at its previous release |
| `just backup-rehearse [key]` | Backup → MinIO → restore into a throwaway Postgres, compare row counts ([backup & restore](backup-restore.md#restore-rehearsal-local)) |

The `baldosa` binary itself: `baldosa [serve]`, `baldosa migrate`, `baldosa gen-contracts [--check]`,
`baldosa admin …` (stubs until M1/M3).

## Troubleshooting

- **A `query!` macro fails to compile:** the dev database must answer and be migrated (`just db-check && just migrate`),
  or build offline from the committed cache with `SQLX_OFFLINE=true`.
- **`just check` fails at `sqlx prepare --check`:** run `just sqlx-prepare` and commit `baldosa/server/.sqlx/`.
- **Port already in use:** the shared containers may already run; `just infra-up` reuses them.
- **`just db-check` fails:** the VPN is down (laptop), or `wg0` is down (VM: `wg show`). Never work around it
  by pointing at `localhost:5432` on the VM: that is production.
