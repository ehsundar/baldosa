# ADR-0032 · Development databases live on the VM's PostgreSQL, over the VPN

- **Status:** Superseded by [ADR-0036](0036-local-dev-database-in-docker.md) (decisions 1, 2 and 4; 3, 5 and 6 still hold); the per-app `<app>_dev` databases became one `baldosa_dev` with a schema per app ([ADR-0034](0034-one-database-schema-per-app.md))
- **Date:** 2026-12-16

## Context

Development runs on more than one machine: the laptop, and the VM itself (Claude Code with Remote
Control, for when the laptop is not at hand). Until now each machine needed its own Postgres in Docker
(`tiles/infra/docker-compose.dev.yml`, `dev-init.sql`), which meant one more container to run, and
state that differed from machine to machine. On the VM, a second Postgres next to production is wasted
memory, and the justfile's `localhost:5432` default pointed straight at production's port.

The project has one developer and no customers yet. Latency to a remote database is acceptable.

The VM's PostgreSQL ([ADR-0018](0018-shared-host-postgresql.md), [ADR-0019](0019-native-processes-one-caddy-monorepo.md))
already isolates databases from each other: each role reaches only the database of the same name
(`sameuser` in `pg_hba.conf`), CONNECT is revoked from PUBLIC, and 5432 is open only to the WireGuard
VPN (10.77.77.0/24) and the container bridge.

## Decision

1. **Every app has a dev database `<app>_dev` on the VM's PostgreSQL**, owned by a login role of the same
   name, next to `<app>` (production) and `<app>_staging`: `identity_dev`, `baldosa_dev`, `finexito_dev`,
   `cms_dev`, `store_dev`, `bus_dev`, `messaging_dev`. `platform/postgres/dev-dbs.sh` creates them
   (idempotent; `setup-host.sh` runs it, `just dev-dbs` runs it over SSH). A new app adds its name there.
2. **Reached only over the VPN, at `db.vpn.internal:5432` (10.77.77.1, the VM's VPN address; IPv4 only), from
   every machine, the VM included.** The VPN's resolver serves the name (`platform/vpn/add-peer.sh`), and the VM
   talks to its own VPN address, so URLs are the same everywhere:
   `postgres://<app>_dev:<app>_dev@db.vpn.internal:5432/<app>_dev`. Postgres is never exposed beyond the VPN.
3. **Dev credentials are not secrets** and are committed (password = role name). What keeps production
   safe is the database, not the password:
   - every dev role belongs to the NOLOGIN group `dev`; the only extra `pg_hba.conf` rule is
     `host all +dev 10.77.77.0/24 scram-sha-256`, so dev roles log in over the VPN only;
   - CONNECT on production and staging databases is revoked from PUBLIC, so a dev role cannot open them,
     nor another app's dev database;
   - dev roles have CREATEDB (for `sqlx::test`, which creates a database per test) and nothing else: never
     SUPERUSER or CREATEROLE;
   - dev databases are not backed up.
4. **No local Postgres container.** The compose stack keeps only MinIO and the gateway.
   `DEV_PG_HOST` points the justfile at another Postgres with the same roles (for example a local one
   made with `dev-dbs.sh`); names keep the `_dev` suffix wherever they live.
5. **CI is unchanged**: GitHub Actions keeps its throwaway Postgres service per workflow.
6. **The owner has one login for every database**, for pgAdmin and psql: role `owner`
   (`platform/postgres/owner-role.sh`, `just owner-role`). It is a member of every app role (production,
   staging and dev), so it has their full rights, production included. It is **not** a superuser (no file
   access, no `COPY … PROGRAM`, no role administration), logs in only over the VPN, and its random password
   lives in `/root/platform-db-credentials` on the VM (`just owner-role --rotate` replaces it), never in Git.
   `setup-host.sh` and `just dev-dbs` re-run it, so it joins new app roles as they appear. Tools and agents
   never use it: development stays on the `_dev` roles.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Local Postgres in Docker on each machine (before) | Fast; offline; no load on the VM | A container per machine; state differs between machines; a second Postgres on the VM next to production |
| A separate Postgres cluster on the VM for dev | Full isolation from production (own process, own memory) | Another service to run and tune on a 4 GB VM; the isolation the cluster already has is enough today |
| An SSH tunnel to the VM's loopback | No VPN needed | Not every client can hold a tunnel; differs per machine; the user wants Postgres reachable only through the VPN |
| Expose 5432 publicly with TLS | Works anywhere | Production's Postgres on the internet: rejected |

## Consequences

- One set of dev data, visible from the laptop, the VM and Remote Control sessions alike.
- Every query crosses the VPN from the laptop: slower tests and `sqlx` macro checks; offline means
  `SQLX_OFFLINE=true` builds only.
- Dev load shares the VM with production: heavy test runs and seeds compete with live traffic, and a dev
  role can still fill the disk (CREATEDB). Revisit when there are customers: a separate cluster or local
  databases again (point `DEV_PG_HOST` at them).
- Anyone on the VPN can use the dev roles. The VPN's peer list is the access list.
- `owner` can change production data from a desktop tool: a wrong click in pgAdmin is a production
  incident. The VPN plus its password are all that guard it; rotate it if a device on the VPN is lost.
- A mistake that sets a dev URL to a production database name fails: the dev role has no CONNECT there.
