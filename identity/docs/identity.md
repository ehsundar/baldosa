# Platform identity and the gateway

**Summary.** One identity service (`identity/`) signs people in for every app on `baldosa.app`
([ADR-0016](../../docs/adr/0016-platform-identity-service-and-gateway.md)). Every
client, the web included, gets short-lived access JWTs and rotating refresh tokens; there are no cookies
([ADR-0042](../../docs/adr/0042-web-tokens-in-local-storage.md)). The Caddy gateway asks the
identity service who is calling (`forward_auth`) and hands apps a user id in `X-Auth-*` headers
([ADR-0017](../../docs/adr/0017-single-origin-path-routing.md)). Apps keep only that id plus their own data:
no app but this one has a users table ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)).

---

## 1. Pieces

```mermaid
flowchart LR
    B[Browser / app] -->|https://baldosa.app| CF[Cloudflare]
    CF -->|tunnel| C[Caddy gateway]
    C -->|/auth/*| IP[identity :8081 public]
    C -->|forward_auth /verify| II[identity :8082 internal]
    C -->|/tiles/api/* + X-Auth-*| API[Baldosa API]
    C -->|/tiles/*| WEB[Baldosa web]
    C -->|everything else| FX[apps page, icons]
    API -->|/internal/users/…| II
    IP & II --> DB[(host PostgreSQL: identity)]
    API --> DB2[(host PostgreSQL: baldosa)]
```

| Listener | Paths | Reached by |
|---|---|---|
| public `:8081` | `/auth/login`, `/auth/return`, `/auth/web.js`, `/auth/google/*`, `/auth/email*`, `/auth/dev`, `/auth/logout`, `/auth/session`, `/auth/authorize`, `/auth/token`, `/auth/.well-known/*`, `/auth/healthz`, `/auth/readyz` | browsers and apps, through the gateway |
| internal `:8082` | `/verify`, `/internal/users/{id}`, `/internal/users/{id}/sign-out`, `/healthz` | the gateway and apps, on `127.0.0.1` only; never routed |

## 2. Data

Database `identity` (`identity/migrations/`), SQL only (ADR-0009):

| Table | Holds |
|---|---|
| `users` | Platform user id (UUID v7), email (unique, case-insensitive), `email_verified`, name, picture, status (`active` / `suspended`); `origin` (`sign_in`, `invited`, `imported`), `created_by_app`, `created_by_user` and `first_sign_in_at` (NULL until the first sign-in) for people created before they sign in (§14) |
| `identities` | `(provider, subject)` → user: `google` (the Google `sub`), `email` (the address, §4a) or `dev` |
| `sessions` | `kind` `browser` (the web) or `native`; `app_id` (the app signed in from, or the native app); SHA-256 of the refresh token and of the previous one (reuse detection); sliding `expires_at`; `revoked_at`; `everyday`: it carries only `default_roles` (§4a) |
| `login_flows` | A sign-in in progress: app, the client's redirect, state and PKCE challenge; the provider's PKCE verifier and nonce. Keyed by the hashed flow token, which is also Google's `state`. For an email sign-in also the address, the hashes of the link and the code, and the tries |
| `email_sends` | Sign-in emails of the last day, by hashed address and by place, for the caps |
| `auth_codes` | Single-use authorisation codes (hashed, 60 s) with the client's PKCE challenge |
| `sign_in_events` | Audit trail: who, how, which app, from which address and user agent, and the outcome |

Tokens, codes and flow ids are 32 random bytes; only their SHA-256 is stored.

Schema `bus` holds identity's bus ([Bus](../../bus/docs/bus.md)): `user.*` events and their deliveries (§14).

## 3. Apps

Each app is registered under `[apps.<id>]` in `identity/config/default.toml` (overridable with
`identity.apps.<ID>.<KEY>`):

