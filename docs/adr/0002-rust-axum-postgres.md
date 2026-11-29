# ADR-0002 · Rust + axum + PostgreSQL for the server

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The author wants the server in Rust. The workload is small but includes money-like accounting (coins),
time-range exclusivity (rentals) and CPU-bound image processing. It runs on a single small VM.

## Decision

- **Web framework:** `axum` on `tokio`, with `tower-http` for CORS, tracing, compression, timeouts.
- **Database:** PostgreSQL 17, accessed with `sqlx` as a driver only — hand-written, compile-time checked SQL, built-in migrations. No ORM or query builder ([ADR-0009](0009-sql-first-no-orm.md)).
- **API description:** `utoipa` generates OpenAPI from handler types; the TS client is generated from it.
- **Images:** `image` crate for decoding/resizing (with `fast_image_resize` if needed), `webp` crate (libwebp) for lossy WebP.
- **Object storage:** `aws-sdk-s3` (or `object_store`) against R2's S3-compatible endpoint.
- **Shape:** a modular monolith — one binary, a pure `baldosa-core` crate for domain logic.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| SQLite (+ Litestream to R2) | Zero ops, trivial backups | No `EXCLUDE` constraints or range types; weaker concurrent writes; migration path later |
| Diesel / SeaORM | Rich ORMs | More abstraction than needed; `sqlx` keeps SQL visible |
| Actix Web | Mature, fast | `axum` integrates more naturally with the `tower` ecosystem |
| Microservices | — | Unjustified complexity for one person |

## Consequences

- PostgreSQL's `tstzrange` + `EXCLUDE` and `CHECK` constraints give strong guarantees for rentals and balances.
- One more container to operate (Postgres) and back up.
- `sqlx` compile-time checks need either a live DB or the offline `.sqlx/` cache in CI.
