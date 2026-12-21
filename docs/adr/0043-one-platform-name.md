# ADR-0043 · People have one name, the platform's

- **Status:** Accepted (2026-12-21, the owner: "use the singular identity we have")
- **Date:** 2026-12-21
- **Amends:** [ADR-0037](0037-no-app-users-tables.md) (Baldosa's `members.display_name`)

## Context

Baldosa kept a display name of its own (`members.display_name`, edited on `/me`), shown on the member's tiles.
Everywhere else a person is who identity says they are, so the same person could have two names.

## Decision

1. Tiles shows the platform name, else the email's local part: `people.display_name`, a generated column of
   the people cache, with the same rule as `bui_server::gateway::display_name`.
2. The `/me` form, the action and permission `tiles.profile.update` and `limits.text.display_name_*` go.
3. A new name or picture republishes the person's tiles (`identity.user.updated`, or their own next write).
4. The published documents keep their field `owner.display_name`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep a name per app | People can use another name on the wall | Two names for one person; a form, an action and limits per app |
| **One platform name** | One identity; less code per app | Nobody can hide their Google name on a public tile |

## Consequences

- A member who never set a name is shown on public tiles by the first part of their email, as before.
- The name comes from Google at sign-in; there is no place to edit it yet. If one is wanted it belongs to
  identity, for every app at once.
- `members.display_name` stays, unread, for one release so that the previous binary works; a later migration
  drops it.
