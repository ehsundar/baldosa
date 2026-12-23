# ADR-0001 · Record architecture decisions

- **Status:** Accepted
- **Date:** 2026-12-23

## Context
mosaic is a personal project that will grow app by app, with gaps between bursts of work. The code shows what was built, but not why, or what was rejected.

## Decision
1. Significant, hard-to-reverse decisions are recorded in `docs/adr/`, using [template.md](template.md).
2. Files are named `NNNN-kebab-case-title.md`. Numbers are never reused or changed.
3. The status is one of Proposed, Accepted, Deferred, Superseded by (with a link) or Deprecated.
4. ADRs are never deleted. A changed decision gets a new ADR, and only the status line of the old one changes.
5. [README.md](README.md) lists every ADR.

## Alternatives considered
| Option | Pros | Cons |
|---|---|---|
| ADRs in the repository | Versioned with the code, easy to find | Needs discipline. **Chosen** |
| Commit messages only | No extra files | Hard to find later, and rejected options are rarely mentioned |
| Notes in `CLAUDE.md` | Always read by Claude | Suits current rules, not history; it would grow without limit |

## Consequences
- The reasons behind the project stay available, including the options that lost.
- Every significant decision costs a few minutes of writing. Trivial choices do not get an ADR.
