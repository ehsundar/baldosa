# ADR-0044 · Between apps: HTTP to ask, the bus for everything that can wait

- **Status:** Accepted (2026-12-21, the owner's rule)
- **Date:** 2026-12-21
- **Builds on:** [ADR-0040](0040-one-process-in-production.md), [ADR-0041](0041-every-queue-is-the-bus.md)

## Context

Apps talk to each other over internal HTTP listeners and over the bus. Since ADR-0040 they run in one process,
which makes calling a function, or feeding every app a copy of the data, look tempting.

## Decision

- **Asynchronous, deferrable or scheduled work goes on the bus.**
- **Synchronous questions and commands whose answer the caller needs now** (a wallet hold, a person's profile,
  a document) are HTTP to the other app's internal listener, also when both run in one process.
- No app calls another app's crate, and no app keeps a copy of another's data to avoid asking, beyond the
  people cache of ADR-0037.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Call the other app's code in the process | No network, no secrets | Ties the apps together; splitting them later means rewriting |
| Copies fed by the bus for every question | Works while the other app is down | A table, a subscription and stale data per question |
| **HTTP to ask, the bus to tell** | Any app can move to its own process or machine by changing a URL | A loopback request per question; the caller must handle "unavailable" |

## Consequences

- Easier: scaling one app out later is configuration (`identity_internal_url` and its like).
- Harder: every internal client needs a timeout and an answer for when the other app is down.
