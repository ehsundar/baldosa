---
name: board
description: The issue board (docs/board.md) and where the work stands. Use when the owner asks what is left, what is next, what is the status, whether something is on main, pushed, deployed or live, what other sessions are doing, or wants to add, change, reorder, drop or finish a pending task.
---

# Where things stand, and what is pending

Pending tasks are in [docs/board.md](../../../docs/board.md) and nowhere else; what exists is in [docs/STATUS.md](../../../docs/STATUS.md).

## "What is left?", "Is it live?"

```bash
just state
```

Read the board, and answer the question that was asked first, in one line. Then, only what applies, one line each: live version; finished but not released; in progress, and in which folder; waiting on the owner, with the numbers; what you would do next and why. Under fifteen lines.

"Done" has four meanings here, so say which: committed on `main`, pushed, deployed, or tried on the live site.

## Changing the board

- A new task takes the number in the board's **Next number** line, and raises it. Numbers are never used again.
- One line: `- **B-12** · area · what should be true when it is done`. If it needs more, two lines at most, or a link to the doc or ADR that has the rest.
- **Doing**: somebody is at it now. **Waiting on the owner**: only the owner can do it (accounts, money, the board in their hand, publishing). **Next**: agreed, the most important first. **Later**: ideas and what can wait.
- A finished task is taken out; Git and [history](../../../docs/history.md) remember it. One that nobody wants any more is taken out too, on the owner's word.
- Before you repeat an old line as a fact, look whether it is still true.
- The repository is public: no secrets, no names of people, and no open security hole. Tell the owner about that in the chat instead.
- Commit `docs/board.md` alone: `docs(board): …`.
