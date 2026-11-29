# ADR-0001 · Record architecture decisions

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Baldosa is a hobby project worked on in bursts. Months may pass between sessions, and the reasons behind
choices are easy to forget.

## Decision

Record significant, hard-to-reverse decisions as short Architecture Decision Records in `docs/adr/`,
numbered sequentially, using [the template](template.md). ADRs are never deleted; a changed decision gets a
new ADR that supersedes the old one.

## Consequences

- A little writing up front; much less archaeology later.
- New contributors (and future-me) can read *why*, not just *what*.
