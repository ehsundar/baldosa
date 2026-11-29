# 10 · Development

**Summary.** A monorepo with a Rust workspace in `server/` and one native client per platform in
`clients/`. The server owns every contract: the data API (OpenAPI) and the Baldosa UI protocol (JSON
Schema). Clients generate their types from those contracts and prove conformance against shared
fixtures. Local development uses Docker only for PostgreSQL (and MinIO as an R2 stand-in). A `justfile`
at the root wraps common commands.

---

## 1. Repository layout (target)

```
baldosa/
├── README.md
├── justfile                         # task runner: just dev, just test, just gen …
├── docs/
├── contracts/                       # generated, committed, diffed in PRs
│   ├── openapi.json                 # data API
│   ├── bui.schema.json              # Baldosa UI protocol
│   ├── bui-fixtures/                # one JSON per component/action/state
│   └── grid_vectors.json            # wrap / chunk / LOD / zoom-limit test vectors
├── server/
│   ├── Cargo.toml                   # workspace
│   ├── crates/
│   │   ├── baldosa-core/            # pure domain: grid maths, pricing, ledger rules (no I/O)
│   │   ├── baldosa-ui/              # BUI protocol types, builders, capabilities, schema export
│   │   └── baldosa-api/             # axum app, screens, actions, repositories, R2, jobs, CLI
│   │       └── src/db/queries/      # hand-written .sql files
│   ├── migrations/                  # sqlx SQL migrations
│   ├── .sqlx/                       # sqlx offline query cache (checked in)
│   └── Dockerfile
├── clients/
│   ├── web/                         # TypeScript + Vite + Lit + WebGL2
│   │   └── src/
│   │       ├── shell/               # router, layout (side panel / bottom sheet), auth state
│   │       ├── grid/                # camera, gestures, LOD, caches, WebGL2 renderer, shaders
│   │       ├── bui/                 # renderer: one Lit component per BUI component
│   │       ├── islands/             # sign_in, image_upload, colour_picker, tile_preview …
│   │       └── gen/                 # generated types (do not edit)
│   └── ios/                         # Swift + SwiftUI + Metal
│       ├── Baldosa.xcodeproj
│       ├── Baldosa/                 # App, Shell, Grid (Metal), BUI, Islands
│       └── Packages/                # local SPM packages: BaldosaGrid, BaldosaBUI, BaldosaAPI
├── infra/
│   ├── docker-compose.yml           # production
│   ├── docker-compose.dev.yml       # local: postgres + minio
│   ├── cloudflared/
│   └── backup/
└── .github/workflows/
    ├── server.yml
    ├── web.yml
    └── ios.yml                      # build + tests on macOS runner (M5)
```

## 2. Contracts flow

```mermaid
flowchart LR
    rust[Rust types<br/>baldosa-ui · baldosa-api] -- schemars --> bui[contracts/bui.schema.json]
    rust -- utoipa --> oas[contracts/openapi.json]
    rust -- test export --> fx[contracts/bui-fixtures/]
    core[baldosa-core tests] --> gv[contracts/grid_vectors.json]

    bui -- quicktype --> ts[web: src/gen/*.ts]
    bui -- quicktype --> sw[ios: BaldosaBUI/Generated/*.swift]
    oas -- openapi-typescript --> ts
    oas -- swift-openapi-generator --> sw

    fx --> wt[web conformance tests]
    fx --> it[iOS conformance tests]
    gv --> wt
    gv --> it
```

CI regenerates `contracts/` from the server and **fails if the committed files differ**, so a contract
change is always visible in review, and clients are rebuilt against it.

## 3. Tooling

| Area | Tool |
|---|---|
| Rust | stable toolchain via `rust-toolchain.toml`; `cargo fmt`, `cargo clippy -D warnings`, `cargo nextest`, `insta` snapshots |
| DB | `sqlx-cli` for migrations; `cargo sqlx prepare --check` in CI |
| Web | Node LTS, `pnpm`, TypeScript strict, Vite, Lit, ESLint, Prettier, Vitest, Playwright |
| iOS | Xcode (latest stable), Swift 6 strict concurrency, SwiftLint, XCTest / Swift Testing, swift-snapshot-testing |
| Codegen | `quicktype` (BUI → TS/Swift), `openapi-typescript`, `swift-openapi-generator` |
| Tasks | `just` |
| Containers | Docker Desktop / OrbStack |

## 4. Conventions

- **Commits:** Conventional Commits (`feat(grid): …`, `fix(ledger): …`, `feat(bui): …`, `docs: …`).
- **Branches:** short-lived feature branches → PR → squash merge into `main`. `main` is always deployable.
- **Decisions:** anything hard to reverse gets an ADR in `docs/adr/`.
- **SQL:** plain SQL only, no ORM or query builder ([ADR-0009](adr/0009-sql-first-no-orm.md)). Queries live in
  repository modules or `.sql` files; values are always bound parameters.
- **BUI changes:** new component/action = protocol doc update + Rust type + fixture + renderer on every live
  client in the same PR (or behind a capability flag with a fallback).
- **Errors (Rust):** `thiserror` for domain errors, mapped to API errors / `ActionResult` in one place.
- **No floats for money.** No `unwrap()` outside tests and start-up.
- **Tests:** domain logic → unit tests; repositories, screens and actions → integration tests against a real
  Postgres (`sqlx::test` gives each test an isolated database).
- **Clients hold no business logic.** If a client needs to decide something, the server should send it.

## 5. Local environment

See the [local development runbook](runbooks/local-development.md).

| Service | Local URL |
|---|---|
| API | `http://localhost:8080` |
| Web client (Vite) | `http://localhost:5173` |
| iOS client | Simulator → `http://localhost:8080` |
| Postgres | `localhost:5432` |
| MinIO (R2 stand-in) | `http://localhost:9000` (console `:9001`) |

## 6. Seed data

`just seed` creates a 64 × 64 world, an admin user, a handful of members and a few hundred listings with
generated pictures (solid colours + initials), so the renderers can be developed and profiled without
real content.
