# ADR-0072 · An admin screen can show and lead to another app's

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0021](0021-cms-content-service-mounts-and-embeds.md), [ADR-0024](0024-admin-site-assembled-from-app-sections.md), [ADR-0034](0034-one-database-schema-per-app.md)

## Context

The design has one page for whoever runs the wall, "Today": reports, people who ask for coins, messages, and how the week goes. Reports are Baldosa's, coins the store's, messages messaging's,
numbers stats'. An app may not read another's data, and Baldosa does not know who may see the store's admin: it is only told its own permissions.

## Decision

1. In the admin site, the route `/admin/~<app>/<rest>` means that app's `/admin/<rest>`, as the target of a link or of an `embed`. The shell (`elsewhere` in `bui/web/src/shell/mounts.ts`) asks **that app's API**,
   so that app checks its own permission. In Rust it is written with `bui_server::admin::elsewhere`.
2. An app that has something for such a page offers a small screen for it: `/admin/waiting` (store, messaging), `/admin/week` (stats), `/admin/people/{id}/so-far` (Baldosa, for the store's
   requests). Links in them use the same form, because they are drawn inside another app's screen;
   `/~<app>/<rest>` (`in_app`) is a place in that app itself, such as a tile on the wall.
3. An app that is down, missing or not theirs to see leaves the embed's one line that says so. The rest of the page works.
4. The admin is the admin site. *Admin* on Baldosa's You page goes there; only the sheets about one picture stay on the wall.

"Today" therefore shows its kinds one after the other, each oldest first, and not in one mixed list as drawn.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Baldosa asks the store and messaging over the internal listeners | One list, sorted by time | Baldosa would show data it cannot check the permission for, or every permission would have to go to every app |
| Baldosa keeps a copy, from the bus | One list, works when others are down | What people wrote would be in a second place, to be erased twice |
| Links with the full address | Nothing new | Leaves the page, and does not work in development |

## Consequences

- Easier: any app's admin page can show a part of another's, with no code between their servers.
- Harder: such a screen is a promise to the other app; when it goes, the fallback stands there and nothing fails loudly.
