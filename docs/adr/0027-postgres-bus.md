# ADR-0027 · A shared bus crate on each app's PostgreSQL: pub/sub, retries, schedules

- **Status:** Accepted (built 2026-12-12; first user: Baldosa's sweepers); a bus in each app's database superseded by [ADR-0034](0034-one-database-schema-per-app.md) (one shared bus, unified topics)
- **Date:** 2026-12-12

## Context

The store ([ADR-0025](0025-store-service-and-grant-events.md)) needs queued, retried, dead-lettered work:
Stripe results, fulfilment, deliveries to apps. Baldosa already has two hand-made queues (the publisher's
`publish_jobs` outbox and the image worker), each with its own claim, back-off and error columns.

The owner asked for a separate module: basic pub/sub with memory and history, scheduled work on a one-second
beat, all on PostgreSQL, **no new dependencies**, agnostic of what flows through it, and good for debugging
and seeing what is happening. Every payment result and fulfilment, even a coin transfer that could be a plain
transaction, should pass through it so it can be audited and debugged in one place. "Don't make it too
heavy."

## Decision

1. A standalone crate `bus/` (crate `bus`), used by path like `bui-server`, depending only on crates every
   app already has (`sqlx`, `tokio`, `serde`, `serde_json`, `uuid`, `time`, `tracing`).
2. It lives in each app's own database, in schema `bus`, with its own migrations applied by `bus::migrate`.
   There is no shared database and no broker process.
3. Publishing takes the caller's transaction (transactional outbox). Fan-out happens at publish: one delivery
   per matching subscription. Subscriptions are declared in code and recorded in the database.
4. Local handlers run in a transaction that also marks the delivery done, so their effect is exactly once;
   remote handlers are at least once and send an idempotency key.
5. Retries with exponential back-off and jitter per subscription; a delivery that runs out of attempts, or
   fails fatally, is dead and waits for an admin to replay or skip it. Optional ordering per key.
6. A one-second beat (one leader per database, advisory lock) fires schedules (`every N seconds`, `once at`),
   releases expired leases and wakes workers; `LISTEN/NOTIFY` makes ordinary messages immediate.
7. Messages, deliveries and attempts are kept for `retention_days`, with correlation and causation ids, a
   timeline view and optional BUI admin screens. Business records never depend on that history.

Detail: [Bus](../../bus/docs/bus.md).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A broker (NATS, RabbitMQ, Redis streams) | Real pub/sub, high throughput | A new process to run and back up; no atomic publish with the business write without an outbox anyway |
| An existing Postgres queue crate (e.g. `apalis`, `sqlxmq`, `graphile`-style) | Less to write | A new dependency (the owner said none); opinions about schema and SQL we don't control (ADR-0009) |
| One queue table per feature, as Baldosa does today | Simplest each time | Claim, back-off, dead letters and visibility rewritten per feature; nothing to see across them |
| A platform-wide bus database shared by apps | Cross-app pub/sub | Couples every app to one database and one schema; apps already talk over HTTP |

## Consequences

- Any app gets fan-out, retries, delays, schedules and a debugging view by adding a crate and a `[bus]`
  config section.
- The crate holds SQL, unlike `bui-server`: it needs its own `.sqlx` offline cache and its own tests against
  real Postgres.
- Throughput is bounded by one Postgres; fine for this platform, not for a firehose.
- Retention means storage grows with traffic; pruning is part of the beat and its limits are config.
- Baldosa's existing queues can move later; nothing forces it.
