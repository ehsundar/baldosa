# ADR-0005 · A wrapping rectangular world grown edge by edge

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The brief asks for a grid that *feels* infinite, starts at `(0, 0)`, loops when you reach the border, grows
over time in any chosen direction (not necessarily keeping a square shape), and does not let users zoom out
too far.

## Decision

- The world is an axis-aligned **rectangle** `[min_x, max_x] × [min_y, max_y]` containing `(0, 0)`.
- Each of the four edges grows independently (admin only); the world never shrinks.
- The rectangle **wraps on both axes** (torus): positions outside the bounds map to canonical tiles by modulo.
- Zoom-out is limited so the viewport never shows more than one full world on either axis.
- Data is chunked on the **absolute** grid (32 × 32), independent of bounds, so growth never invalidates chunks.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Arbitrary set of enabled chunks (any shape) | Maximal shape freedom | Wrapping is undefined for non-rectangular shapes |
| Truly infinite plane, no wrap | Conceptually simple | Empty forever in all directions; no "loop" feel; unbounded loading |
| Hard edges with no wrap | Simplest rendering | Contradicts the brief |

## Consequences

- Growing the world changes the wrap period; clients re-canonicalise their camera when the world version changes.
- The seam is a real adjacency; multi-tile listings must decide whether they may straddle it.
- Coordinates stored in the database are always canonical and stay valid after growth.
