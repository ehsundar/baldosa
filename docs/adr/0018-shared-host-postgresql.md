# ADR-0018 · One PostgreSQL on the host for every app

- **Status:** Accepted; container access and the backup container superseded by [ADR-0019](0019-native-processes-one-caddy-monorepo.md); a database per app superseded by [ADR-0034](0034-one-database-schema-per-app.md) (one database, a schema per app)
- **Date:** 2026-12-05

## Context

Baldosa ran PostgreSQL in a container next to its API; Finexito ran its own. The identity service needs a
third. On a 4 GB VM, several PostgreSQL servers waste memory, each needs its own backups and upgrades, and
none of them is easy to reach for maintenance.

## Decision

- **PostgreSQL 17 runs on the VM itself** (PGDG packages, systemd), set up by `platform/postgres/setup-host.sh`.
  No database runs in a container in production.
- **One role and one database per app**, plus `<app>_staging`: `identity`, `baldosa`, `finexito`. Each role
  owns its database; `CONNECT` is revoked from `PUBLIC`; `pg_hba.conf` admits a role only into the database
  of the same name (`sameuser`), and only from the Docker network `platform` (172.30.0.0/24), the WireGuard
  VPN and localhost. A `backup` role has `pg_read_all_data`.
- Containers reach it at `172.30.0.1:5432` (the `platform` network's gateway). ufw keeps 5432 closed to the internet.
- One backup container dumps every database nightly to R2 (`pg/<db>/YYYY/MM/DD.dump`).
- Local development keeps a PostgreSQL container (`tiles/infra/docker-compose.dev.yml`) with the same database
  names; development never connects to production databases.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A container per app | Isolation, simple compose | Memory per server; N backups and upgrades |
| One shared container | One server | Still a container to upgrade by dump/restore; data in a Docker volume |
| Managed PostgreSQL | Backups and upgrades handled | Cost; latency from the VM; another vendor |
| **Host PostgreSQL, role per app** | One server to tune, back up and upgrade (`pg_upgradecluster`); simple access over VPN | Apps share a failure domain and resources; host packages to keep patched (unattended upgrades) |

## Consequences

- Credentials per database; per-database keys or certificates can come later without changing apps.
- A noisy app can slow the others: watch slow-query logs (`log_min_duration_statement`).
- Major upgrades are a host operation (`pg_upgradecluster`), planned and rehearsed with a restore.
