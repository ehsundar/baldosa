# ADR-0022 · Platform roles: admin access is a grant on the one platform user

- **Status:** Accepted; decisions 2 and 3 (roles sent to apps, apps map roles) superseded by [ADR-0023](0023-permissions-per-action.md)
- **Date:** 2026-12-06

## Context

Admins sign in like everybody else ([ADR-0016](0016-platform-identity-service-and-gateway.md)). Until now each
app decided who is an admin itself: Baldosa from `auth.admin_emails` in its config, Finexito not at all. The
content service ([ADR-0021](0021-cms-content-service-mounts-and-embeds.md)) needs editors, and the owner wants
"the same login, just additional access on the user" across every app: editing pages, moderating Baldosa
tiles and whatever comes next.

## Decision

1. **Roles live in the identity service.** Table `user_roles (user_id, role, granted_at, granted_by)`.
   A role is a lower-case name, either platform-wide (`admin`) or scoped to an app (`<app>.<role>`:
   `cms.editor`, `baldosa.admin`).
2. **The gateway carries them.** `/verify` adds `X-Auth-Roles` (comma-separated, sorted) for a signed-in
   user with roles; Caddy strips the header from clients like every other `X-Auth-*` header and copies it
   from `/verify`. `GET /auth/session` and `GET /internal/users/{id}` include `roles`.
3. **Apps map roles to permissions** and check them in every admin screen and action. `admin` means
   everything everywhere. The CMS lets `admin` and `cms.editor` edit content; Baldosa treats `admin` and
   `baldosa.admin` like an email in `auth.admin_emails` (which stays as a bootstrap).
4. **Granting is an operator command for now:** `identity grant <email> <role>` / `identity revoke …` /
   `identity roles <email>`. No UI can grant a role yet; an admin screen for it comes with the admin site.
5. Changes reach apps within `limits.verify_cache_secs` (30 s): the CLI cannot evict the running
   service's cache. Suspension still ends every session at once.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Each app keeps its own admin list | No identity change | One list per app; the same person granted N times; no single place to revoke |
| Roles inside the access JWT | No header | Browsers use a cookie, not JWTs; native tokens would keep a revoked role for 15 minutes |
| Apps call `/internal/users/{id}` for roles | No new header | A call per request (or a cache per app) and a service secret for every app |
| Fine-grained permissions (`cms.page.publish`) | Precise | Nothing needs that yet; roles map to permissions inside each app |

## Consequences

- One place to see and revoke who can administer what (`identity roles`, `user_roles`).
- Apps must treat `X-Auth-Roles` exactly like the other identity headers: only from the gateway.
- A role takes up to 30 s to appear or disappear.
- Baldosa's `admin_emails` remains as a bootstrap until an admin screen can grant roles.
