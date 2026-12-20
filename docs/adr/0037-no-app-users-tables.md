# ADR-0037 · Apps keep no users tables: the caller from the gateway, others from a people cache

- **Status:** Accepted (2026-12-20, the owner's review: "apps' own `users` tables are to be replaced by data
  the gateway sends on every request")
- **Date:** 2026-12-20
- **Builds on:** [ADR-0016](0016-platform-identity-service-and-gateway.md) (identity and the gateway),
  [ADR-0023](0023-permissions-per-action.md) (permissions), [ADR-0031](0031-people-before-sign-in.md)
  (identity's events), [ADR-0034](0034-one-database-schema-per-app.md) (a schema per app, one bus).
- **Replaces:** Baldosa's `auth.admin_emails`, its stored `role`, its user cache and its role sync.

## Context

Baldosa (`tiles`), Finexito, the CMS and the store each kept a `users` table keyed by the platform user id,
written on a person's first request from the gateway's `X-Auth-*` headers and refreshed from them, with an
in-process "known users" cache in front so the write happened once per process. Every app table that
belonged to a person had a foreign key to it. Messaging had none (it asks identity's internal API).

What each one used it for (the inventory this decision was made from):

| App | Reads and writes of `users` | What they need |
|---|---|---|
| tiles | created on first request (`auth::upsert_platform_user`, with the **welcome bonus** in the same transaction); email, avatar and **role** refreshed from the headers and from `auth.admin_emails` (`sync_roles` at start-up); `display_name` edited by `profile.update`; **status** set by Baldosa's own suspend / restore (admin screen and CLI); an in-process `UserCache`; a store grant for an unseen id created the user from identity's internal API; `ads::apply_saved` skipped owners never seen | the caller's profile and permissions; the Baldosa display name and suspension; the welcome bonus once; tile owners' names and avatars in published tiles; owners' and reporters' names in admin reports, the audit log and the users screen; a row to lock so one member's rentals serialise |
| finexito | `ensure_user` on first request; admin counts of people and new people, a per-person usage list with emails; a join for a task body's owner email | the caller's id; who uses Finexito (counts) |
| cms | `ensure_user` with the display name; documents' owners, pages' editors and publishers, shares' adders and the audit log show names; the media route locks the owner's row; the internal API creates rows for documents made on someone's behalf | the caller; other people's names |
| store | `ensure_user` with email and name; orders, invoices, the wallet accounts list, the audit log and product revisions show email and name; checkout locks the buyer's row so two purchases serialise | the caller; buyers' and admins' names and emails |

Keeping a copy of the person in every app couples each app to identity's shape, makes every first request
a write, and has to be kept in step by hand (the caches, the sync, the role). The owner wants apps that can
be added and dropped fast, decoupled through the gateway and the bus, accepting eventual consistency, with no
cross-schema reads, shared tables or cross-app transactions.

## Decision

1. **No app but identity has a `users` table.** The caller is built entirely from the gateway's headers on
   every request: `X-Auth-User-Id`, `-Session-Id`, `-Email`, `-Name`, `-Picture`, `-Via` and
   `-Permissions`, parsed once for every app by `bui_server::gateway` (`Caller`). No app writes anything about
   a person just because they made a request, and there is no in-process user cache.
2. **Other people's names come from a per-app `people` cache** (`id`, `email`, `name`, `picture`, `status`,
   `updated_at`), only in apps that show other people (tiles, the CMS, the store). It is filled from
   identity's events on the bus (subscription `<app>.people`, pattern `identity.user.*`; parsed by
   `kit::people`) and, on every write request, from the caller's own headers (an upsert that writes only
   when something differs), so someone who acted before the subscription existed is still named. A screen
   that finds no row shows the id's short form; nothing depends on the cache being complete. Erasure
   deletes the row. Finexito shows nobody's name and keeps no cache.
3. **Identity's events carry the person.** Every `identity.user.*` event but `erased` carries
   `profile: {email, name, picture, status}` as it is after the change, and identity publishes a new
   `identity.user.updated` when a sign-in changes someone's email, name or picture. Events are keyed by the
   user id, so a subscription applies them in order.
4. **No `X-Auth-Status`.** Suspension in identity already ends every session, and `/verify` answers only
   for live sessions, so a suspended person never reaches an app signed in. What apps need to know about
   suspension (to stop showing someone's content) comes from `identity.user.suspended` / `.restored` into
   the people cache's `status`.
5. **Per-app facts about a person live in a small app table keyed by the user id**, with no foreign key and
   no copy of the profile. Baldosa's is `members` (`user_id`, `display_name` – the Baldosa name the member
   chooses, `suspended_at`, `suspended_by`, `created_at`): its row is created on the member's first
   request, in one transaction with the welcome bonus, which is how the bonus stays once per person. A
   request reads it by primary key (suspension in Baldosa still makes the caller a visitor).
6. **Baldosa admins are recognised only by platform permissions** (`baldosa.admin.view` for the screens,
   `baldosa.admin.*` for the actions). `auth.admin_emails`, `auth::sync_roles`, the `role` column and
   `UserCache` (`auth.user_cache_secs`, `auth.user_cache_max_entries`) are removed. `UserView.role` stays in
   the API, derived from the permission.
7. **Foreign keys to `users(id)` become plain `uuid` columns.** The migrations drop each foreign key and the
   table; the columns, their `NOT NULL` and their indexes stay. What a cascade used to do on deletion
   happens on `identity.user.erased` where it matters (tiles: the person's content leaves the wall).
   Where a row was locked to serialise one person's work, the app locks its own row (Baldosa: `members`)
   or takes a transaction-level advisory lock on the id (the store's checkout, the CMS's media).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep `users` per app, synced from headers (as was) | Names everywhere, joins | A write on first sight, caches and syncs in every app, roles and emails copied |
| Read identity's `users` across schemas | Always current | A cross-schema grant; couples every app to identity's table (rejected by the owner) |
| Ask identity's internal API for names at render time | No copy | A call per screen, a secret per app, slow and fails when identity is down |
| `X-Auth-Status` header | Suspension visible per request | Never needed: suspended people have no session |
| Events carry only the id; subscribers call the internal API | Small payloads | Every subscriber needs a service secret and identity up to handle an event |

## Consequences

- Adding an app needs no user plumbing: read `Caller` from the headers; subscribe to `identity.user.*` only
  if the app shows other people.
- Names of other people are eventually consistent: a profile change reaches a cache when its event is
  handled (normally within a second), or when the person next writes something. A cache started late knows
  only people who changed or acted since; the screens cope with a missing row.
- The person's email in a store order or invoice is read from the cache; the cache is filled from the
  buyer's own headers at checkout, so it is there for their orders.
- Identity's event payloads grew (`profile`); messaging ignores the new fields and the new topic.
- Platform suspension now also takes a person's tiles off Baldosa's wall (`identity.user.suspended`), as
  Baldosa's own suspension does.
