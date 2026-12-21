# ADR-0042 · Zero cookies: the web signs in like a native app, with its tokens in localStorage

- **Status:** Accepted (2026-12-21, the owner: "we always go zero cookies! use local storage")
- **Date:** 2026-12-21
- **Amends:** [ADR-0016](0016-platform-identity-service-and-gateway.md) (the browser's session cookie)

## Context

Browsers were signed in by a platform session cookie (`HttpOnly`, `SameSite=Lax`), native apps by OAuth
(authorisation code with PKCE, a short access token, a rotating refresh token). Two procedures meant two
code paths in identity and the gateway, a second short cookie while signing in, and a CSRF rule in every app
for the requests a cookie authenticates. The owner wants one procedure for every client and no cookies.

Every app is on one origin (ADR-0017), draws screens from JSON it fetches itself (ADR-0008) and is a static
build, so nothing needs a credential that the browser sends by itself.

## Decision

1. **No cookies, for sessions, sign-in flows or anything else.** `/verify` reads only `Authorization: Bearer`.
2. **The web is one OAuth client, `web`,** for every app on the origin. `/auth/login?app=…&return_to=…` is a page
   whose script (`identity/src/web.js`) keeps a PKCE verifier and a state in localStorage and goes to
   `/auth/authorize`; `/auth/return` exchanges the code at `/auth/token` and goes back to the app.
3. **The session is in localStorage** (`baldosa.session`: access token, refresh token, expiry), shared by every
   app and tab. Apps make requests with BUI's `webFetch`, which adds the token to requests to our own origin
   only, renews it shortly before it expires (one tab at a time, Web Locks) and once more when it is refused.
4. **Access tokens** for the web have the audience `web` and open every app; a native app's open that app only.
   Both name a session that the gateway checks, so sign-out and suspension are immediate.
5. **Refresh tokens rotate.** The one just replaced works for `limits.refresh_reuse_grace_secs` more (an answer
   lost on the way, a page closed); used later, it ends the session.
6. **No CSRF rule and no `X-Auth-Via`:** a cross-site page cannot make a browser send the token.
7. **A page load carries no sign-in.** Links that open a page of the server's own are signed and short-lived
   (messaging's kept emails), or the address is given in an answer only its owner gets (Stripe's page).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep the session cookie | A script cannot read it; page loads are signed in | Two procedures; CSRF rules; the owner wants no cookies |
| Access token in memory, refresh token in an `HttpOnly` cookie | A script cannot steal the long-lived token | Still a cookie |
| sessionStorage | Gone when the tab closes | A sign-in per tab |
| **localStorage, the native procedure** | One procedure; one session for every app and tab; no CSRF | A script running on our origin can read the tokens |

## Consequences

- Easier: one sign-in procedure to maintain; apps have no CSRF code; adding an app adds no sign-in work.
- Harder: cross-site scripting anywhere on the origin can now steal a session, where a cookie could only have
  been used in place. What limits it: BUI is data without scripts or raw HTML, third-party scripts are not
  loaded, access tokens live 15 minutes, a stolen refresh token used after the grace period ends the session.
- Local development signs in through the gateway (`http://localhost:8000`): localStorage belongs to one
  origin, so Vite's own ports are signed out.
- The first release signs everyone out once. Identity and every web build change together: rolling back one
  means rolling back both.
