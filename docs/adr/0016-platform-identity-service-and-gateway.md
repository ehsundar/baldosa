# ADR-0016 · A platform identity service and an authenticating gateway

- **Status:** Accepted
- **Date:** 2026-12-05

## Context

Baldosa signed people in itself (Google ID tokens checked by the API, its own `sessions` table). More apps
are coming to the same VM and domain (Finexito, Finexito to-do), and each would repeat sign-in, sessions,
Google configuration and user tracking. Google's OAuth client wants redirect URIs on our own domain, and one
sign-in for all apps is what people expect. We also want one place where authentication is decided and
audited, so later rules (consent, data requests, retention) are applied once.

## Decision

1. **One identity service** (`identity/`, Rust + axum + sqlx, its own database) owns people: accounts,
   emails, Google identities, browser and native sessions, sign-in audit events, and the signing key. It
   serves the sign-in pages at `/auth/login?app=<id>` (a method chooser, skipped when an app has one method
   or `skip_chooser`), the Google authorisation-code round trip (`/auth/google/callback`, PKCE, nonce, server-
   side state), sign-out, and an OAuth 2.1 code + PKCE flow for native apps that issues short-lived EdDSA
   access JWTs (JWKS at `/auth/.well-known/jwks.json`) and rotating refresh tokens. Apps are registered in
   its config (`[apps.<id>]`: name, path prefix, sign-in methods, redirect URIs, service secret).
2. **The gateway authenticates.** Caddy calls the identity service's internal `/verify?app=<id>` with
   `forward_auth` for every app request. A valid browser session cookie or bearer token becomes
   `X-Auth-User-Id`, `X-Auth-Session-Id`, `X-Auth-Email`, `X-Auth-Name`, `X-Auth-Picture` and `X-Auth-Via`;
   Caddy strips any such headers the client sent. Anonymous requests pass with no headers; an invalid
   bearer token is refused at the gateway.
3. **Apps trust the headers and keep only a user id.** An app stores the platform user id (a UUID) as its
   own user key, with no foreign key across databases, plus whatever it needs of its own (Baldosa: role,
   display name, balance). It asks the identity service's internal API for personal data when it needs it,
   and calls it to sign a user out everywhere (bearer service secret). Internal endpoints listen on a
   separate port that the gateway never routes.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep per-app sign-in | Nothing to build | Repeated in every app; one Google client per app; no single sign-on |
| Hosted identity (Auth0, Clerk, Cognito, Zitadel cloud) | Mature | Cost, data elsewhere, another vendor; more than we need |
| Self-hosted Keycloak / Zitadel / Authentik | Complete | Heavy (JVM or several services) on a 4 GB VM; their own UI and concepts to operate |
| JWT verification in Caddy (plugin) | No call per request | Custom Caddy build; revocation only at token expiry; cookies are opaque anyway |
| **Own small service + `forward_auth`** | Small, SQL-first like the rest; instant revocation; stock Caddy | We own security-sensitive code; one internal call per app request (cached in-process for `verify_cache_secs`) |

## Consequences

- Sign-in, sessions and Google configuration live in one place; adding an app is a config entry and a
  Caddyfile route.
- Apps must never be reachable except through the gateway (no published ports), or the headers could be forged.
- The identity service is on the critical path: if it is down, apps serve anonymous reads only and refuse
  writes (Baldosa answers 503 for its own database errors; the gateway answers 5xx for a failed verify).
- Users suspended in the identity service are signed out everywhere; an app can still suspend locally (Baldosa: suspended users browse as visitors).
- Personal data (email, name, picture) has one home, which keeps data requests and deletion manageable.
