# ADR-0006 · Cloudflare Tunnel and flat subdomains

- **Status:** Tunnel accepted; flat subdomains superseded by [ADR-0017](0017-single-origin-path-routing.md)
- **Date:** 2026-11-29

## Context

The API runs on a Hetzner VM; the domain `ehsandar.dev` is on Cloudflare. We want free TLS, caching,
DDoS protection, and a minimal attack surface on the VM.

## Decision

1. Connect the VM to Cloudflare with **Cloudflare Tunnel** (`cloudflared` container). The VM opens no
   inbound HTTP/HTTPS ports; only SSH is allowed by the Hetzner firewall.
2. Use **flat, one-level subdomains** so Cloudflare's free Universal SSL certificate covers them:
   `baldosa.ehsandar.dev` (web), `baldosa-api.ehsandar.dev` (API), `baldosa-cdn.ehsandar.dev` (public bucket: published documents and images).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Caddy on the VM with ports 80/443 open, Cloudflare proxy in front | Familiar | Origin exposed unless firewall tracks Cloudflare IP ranges; certificate management |
| Nested names (`api.baldosa.ehsandar.dev`) | Tidier naming | Not covered by free Universal SSL; needs Advanced Certificate Manager (paid) |
| Single host with path routing (`/api`, `/img`) via a Worker | One origin, no CORS | Extra Worker to maintain; mixes static hosting and API routing |

## Consequences

- CORS is required between the web and API hosts; both are same-site, so `SameSite=Lax` cookies work.
- The tunnel token is a critical secret; rotating it is a runbook step.
- If the tunnel is down the API is unreachable even though the VM is healthy — monitor `/healthz` externally.