| Key | Meaning |
|---|---|
| `name` | Shown on the sign-in page ("Sign in to Baldosa") |
| `path_prefix` | Browser sign-in may only return to same-origin paths under it (`/tiles`, `/tiles/@3,4`) |
| `sign_in_methods` | Offered on the chooser, in order: `google`, `email` while `email_sign_in` is on (§4a), and `dev` while `dev_auth` is on. A client that has its own buttons adds `method=` to `/auth/login` and skips the chooser |
| `skip_chooser` | Go straight to the first available method; also implied when only one method is available |
| `redirect_uris` | Native redirect URIs, exact match (`app.baldosa.tiles:/auth/callback`) |
| `service_secret` | Bearer secret the app uses for `/internal/*`; empty means no internal access (Tasks); production refuses a short or `dev-` one |
| `api` | The app's API through the gateway, for the admin site (§13); default `<path_prefix>/api` |
| `create_people` | May create people before they sign in, `POST /internal/users` (§14); default false |
| `manage_people` | May change people's names and delete accounts at their own wish (§9, [ADR-0070](../../docs/adr/0070-deleting-an-account.md)); default false, Baldosa has it |
| `list_people` | May page through people's ids, `GET /internal/users`; default false |
| `device_sessions` | May open sessions for people on its devices, `POST /internal/sessions` (§9); default false |
| `device_permissions` | What the devices of such an app may do in this one, only at `/v1/device/…` of its API ([ADR-0059](../../docs/adr/0059-devices-in-other-apps.md)); default none |

`[apps.platform]` is the admin site itself (`/admin/`, [Admin site](../../admin/docs/admin.md)); its API is this service's
`/auth/admin`. Every registered app is offered to the admin site; removing an app's block removes it there too.

## 4. Web sign-in

The web is an OAuth client like any native app (§6): one client, `web`, and one session for every app on the
origin, kept in localStorage. No cookies ([ADR-0042](../../docs/adr/0042-web-tokens-in-local-storage.md)).

```mermaid
sequenceDiagram
    autonumber
    participant B as Browser
    participant I as identity (/auth)
    participant G as Google
    B->>I: GET /auth/login?app=tiles&return_to=/tiles/@3,4
    I->>I: check app and return_to
    I-->>B: page with /auth/web.js: keep a PKCE verifier and state in localStorage
    B->>I: GET /auth/authorize?client_id=web&app=tiles&redirect_uri=…/auth/return&state&code_challenge
    I-->>B: chooser, or 303 to the only method (a login flow; its token is in the links)
    B->>G: consent (state = the flow token, PKCE S256, nonce)
    G-->>B: 303 /auth/google/callback?code&state
    B->>I: callback
    I->>G: POST token (code, client secret, PKCE verifier)
    I->>I: check iss, aud, exp, nonce, email_verified; find or create user
    I-->>B: 303 /auth/return?code&state
    B->>I: web.js: state known here? POST /auth/token (code, verifier)
    I-->>B: access and refresh token → localStorage, back to /tiles/@3,4
```

- **Stored:** `baldosa.session` = `{access_token, refresh_token, expires_at}`. Apps use it through BUI's `webFetch`
  (`bui/web/src/protocol/session.ts`): the token goes to our own origin only, is renewed 30 s before it
  expires by one tab at a time, and once more when an answer says `invalid_token`. A refused renewal forgets it.
- **Login CSRF and stolen codes:** a sign-in completes only in the browser that started it, because the state
  and the PKCE verifier never left it. Someone else's callback address signs nobody in. A flow expires after
  `limits.login_flow_ttl_secs` and is single use.
- The ID token comes straight from Google over TLS, so its claims are checked without verifying its signature (OIDC Core §3.1.3.7).
- Users are found by Google subject, else by verified email (linking a dev identity), else created.
- **Dev sign-in** (`dev_auth`, never in production): the chooser shows an email form posting to `/auth/dev`.
- **Sign-out:** `POST /auth/logout[?everywhere=1]` with the access token answers `204`; the page then forgets the
  session, for every app and tab.
- `GET /auth/session` returns the signed-in platform user with their `roles` (or 401).
- **A page load carries no sign-in:** a server page opened by the browser needs a signed link of its own.

## 4a. A link by email

