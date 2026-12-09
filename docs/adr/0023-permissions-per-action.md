# ADR-0023 · Every action needs a permission; roles are sets of permissions

- **Status:** Accepted
- **Date:** 2026-12-07

## Context

Supersedes decisions 2 and 3 of [ADR-0022](0022-platform-roles.md), from the day before. There, apps got the
user's **roles** (`X-Auth-Roles`) and each app decided what a role meant, so "who may do what" was spread over
every app's code, and nothing a member did was controlled at all.

The owner wants to control what each person can do: every action has a permission, roles are made of
permissions, and the same mechanism covers customer-facing features, so they can be switched on or off for
people later. And it must stay small.

## Decision

1. **Every action needs a permission named after it:** `<app>.<action id>` (`baldosa.rental.create`,
   `finexito.todos.quick_add`, `cms.admin.page.publish`). Admin screens need `<app>.admin.view`; a write
   endpoint outside BUI names its own (`baldosa.media.upload`). The check is in each app's one action
   dispatcher, so a new action is covered without anyone remembering to add a check. Without the permission an
   action answers a BUI `error` (`forbidden`, "You don't have permission to do this."); a screen answers 403.
   Reading public content needs no permission.
2. **A role is a named set of permission patterns**, defined in identity's configuration (`[roles.<name>]`
   in `identity/config/default.toml`, reviewed and deployed like code). A pattern is a permission, a prefix
   with `.*` (`cms.admin.*`), or `*`.
3. **People get roles** (`user_roles`, `identity grant/revoke`). Every new user gets `default_roles`
   (`member`: the customer-facing permissions of every app); existing users got `member` by migration.
   To switch something off for one person, give them a role without it instead of `member`; to switch a
   feature on for a few, give them a role that has it.
4. **The gateway sends permissions, not roles:** `/verify?app=<id>` resolves the user's roles to the patterns
   that concern that app (`*` or `<id>.…`) and sends them as `X-Auth-Permissions`. Caddy strips the header
   from clients. Apps only ever ask "is this permission allowed" (`bui_server::permissions`); they never see
   role names.
5. Roles from ADR-0022 keep their names: `admin` (`*`), `cms.editor` (`cms.admin.*`), `baldosa.admin`
   (`baldosa.admin.*`). Baldosa's `auth.admin_emails` stays a bootstrap that grants `baldosa.*`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Roles only, apps map them (ADR-0022) | Fewest concepts | Rules scattered across apps; members uncontrolled |
| Roles and their permissions in database tables | Editable without a deploy; ready for an admin screen | More tables and commands now; role changes unreviewed |
| Per-user allow/deny overrides | Fine control per person | A second mechanism next to roles; harder to reason about |
| Permission per resource group (`baldosa.rentals`) | Fewer names | Not "every action has a permission"; splitting later means renaming |
| Every permission expanded in the header | Apps need no pattern matching | Identity would need every app's catalogue; long headers |

## Consequences

- One place answers "what can this person do": their roles (`identity roles <email>`) and the role
  definitions (`identity roles`).
- Changing what a role contains is a configuration change and a deploy of identity; granting a role is a
  command. A change reaches apps within `limits.verify_cache_secs` (30 s).
- Adding an action to an app means adding its permission to a role (usually `member` or the app's admin role),
  or nobody can use it. Tests in each app send the permissions a member has.
- Moving roles into tables (for an admin screen) later changes identity only; apps keep reading
  `X-Auth-Permissions`.
