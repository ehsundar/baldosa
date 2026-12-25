---
name: adr
description: Write and maintain Architecture Decision Records (ADRs) in docs/adr/. Use whenever the user makes, changes, reverses or rejects a significant technical decision — language, framework, database, architecture style, hosting/infrastructure, protocol or API contract design, security model, payment or monetisation approach, or "we will never use X" rules (e.g. no ORM). Also use when the user says "ADR", "record this decision", "write this down as a decision", "log this option", "log it but not now", "supersede", "deprecate that decision", or similar. Use proactively during planning or design work: when a hard-to-reverse choice gets settled in conversation, offer to record it as an ADR, even if the user didn't ask. Do not use for trivial, easily reversed choices (naming, formatting, a small library swap).
---

# Architecture Decision Records

ADRs exist so that someone opening the repo months from now — including the user, having forgotten everything — can see *what* was decided, *why*, and *what else was on the table*. Every rule below serves that reader.

## When to write one

Write (or offer to write) an ADR when a choice is **significant and hard to reverse**:

- language, framework or database
- architecture style (monolith, services, event-driven, …)
- hosting or infrastructure
- protocol or contract design (API shape, message formats, versioning)
- security model (auth, secrets, trust boundaries)
- payment or monetisation approach
- prohibitions — "we will never use X" (e.g. no ORM, no React Native)

**Proactive use:** during planning or design, when such a choice is settled, suggest it in one line — e.g. "That's a hard-to-reverse choice; shall I record it as an ADR?" — and write it if the user agrees (or straight away if they've previously asked you to just do it). Don't suggest ADRs for trivial choices; noise devalues the log.

## Conventions

- **Location:** `docs/adr/` in the current repository root.
- **First use in a repo:** if `docs/adr/` doesn't exist, create it with:
  - `template.md` — the template below, verbatim.
  - `0001-record-architecture-decisions.md` — an Accepted ADR stating that the project records significant decisions as ADRs in `docs/adr/`, using this template and these status rules. Then the user's decision becomes `0002`.
- **File name:** `NNNN-kebab-case-title.md`, four digits, numbered one above the highest existing number (scan the folder; don't count files). Never reuse a number or renumber, even if there are gaps — links elsewhere depend on stable numbers.
- **Heading:** `# ADR-NNNN · Title`.
- **Date:** today's date, `YYYY-MM-DD` (check the environment's date; don't guess).
- **Status values** — exactly one of:
  - `Proposed` — under discussion, not yet agreed
  - `Accepted` — agreed and in force
  - `Deferred` — options logged, nothing to build yet
  - `Superseded by [ADR-NNNN](NNNN-title.md)` — always linked
  - `Deprecated` — no longer applies, nothing replaces it
- **Length:** one to two screens. Be concrete and plain; cut filler. The reader wants the reasoning, not an essay.
- **Language:** match the user's language variant (e.g. British English spelling if that's what they write in or have asked for).
- **Never delete an ADR.** The history of *why we changed our minds* is part of the value.

## Template

```markdown
# ADR-NNNN · Title

- **Status:** Proposed | Accepted | Deferred | Superseded by ADR-XXXX
- **Date:** YYYY-MM-DD

## Context
The problem and the forces at play: constraints, goals, what the user explicitly wants or rejects.

## Decision
What we will do, stated plainly. Numbered rules if there are several.

## Alternatives considered
| Option | Pros | Cons |
|---|---|---|
(at least 2–3 real alternatives, each with an honest verdict)

## Consequences
What becomes easier, what becomes harder, risks to watch, and follow-up work.
```

Guidance on each section:

- **Context** — capture the user's stated preferences and rejections in their own terms; these are the parts most easily forgotten later.
- **Decision** — state it so it could be checked against code ("All persistence goes through hand-written SQL in `db/`"), not vaguely ("we prefer simplicity").
- **Alternatives** — real contenders only, with an honest verdict for each (why it lost). Don't invent straw men to pad the table.
- **Consequences** — include the downsides. An ADR with only upsides isn't trusted.

## Changing a decision (supersede)

When a decision changes, don't edit the old reasoning — the old ADR is a historical record.

1. Write a new ADR. In Context, say "Supersedes [ADR-XXXX](XXXX-title.md)" and explain what changed.
2. In the old ADR, change **only** the status line to `Superseded by [ADR-NNNN](NNNN-title.md)`. Leave its body untouched.
3. Update the index for both.

For a decision that simply stops applying with no replacement, set status `Deprecated` and add one dated line under the status saying why.

## Special cases

**Options log** ("log it but I don't want it now", "note the options"):
- Status `Deferred`.
- Decision section: say plainly that nothing is chosen yet and what would trigger a choice.
- Record every option with pros and cons in the table.
- Add a `## Constraints already honoured` section — what the current design already does to keep these options open.
- Add a `## Things to check before choosing` section — open questions, measurements, prices or limits to verify at decision time.

**Rejections** ("no ORM", "never React Native"):
- State the rule as a rule, its exact scope (where it applies and where it doesn't — e.g. "applies to the application database; migrations tooling is fine"), and **what to use instead**. A ban without an alternative just gets worked around.

**Time-sensitive facts** (versions, pricing, quotas, platform or store rules, licence terms):
- Check current information (web search / official docs) before writing rather than relying on memory.
- Note when the facts were checked, e.g. "Pricing checked 2026-11-29", next to the facts or at the end of Context.

## Index

Keep a table of every ADR — number, title (linked), status:

```markdown
| ADR | Title | Status |
|---|---|---|
| [0001](adr/0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
```

- Put it in `docs/README.md` if that file exists (add an "Architecture decisions" section if missing); otherwise in `docs/adr/README.md` (create it). Adjust link paths to the file's location.
- Update it on **every** change: new ADR, status change, supersession.

## After writing

1. Update the index.
2. Search the rest of the docs (`docs/`, top-level `README.md`, `CLAUDE.md`, other ADRs) for anything that contradicts the new decision — e.g. a README still naming the old database. Fix straightforward contradictions; for anything ambiguous or substantial, list the file and line for the user instead of guessing.
3. Finish with a two-line summary:
   - **Decided:** one sentence on what was decided (and status).
   - **Files:** the files created or changed.