[ADR-0069](../../docs/adr/0069-sign-in-by-email.md), `identity/src/email.rs`. The method `email` stands beside Google in every app but the admin site
(`[apps.platform]`), and is switched off as a whole with `email_sign_in = false`. The session it gives is an **everyday** one: only those of the person's roles
that are among `default_roles` count in it, so an admin who signs in by email is a member until they sign in with Google. Sessions opened with
`POST /internal/sessions` are everyday ones as well. What a device may do in *another* app is the one exception: that app's `device_permissions`, for which
all of the person's roles count, so that a device can use an app that not everybody has (Scribe).

| Request | Does |
|---|---|
| `GET /auth/email?flow=` | "What's your email?" |
| `POST /auth/email` | Sends the link and the code: `identity.messaging.request` for `identity.sign-in-link`, to the address, in the transaction that stores their hashes. The page then waits for the code |
| `POST /auth/email/code` | The six digits, in the browser that asked |
| `GET /auth/email/open?t=` | The link. Uses nothing up; a script goes on only where the PKCE state of this sign-in is kept, and elsewhere the page says where to open it |
| `POST /auth/email/open` | From that script: the sign-in is done, and `/auth/return` follows as after Google |

A newer email makes the older link and code void. The caps are `limits.email_*` and `limits.emails_per_*`. An address we refuse to mail (too many) is
told to wait; whether an address has an account is never said. In development `[server] links_origin` stands in the link, because messaging takes https
links on its own origin only: read the code in the admin's Outbox (`/admin/messaging/outbox`), or put `http://localhost:8000` in the link's place.

## 5. The gateway

For every request under an app's API path Caddy calls `GET /verify?app=<id>` with the original headers:

| Caller has | `/verify` answers | Caddy |
|---|---|---|
| `Authorization: Bearer <access JWT>`, the web's or this native app's | `200` + identity headers | copies the headers, forwards |
| nothing | `200`, no headers | forwards anonymously |
| an invalid or expired bearer token, or one for another app | `401 invalid_token` | returns the 401 |
| `require=1` in the gateway route and no identity | `401 unauthenticated` | returns the 401 |

Headers: `X-Auth-User-Id`, `X-Auth-Session-Id`, `X-Auth-Email`, `X-Auth-Name`, `X-Auth-Picture`
(non-ASCII percent-encoded), and `X-Auth-Permissions` (the permission patterns the user's roles
grant in this app, comma-separated and sorted, absent when there are none; §12). Caddy deletes all of them from the client's request first
(`platform/caddy/Caddyfile`), so only the identity service can set them. Results are cached in-process for
`limits.verify_cache_secs` (30 s); sign-out, suspension and "sign out everywhere" evict at once.
Sessions slide: every refresh extends them to a full `session_lifetime_days` (web) or
`native_session_lifetime_days`.

Apps must be reachable only through the gateway (no published ports), and must treat the headers as the
only proof of identity. They read them with `bui_server::gateway::Caller` and keep no users table
([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)). There is no status header: suspension ends every
session, so a suspended person never reaches an app signed in; apps that show other people learn of it
from `identity.user.suspended` (§14). Apps need no
CSRF defence: nothing a browser sends by itself signs anyone in.

## 6. Native apps

OAuth 2.1 authorisation code with PKCE (RFC 7636), public clients, no client secret:

1. Open `GET /auth/authorize?client_id=<app>&redirect_uri=<registered>&response_type=code&code_challenge=…&code_challenge_method=S256&state=…`
   in the system browser (`ASWebAuthenticationSession`). It signs in like §4.
2. The browser is sent to `redirect_uri?code=…&state=…`.
3. `POST /auth/token` (form) `grant_type=authorization_code&client_id&code&redirect_uri&code_verifier` →
   `{access_token, token_type: "Bearer", expires_in, refresh_token}`.
4. Call the app's API with `Authorization: Bearer <access_token>`.
5. `POST /auth/token` `grant_type=refresh_token&client_id&refresh_token` rotates the refresh token. A token
   that was just rotated still works for `limits.refresh_reuse_grace_secs` (the answer may have been lost);
   presented later, it revokes the session (theft detection).

