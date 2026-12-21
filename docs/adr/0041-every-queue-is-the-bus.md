# ADR-0041 · All background work is the bus: no queues, loops or sweeps of an app's own

- **Status:** Accepted
- **Date:** 2026-12-21
- **Amends:** [ADR-0011](0011-bucket-first-public-reads.md) (the publisher's outbox, `publish_jobs`) and
  [ADR-0029](0029-cms-templates-and-documents.md) (tile-picture and task-body sweeps); builds on
  [ADR-0027](0027-postgres-bus.md) and [ADR-0034](0034-one-database-schema-per-app.md)

## Context

The bus ([Bus](../../bus/docs/bus.md)) gives every app transactional publishing, ordered deliveries per key,
retries with back-off, dead letters, history and one admin section. Some background work predated it, or
grew next to it, and kept machinery of its own:

| App | Own machinery | What it duplicated |
|---|---|---|
| tiles | `publish_jobs` outbox, a `LISTEN`/`NOTIFY` and poll loop, its own claim, back-off and `--status` | the bus's outbox, workers, retries and admin |
| tiles | a `tokio` loop for the daily media cleanup | a bus schedule |
| tiles | `images.attempts`, `run_after`, `claim_id` and `tile-images-sweep`, which leased waiting pictures and re-queued renders | the bus's retries |
| tiles | a start-up "warm-up" task runner (`warmups`) | a one-off command |
| todos | `cms_deletions` (filled by a trigger) and `task-bodies-sweep`, which deleted bodies and re-queued pending descriptions | the bus's outbox and retries |

Two models of "what is waiting and why did it fail" meant two places to look, two retry policies to
tune, and code that each new app was tempted to copy. The owner wants apps added and dropped quickly:
every app should be its handlers and nothing else.

## Decision

1. **All background work is a subscription or a schedule on the bus.** No app keeps a queue table, a polling
   or `LISTEN` loop, a worker of its own, or a sweep that re-queues work the bus would retry. `consume` builds
   the bus and runs it, nothing else (`kit/docs/app-template.md`).
2. **Tiles' publisher** is the subscription `tiles.publisher` on `tiles.publish.*` (`listing`, `unpublish`,
   `chunk`, `purge-image`, `world`), published by `outbox` in the change's transaction. Ordering keys
   (`listing:<id>`, `chunk:<cx,cy>`, `image:<id>`) keep one thing's writes in order; a chunk writes the listing
   documents it references, then asks for `world.json`. Retries, dead letters and replays are the bus's
   (`[publisher]` sets the retry policy). `admin publish --all | --restore-missing` writes the bucket directly;
   `--status` is gone (the Bus admin section shows the subscription).
3. **"Latest wins" is a bus feature:** `Message::supersede()` skips the still-pending deliveries of earlier
   messages with the same topic and key. `world.json` requests wait `[publisher] world_debounce_secs` and
   supersede each other, so a burst of chunk writes is followed by one `world.json`.
4. **Tile-picture renders** are asked for (`tiles.tile-images.render`) when a picture is new or comes back
   after moderation purged it; the sweep and the lease columns go. **The media cleanup** is the schedule
   `tiles.media-cleanup`.
5. **Todos:** deleting a task, section or project publishes `todos.task-body.delete` for every body the
   deletion removed (cascades included), in the same transaction; `cms_deletions`, its trigger and
   `task-bodies-sweep` (with its re-queue of pending descriptions) go.
6. **One-off deploy tasks** are commands an operator runs (`platform run <app> …`), noted in the deploy
   runbook, not code that runs at every start-up.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep the publisher's outbox (it worked, with its own batching) | No change | Two queues, two admin views, two retry policies; the pattern gets copied |
| Coalesce `world.json` with a time-window dedup key | No bus change | Depends on clocks agreeing; a request in a window that already ran is lost |
| **Everything on the bus, with "latest wins" in the bus** | One model for every app; a new app is its handlers | Messages queued before the subscription first exists get no delivery (a first deploy rebuilds once); a dead delivery holds back its key until replayed |

## Consequences

- Easier: one place (the Bus admin section) to see what waits, fails or died, for every app; adding an app
  adds no background machinery.
- Harder: a dead delivery blocks the later deliveries of its key (one chunk, one listing) until someone
  replays or skips it. It is loud and visible, but it needs a person; the old outbox retried forever instead.
- A pending `world.json` costs one more bus message per chunk write; duplicates of listing and chunk
  messages cost one read each (the recorded versions make them no-ops).
- First deploy: `publish_jobs` and `cms_deletions` are dropped without carrying their rows over; run
  `platform run tiles admin publish --all` once after the release ([deploy runbook](../../platform/docs/runbooks/deploy.md)).
