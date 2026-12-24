# ADR-0038 · Code names are fixed and apart from product labels: `tiles`, `todos`; `baldosa` is the platform

- **Status:** Accepted (the owner, 2026-12-20)
- **Date:** 2026-12-20
- **Supersedes:** the naming in point 7 of [ADR-0033](0033-one-binary.md) (URLs, app ids, permissions and
  templates "stay `baldosa`").

## Context

ADR-0033 renamed Baldosa's code `tiles` but kept every name other systems or people see as `baldosa`: the
URL `/baldosa`, the app id in identity, the CMS, the store and messaging, permissions `baldosa.*`, store
grant types and message templates. Finexito was `finexito` everywhere. So the tile wall had two names in
code (`tiles` for its crate, schema, config and bus; `baldosa` for its ids and URLs), and `baldosa` meant
both the platform (the binary, the database, `BALDOSA_*`, `baldosa@<app>`) and one app on it.

Brands change; code names should not. The owner wants apps added and dropped fast, and does not want
configuration for naming. Labels and copy will come later through translation.

## Decision

1. **Every app has one fixed code name**, used for everything in code and operations: crate and folder,
   schema and role, config section, identity app id, URL path, permissions `<app>.*`, roles
   `<app>.admin`, CMS space, store subscriber id and grant types, message templates, bus topics,
   subscriptions and schedules, units and release names.
   - The tile wall is **`tiles`** (it was `baldosa` outside its crate): `/tiles/`, `tiles.rental.create`,
     `tiles.admin`, `tiles.tile_pass`, `tiles.rental-expiring`, the CMS space `tiles` and template
     `tiles.ad`, the store plan `tiles-passes`.
   - The task manager is **`todos`** (it was `finexito`): `todos/`, crate `todos`, schema and role
     `todos` (`todos_dev`), `[todos]`, `/todos/`, `todos.*`, `todos.task-body`, `baldosa@todos`,
     the release `todos-web`.
2. **`baldosa` names the platform only:** the binary `baldosa`, the databases `baldosa`, `baldosa_dev`,
   `baldosa_staging`, the `BALDOSA_*` environment prefix, the units `baldosa@<app>`, `/etc/baldosa`,
   `/opt/baldosa`, the compose project, the session cookie `__Host-baldosa_session`, and the BUI
   protocol's platform-wide headers (`Baldosa-UI`, `Baldosa-Client`, `Baldosa-Islands`,
   `X-Baldosa-Client`), which every app's web client and server use.
3. **Product labels are text, not code.** "Baldosa" and "Finexito" stay where a person reads them (an
   app's `name`, page titles, copy, prose in docs) as plain strings. There is no configuration for
   brands; labels and copy move to translations later.
4. **Stored names move with forward migrations:** identity's roles and app ids, the CMS's spaces,
   templates and messaging copy, the store's subscriber, plan, revisions, order lines and grant events,
   messaging's templates and apps, the bus's `finexito.*` subscriptions, schedules and topics. The
   schema and role are renamed by `rename_platform_app` (`platform/postgres/platform-db.sh`) before the
   app connects, since the app cannot rename its own role. Applied migrations are never edited.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep ADR-0033's split (code `tiles`, ids and URLs `baldosa`) | No migration | Two names for one app; `baldosa` means the platform and an app |
| Brand names as code names, renamed with each brand | Names match what people see | Every rebrand is a migration of ids, permissions, URLs and data |
| A naming configuration (brand per app) | Rebrand without code | The configuration the owner does not want; labels belong to translations |
| Rename the platform headers to a neutral name too | No `baldosa` in the protocol | Breaks every deployed client for no gain: they are the platform's |

## Consequences

- A code name never changes again; a new brand is a label. New apps pick a short, plain code name.
- Old URLs (`/baldosa/…`, `/finexito/…`) stop working; there are no real users, so no redirects.
- Production needs a one-off step for the schema, role and OS user `finexito` → `todos`, the static site
  directories and the units ([runbook](../../platform/docs/runbooks/code-names.md)).
- The R2 buckets `baldosa-public`, `baldosa-private`, `baldosa-backups` and the CDN host
  `baldosa-cdn.ehsandar.dev` are the platform's and keep their names; each app has a folder in them
  ([ADR-0039](0039-platform-buckets-with-a-folder-per-app.md)).
- Finexito's label is "Tasks" since 2026-12-24; its code name stays `todos`.
- Left for the owner: the iOS project name `Baldosa.xcodeproj` and the From addresses
  `baldosa@ehsandar.dev` and `finexito@ehsandar.dev` still say the old names. They are external names,
  kept until the owner decides.
- Migrations and ADRs written before this one keep the old names as history.