Access tokens are EdDSA (Ed25519) JWTs: `iss` `<public_origin>/auth`, `aud` the app id (`web` for the web, good in every app), `sub` the user id,
`sid` the session id, `exp` after `access_token_ttl_secs` (15 min). Keys are published at
`/auth/.well-known/jwks.json`; server metadata at `/auth/.well-known/oauth-authorization-server` (RFC 8414).
The gateway still checks that the session behind a token is alive, so revocation is immediate.

## 7. Signing keys

`signing.private_key` is the base64 PKCS#8 of an Ed25519 key: `baldosa identity keygen`, or
`openssl genpkey -algorithm ed25519 -outform DER | base64 -w0`. In development an empty key means a throwaway
key per process. To rotate: generate a new key (`baldosa identity keygen` also prints its public key), put the
*old* key's public key (printed when it was generated) into
`signing.previous_public_keys`, deploy, and remove it after `access_token_ttl_secs`.

## 8. Configuration

`identity/config/default.toml` documents every key; it is the `[identity]` section of the tree
([Apps §4](../../kit/docs/app-template.md)). Production (`environment = "production"`, in `platform/config/production.toml`) refuses
`dev_auth`, an http `public_origin`, a missing signing key and weak service secrets. Secrets come from `/etc/baldosa/secrets.toml` (its `identity.*` keys): `identity.google.client_secret`,
`identity.signing.private_key`, and the service secrets. The database is reached over the Unix socket with `peer` authentication
(`[identity.database] url` in `production.toml`; the one process logs in as role `identity` through the peer map), so there is no database password ([ADR-0019](../../docs/adr/0019-native-processes-one-caddy-monorepo.md), [ADR-0040](../../docs/adr/0040-one-process-in-production.md)).

Google Cloud console: one **Web** OAuth client with the authorised redirect URI
`https://baldosa.app/auth/google/callback` (and `http://localhost:8000/auth/google/callback` for local
development, if you use Google locally). No JavaScript origins are needed.

## 9. Internal API

Bearer `service_secret` of the calling app, on the internal listener only:

| Method | Path | |
|---|---|---|
| `GET` | `/internal/users/{id}` | `{id, email, email_verified, name, picture, status, created_at, roles, origin, first_sign_in_at}` (`first_sign_in_at` RFC 3339 or `null`) |
| `PATCH` | `/internal/users/{id}` | Apps with `manage_people`: `{name}`, the name the person chose. Google's does not overwrite it afterwards |
| `DELETE` | `/internal/users/{id}` | Apps with `manage_people`: deletes the account at the person's wish (§14); `409` while they have a role besides `default_roles` |
| `POST` | `/internal/users/{id}/sign-out` | Ends every session of the user (`{revoked}`) |
| `POST` | `/internal/users` | Apps with `create_people`: `{email, name?, origin: "invited" \| "imported", on_behalf_of?}` → `201` (created) or `200` (existed) `{id, created, signed_in}`; `422` for a bad email, name, origin or inviter; `429` over `limits.people_created_per_app_per_day` (§14) |
| `GET` | `/internal/users?role=&signed_in=&origin=&after=&limit=` | Apps with `list_people` (messaging, for campaigns): `{ids, next}`, active people in id order (`origin`: `sign_in`, `invited`, `imported`), at most `limits.internal_users_page`; ids only, never emails |
| `POST` | `/internal/sessions` | Apps with `device_sessions` ([ADR-0049](../../docs/adr/0049-device-sign-in.md)): `{user_id, label}` → `201 {id}`, a native session of that app; `404` if the person does not exist or is suspended. It has no refresh token |
| `POST` | `/internal/sessions/{id}/token` | The app's own device session → `{access_token, expires_in}`, and the session lives on for `native_session_lifetime_days`; `404` once it has ended |
| `DELETE` | `/internal/sessions/{id}` | Ends the app's own device session at once |

## 10. Operations

Identity is an app of the `baldosa` binary ([Apps](../../kit/docs/app-template.md)):

