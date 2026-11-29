# Runbook · Local development

> Status: **target procedure**. Commands become real as the skeleton lands in M0.

## Prerequisites (macOS)

1. Docker runtime (Docker Desktop or OrbStack).
2. Rust via `rustup` (the repo's `rust-toolchain.toml` pins the version).
3. Node LTS + `pnpm` (`corepack enable`).
4. Tools:
   ```bash
   cargo install sqlx-cli --no-default-features --features postgres,rustls
   ```
   ```bash
   brew install just
   ```
5. For iOS (M5): Xcode (latest stable) + iOS Simulator; `brew install swiftlint`.

## First run

1. Copy the example environment:
   ```bash
   cp server/.env.example server/.env
   ```
2. Start Postgres (and MinIO as a local R2 stand-in):
   ```bash
   just infra-up
   ```
3. Apply migrations and seed data:
   ```bash
   just migrate
   ```
   ```bash
   just seed
   ```
4. Run the API (auto-reload with `cargo watch` if installed):
   ```bash
   just api
   ```
5. In a second terminal, run the web client:
   ```bash
   just web
   ```
6. Open http://localhost:5173.
7. iOS (M5): open `clients/ios/Baldosa.xcodeproj`, choose the *Local* scheme (API at `http://localhost:8080`), run on a simulator.

## Google sign-in locally

Add `http://localhost:5173` to the **Authorised JavaScript origins** of the web OAuth client and put the
client id in `server/.env` (`GOOGLE_CLIENT_IDS`) and `clients/web/.env.local` (`VITE_GOOGLE_WEB_CLIENT_ID`).
Make your own email an admin via `ADMIN_EMAILS`.

## Everyday commands

| Command | Does |
|---|---|
| `just test` | Rust, web and (on macOS) iOS tests, including grid vectors and BUI fixtures |
| `just check` | fmt + clippy + sqlx check + tsc + lint + contracts diff (same as CI) |
| `just gen` | Regenerate `contracts/` from the server, then client types for web and iOS |
| `just ui-preview <route>` | Print the BUI JSON for a route against the local database |
| `just migration add <name>` | New SQL migration |
| `just db-reset` | Drop, recreate, migrate, seed |
| `just sqlx-prepare` | Refresh `.sqlx/` offline cache (commit the result) |
