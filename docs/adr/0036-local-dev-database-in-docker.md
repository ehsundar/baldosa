# ADR-0036 · The development database runs locally in Docker

- **Status:** Accepted (2026-12-19, the owner)
- **Date:** 2026-12-19
- **Supersedes:** [ADR-0032](0032-dev-databases-on-the-vm.md) decisions 1, 2 and 4 (the dev database on the
  VM over the VPN; no local Postgres). Its decisions 3 (dev credentials are not secrets), 5 (CI) and 6 (the
  owner's `owner` login) still hold.

## Context

Since ADR-0032 every machine used `baldosa_dev` on the VM's PostgreSQL over the WireGuard VPN. In practice
that meant: no development without the VPN, every test and `sqlx` macro check crossing it, one set of dev
data shared by every machine and session (a test page made on one shows up on another), and dev load next
to production on a 4 GB VM. Testing a change locally in the browser also needed migrations applied to that
shared database by hand.

The owner no longer wants to use the VM's database for local testing, and prefers apps run natively with
only PostgreSQL in Docker. MinIO and the gateway already run in the dev compose stack.

## Decision

1. **`baldosa_dev` runs in the `postgres` service of `tiles/infra/docker-compose.dev.yml`** (PostgreSQL 17,
   as production), one per machine, published on **`127.0.0.1:55432`** only. Not 5432: on the VM that is
   production's port, and a laptop may run its own Postgres there.
2. **It is built by the same script as production's, staging's and CI's**, `platform/postgres/platform-db.sh`
   (a schema per app, ADR-0034), through `platform/postgres/dev-local.sh`: the container runs it on its first
   start, `just db-roles` again. Roles, passwords and schemas are as before (`<app>_dev`, password = role,
   group `dev`, CREATEDB for `sqlx::test`), so every URL changes only its host and port:
   `postgres://<app>_dev:<app>_dev@localhost:55432/baldosa_dev`.
3. **Every compiled-in development default points there**: each app's `config/default.toml`,
   `.cargo/config.toml` (the `sqlx` macros), the justfile (`DEV_PG`, host:port, for tests and recipes).
4. **Apps run natively** (`just dev`, `just serve <app…>`), never in containers; the compose stack is
   PostgreSQL, MinIO and the gateway (`just infra-up`). `just setup` prepares a new machine or worktree;
   `.claude/launch.json` gives Claude Code's preview the same commands.
5. **The VM's `baldosa_dev` is retired**, not dropped: `dev-dbs.sh` and `just dev-dbs` stay until the owner
   drops it (and its `pg_hba.conf` rule) in a deploy of `platform/`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep the VM's `baldosa_dev` (ADR-0032) | One set of data everywhere; no container | Needs the VPN; slow; shared state between sessions; dev load on production's host. Rejected by the owner |
| Everything in Docker (apps too) | One command, identical environments | Slow Rust rebuilds in containers, harder debugging; ADR-0019 keeps our own code out of images |
| Postgres installed natively (Homebrew) | No Docker | Differs per machine and OS; versions drift; the dev roles and schemas to set up by hand |
| The container on 5432 | Default port | Clashes with a native Postgres and, on the VM, with production |

## Consequences

- Development works offline (Docker running), and tests and macro checks are local and fast.
- Each machine has its own data: nothing is shared between the laptop and the VM. `just cms-seed`,
  `just seed`, `just dev-user` set a machine up; `just db-recreate` starts over.
- On the VM the container costs memory next to production (a default PostgreSQL is small, but it is a
  second one); stop it (`just infra-down`) when not developing there. `DEV_PG` and the
  `BALDOSA_<APP>__DATABASE__URL` variables can still point a machine at another Postgres with the same roles.
- The container's superuser (`postgres`/`postgres`) and the dev roles are local and not secrets; the port is
  bound to 127.0.0.1 only.
- Follow-up for the owner: drop the VM's `baldosa_dev`, its `dev` roles and their `pg_hba.conf` rule, and
  remove `dev-dbs.sh` from `setup-host.sh`.