| Command | |
|---|---|
| `baldosa serve identity` | Both listeners (migrations run first unless `database.migrate_on_start = false`) |
| `baldosa identity migrate` | Apply migrations and exit |
| `baldosa identity keygen` | Print a new signing key |
| `baldosa identity admin suspend <email>` / `baldosa identity admin restore <email>` | Suspend (ends every session) or restore a user |
| `baldosa identity admin grant <email> <role>` / `baldosa identity admin revoke <email> <role>` / `baldosa identity admin roles [<email>]` | Roles and permissions (§12); apps see a change within `limits.verify_cache_secs` |
| `baldosa identity admin invite <email> [--name <name>] [--imported]` | Create a person before they sign in (§14); prints their id. Sends nothing by itself |
| `baldosa identity admin erase <email>` | Erase a person who never signed in; refuses anyone who did |

In production: `platform run identity admin suspend someone@example.com`.

## 11. Adding an app

[Tasks](../../todos/docs/todos.md) is the worked example.

1. Register it in `identity/config/default.toml` (`[apps.<id>]`). Only if it calls the internal API, give it
   a service secret (`identity.apps.<ID>.service_secret` in `/etc/baldosa/secrets.toml`); otherwise leave it empty.
2. Give it a database: `sudo platform/postgres/setup-host.sh --databases "<id>"` (adds `<id>` and `<id>_staging`).
3. Run it on loopback: a Rust app is an app of the one binary and runs in `baldosa.service` once it is in
   `[serve] apps` of `platform/config/production.toml` ([Apps §7](../../kit/docs/app-template.md#7-a-new-app),
   ADR-0040); a Python service runs in containers publishing on `127.0.0.1` only ([ADR-0019](../../docs/adr/0019-native-processes-one-caddy-monorepo.md)).
4. In `platform/caddy/Caddyfile` (and `Caddyfile.dev`) add `import authed_api /<id>/api <id> 127.0.0.1:8082 127.0.0.1:<port>` and a
   `handle_path /<id>/* { import spa /srv/www/<id>/current }` block; add the binary and the web build as
   releases in `platform/deploy.sh` and `.github/workflows/deploy.yml`.
5. To show CMS content under `/<id>/pages/…`, add `import cms_pages /<id> <id> 127.0.0.1:8082 127.0.0.1:8084`
   before the app's `authed_api` line, and a space for it in the CMS ([CMS](../../cms/docs/cms.md)).
6. Store the platform user id as the app's user key (a plain `uuid`, no users table; ADR-0037). The web app is `createApp({ appId: '<id>', … })` from
   `@ehsandar/bui` ([BUI](../../bui/README.md)), which sends people to `/auth/login?app=<id>&return_to=/<id>/…`.
7. Every action checks `<id>.<action id>` against `X-Auth-Permissions` (`bui_server::permissions`); add the
   customer-facing ones to `member` and the rest to an admin role (§12).
8. For a section on the admin site, build `/admin…` screens and serve `GET /v1/admin` with
   `bui_server::admin` ([Admin site §4](../../admin/docs/admin.md#4-adding-admin-to-an-app-the-kit)); nothing else changes.

## 12. Permissions and roles

What each person can do ([ADR-0023](../../docs/adr/0023-permissions-per-action.md)):

- **Every action needs a permission** named after it, `<app>.<action id>` (`tiles.rental.create`,
  `todos.todos.quick_add`, `cms.admin.page.publish`); admin screens need `<app>.admin.view`. Apps check it
  in their action dispatcher, so new actions are covered automatically.
- **Roles are sets of permission patterns**, in `[roles.<name>]` of `config/default.toml`: a permission,
  a prefix with `.*`, or `*`.
- **People get roles** (`user_roles`); every new user gets `default_roles`.

| Role | Permissions | Who |
|---|---|---|
| `member` (default) | the customer-facing actions: `tiles.session.revoke_all`, `.rental.create`, `.rental.renew`, `.rental.choose_ad`, `.rental.choose_tile`, `.rental.take_down`, `.rental.attach_ad`, `.coins.redeem` and `.coins.ask` (answered by the store, ADR-0066), `.account.rename` and `.account.delete`, `.contact.send` (answered by messaging, ADR-0067), `.listing.report`, `.media.upload` and `.content.document.*` (ads and uploads, answered by the CMS, ADR-0029); `todos.todos.*`, `todos.content.document.*`; `store.shop.checkout`, `.shop.buy_with_coins`, `.wallet.voucher.redeem`; `mosaic.devices.*`, `mosaic.store.*` | everyone who signs in |
| `admin` | `*` | the owner |
| `cms.editor` | `cms.admin.*` | people who edit content |
| `tiles.admin` | `tiles.admin.*` | Baldosa's moderators |
| `todos.admin` | `todos.admin.*` | who may see how Tasks is used (counts only) |
| `store.admin` | `store.admin.*` | the store's and wallet's admin: catalogue, orders and refunds, the bus, coin grants, vouchers ([Store §9](../../store/docs/store.md#9-permissions-adr-0023)) |
| `platform.admin` | `platform.admin.*` | who may manage people and roles on the admin site (§13) |

`/verify?app=<id>` turns the user's roles into the patterns that concern that app and sends them as
`X-Auth-Permissions`; the gateway strips that header from clients like every `X-Auth-*` header. Apps never
see role names.

**Recipes.** Switch something off for one person: revoke `member` and grant a role without it (define one
if needed). Switch a feature on for a few people: put its permission in a new role (`beta`) and grant that.
Change what a role holds: edit `[roles.*]` and deploy identity.

```
baldosa identity admin roles                              # every role and its permissions
baldosa identity admin roles someone@example.com          # their roles, and what they grant in each app
baldosa identity admin grant someone@example.com cms.editor
baldosa identity admin revoke someone@example.com member
```

In production prefix them with `platform run` (`platform run identity admin roles`). Granting refuses roles that
are not defined. A change reaches running apps within `limits.verify_cache_secs` (30 s), since the CLI cannot
evict the service's cache (a cached session is re-read from the database once it is that old, however busy
it is). The same changes made on the admin site (§13) apply at once.

## 13. The platform admin section

The admin site ([Admin site](../../admin/docs/admin.md), [ADR-0024](../../docs/adr/0024-admin-site-assembled-from-app-sections.md))
gets its list of apps and its own section from this service, on the public listener under `/auth/admin`
(the gateway's `/auth/*` rule; the service checks the access token itself):

| Endpoint | Who | What |
|---|---|---|
| `GET /auth/admin/apps` | signed in | `{apps: [{id, name, path, api}]}`, the admin site first |
| `GET /auth/admin/v1/admin` | 401 / 403 / 200 | The section (`bui_server::admin`): Overview, People, Roles, Sign-ins |
| `GET /auth/admin/v1/ui/screens/admin…` | `platform.admin.view` | BUI screens (below) |
| `POST /auth/admin/v1/ui/actions/{id}` | `platform.<id>` | BUI actions |

| Screen | Shows |
|---|---|
| `/admin` | Counts (people, signed in this week, suspended, live sessions), registered apps, recent admin actions |
| `/admin/people?q=` | Search by email or name; the newest `admin_page_size`; **Add someone**; a "Not signed in yet" badge (§14) |
| `/admin/people/invite` | Sheet: an email and an optional name, creating the person before they sign in |
| `/admin/people/{id}` | Facts (how they were added, first sign-in), roles (grant, revoke), sign out everywhere, suspend / restore, **Erase** (never signed in only), recent sign-ins, admin actions about them |
| `/admin/people/{id}/grant` | Sheet: the roles this admin may grant them |
| `/admin/roles` | Every role, its permissions and how many people have it |
| `/admin/sign-ins` | The latest sign-in events |

Actions: `admin.people.search`, `admin.person.suspend` (also ends every session), `admin.person.restore`,
`admin.person.sign_out`, `admin.role.grant`, `admin.role.revoke`, `admin.person.invite`, `admin.person.erase`.
Identity's events and the erasure schedule are in the admin site's Bus section (the `bus` app, filtered by
app `identity`; [Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)). Each one sets a state, so it is idempotent
by nature (an `Idempotency-Key` is accepted, not stored); each writes `admin_audit` (who, what, about whom)
and evicts the person from the verify cache so apps see the change at once.

**No escalation.** A role can be granted or revoked only by someone whose own patterns cover every pattern of
the role (`platform.admin` cannot make anyone an `admin` or a `cms.editor`); a person can be acted on only by
someone whose patterns cover every pattern of that person's roles, not counting `default_roles` (so a
`platform.admin` manages members but not editors or admins); default roles can be granted and revoked by
anyone allowed to grant. Nobody changes their own account on the admin site; the `identity` command is the
way round all of this. Limits: `admin_page_size`, `admin_recent`, `admin_search_max`, `admin_screen_bytes`.

## 14. People before they sign in, and events

[ADR-0031](../../docs/adr/0031-people-before-sign-in.md). Messages ([Messaging](../../messaging/docs/messaging.md)) and app records go to
user ids only, so someone who has never signed in must exist first.

- **Creating.** An admin's **Add someone**, `baldosa identity admin invite`, or an app with `create_people` calling
  `POST /internal/users` creates a person from an email: `email_verified = false`, `origin` `invited` or
  `imported`, who asked (`created_by_app`, `created_by_user`), no identities, no sessions, the
  `default_roles`. Asking again for the same email (any case) returns the same person, and someone who
  already signed in is returned as they are. Each app (the admin site and the CLI count as `platform`) may
  create at most `limits.people_created_per_app_per_day` per rolling day. Nothing is sent from identity:
  an invitation is messaging's reaction to `identity.user.created`.
- **Claiming.** A sign-in whose verified email matches attaches the identity to that row (§4's "else by
  verified email"), sets `email_verified` and `first_sign_in_at`, and keeps `origin`. The id never changes,
  so everything sent or recorded before is theirs.
- **Erasing.** People who never signed in can be erased (admin **Erase**, `baldosa identity admin erase`) and are erased
  automatically `people.never_signed_in_erase_days` after they were created (a bus schedule every
  `people.erase_interval_secs`; 0 turns it off). People who signed in are never erased this way.
- **Deleting one's own account** ([ADR-0070](../../docs/adr/0070-deleting-an-account.md)). `DELETE /internal/users/{id}` deletes the person with their identities and
  sessions and publishes the same `identity.user.erased`. Not for somebody with a role that was given to them.
- **Events.** Identity publishes on the one bus (schema `bus`, ADR-0034), in the transaction of each
  change, keyed by the user id so one person's events stay in order:

  | Topic | Payload |
  |---|---|
  | `identity.user.created` | `{user_id, origin, created_by_app, created_by_user, signed_in}` (also for people who simply signed in) |
  | `identity.user.first_sign_in` | `{user_id, origin}` (people created before they signed in) |
  | `identity.user.updated` | `{user_id}`: a sign-in changed their email, name or picture, or they changed their name |
  | `identity.user.suspended` · `identity.user.restored` | `{user_id}` (admin site or CLI) |
  | `identity.user.erased` | `{user_id}`: forget this id |

  Every payload but `erased`'s also carries `profile: {email, name, picture, status}`, the person as
  they are after the change ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)), so an app can keep
  a cache of the people it shows from the events alone (`kit::people`).

- **Who forgets what** on `identity.user.erased`: `tiles` takes the tiles down and deletes pictures, listings and the member; `cms` documents, images
  and shares; `todos` everything of theirs; `messaging` messages, preferences and what they wrote; `mosaic` their devices' pairing; `store` the profile
  and requests for coins, while the ledger keeps its rows under the id; `stats` puts another id in
  place of theirs; `scribe` everything said around their devices. Identity itself keeps what admins did, with "deleted account" for the address. An app that starts to keep something about people subscribes too.
- **Subscribers.** Other apps subscribe to `identity.user.*` on the bus themselves; identity knows nothing
  of them. Baldosa, the CMS and the store keep their `people` caches with it (`<app>.people`, ADR-0037).
  Messaging is the first (`messaging.people-sync`), with `[apps.messaging]` here for its calls to
  the internal API (its `service_secret` is empty by default; `just` sets the development one) and the role
  `messaging.admin`. A delivery that keeps failing is dead in that app's subscription, replayable in the
  admin site's Bus section (the `bus` app, `[apps.bus]` here, role `bus.admin`).
