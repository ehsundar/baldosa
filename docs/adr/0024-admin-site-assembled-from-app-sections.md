# ADR-0024 · One admin site, assembled from a section each app declares

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

Every app already has BUI admin screens behind `<app>.admin.view` ([ADR-0023](0023-permissions-per-action.md)):
Baldosa's `/admin` (users, coins, vouchers, reports, the world, the audit log), the CMS's `/admin` (spaces and
pages). Each lives only inside its own app, Finexito had none, and the platform's own administration (who
has which role, suspending someone) was a command on the VM. The owner wants one admin suite for the whole
platform, with one property above all: an app can be shut down or deleted as easily as today, **and its
admin goes with it**. Admin features should be switched on where the feature is written, not in a second
place that has to be kept in step.

## Decision

1. **An admin kit in BUI.** `bui_server::admin` lets an app declare its **section**: a name, an icon and the
   entries of its navigation (screen routes under `/admin`, each optionally needing a permission beyond
   `<app>.admin.view`). The app serves it at `GET /v1/admin` (401 signed out, 403 without the view
   permission, else the section as this caller may see it). The section is written next to the app's admin
   screens; a new admin screen is one more `.entry(…)` line.
2. **One admin site at `/admin/`**, a static build of `createAdminApp` from `@ehsandar/bui` (`admin/web`).
   It names no app. It asks the identity service for the registered apps (`GET /auth/admin/apps`, from
   `[apps.*]`), asks each for its section, and draws each app's own BUI screens in a group of the navigation,
   showing the app's `/admin/<rest>` at `/admin/<app>/<rest>`. A 401/403/404 means "no section for you"; any
   other failure shows the app as **offline**.
3. **The shell mounts apps.** The BUI web shell gained *mounts*: routes under a prefix are another app's
   routes, fetched from that app's API, with its invalidation keys and actions kept to it. Screens do not
   know they are mounted; routes outside `/admin` open in the app itself.
4. **The platform's own section is served by identity** at `/auth/admin` (app id `platform`, the admin site's
   registration): people (search, suspend, restore, sign out everywhere), roles (grant, revoke), sign-ins and
   an audit trail (`admin_audit`). It is BUI like every app's, with permissions `platform.<action id>`.
5. **No escalation through the admin site.** A role can be granted or revoked only by someone whose own
   permissions cover all of the role's; a person can be acted on only by someone whose permissions cover
   all of that person's roles (default roles such as `member` count as no power); nobody changes their own
   account there. The `identity` command remains the operator's way round these rules.
6. Changes made on the admin site evict the person from the gateway's cache, so they apply at once rather
   than within `verify_cache_secs`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A separate admin app with its own server calling each app's API | One codebase for admin | Every app's admin logic duplicated or proxied; removing an app means editing the admin app |
| The admin site lists the apps itself (a build-time list) | No registry call | A second list to keep in step; deleting an app breaks or orphans its section |
| The gateway mounts each app's admin under `/admin/api/<app>` | Clients need no mounts | A Caddy rule per app, and screens would have to know their mount to write routes |
| Each app keeps its admin inside its own client only | Nothing to build | No single place; Finexito and the platform had no admin at all |
| Roles editable in the admin site (roles in tables) | Change roles without a deploy | Role definitions stay reviewed config (ADR-0023); granting is what admins need day to day |

## Consequences

- Adding an app's admin: build `/admin…` screens as usual, declare the section, route `GET /v1/admin`.
  Removing an app (its `[apps.<id>]` block) removes its section; stopping it shows it offline. Nothing in
  `admin/web` changes either way.
- The admin site costs one request per registered app on load; there are few apps.
- Section entries are navigation, not access control: each screen and action still checks its permission.
- Admin screens must keep their routes under `/admin` to be reachable in the admin site; links elsewhere
  open the app in a new tab.
- Identity now depends on the `bui` crates and serves BUI; it stays the only service that reads the session
  cookie directly.
