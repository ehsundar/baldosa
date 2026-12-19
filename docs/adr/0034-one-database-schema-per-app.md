# ADR-0034 · One database, `baldosa`, with a schema per app, and one bus

- **Status:** Accepted (2026-12-18, the owner); done: production moved over on 2026-12-19 (see the end)
- **Date:** 2026-12-18
- **Supersedes:** ADR-0027 (a bus in each app's database); the "own database" part of ADR-0018 and
  ADR-0033; the database names of ADR-0032 (dev databases stay on the VM, over the VPN)

## Context

Every app has its own database (`identity`, `tiles`, `finexito`, `cms`, `store`, `messaging`), its own role,
and its own copy of the bus in a `bus` schema inside that database (ADR-0027). Apps talk to each other over
signed HTTP on loopback, and every event that crosses apps is carried by hand:

```
CMS: document.saved on the CMS bus → subscription deliver.tiles → POST /internal/cms/events (signed)
tiles: check signature → publish cms.document.saved on the tiles bus (dedup cms:<id>) → ads-project
```

That is five such links today (CMS → tiles, CMS → finexito, CMS → messaging, identity → messaging,
store → apps), each with its own endpoint, signing, dedup key and tests. One story is split across two or
three buses, linked only by ids, so following it means opening several admin sections and matching ids by
hand. A single bus admin section would have to fan out to six databases. Cross-database joins are impossible
in PostgreSQL without `postgres_fdw`, and a transaction can never span two apps, so true consistency
between apps (when it is really needed) has no tool at all.

What the separation was for, keeping each app's code and data its own, does not need separate databases:
PostgreSQL schemas and roles give the same boundary inside one database.

## Decision

1. **One database per environment:** `baldosa` (production), `baldosa_staging`, `baldosa_dev`.
2. **A schema per app**, named after the app: `identity`, `tiles`, `finexito`, `cms`, `store`,
   `messaging`. Schema names are the same in every environment; only the database and role names
   differ. Each app keeps its own login role (production `<app>`, peer over the socket as today;
   staging `<app>_staging`; dev `<app>_dev`), which **owns its schema**; the app's connections set
   `search_path = <app>, public` (`kit::db`). App SQL stays unqualified and unchanged; each app's
   migrations create their schema if missing and record themselves in `<app>._sqlx_migrations`. App roles
   have CONNECT and CREATE (schemas) on the database, nothing on another app's schema. Extensions
   (`btree_gist`) live in `public`. One script builds this everywhere: `platform/postgres/platform-db.sh`.
3. **Cross-schema access is denied by default and granted explicitly.** A role has no rights on another
   app's schema unless a migration of the *owning* app grants it (`GRANT SELECT …`, `GRANT REFERENCES …`),
   with a comment naming the reason. Every such grant is approved by the owner first and listed in
   `docs/development.md` (§ "Cross-schema grants"). The first expected one: app `users` tables referencing
   `identity.users` (one to one), reacting to changes through the bus rather than triggers; a trigger only
   where true consistency is worth the coupling.
4. **One bus**, in schema `bus`, owned by the `bus` role (`bus_dev`…), of which every app role is a
   member; `bus::migrate` runs the bus's migrations as that role, from whichever app starts first:
   - **Topics are unified and owned:** `<app>.<event>` (`tiles.rental.started`, `cms.document.saved`,
     `identity.user.created`). An app publishes only under its own prefix, in the same transaction as the
     change it reports.
   - **Subscriptions belong to an app:** `<app>.<name>` (`tiles.ads-project` on `cms.document.*`). Each
     app's bus runtime claims only its own subscriptions' deliveries, so an app that is stopped only
     delays its own work.
   - **Cross-app events need no HTTP:** a subscriber reads the publisher's topic directly. The five
     `deliver.*` subscriptions, their `/internal/*/events` endpoints, signing and dedup go away.
   - Request/response calls between apps (wallet holds, identity's user lookups, CMS documents) stay HTTP
     for now; each may later become a granted read (point 3).
   - Retention and maintenance run once, in one place.
5. **One Bus admin section**, served by a small `bus` app in the binary (`baldosa serve bus`, which also
   runs the bus's upkeep once), not one per app; filtered by app, topic, key, correlation and status; one
   timeline shows a story across apps.
6. **Backups** dump one database (`pg_dump -Fc baldosa`); restoring one app is `pg_restore -n <app>`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep a database per app; a Bus section that asks each app over HTTP | No migration | Every cross-app event still hand-carried; no shared transactions; six-way fan-out for every admin list |
| Keep a database per app; a bus reader with access to every database | Less code than HTTP | Weakens isolation anyway, without the benefits; still no joins or shared transactions |
| One database, one schema for all apps | Simplest SQL | Table names collide (`users`, `sessions`, `images`, `vouchers`…); no boundary between apps |
| **One database, a schema and role per app, one bus** | Same boundaries via roles; shared transactions and grants when approved; one bus, one story | One production cutover; one database to back up and restore; a mistake in grants crosses apps |

## Consequences

- Easier: following a story across apps, adding a consumer of another app's events (a subscription,
  nothing else), backups, the admin site, and consistency between apps when it is worth it.
- Harder: restoring one app alone (`pg_restore -n`), and keeping cross-schema grants honest (review them;
  they are the new boundary).
- `sqlx::test` creates a database per test; each test database gets the schemas it needs from the
  migrations of the apps involved (an app's tests run its own and the bus's).
- Production moves in one cut-over ([platform runbook §9](../../platform/docs/runbooks/platform.md#9-one-off-one-database-the-adr-0034-cut-over)): stop the apps, copy each app's `public` schema
  into its schema in `baldosa`, start the new release, then keep the old databases until a restore has
  been rehearsed from the new backup. **Bus history is not carried over** (the owner, 2026-12-18: the
  apps are new); the old buses are dropped with the old databases.
- Development started fresh: `baldosa_dev` holds no data from the per-app `_dev` databases, which the
  owner dropped on 2026-12-19 (`identity_dev`, `tiles_dev`, `finexito_dev`, `cms_dev`, `store_dev`,
  `messaging_dev`, `bus_dev`); no script creates them any more.

## Steps

1. One database: `platform-db.sh`, `dev-dbs.sh`, `setup-host.sh`, `kit::db`, per-schema migrations, CI.
2. One bus: subscriptions and schedules belong to an app, topics are `<app>.<event>`. **Built.**
3. Cross-app events through the bus: the `deliver.*` subscriptions and `/internal/*/events` go. **Built**:
   apps answer grants on `<app>.grant.result` and ask messaging on `<app>.messaging.request`
   ([Bus §7](../../bus/docs/bus.md#7-users-and-topics)); `platform/deploy.sh` removes the secrets of the
   links that went (`obsolete_secrets`). The store's pull feed (`GET /internal/events`), which nothing used
   any more, went after step 4, with its `limits.events.pull_page_size` / `pull_lag_secs`.
4. The `bus` app and its admin section; the apps' own bus screens go. **Built**: `bus/server` (package
   `bus-app`, `baldosa serve bus`, port 8091, `/bus/api`) serves the one Bus section, filterable by app
   ([Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)), as role and OS user `bus` with `bus.admin.*`
   (role `bus.admin`), and runs the upkeep (expired leases, pruning, `[bus.upkeep]`) that every app's beat
   used to share; `retention_days` and `prune_every_secs` left the apps' `[<app>.bus]`. Identity's,
   Baldosa's, the CMS's, the store's and messaging's bus screens and `<app>.admin.bus.*` permissions are
   gone; the store's `admin.order.replay` needs `store.admin.order.replay`.
5. Production: the cut-over runbook, backups, the old databases dropped after a rehearsed restore.
   **Written** ([platform runbook §9](../../platform/docs/runbooks/platform.md#9-one-off-one-database-the-adr-0034-cut-over)):
   rehearse on last night's dumps, stop the apps, copy each old database's `public` into its schema of
   `baldosa` through a scratch copy (the old databases are never changed), compare exact row counts, back
   up `baldosa` alone, release; drop the old databases only after a restore of the new dump has been
   rehearsed. **Done on 2026-12-19** (release `453c62f`, from the laptop, `just release`): rehearsed on the
   laptop with that day's dumps, the apps were down for about five minutes, every table's row count matched,
   a dump of `baldosa` was restored into a scratch database and matched (108 tables), and the old
   databases (`identity`, `tiles`, `finexito`, `cms`, `store` and their empty `_staging` copies) were
   dropped. Their last dumps stay in `/var/backups/adr-0034` on the VM until the first nightly backup of
   `baldosa` has been rehearsed from R2.
