# ADR-0009 · SQL first: no ORM, no query builder

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The data model relies on PostgreSQL features — `tstzrange`, `EXCLUDE` constraints, `CHECK` constraints,
deferred constraint triggers, `ON CONFLICT`, row locks — that ORMs hide or fight. The author wants the
database accessed with plain queries only.

## Decision

1. **No ORM and no query-builder DSL** in the server: no Diesel, SeaORM, SeaQuery, `sqlx::QueryBuilder`
   for dynamic SQL construction, or similar.
2. Database access uses **`sqlx` as a driver only**: hand-written SQL via `sqlx::query!` / `query_as!` /
   `query_file_as!` macros, checked at compile time against the schema (offline cache `.sqlx/` committed).
3. Longer queries live in **`.sql` files** next to the repository module that uses them
   (`baldosa/server/crates/baldosa-api/src/db/queries/*.sql`) and are loaded with `query_file_as!`.
4. **Repository functions** are the only code that touches SQL: one module per aggregate
   (`db::rentals`, `db::ledger`, `db::listings`, …), each exposing plain async functions that take an
   executor (`&mut PgConnection` or a transaction) and return domain structs.
5. **Transactions are explicit** in service code (`let mut tx = pool.begin().await?; … tx.commit().await?`).
6. **Schema is defined only by SQL migrations** (`baldosa/server/migrations/*.sql`); no schema generated from Rust types.
7. Dynamic filtering (e.g. admin search) is handled with fixed SQL using nullable parameters
   (`WHERE ($1::text IS NULL OR email ILIKE $1)`), not by concatenating SQL strings.
8. String concatenation of SQL is forbidden; all values are bound parameters.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Diesel | Type-safe DSL, mature | DSL instead of SQL; weak support for ranges/exclusion constraints; heavy macros |
| SeaORM / SeaQuery | Async, dynamic queries | ORM abstraction; SQL hidden; learning a second query language |
| `tokio-postgres` directly | Thinnest possible | Loses compile-time checking and migrations tooling |
| `sqlx` macros (chosen) | Real SQL, compile-time checked, async, migrations | Needs a DB or offline cache to compile |

## Consequences

- What runs in production is exactly the SQL in the repo — easy to `EXPLAIN`, review and tune.
- Invariants stay in the database where they belong.
- Some repetitive mapping code; acceptable.
- CI must run `cargo sqlx prepare --check` to make sure the offline cache matches the queries.
