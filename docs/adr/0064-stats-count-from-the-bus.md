# ADR-0064 · Stats is an app that counts from the bus

- **Status:** Accepted (the owner's design: an app of its own, events in batches, a topic per type, no outside service; the details are this ADR's)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0033](0033-one-binary.md), [ADR-0034](0034-one-database-schema-per-app.md), [ADR-0041](0041-every-queue-is-the-bus.md), [ADR-0044](0044-http-to-ask-bus-to-tell.md)

## Context

Nobody could say how the wall is doing: how many people come, whether they stay after the free month, whether anyone looks at a tile. Public reads come
from the bucket, so the server does not even see that a tile was opened; only the browser knows.

## Decision

1. `stats` is an app like the others: its own crate, schema, role and port in the one binary.
2. The web app sends **events in batches**, at ten events or after ten seconds, in the background. The API checks them, puts each on the bus under
   **the topic of its type** (`stats.tiles.tile_opened`) and answers. It counts nothing itself.
3. Stats' subscriptions count: its own events, and what `tiles` and `identity` publish anyway. Baldosa adds one thing, the measured wall.
4. **Counts only.** No event, message or table of stats says who opened or followed something. The rentals it keeps have the renter's id, because
   "who stayed" and "is this your tile" need it. The events of one batch share their time on the bus until it is pruned (30 days): an admin of the
   bus could see that they were one visit, not whose.
5. A person's numbers are a screen of stats inside Baldosa, through a gateway mount like the CMS's and messaging's, and only for whoever put the tile up.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| An analytics service, or a self-hosted one | Funnels and charts at once | Another party, or another thing to run, and a trail of every visitor |
| Counting in the API, without the bus | A message less for each event | A second way to do background work, and nothing to look at or replay when a number is wrong |
| Baldosa counts in its own tables | No new app | Every app would build it again; "how it's going" needs people as well as tiles |
| One topic for all events | One line less for a new type | The owner wants them apart: anyone can subscribe to just one |

## Consequences

- Easier: a new number is a type and a line in the web app, and other apps can hear the same events.
- Harder: each event is a row on the bus for 30 days. With many visitors the batch, not the event, should become the message.
- Anyone can send events, so the numbers are good for direction, not for money. Limits per address and per person keep the noise down.
- Counting visits, not people, is a little too high for "people opened it", and needs no identifier.
