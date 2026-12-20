# ADR-0040 · Production runs every app in one process, `baldosa.service`

- **Status:** Accepted
- **Date:** 2026-12-20
- **Amends:** [ADR-0033](0033-one-binary.md) point 6 (one process per app) and [ADR-0019](0019-native-processes-one-caddy-monorepo.md)
  point 2 (each Rust service its own system user and unit)

## Context

Since [ADR-0033](0033-one-binary.md) every app is a library crate in one binary, and `baldosa serve`
already runs any set of apps in one process (development does). Production still runs one systemd unit
per app, `baldosa@<app>`, each as an OS user named after the app, so that peer authentication on the
Unix socket logs it in as the role of the same name ([ADR-0034](0034-one-database-schema-per-app.md)),
with its own secrets file (`/etc/baldosa/secrets/<app>.toml`, `root:<app>`) and memory cap.

The owner wants to add and drop products fast. Every new app costs, beyond its crate: an OS user, a
secrets file with its own group, a unit drop-in, a place in `deploy.sh`'s start order and health loop,
and the release script's switches. Dropping an app means undoing all of that. Seven processes also hold
seven tokio runtimes, seven sets of pools and seven copies of the binary's pages on a 4 GB VM shared with
PostgreSQL. The isolation the units bought (another OS user per app, another secrets file per app) is
weak inside one binary built from one repository: every app's code is in every process anyway.

What must stay: each app logs in as **its own Postgres role** and sees only its own schema and the bus;
no cross-schema rights (ADR-0034). Apps stay decoupled through the bus and the gateway's headers, never
by sharing memory or calling each other in-process.

## Decision

1. **One unit, one command.** Production runs `baldosa serve` as one systemd unit,
   `baldosa.service` ([`platform/systemd/baldosa.service`](../../platform/systemd/baldosa.service)), which
   runs every app listed in `[serve] apps` of `platform/config/production.toml` (both roles, http and
   bus). Which apps run is configuration in Git: adding an app to production, or dropping one, is one line
   there (plus its routes), not a unit. `baldosa@.service` and its drop-ins are removed.
2. **One OS user, `baldosa`; each app keeps its own role, by a peer map.** The process runs as the system
   user `baldosa`. PostgreSQL's `pg_ident.conf` gets a map, `baldosa`, that lets OS user `baldosa` log in
   over the socket as each production app role (`identity`, `tiles`, `todos`, `cms`, `store`,
   `messaging`, `bus`) and nothing else; the socket's `peer` rule for `baldosa` uses it. The map also
   keeps every OS user logging in as the role of its own name (what `peer` without a map did), so the old
   per-app users and `backup` keep working. Each app's database URL still names its role
   (`postgres://tiles@localhost/baldosa?host=/var/run/postgresql`); nothing changes in code. The map is
   written by `platform/postgres/setup-host.sh` from its list of apps. Development is unchanged (TCP,
   `<app>_dev` with passwords, in Docker).
3. **One secrets file**, `/etc/baldosa/secrets.toml` (mode 640, `root:baldosa`), holding every app's
   flat dotted keys (they already start with the app's name, so they cannot collide). The unit reads
   `BALDOSA_CONFIG=/etc/baldosa/production.toml:/etc/baldosa/secrets.toml`. A secret two apps share is
   still written under both keys. A new app needs no new file or group.
4. **Listeners stay as they are.** Each app keeps its own loopback ports (public and internal), and
   Caddy keeps routing each path to that port. No code change, internal URLs between apps stay as they
   are, and an app can be moved back to a process of its own without touching the gateway.
5. **Failure stays fail-fast.** As today in `cli/src/serve.rs`: an app that fails to start, a role that
   fails, or an HTTP role that ends on its own stops the whole process with a failure, and systemd restarts
   it (`Restart=always`). One app's crash now restarts every app; the answer to a crash-looping app is to
   take it out of `[serve] apps` (`deploy.sh config`, no release) and fix it.
6. **Deploys restart one unit.** `deploy.sh release baldosa` checks the configuration of every served
   app with the new binary (`baldosa check`, which now defaults to the apps `serve` would run), points
   `current` at it, restarts `baldosa.service`, and checks each served app's health **through the
   gateway**; a failed check points `current` back and restarts again. `deploy.sh run <app> …` runs as
   `baldosa` with the same configuration. `release.sh` loses `STORE_ENABLED` and `MESSAGING_ENABLED`:
   `[serve] apps` says what runs.
7. **Resources** are capped for the one process: `MemoryHigh=1G`, `MemoryMax=1536M` (the per-app caps
   added up to about 2.4 GB, most of it head-room for the two image resizers).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep `baldosa@<app>` (ADR-0033) | Per-app users, secrets, caps, restarts | Every app costs a user, a file, a drop-in and script changes; seven runtimes on a 4 GB VM |
| **One process; peer map from `baldosa` to each app role (chosen)** | No passwords; one line per app in `pg_ident.conf`; URLs and code unchanged; each app still its own role | `baldosa` can open any app's role, so the process, not the OS, is the boundary between apps |
| One process; a password per role in the secrets | No change to `pg_hba.conf` | Seven database passwords to create, store and rotate where today there are none |
| One process; one login role and `SET ROLE` per app | One role to log in | Code change in `kit::db`; a bug or a `RESET ROLE` gives an app another app's rights; the login role is a member of every app role |
| Per-app secrets files, all read by the one process | No file to merge | The process reads them all anyway; the unit must list every file, so each new app edits the unit |
| One listener for every app, routes by path in-process | One port | Code change in every app's router; Caddy and internal URLs change; harder to split an app out again |

## Consequences

- Adding an app to production: its crate and feature (ADR-0033), its section and its name in
  `[serve] apps` in `production.toml`, its keys in `secrets.toml`, its name in `platform/postgres/`
  (schema, role and peer map) and its routes in the Caddyfile. No OS user, secrets file, unit or
  drop-in. Dropping one is the same in reverse; its schema and role stay until a person drops them.
- One crash restarts every app (a few seconds of 502s at the gateway for all of them). A memory leak in
  one app counts against the one cap. Logs are one journal unit (`journalctl -u baldosa`); each line
  carries the app's span (`app=tiles`).
- The OS no longer separates apps: a bug that lets one app run arbitrary code can reach every app's role
  and secrets. Postgres still separates their data for honest code: an app's pool logs in as its own
  role, which has no rights on another app's schema.
- The VM is switched over once ([runbook](../../platform/docs/runbooks/one-process.md)): user `baldosa`,
  the peer map, the merged secrets file, the new unit; the old units are stopped and disabled, and
  their users and files kept until the switch has held, so a rollback is a few commands.
