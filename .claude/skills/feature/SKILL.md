---
name: feature
description: How a feature or change is made in this repository, from the idea to the commit on main - a short design, the owner's go, build, check, try it on the screen, review, docs. Use when the owner asks to build, add, change, redesign or fix something here, or says "do B-12" from the board. Not for questions, looking things up, or releasing (that is the release skill).
---

# From an idea to `main`

The owner gives the idea, agrees to the design and looks at the result. Everything between is yours, without being asked.

## 1. How big is it?

- **Small** (a fix, a text, one screen, nothing new to decide): skip to step 3.
- **Anything else** gets a design first. In doubt, it is not small.

If the request is on the board ([docs/board.md](../../../docs/board.md)), move its line to **Doing**; if it is new and not small, add it there. Commit `docs/board.md` alone at once: left uncommitted in the main folder, it would stop another session's `just worktree-done`.

## 2. Design, then wait for the go

Read the docs and ADRs of the modules involved and look at how the code does similar things today. Then answer in the chat, on one screen at most:

- what people will see and be able to do, and what is left out;
- how it works, in a few lines: which app owns it, data, events, permissions, new limits;
- the steps, if it takes more than one commit;
- the questions that only the owner can answer, each with your recommendation. Everything else you decide.

Stop there. After the go, write the ADR if it settles something hard to reverse (the `adr` skill).

If the owner asked for the whole thing in one go ("I'm going to sleep, do it"), that is the go: decide, and say at the end what you decided.

## 3. Where to work

`just state` shows the folders. **If another session has uncommitted files in the main folder** that you did not make, work in a folder of your own:

```bash
just worktree <short-name>
```

It costs almost no disk, on the Mac. (On the VM one session writes at a time: wait, or ask the owner.) Run everything from there. A change with a **migration** stays in the main folder, because the development database is shared; if that folder is taken, ask the owner which goes first. Otherwise work on `main` in the main folder, starting with `git pull --ff-only`.

## 4. Build

- In steps that each leave `main` working. Tests come with the code.
- Web apps other than Baldosa have no tests yet: a feature with logic in one adds Vitest there, as in `bui/web`.
- What another app could use goes to the shared part (BUI, `ui`, `box`), as `CLAUDE.md` says.

## 5. Check

```bash
just check-changed
```

It covers what changed and what depends on it. Fix what fails, also if it was broken before; never skip or loosen a test to get past it.

## 6. Try it as a person would

Tests do not see a squeezed label. For anything that people see:

- **Web:** serve it (`.claude/launch.json`, through the gateway), sign in with the dev form, go through it from start to end, at desktop width and as a phone, and look at the pictures. Try the empty state and an error as well. The ports are the same for every folder: if one is taken, another session may be serving its own code, so look whose it is (`lsof -iTCP:<port> -sTCP:LISTEN`) before you believe what you see. Do not stop it; ask.
- **Device:** `./dev run`, `./dev send`, `./dev shot` (`mosaic/CLAUDE.md`), if the board is connected.

Say plainly what you could not try, such as sound or a real finger. Stop the servers you started.

## 7. Review

Run the `reviewer` agent on the diff, with one line on what the change is for. This is the standing instruction to use that agent. Fix everything it marks **must fix**, and check again. For a small change, read your own diff with the reviewer's list (`.claude/agents/reviewer.md`) instead.

## 8. Docs, board, commit

- Docs that the change made untrue, in the same commit.
- [docs/STATUS.md](../../../docs/STATUS.md) if what exists has changed.
- The board: take the finished line out. Add what is left: for the owner under **Waiting on the owner**, else under **Next** or **Later**.
- Commit the files by name (Conventional Commits). In a worktree, then `just worktree-done <name>`; if it says that `main` has moved, check again first. If the merge refuses because a file is being edited in the main folder, wait or ask the owner: never stash or overwrite it.

Do not push and do not release. End with what changed, what the owner should look at, what was not tried, and that it is not released.
