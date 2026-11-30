# 07 · Authentication & authorisation

**Summary.** Users sign in with Google on both web and iOS. The client obtains a Google **ID token**
and sends it to `POST /v1/auth/google`. The server verifies it against Google's public keys, finds or
creates the user, and issues its **own** opaque session token: an `HttpOnly` cookie on web, a bearer
token on iOS. Google tokens are never stored and never used after sign-in.

---

## 1. Why this shape

- One server endpoint for every platform — the server only needs to verify a JWT.
- No Google access/refresh tokens to store or refresh; we need identity, not Google APIs.
- Server-side sessions can be listed and revoked instantly (sign out everywhere, suspend a user).
- Adding *Sign in with Apple* later (likely required for App Store review when offering Google sign-in on iOS)
  is a second endpoint, `POST /v1/auth/apple`, with the same pattern.

## 2. Web flow

```mermaid
sequenceDiagram
    autonumber
    participant B as Browser (app)
    participant G as Google Identity Services
    participant A as API

    B->>G: "Sign in with Google" button (GIS, popup / One Tap)
    G-->>B: ID token (JWT, aud = web client id), nonce echoed
    B->>A: POST /v1/auth/google {id_token, nonce, client: "web"}
    A->>A: verify signature (cached JWKS), iss, aud, exp, nonce, email_verified
    A->>A: upsert user by google_sub
    A->>A: create session, token = 32 random bytes
    A-->>B: 200 user + Set-Cookie: baldosa_session=…; HttpOnly; SameSite=Lax; Path=/; Secure
    B->>A: subsequent requests (credentials: "include")
```

- The web app (`baldosa.ehsandar.dev`) and API (`baldosa-api.ehsandar.dev`) are **same-site**
  (both under `ehsandar.dev`), so a `SameSite=Lax` cookie is sent on API calls.
- CORS: `Access-Control-Allow-Origin: https://baldosa.ehsandar.dev`, `Allow-Credentials: true`.
- **CSRF:** every state-changing request (anything but `GET`/`HEAD`/`OPTIONS`) that does not carry
  `Authorization: Bearer` must send a non-empty `X-Baldosa-Client` header (the web sends `X-Baldosa-Client: web`);
  otherwise `403 forbidden`. This covers cookie-authenticated writes **and** sign-in itself (login CSRF). A
  cross-site form cannot set the header, and a cross-site `fetch` that sets it fails the CORS preflight
  (only `server.cors_origins` are allowed). The web also sends JSON bodies, as everywhere.
- **Nonce:** the web passes a random nonce to Google Identity Services and sends it with the token; when
  `nonce` is present the token's `nonce` claim must equal it.
- **Cookie:** `baldosa_session`, `HttpOnly; SameSite=Lax; Path=/; Max-Age=<lifetime>`, `Domain` from
  `auth.session_cookie_domain` when set, and `Secure` in production (local development runs over plain
  `http://localhost`, where Safari drops `Secure` cookies). It is re-sent whenever the session slides, and
  cleared (`Max-Age=0`) on sign-out or when a request presents a dead session.
- **Who am I:** the web cannot read its `HttpOnly` cookie, so the shell calls `GET /v1/auth/session`
  (`{user, expires_at}` or `401`).

## 3. iOS flow

```mermaid
sequenceDiagram
    autonumber
    participant I as iOS app
    participant G as Google Sign-In SDK
    participant A as API
    participant K as Keychain

    I->>G: signIn()
    G-->>I: ID token (aud = iOS client id)
    I->>A: POST /v1/auth/google {id_token, client: "ios"}
    A->>A: verify (accepts iOS client id as audience)
    A-->>I: 200 user + {session_token}
    I->>K: store session_token
    I->>A: Authorization: Bearer <session_token>
```

