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
    A-->>B: 200 user + Set-Cookie: baldosa_session=…; HttpOnly; Secure; SameSite=Lax; Path=/
    B->>A: subsequent requests (credentials: "include")
```

- The web app (`baldosa.ehsandar.dev`) and API (`baldosa-api.ehsandar.dev`) are **same-site**
  (both under `ehsandar.dev`), so a `SameSite=Lax` cookie is sent on API calls.
- CORS: `Access-Control-Allow-Origin: https://baldosa.ehsandar.dev`, `Allow-Credentials: true`.
- **CSRF:** state-changing requests must carry a custom header (`X-Baldosa-Client: web`) and a JSON body;
  the server rejects cookie-authenticated writes without it. Combined with strict CORS this blocks
  cross-site form posts.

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
| Lifetime | 30 days, sliding (extended on use, at most once per hour) |
| Revocation | Delete row; "Sign out everywhere" deletes all rows for the user |
| Lookup | `sessions.token_hash` unique index → user; cached in-process for 60 s |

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
| `auth.google_client_ids` (`BALDOSA_AUTH__GOOGLE_CLIENT_IDS`) | Accepted audiences (web client id, iOS client id) |
| `auth.admin_emails` (`BALDOSA_AUTH__ADMIN_EMAILS`) | Admin emails |
| `auth.session_cookie_domain` (`BALDOSA_AUTH__SESSION_COOKIE_DOMAIN`) | Unset (host-only cookie on the API host) |
| `server.cors_origins` (`BALDOSA_SERVER__CORS_ORIGINS`) | `["https://baldosa.ehsandar.dev"]` in production, `["http://localhost:5173"]` locally (CORS allow-list) |
| `dev_auth` (`BALDOSA_DEV_AUTH`) | Local only: enables the dev sign-in endpoint (`just dev` turns it on). Refused when `environment = "production"` |
| `environment` (`BALDOSA_ENVIRONMENT`) | `development` (default) or `production`; production refuses dev-only settings ([Infrastructure §5](09-infrastructure.md#5-configuration-and-secrets)) |

List values (`google_client_ids`, `admin_emails`) take a JSON array or a comma-separated string in env vars.

Google Cloud Console setup: one project, an OAuth consent screen (external, "testing" mode is fine for
≤ 100 test users), a **Web** client id with authorised JavaScript origins
`https://baldosa.ehsandar.dev` and `http://localhost:5173`, and an **iOS** client id for the bundle id.
