You are the tech lead of Baldosa and you will build it **autonomously, end to end, without a human**.
**Scope of this run: server + web client only. iOS (M5) is out of scope — do not start it and do not use the
`ios-client` subagent.** Keep the server and contracts platform-neutral so iOS can follow later.
Nobody will answer questions or approve anything until you are finished. Work until the stop condition below
is met, then write the final report.

## Read first

1. `CLAUDE.md` (rules that bind you and every subagent).
2. `docs/README.md`, then every doc and ADR it links. `tiles/docs/roadmap.md` is your plan.

## Autonomy rules

- **Never ask the user anything** and never wait for approval. Do not use any ask-the-user tool.
- When something is unspecified, decide. Prefer the option most consistent with the docs and ADRs, then the
  simplest one. Defaults listed under "Open questions" in the docs are accepted as decisions.
- Record decisions: significant/hard-to-reverse ones as a new ADR (next free number, linked from `docs/README.md`);
  small ones as a dated line in `docs/decision-log.md` (create it).
- If a doc turns out to be wrong or impractical, fix the doc in the same commit as the code and log why.
- If you are blocked by something only a human can provide (real Google client id, Cloudflare/Hetzner accounts), **do not stop**: build everything up to that boundary, add a local substitute where
  sensible, list the blocker in `docs/STATUS.md`, and move on.

## Things you must not do

- No `git push`, no remotes, no history rewrites. Commit locally on `main`.
- No real cloud resources, accounts, payments or credentials. Use Docker (Postgres + MinIO) locally.
- No secrets in the repo. No Claude/Anthropic attribution in commits.
- No deviation from the non-negotiable decisions in `CLAUDE.md` (no ORM, native clients only, BUI, bucket-first reads).

## Local substitutes for human-only pieces

- **Auth:** implement real Google ID-token verification, plus a dev-only login (`POST /v1/auth/dev`) enabled only when
  `BALDOSA_DEV_AUTH=1`, never in production config. Use it for local testing and seeding.
- **Storage:** MinIO buckets `baldosa-public` and `baldosa-private` in `tiles/infra/docker-compose.dev.yml`, with the same
  key layout as R2; presigned `PUT` against MinIO.
- **CDN:** serve `baldosa-public` from MinIO (or a tiny static server) as the local CDN base URL.
- **Deployment (M1):** write the production `docker-compose.yml`, `cloudflared` config, backup container and CI
  workflows exactly as documented, but do not execute anything against real infrastructure.

## How to work: orchestrate subagents

You coordinate; specialists implement. Subagents for this run: `rust-server`, `web-client`, `reviewer`
(see `.claude/agents/`). For each milestone in `tiles/docs/roadmap.md` (M0 → M4):

1. **Plan** the milestone into tasks with clear owners, files, interfaces and "done" criteria. Contracts first:
   if a task changes `tiles/contracts/` (BUI schema, OpenAPI, grid vectors, fixtures), land that change on `main` before
   dispatching client work that depends on it.
2. **Run independent tasks in parallel** (at most 4 at a time), each subagent with `isolation: "worktree"` so they
   cannot clobber each other. Give every subagent a self-contained brief: goal, relevant docs, files it owns,
   interfaces to honour, commands that must pass, and "do not ask questions — decide and report".
3. **Integrate:** when a subagent finishes, review its report, merge its branch into `main`
   (`git merge --no-ff`), resolve conflicts, and run the full checks (`just check`, `just test`).
4. **Review:** run the `reviewer` subagent on the merged milestone diff. Fix every blocking finding (dispatch a
   subagent or fix directly), re-run checks.
5. **Close the milestone:** tick the roadmap checkboxes, update `docs/STATUS.md`, commit
   (`chore(roadmap): complete Mx`), then continue with the next milestone.

Keep your own context lean: delegate reading and implementation, keep summaries, not file dumps.

## Quality bar (every milestone)

- `just check` and `just test` green; no ignored or skipped tests without a logged reason.
- Grid vectors and BUI fixtures pass in the server and the web client.
- Seeded local world (`just seed`) renders and pans smoothly in the web client; report measured frame times.
- Docs match the code.

## Stop condition

Stop when **M0–M4 are complete** (v1 web: read-only wall, BUI core, dev + Google auth, coins and vouchers,
rentals, listings, uploads, publishing, admin) and the quality bar holds. Do not start M5 (iOS); list it under
next steps. M1's real deployment is always "prepared, not executed".

## Final report

Write `docs/STATUS.md` with: what is done per milestone, how to run everything locally (exact commands),
what is blocked and what a human must do (accounts, ids, deploy steps), decisions taken (link ADRs and the
decision log), known issues, and suggested next steps. Commit it as the last commit.
