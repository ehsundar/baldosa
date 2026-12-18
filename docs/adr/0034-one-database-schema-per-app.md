# ADR-0034 · One database, `baldosa`, with a schema per app, and one bus

- **Status:** Proposed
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
   `messaging`. Each app keeps its own login role (production `<app>`, peer over the socket as today;
   dev `<app>_dev`), which **owns its schema** and whose `search_path` is `<app>, public`. App SQL stays
   unqualified and unchanged; each app's migrations run in its schema and record themselves in
   `<app>._sqlx_migrations`. Extensions (`btree_gist`) live in `public`.
3. **Cross-schema access is denied by default and granted explicitly.** A role has no rights on another
   app's schema unless a migration of the *owning* app grants it (`GRANT SELECT …`, `GRANT REFERENCES …`),
   with a comment naming the reason. Every such grant is approved by the owner first and listed in
   `docs/development.md` (§ "Cross-schema grants"). The first expected one: app `users` tables referencing
   `identity.users` (one to one), reacting to changes through the bus rather than triggers; a trigger only
   where true consistency is worth the coupling.
4. **One bus**, in schema `bus`, owned by the `bus` role and used by every app:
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
5. **One Bus admin section** (its own entry on the admin site, not one per app), filtered by app, topic,
   key, correlation and status; one timeline shows a story across apps.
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
- Production moves in one cut-over (runbook: platform §8): drain every bus, stop the apps, copy each app's
  `public` schema into its schema in `baldosa`, start the new release, then keep the old databases until
  a restore has been rehearsed from the new backup.
