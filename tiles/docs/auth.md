# Authentication & authorisation

**Summary.** Baldosa does not sign anyone in. The platform identity service does, for every app on
`ehsandar.dev` ([Identity & gateway](../../identity/docs/identity.md), [ADR-0016](../../docs/adr/0016-platform-identity-service-and-gateway.md)).
The Caddy gateway checks the caller's platform session cookie or bearer token and forwards the request to
the API with `X-Auth-*` headers. The caller is built from those headers on every request, plus Baldosa's
`members` row (the display name chosen here and Baldosa's own suspension); Baldosa keeps no users table
([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)).

---

## 1. Why this shape

- One sign-in for every app on the domain, one Google OAuth client, one place for sessions and audit.
- Baldosa keeps only what is Baldosa's: the member's display name here and Baldosa's suspension. Personal data
  (email, name, picture) is owned by the identity service and read from the headers; other people's come
  from the `people` cache that identity's events keep (`tiles.people`). Who is an admin is a platform
  permission.
- Revocation is instant: the gateway asks the identity service on every request (cached for 30 s at most).

## 2. The gateway contract

Requests reach the API only through the gateway (no published port; [Infrastructure](../../platform/docs/infrastructure.md)):
`https://ehsandar.dev/baldosa/api/<path>` → `http://127.0.0.1:8080/<path>` (tiles).

| Header | Meaning |
|---|---|
| `X-Auth-User-Id` | Platform user id (UUID): `members.user_id` and every person column in Baldosa |
| `X-Auth-Session-Id` | Platform session id |
| `X-Auth-Email`, `X-Auth-Name`, `X-Auth-Picture` | From the identity service (non-ASCII percent-encoded) |
| `X-Auth-Via` | `cookie` (browser) or `bearer` (native access token) |
| `X-Auth-Permissions` | What the person may do in Baldosa (ADR-0023) |

No header means a visitor. The gateway deletes any of these a client sends, so the API trusts them as they
are (`bui_server::gateway::Caller`, `src/auth/session.rs`).

- **First sight:** a new user id creates the member row with the welcome bonus, in one transaction
  ([Coins](coins-and-rentals.md)), display name from the platform name (else the email's local part); the
  display name then belongs to the member (`profile.update`). Every request reads the member row by primary
  key; there is no in-process cache.
- **People cache:** a write (anything but `GET`/`HEAD`/`OPTIONS`) also brings the caller's row of `people`
  up to date from the headers (a new picture republishes their tiles). Identity's `identity.user.*` events
  keep everyone's rows (`tiles.people`): a new picture republishes the person's tiles, a platform
  suspension takes them off the wall and a restoration puts them back.
- **CSRF:** every state-changing request (anything but `GET`/`HEAD`/`OPTIONS`) not authenticated by a
  bearer token must carry a non-empty `X-Baldosa-Client` header (the web sends `X-Baldosa-Client: web`);
  otherwise `403 forbidden`. A cross-site form cannot set it, and the platform cookie is `SameSite=Lax`.
- **Unavailable identity:** if the gateway cannot verify, it answers 5xx itself; if Baldosa's own database
  is down, resolving a member answers `503 unavailable`.

## 3. Web

The web app lives at `https://ehsandar.dev/baldosa/` and calls `/baldosa/api` on the same origin with
`credentials: 'include'`. `GET /v1/config` publishes:

| Field | Value |
|---|---|
| `auth.sign_in_url` | `/auth/login?app=baldosa`; the `sign_in` island appends `&return_to=/baldosa/<route>` |
| `auth.sign_out_url` | `/auth/logout`; the shell `POST`s it with `Accept: application/json` |

At start-up the shell asks `GET /v1/auth/session` (the user, or `401`). After the platform sign-in page sends
the browser back, the page loads signed in. Sign-out ends the platform session for every app on this browser.

## 4. iOS

iOS uses the platform's native flow ([Identity §6](../../identity/docs/identity.md#6-native-apps)): authorisation code with
PKCE in `ASWebAuthenticationSession`, then `Authorization: Bearer <access JWT>` on API calls; the refresh
token lives in the Keychain. Sign-in stays a **native island** (`sign_in`) in server-driven UI.

## 5. Roles, suspension and sessions

| Action | Visitor | Member | Admin |
|---|:-:|:-:|:-:|
| Browse world, view tiles | ✅ | ✅ | ✅ |
| Report a listing | | ✅ | ✅ |
| Redeem voucher, rent, edit own listing | | ✅ | ✅ |
| Grant coins, manage vouchers | | | ✅ |
| Grow world, moderate, cancel rentals | | | ✅ |

- **Permissions** ([ADR-0023](../../docs/adr/0023-permissions-per-action.md)): every action needs `baldosa.<action id>`
  (`baldosa.rental.create`…), the admin screens `baldosa.admin.view`, uploads `baldosa.media.upload` and ads `baldosa.content.document.*` (both answered by the CMS under Baldosa's
  identity, ADR-0029), from the
  gateway's `X-Auth-Permissions`. Members get theirs from identity's `member` role. Without it an action answers
  an `error` banner (`forbidden`).
- **Admins** are people with `baldosa.admin.view` (screens) and `baldosa.admin.*` (actions): roles `admin` or
  `baldosa.admin` (`baldosa identity admin grant <email> baldosa.admin`, or the admin site's People screen).
  Nothing else makes an admin: there is no email list and no stored role, so a revoked role demotes on the
  next request (within the gateway's 30 s cache). Locally: `just dev-user you@example.com admin`.
- **Suspension** (admin screen or `baldosa tiles admin suspend`) is Baldosa's own (`members.suspended_at`): a
  suspended member browses as a visitor (member screens `401`, no writes) and their tiles leave the wall.
  Suspending in the identity service ends every platform session; Baldosa hears of it on the bus and takes
  the person's tiles off the wall too. There is no `X-Auth-Status`: a suspended person never arrives signed in.
- **Sessions** belong to the identity service. `/me` → "Sign out everywhere" (`session.revoke_all`) calls its
  internal API (`POST /internal/users/{id}/sign-out`, bearer `auth.service_secret`) and then signs this
  browser out.

## 6. Configuration

Server config keys (TOML in `tiles/server/config/default.toml`; environment overrides `tiles.<SECTION>.<KEY>`):

| Key (env var) | Purpose |
|---|---|
| `auth.identity_internal_url` (`tiles.auth.identity_internal_url`) | The identity service's internal listener (`http://identity:8082` in production) |
| `auth.service_secret` (`tiles.auth.service_secret`) | Bearer secret for the internal API; production refuses the development one or anything under 32 characters |
| `auth.identity_timeout_secs` | Timeout of internal API calls |
| `auth.sign_in_url`, `auth.sign_out_url` | Published in `/v1/config` |
| `public.web_base_url` (`tiles.public.web_base_url`) | The web app's base URL, path included (`https://ehsandar.dev/baldosa`); `https` in production |
| `server.cors_origins` (`tiles.server.cors_origins`) | Unused in production (same origin); local tools only |
| `dev_auth` (`[tiles] dev_auth`) | Local development tools (gallery, fixtures). Refused in production. Dev **sign-in** is the identity service's `dev_auth` |
| `environment` (top level) | `development` (default) or `production` ([Infrastructure §5](../../platform/docs/infrastructure.md#5-configuration-and-secrets)) |
