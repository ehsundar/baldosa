# Sample tiles

A new wall is empty, and an empty wall shows nobody what it is for. `baldosa tiles admin samples` hangs a
picture made of sample tiles, in production too (unlike the [seed](../../docs/development.md#6-seed-data), which
is made-up test data and refuses to run there).

```bash
baldosa tiles admin samples put      # on the VM: platform run tiles admin samples put
baldosa tiles admin samples remove   # takes every sample tile away again
```

**What it looks like.** From far away, 64 × 64 tiles form a sunset over the sea; up close each tile is one of 30 little
posters (`tiles/server/src/samples/motifs/*.svg`) in one of ten palettes. About one tile in eleven stays free, for people
to take. The picture is drawn by code, always the same (`scene.rs`), with the origin in the middle, and its outlines meet
where the wall wraps.

**The world's size.** `put` grows each edge until the picture fits, so production's 16 × 16 becomes 64 × 64: square, by
the owner's preference. Nothing enforces a square: a bigger world keeps its shape, and `baldosa tiles admin world grow`
still moves any edge. The world never shrinks, so `remove` leaves it at its size.

**What the tiles are.** Listings of one sample member called "Baldosa", who is no account of identity's: nobody can sign in
as them. Each description says that it is a sample. They hang through real rentals paid with a tile pass, for ten years
(`--days` changes that), so everything else treats them like any tile: they can be reported and hidden, and
nobody can rent their place while they hang.

**Other people's tiles** are never touched: `put` skips places that somebody rents, `remove` deletes only the sample
member's things.

**Running it again.** `put` hangs everything in one transaction, then writes the public bucket directly. If the
second part fails, run it again: it finds the tiles and only publishes. The same goes for a
database error (a deadlock with somebody's change): nothing was hung, run it again. Neither command publishes `rental.*`
events. `remove` publishes through the bus, so the app must be
running; with one message per tile, expect a few minutes until the wall is empty. To change the picture: `remove`, wait until the wall is empty, then `put` from the new release.
