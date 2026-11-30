# Baldosa — instructions for Claude

Baldosa is a wrapping, zoomable wall of square tiles that people rent with internal coins.
`docs/` is the source of truth. Read `docs/README.md` first, then the docs relevant to your task.

## Non-negotiable decisions (see `docs/adr/`)

- **Server:** Rust, `axum`, `tokio`, PostgreSQL 17. Modular monolith: `baldosa-core` (pure domain, no I/O),
  `baldosa-ui` (BUI protocol), `baldosa-api` (binary). — ADR-0002
- **SQL only. No ORM, no query builder** (no Diesel, SeaORM, SeaQuery, `sqlx::QueryBuilder`). Use `sqlx`
  `query!`/`query_as!`/`query_file_as!` with hand-written SQL, bound parameters only, schema only via
  SQL migrations. — ADR-0009
- **Native clients only.** Web: TypeScript + Vite + Lit + hand-written WebGL2. iOS: Swift 6 + SwiftUI + Metal.
  **Never** React, React Native, Expo, Flutter, Capacitor, Compose Multiplatform, PixiJS (unless an ADR says so). — ADR-0007
- **Server-driven UI (BUI)** for every screen around the grid; grid, sign-in, image upload, colour picker,
  tile preview are native islands. Data only — no scripts or expressions in BUI. — ADR-0008, `docs/12-server-driven-ui.md`
- **Process on write, read from the bucket.** Public reads (world, chunks, tile docs, images) come from the
  public bucket; Postgres is the source of truth; a publisher writes the projection via an outbox. — ADR-0011
- **Uploads** go directly to the private bucket via presigned `PUT`; clients send a square crop; the image
  worker publishes variants. First image of a listing = tile. — ADR-0012
- **Coins** are a closed-loop, double-entry ledger with integer amounts and idempotency keys. No real payments. — ADR-0004
- **All caps** live in the `[limits]` config, per `docs/14-limits.md`. No magic numbers in code.

## Engineering rules

- British English in docs, comments and UI copy.
- Rust: `cargo fmt`, `cargo clippy -- -D warnings`, no `unwrap()`/`expect()` outside tests and start-up,
  `thiserror` for domain errors, integers for money.
- Grid maths must pass `contracts/grid_vectors.json` on every platform. BUI renderers must pass
  `contracts/bui-fixtures/`. Contracts are generated from the server and committed.
- Tests: domain → unit tests; repositories, screens, actions → integration tests against real Postgres
  (`sqlx::test`). Web → Vitest (+ Playwright where useful). iOS → XCTest / Swift Testing.
- Local infra: `infra/docker-compose.dev.yml` (Postgres + MinIO as the R2 stand-in). Never use real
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
