# ADR-0019 · Native processes behind one Caddy, containers only for Python, one repository

- **Status:** Accepted (supersedes the hosting parts of ADR-0017 and ADR-0018); point 2's unit and user per service amended by [ADR-0040](0040-one-process-in-production.md) (one unit, one user)
- **Date:** 2026-12-05
- **Update 2026-12-05:** the old Finexito build could not move under `/todos/` (root paths compiled in), so it
  was taken offline until its rewrite in this repository; `todos/` was removed, the landing page serves `/`, and
  no containers run. Rule 5 stands for any future Python service.

## Context

The VM (2 vCPU, 4 GB) ran 15 containers in three Compose projects, with two front doors: Finexito's own
Caddy on public 80/443 with its own certificate and database container, and the platform's Caddy behind
the Cloudflare Tunnel. The apex DNS still pointed at Finexito's Caddy, so `/tiles/` and `/auth/` never
reached the platform gateway and Baldosa was unreachable; the platform gateway in turn could not reach
Finexito (different Docker network). About 12 GB of disk went to images, build caches and a buildx
builder; the platform backup dumped an empty `todos` database while the real one lived in a container.

The owner wants, in their words: everything HTTP and WebSocket behind Cloudflare; one native PostgreSQL;
**one native Caddy and no nginx**; "path rule → process or static dir"; **processes for Rust, containers
only for Python**; Finexito managed from this repository (it will be rewritten in Rust here); a personal
landing page at `ehsandar.dev` that routes to the apps, each app's web build served directly by Caddy.
Finexito's production data is disposable. The web stack per app stays open: a shared design system across
apps is wanted, possibly on React; ADR-0007 and ADR-0015 keep applying to Baldosa until that is settled.

Supersedes the container hosting in [ADR-0017](0017-single-origin-path-routing.md) (gateway as `caddy:80`
on a Docker network) and [ADR-0018](0018-shared-host-postgresql.md) (containers reaching PostgreSQL on the
`platform` network, a backup container). Their substance — one origin with apps on paths, one host
PostgreSQL with a database per app — stands. [ADR-0016](0016-platform-identity-service-and-gateway.md) is
unchanged.

## Decision

1. **One way in.** Cloudflare (TLS, WAF, cache) → `cloudflared` (native, systemd) → **one native Caddy**
   on `127.0.0.1:8000` (`platform/caddy/Caddyfile`). No HTTP port is open on the VM; ufw allows only SSH and
   WireGuard. Every route is a path rule to either a **process on loopback** or a **static directory**.
2. **Rust services are systemd units, not containers**: `identity` (`127.0.0.1:8081`, internal `:8082`)
   and `baldosa-api` (`:8080`), each its own system user, hardened units in `platform/systemd/`. Secrets in
   `/etc/<service>/env` (mode 600); everything else fixed in the unit.
3. **Web builds are static directories served by Caddy** (`/srv/www/<app>/current`), no nginx, no Node
   server for our own apps. Hashed assets are immutable for a year, the app shell is `no-cache`.
4. **Releases, not images.** CI compiles the binaries natively on Linux and builds the web apps; the deploy
   copies tarballs to the VM and `platform/deploy.sh` unpacks each into `<root>/releases/<sha>`, points the
   `current` symlink at it, restarts, health-checks and points back on failure. Rollback is a symlink.
5. **Containers only for Python** (today: Finexito's Django backend, worker, cron, and its Next.js frontend
   until the rewrite). They publish on `127.0.0.1` only, use the host PostgreSQL over the bridge
   `todos` (172.30.0.0/24, gateway 172.30.0.1), and their images are pinned in `todos/compose.yml`.
6. **One native PostgreSQL.** Native services connect over the Unix socket with **`peer`** authentication
   (OS user = role), so they hold no database password; containers and the VPN use TCP with a password.
   The nightly backup is a systemd timer running the same scripts as the OS user `backup`.
7. **One repository**: `baldosa/` (server, clients, contracts, dev infra), `identity/`, `platform/` (gateway,
   tunnel, units, PostgreSQL, backup, VPN, setup and deploy scripts), `todos/` (deploy only, until the
   rewrite), `landing/` (static). `docs/` stays shared at the root.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Finish the container layout (platform Compose + Finexito joining its network) | Smallest change from what existed | Keeps two Caddy configs' worth of routing in one container, an nginx per web app, images and build caches eating a 40 GB disk, Docker networks to wire up; not what the owner wants |
| Everything native, Python included (uv + systemd) | No Docker at all | Finexito is about to be rewritten; porting its deploy now is wasted work |
| Kubernetes / k3s, Nomad, Coolify | Declarative, UI | Far too much machinery for one 4 GB VM and two apps |
| Caddy on public 443 with its own certificates, no tunnel | One fewer moving part | Opens the VM to the internet, loses Cloudflare's WAF and hides the origin IP less well |

## Consequences

- Fewer moving parts: four containers (Finexito only), about 16 GB of disk freed, one config to read for
  routing, no registry for our own code. Restarts are seconds; rollback is instant.
- The binaries must run on the VM's glibc: CI builds on a runner no newer than the VM (today Ubuntu 24.04 →
  26.04). Upgrading the runner past the VM's OS would break this; build in an older container then.
- Process isolation is systemd's (users, `ProtectSystem=strict`, syscall filters, memory caps), not a
  container's; the units must stay hardened.
- There is no local "production-like" image build any more; production builds happen only in CI
  (`just deploy` runs the workflow). The dev gateway (`platform/caddy/Caddyfile.dev`) mirrors the routes.
- Follow-up: move Finexito under `/todos/` when it is rewritten, then route `/` to `landing/`; a
  non-root `deploy` user with a narrow sudo rule; alerting when the backup timer fails; reconcile the web
  stack and design system across apps (may revisit ADR-0007 / ADR-0015).
