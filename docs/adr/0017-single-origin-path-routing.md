# ADR-0017 · One origin, apps on paths, through one Caddy gateway

- **Status:** Accepted (supersedes the subdomain part of ADR-0006); hosting superseded by [ADR-0019](0019-native-processes-one-caddy-monorepo.md)
- **Date:** 2026-12-05

## Context

ADR-0006 gave each service a flat subdomain (`baldosa.`, `baldosa-api.`). With a platform identity service
(ADR-0016) a browser session should cover every app, and the Google OAuth client should need one redirect
URI. Separate subdomains mean cross-site cookies or per-app sessions, CORS between web app and API, and one
DNS record and route per service. Finexito already served the apex with its own Caddy.

## Decision

Everything is served from **`https://ehsandar.dev`**, routed by path in one Caddy gateway
(`platform/caddy/Caddyfile`):

| Path | Upstream |
|---|---|
| `/auth/*` | identity service (public port) |
| `/baldosa/api/*` | Baldosa API, after `forward_auth`, prefix stripped |
| `/baldosa/*` | Baldosa web app (built with Vite `base: '/baldosa/'`) |
| everything else | Finexito, until it moves under its own path |

The Cloudflare Tunnel (ADR-0006) carries every hostname to `caddy:80`; TLS ends at Cloudflare and no port
is open on the VM. The old subdomains stay in the tunnel only to redirect (308) to their paths.
Static objects stay on the R2 custom domain `baldosa-cdn.ehsandar.dev` (it is a bucket, not an app).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Subdomain per app with a `Domain=ehsandar.dev` cookie | Apps isolated by origin | Cookie shared with every subdomain anyway; CORS; DNS per app; Google origins per app |
| Caddy on :443 with its own certificates | No tunnel dependency | Opens 80/443 on the VM; ACME behind Cloudflare's proxy is fiddly |
| **Paths on one origin behind the tunnel** | One cookie, no CORS, one Google redirect URI, no open ports | Apps share an origin (same-origin JS could read each other's non-HttpOnly storage); every app must work under a path prefix |

## Consequences

- Session cookies are host-only `__Host-` cookies on `ehsandar.dev`; the web app calls `/baldosa/api` on
  its own origin, so CORS is unused in production.
- Apps must be built for a path prefix (Vite `base`, Next.js `basePath`) and must not set cookies or
  storage that another app could misuse; HttpOnly cookies are set only by the identity service.
- The apex DNS record is a proxied CNAME to the tunnel.
