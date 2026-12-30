# ADR-0065 · A tile is lit for any number of days, and can be taken down

- **Status:** Accepted (from the owner's app design; the owner asked for it to be built and is told of the details afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0004](0004-closed-loop-coins.md)

## Context

A rental had one of three lengths (7, 30, 60 days), and somebody with 23 coins could buy only 7 days. The design says "one coin lights one tile for one
day", and lets people spend all they have. It also has "Take down" on every tile of one's own; until now a tile only ended by running out.

## Decision

1. `rental.create` and `rental.renew` take **any whole number of days** from 1 to what the caps allow. `pricing.durations_days` (now 7, 14, 30) is only
   what the screens offer; when the coins do not reach the longest, the screens offer exactly what they reach.
2. `rental.take_down` ends the renter's own tile at once: the rental is `cancelled`, the tile is free for anyone, the picture stays with its owner under
   *Saved pictures* and can go up again.
3. **No coins come back** for the days left, and the question before it says so with their number.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Fixed lengths only | Nothing changes | "Not quite a month" is not possible, and 23 coins look worthless |
| Coins back for the days left | Kind | A tile becomes a place to park coins, moving is free, and the ledger needs partial reversals of captured holds |
| Taking down hides the picture but keeps the tile | Nothing is lost by mistake | A dark tile nobody else can use, on a wall that wants to be lit |

## Consequences

- Easier: one rule for every length, and the first screen that needs another length only offers it.
- Harder: somebody who takes a tile down by mistake has lost its days. The confirmation is the only guard; an admin can give coins by hand.
- To revisit: coins back within the first minutes, if people ask for it.