Library: [GoogleSignIn-iOS](https://github.com/google/GoogleSignIn-iOS) via Swift Package Manager. The session
token is stored in the Keychain. Bearer tokens are only used by native clients and never stored in web `localStorage`.

Sign-in is a **native island** (`sign_in`) in server-driven UI: the server decides *where* the sign-in prompt
appears; the platform SDK does the actual flow.

## 4. Sessions

| Property | Value |
|---|---|
| Token | 32 random bytes, base64url; only its SHA-256 is stored |
| Lifetime | 30 days (`limits.api.session_lifetime_days`), sliding: extended to a full lifetime on use, at most once per hour (`auth.session_renew_after_secs`) |
| Cap | 20 per user (`limits.api.sessions_per_user`); signing in again evicts the oldest (and expired ones) |
| Revocation | Delete row; "Sign out everywhere" (`session.revoke_all`) deletes all rows for the user; `session.revoke` one |
| Lookup | `sessions.token_hash` unique index → user (active users only); cached in-process for 60 s (`auth.session_cache_secs`). Sign-out, revocation and profile edits evict the cache entry on that instance at once; other instances (none in v1) may lag up to 60 s |
| Suspension | Suspended users cannot sign in (`403`) and their sessions stop resolving |

**Google ID token checks:** RS256 signature with Google's JWKS (`auth.google_jwks_url`, cached for the
response's `Cache-Control: max-age` minus `Age`, else `auth.jwks_fallback_cache_secs`; an unknown `kid`
refetches at most every `auth.jwks_refetch_min_secs`; a failed refetch falls back to the stale set), `iss` ∈
`auth.google_issuers`, `aud` ∈ `auth.google_client_ids` ∪ `auth.google_web_client_id`, `exp`/`iat` with
`auth.token_leeway_secs` (60 s) of skew, `email_verified`, and `nonce` when sent. Users are found by Google
subject, else a user with the same email and no subject yet (created by the dev sign-in) is linked, else a
user is created with the Google name as display name. Email, avatar and role are refreshed on every sign-in;
the display name belongs to the user.

**Dev sign-in** (`dev_auth` only, never in production): `POST /v1/auth/dev {email, display_name?, admin?, client?}`
signs in as the oldest user with that email or creates one; `admin: true` grants the admin role for that
sign-in. With `dev_auth` off the route does not exist (404).

## 5. Roles and permissions

| Action | Visitor | Member | Admin |
|---|:-:|:-:|:-:|
| Browse world, view tiles | ✅ | ✅ | ✅ |
| Report a listing | | ✅ | ✅ |
| Redeem voucher, rent, edit own listing | | ✅ | ✅ |
| Grant coins, manage vouchers | | | ✅ |
| Grow world, moderate, cancel rentals | | | ✅ |

The admin role is assigned by setting `auth.admin_emails` (`BALDOSA_AUTH__ADMIN_EMAILS`) in server config; on sign-in, matching verified
emails get `role = admin`. No UI can grant admin.

## 6. Configuration

Server config keys (TOML in `server/config/default.toml`; environment overrides `BALDOSA_<SECTION>__<KEY>`):

| Key (env var) | Purpose |
|---|---|
| `auth.google_client_ids` (`BALDOSA_AUTH__GOOGLE_CLIENT_IDS`) | Accepted audiences (iOS client id; the web one may be listed here too) |
| `auth.google_web_client_id` (`BALDOSA_AUTH__GOOGLE_WEB_CLIENT_ID`) | Web client id: published in `GET /v1/config` (`auth.google_web_client_id`) and accepted as an audience. Unset = no Google button on web |
| `auth.google_jwks_url`, `auth.google_issuers`, `auth.token_leeway_secs`, `auth.jwks_*` | Token verification (defaults in `server/config/default.toml`) |
| `auth.session_renew_after_secs`, `auth.session_cache_secs`, `auth.session_cache_max_entries` | Sliding renewal and the in-process session cache |
| `public.web_base_url` (`BALDOSA_PUBLIC__WEB_BASE_URL`) | The web app's origin (share links, `update_required`); must be `https` in production |
| `auth.admin_emails` (`BALDOSA_AUTH__ADMIN_EMAILS`) | Admin emails |
| `auth.session_cookie_domain` (`BALDOSA_AUTH__SESSION_COOKIE_DOMAIN`) | Unset (host-only cookie on the API host) |
| `server.cors_origins` (`BALDOSA_SERVER__CORS_ORIGINS`) | `["https://baldosa.ehsandar.dev"]` in production, `["http://localhost:5173"]` locally (CORS allow-list) |
| `dev_auth` (`BALDOSA_DEV_AUTH`) | Local only: enables the dev sign-in endpoint (`just dev` turns it on). Refused when `environment = "production"` |
| `environment` (`BALDOSA_ENVIRONMENT`) | `development` (default) or `production`; production refuses dev-only settings ([Infrastructure §5](09-infrastructure.md#5-configuration-and-secrets)) |

List values (`google_client_ids`, `admin_emails`) take a JSON array or a comma-separated string in env vars.

Google Cloud Console setup: one project, an OAuth consent screen (external, "testing" mode is fine for
≤ 100 test users), a **Web** client id with authorised JavaScript origins
`https://baldosa.ehsandar.dev` and `http://localhost:5173`, and an **iOS** client id for the bundle id.
