# Runbook · Local development

> Status: server side is real as of M0. Web client commands work once `clients/web` exists; iOS from M5.

## Prerequisites (macOS)

1. Docker runtime (Docker Desktop or OrbStack).
2. Rust via `rustup` (`server/rust-toolchain.toml` pins the stable channel).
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
2. Start Postgres and MinIO (the local R2 stand-in) and create the buckets:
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
4. Run the API, and the web client if `clients/web` exists:
   ```bash
   just dev
   ```
   Or run them separately: `just api` and, in a second terminal, `just web`.
5. Open http://localhost:5173 (web) or check the API: `curl localhost:8080/healthz`.
6. iOS (M5): open `clients/ios/Baldosa.xcodeproj`, choose the *Local* scheme (API at `http://localhost:8080`), run on a simulator.

## Local services

The compose project is named `baldosa`, so every git worktree shares the same containers and volumes.

| Service | URL | Credentials (local only) |
|---|---|---|
| API | http://localhost:8080 | — |
| Web client (Vite) | http://localhost:5173 | — |
| Postgres 17 | `postgres://baldosa:baldosa@localhost:5432/baldosa` | `baldosa` / `baldosa` |
| MinIO S3 API | http://localhost:9000 | `baldosa-dev` / `baldosa-dev-secret` |
| MinIO console | http://localhost:9001 | same |
| Local CDN (public bucket) | http://localhost:9000/baldosa-public | anonymous read |

Buckets: `baldosa-public` (anonymous read, same key layout as R2) and `baldosa-private` (no anonymous
access; browsers upload with presigned `PUT`, CORS allows `http://localhost:5173`).

## Configuration

The server reads `server/config/default.toml` (compiled in), then an optional file given by `--config FILE`
or `BALDOSA_CONFIG`, then environment variables `BALDOSA_<SECTION>__<KEY>` (double underscore between levels),
e.g. `BALDOSA_LOG__FORMAT=json`, `BALDOSA_LIMITS__IMAGES__PER_LISTING=12`, `BALDOSA_DEV_AUTH=1`.
`DATABASE_URL` is read as-is. `just` loads `.env` from the repository root; `server/.cargo/config.toml`
supplies the local `DATABASE_URL` default to plain `cargo` commands.

## Google sign-in locally

Add `http://localhost:5173` to the **Authorised JavaScript origins** of the web OAuth client and put the
client id in `.env` as `BALDOSA_AUTH__GOOGLE_WEB_CLIENT_ID`; the API accepts it as an audience and publishes
it to the web app in `GET /v1/config` (`auth.google_web_client_id`). Without a Google client, use the dev
sign-in (`BALDOSA_DEV_AUTH=1`; `just dev` and `just api` set it): `POST /v1/auth/dev {"email": …, "admin": true}`.

## Everyday commands

| Command | Does |
|---|---|
| `just dev` | Infra up, migrate, API on :8080 and web on :5173 (API only if `clients/web` is missing) |
| `just api` / `just web` | Run one side only |
| `just infra-up` / `just infra-down` | Start / stop Postgres and MinIO (volumes are kept) |
| `just migrate` | Apply pending migrations (`baldosa migrate`) |
| `just migration-add <name>` | New sequential SQL migration in `server/migrations/` |
| `just db-reset` | Drop, recreate, migrate, seed |
| `just seed` | Seed a demo world and publish it to MinIO (`just seed --reset` recreates it), see [Development §6](../10-development.md#6-seed-data) |
| `just test` | Rust unit + integration tests (needs `just infra-up`), plus web tests when present. The MinIO end-to-end test uses a throw-away bucket and is skipped with a note when MinIO is down; `BALDOSA_REQUIRE_MINIO=1` makes that a failure |
| `just check` | fmt + clippy + sqlx cache check + contracts diff + web typecheck/lint (same as CI) |
| `just gen` | Regenerate `contracts/` from the server, then client types when `clients/web` exists |
| `just gen-check` | Fail if committed `contracts/` differ from the generated ones |
| `just sqlx-prepare` | Refresh the `server/.sqlx/` offline cache after changing a query (commit the result) |
| `just docker-build` | Build the production API image (`server/Dockerfile`) as `baldosa-api:local` |
| `just prod-config` | Validate `infra/docker-compose.yml` with the placeholder `infra/.env.production.example` |
| `just backup-rehearse [key]` | Backup → MinIO → restore into a throwaway Postgres, compare row counts ([backup & restore](backup-restore.md#restore-rehearsal-local)) |

The `baldosa` binary itself: `baldosa [serve]`, `baldosa migrate`, `baldosa gen-contracts [--check]`,
`baldosa admin …` (stubs until M1/M3).

## Troubleshooting

- **A `query!` macro fails to compile:** the database must be running and migrated (`just infra-up && just migrate`),
  or build offline from the committed cache with `SQLX_OFFLINE=true`.
- **`just check` fails at `sqlx prepare --check`:** run `just sqlx-prepare` and commit `server/.sqlx/`.
- **Port already in use:** another worktree may already run the shared containers; `just infra-up` reuses them.
