# 09 · Infrastructure

**Summary.** One Hetzner Cloud VM serves everything on `ehsandar.dev`
([ADR-0019](adr/0019-native-processes-one-caddy-monorepo.md)). Cloudflare is the only way in: the
Cloudflare Tunnel carries every hostname to **one native Caddy** on `127.0.0.1:8000`, which routes each path
to **a process on loopback or a static directory** ([ADR-0017](adr/0017-single-origin-path-routing.md)). The
Rust services (identity, baldosa-api) are **systemd units**, not containers; web builds are directories
Caddy serves itself; **only Python runs in containers** (Finexito, until its rewrite). PostgreSQL 17 runs on
the host, one database per app ([ADR-0018](adr/0018-shared-host-postgresql.md)). Images and backups live in
R2. The deploy workflow builds binaries and web builds, copies them to the VM as releases and switches a
`current` symlink. Everything that configures the VM is in [`platform/`](../platform/).

---

## 1. Hostnames and paths

| Hostname / path | Goes to | Purpose |
|---|---|---|
| `ehsandar.dev/auth/*` | `identity` on `127.0.0.1:8081` | Platform sign-in ([Identity](16-identity.md)) |
| `ehsandar.dev/baldosa/api/*` | `forward_auth` → `identity` `:8082/verify`, then `baldosa-api` on `127.0.0.1:8080`, prefix stripped | Baldosa API (HTTP and WebSocket) |
| `ehsandar.dev/baldosa/*` | static `/srv/www/baldosa/current` (SPA: unknown paths such as `/baldosa/@12,-4` serve `index.html`; `/baldosa/assets/*` immutable for a year, the shell `no-cache`) | Baldosa web app |
| `ehsandar.dev/api/media/*` | static `/srv/finexito/storage/public` | Finexito public uploads |
| `ehsandar.dev/api/*` | Finexito backend container, `127.0.0.1:8100` (private files via `X-Accel-Redirect` from `/srv/finexito/storage/private`) | Finexito API |
| `ehsandar.dev/*` (anything else) | Finexito frontend container, `127.0.0.1:8101` | Finexito (until it moves to `/finexito/`; then `/` is the landing page, `/srv/www/landing/current`) |
| `www.ehsandar.dev`, `baldosa.ehsandar.dev`, `baldosa-api.ehsandar.dev` | `308` to `ehsandar.dev`, `/baldosa/…`, `/baldosa/api/…` | Old links |
| `baldosa-cdn.ehsandar.dev` | R2 bucket `baldosa-public` custom domain | All public reads: `world.json`, chunks, tile documents, images |
| `vpn.ehsandar.dev` | VM public IP, **DNS only** (not proxied) | Owner's personal WireGuard VPN, UDP 51820; see [`platform/vpn/`](../platform/vpn/README.md) and [ADR-0014](adr/0014-wireguard-vpn-on-the-vm.md) |

DNS: every web hostname is a proxied CNAME to the tunnel (`<tunnel id>.cfargotunnel.com`; `cloudflared
tunnel route dns -f hetzner <host>` once an A record of the same name is deleted). TLS ends at Cloudflare;
the tunnel's ingress ([`platform/cloudflared/config.yml`](../platform/cloudflared/config.yml)) sends every
hostname to `http://127.0.0.1:8000`, and the gateway ([`platform/caddy/Caddyfile`](../platform/caddy/Caddyfile))
picks the route by host and path.

## 2. Topology

```mermaid
flowchart TB
    subgraph gh[GitHub]
        repo[repo] --> ci[Actions: checks, binaries, web build]
    end

    subgraph cfz[Cloudflare]
        dns[DNS + TLS + WAF + cache]
        r2i[(R2 baldosa-public)]
        r2p[(R2 baldosa-private)]
        r2b[(R2 baldosa-backups)]
    end

    subgraph vm[Hetzner VM · Ubuntu 26.04]
        cfd[cloudflared<br/>systemd]
        gw[Caddy :8000<br/>systemd]
        idp[identity :8081/:8082<br/>systemd]
        api[baldosa-api :8080<br/>systemd]
        www[/srv/www/baldosa · landing/]
        subgraph dk[Docker: Python only]
            fxb[finexito backend :8100<br/>worker · cron]
            fxf[finexito frontend :8101]
        end
        bk[platform-backup.timer]
        pg[(PostgreSQL 17<br/>identity · baldosa · finexito · *_staging)]
    end

    ci -- ssh: bundle → platform/deploy.sh --> vm
    dns <--> cfd
    cfd --> gw
    gw --> idp
    gw --> api
    gw --> www
    gw --> fxb
    gw --> fxf
    api -- socket, peer --> pg
    idp -- socket, peer --> pg
    fxb -- TCP 172.30.0.1 --> pg
    bk -- socket, peer --> pg
    api --> r2i
    api --> r2p
    bk --> r2b
```

## 3. Hetzner VM

| Item | Choice |
|---|---|
| Type | CX22-class (2 vCPU, 4 GB RAM, 40 GB disk) |
| OS | Ubuntu 26.04 LTS, unattended security upgrades |
| Access | SSH key only; CI deploys as `root` (a narrower `deploy` user is a follow-up) |
| Firewall | ufw: inbound **22/tcp** and **51820/udp** (WireGuard) only; 5432 open only to the container bridge and the VPN. No HTTP port: the tunnel dials out. The Hetzner Cloud Firewall, if one is attached, should allow the same and nothing more |
| Set-up | [`platform/setup.sh`](../platform/setup.sh) (idempotent): Caddy and cloudflared from their apt repositories, rclone, PostgreSQL ([`platform/postgres/setup-host.sh`](../platform/postgres/setup-host.sh)), service users, directories, secret files from templates, ufw, then `deploy.sh config` |
| PostgreSQL | 17 from PGDG: a role and database per app and per staging copy. Native services connect over `/var/run/postgresql` with **`peer`** authentication (OS user = role, no password); containers use TCP to `172.30.0.1:5432` with a password (`/root/platform-db-credentials`); `sameuser` everywhere |
| VPN | WireGuard `wg0` + VPN-only `unbound`, [`platform/vpn/setup.sh`](../platform/vpn/README.md); from the VPN, `psql -h 10.77.77.1` reaches the databases |
| Backups | Hetzner snapshots weekly + nightly dumps of every database to R2 |

## 4. What runs

| Unit / container | What | Notes |
|---|---|---|
| `caddy.service` | Gateway (apt package, `/etc/caddy/Caddyfile` + `snippets.caddy`) | `127.0.0.1:8000`; admin API on `localhost:2019` for `systemctl reload caddy`. Strips client `X-Auth-*` headers; sets `CF-Connecting-IP` to the resolved client |
| `cloudflared.service` | Tunnel `hetzner` ([unit](../platform/systemd/cloudflared.service)) | Locally managed ingress `/etc/cloudflared/config.yml`; `TUNNEL_TOKEN` in `/etc/cloudflared/env`; metrics on `127.0.0.1:20241` |
| `identity.service` | `/opt/identity/current/identity serve` ([unit](../platform/systemd/identity.service)) | User `identity`; `127.0.0.1:8081` public, `:8082` internal; health `/auth/readyz` |
| `baldosa-api.service` | `/opt/baldosa/current/baldosa serve` ([unit](../platform/systemd/baldosa-api.service)) | User `baldosa`; `127.0.0.1:8080`; health `/readyz`; migrations at start-up; publisher, image worker and sweeper in-process |
| `platform-backup.timer` → `.service` | [`platform/backup/`](../platform/backup/) scripts, 03:00 UTC daily | OS user `backup` (peer → role `backup`, `pg_read_all_data`); `pg_dump -Fc` of each database in `BACKUP_DATABASES` → `baldosa-backups/pg/<db>/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly |
| `postgresql@17-main` | The database server | see §3 |
| Finexito ([`finexito/compose.yml`](../finexito/compose.yml), `/opt/finexito`) | `backend` (gunicorn), `worker`, `cron`, `frontend` (Next.js), one-shot `migrate` | Images `ghcr.io/ehsundar/finexito-*` (public), tag pinned in the compose file; published on `127.0.0.1` only; bridge `finexito` 172.30.0.0/24; uploads in `/srv/finexito/storage` |

Native units run hardened: their own user, `ProtectSystem=strict`, `PrivateTmp`, `NoNewPrivileges`, no
capabilities, `@system-service` syscall filter, `MemoryDenyWriteExecute`, a `MemoryMax`. Logs go to the
journal (`journalctl -u baldosa-api`); container logs to Docker's rotated JSON files.

**Releases.** `identity` and `baldosa-api` live in `/opt/<app>/releases/<sha>/`, web builds in
`/srv/www/<app>/releases/<sha>/`; `current` is a symlink. `platform/deploy.sh release` unpacks, switches the
symlink, restarts and checks health, and switches back if the check fails; the newest five releases are kept.
On the VM the script is also the command `platform` (`platform status`, `platform rollback baldosa-api`,
`platform run baldosa-api admin world`, `platform smoke`).

## 5. Configuration and secrets

The API reads `baldosa/server/config/default.toml` (compiled in) overridden by `BALDOSA_<SECTION>__<KEY>`
environment variables plus `DATABASE_URL`; the identity service does the same with `IDENTITY_` ([Identity §8](16-identity.md#8-configuration)).
Fixed production settings are `Environment=` lines in the units; secrets are in one file per service, mode
600, never in Git (templates in [`platform/env/`](../platform/env/)).

| Where | Holds | Template |
|---|---|---|
| unit `identity.service` | environment `production`, JSON logs, binds, public origin `https://ehsandar.dev`, client IP header, `DATABASE_URL` (socket, peer), Baldosa's sign-in methods | — |
| `/etc/identity/env` | Google client id and secret, signing key, `IDENTITY_APPS__BALDOSA__SERVICE_SECRET` | [`identity.env.example`](../platform/env/identity.env.example) |
| unit `baldosa-api.service` | environment `production`, JSON logs, bind, `TRUST_CF_CONNECTING_IP`, identity internal URL, web and CDN base URLs, CORS origin, `DATABASE_URL` (socket, peer) | — |
| `/etc/baldosa/env` | `BALDOSA_AUTH__SERVICE_SECRET` (same value as identity's), admin emails, R2 endpoint, keys and bucket names | [`baldosa.env.example`](../platform/env/baldosa.env.example) |
| `/etc/cloudflared/env` | `TUNNEL_TOKEN` | [`cloudflared.env.example`](../platform/env/cloudflared.env.example) |
| `/etc/platform/backup.env` | `BACKUP_DATABASES`, R2 backup endpoint, keys, bucket, retention | [`backup.env.example`](../platform/env/backup.env.example) |
| `/opt/finexito/.env` | Every Django setting and secret, `FINEXITO_DB_PASSWORD` | [`finexito/.env.example`](../finexito/.env.example) |
| GitHub `production` environment | `SSH_HOST`, `SSH_USER`, `SSH_DEPLOY_KEY`, `SSH_KNOWN_HOSTS`; optional variable `PLATFORM_URL` | — |

`systemd` gives `EnvironmentFile=` precedence over `Environment=`, so a secret file must not repeat a fixed
setting. `BALDOSA_DEV_AUTH` and `IDENTITY_DEV_AUTH` must never be set in production; with the environment
`production` both services refuse to start when they are, and on other unsafe settings (development keys and
secrets, `http` URLs, pretty logs).

The buckets — names, public domain, CORS, lifecycle and lock rules — are described in
[`baldosa/infra/r2/buckets.json`](../baldosa/infra/r2/buckets.json) and applied with `just r2-apply`
(wrangler); change the file, never the dashboard. CORS allows `https://ehsandar.dev` (and the local origins).
R2 API tokens are scoped per bucket with the least privilege. The backup bucket has a **bucket lock** on
`pg/` for slightly less than the daily window, so a leaked token or a pruning bug cannot destroy recent
dumps — which also means a second backup on the same day cannot overwrite that day's object.

## 6. CI/CD

```mermaid
flowchart LR
    push[push / PR] --> chk[server.yml · identity.yml · web.yml<br/>fmt · clippy · tests · sqlx check<br/>tsc · lint · tests]
    trig[push to main · v* tag · manual run<br/>main or v* only] --> dchk[deploy.yml: the three checks]
    trig --> bin[compile baldosa · identity<br/>native release, rust-cache]
    trig --> web[build baldosa-web<br/>Vite, base /baldosa/]
    dchk --> dep
    bin --> dep
    web --> dep[bundle: platform/ finexito/ landing/ + tarballs<br/>scp → /opt/platform/src]
    dep --> cfg[deploy.sh config<br/>gateway · tunnel · units · Finexito]
    cfg --> rel[deploy.sh release ×4<br/>identity · baldosa-api · baldosa-web · landing]
    rel --> smoke[smoke through the gateway<br/>+ public check]
```

- **Checks** run on every push and PR; the deploy runs them (reusable workflows) in parallel with the
  builds, and nothing reaches the VM until all are green.
- **Every push to `main` deploys** ([`deploy.yml`](../.github/workflows/deploy.yml), GitHub `production`
  environment), filtered by path: `baldosa/server/`, `baldosa/clients/web/`, `baldosa/contracts/`,
  `identity/`, `platform/`, `finexito/`, `landing/` and the workflows. Runs queue; other refs are refused.
  `just deploy` starts it by hand.
- **Binaries** are compiled on the Ubuntu runner; it must be no newer than the VM's OS (glibc). TLS is rustls,
  so libc is the only dependency.
- **Config** (`deploy.sh config`): the Caddyfile is validated before it replaces the old one and Caddy only
  reloads when it changed; cloudflared and the services restart only when their unit or config changed;
  Finexito's containers are brought up to the pinned tag.
- **Web** is built with `VITE_API_BASE_URL=/baldosa/api` (same origin) and Vite `base: '/baldosa/'`.
- **Without Actions**: `just deploy-config` pushes `platform/`, `finexito/` and `landing/` from a clean
  checkout and applies them; binaries are only built in CI.
- **Rollback**: `just rollback <app>` (or `platform rollback <app>` on the VM) — see the
  [Deploy runbook](runbooks/deploy.md).

## 7. Observability

| Need | v1 approach |
|---|---|
| Logs | `tracing` JSON to the journal (`journalctl -u baldosa-api -u identity`); Finexito: `docker compose logs` in `/opt/finexito` |
| Uptime | Free external check (e.g. UptimeRobot / Better Stack) on `/baldosa/api/readyz`, alerts by email |
| Backups | `systemctl list-timers platform-backup.timer`, `journalctl -u platform-backup`; alerting on failure is a follow-up |
| Errors | Optional: Sentry free tier for both server and app |
| Metrics | Later: Prometheus endpoint `/metrics` if needed |

## 8. Cost estimate

| Item | Monthly |
|---|---|
| Hetzner CX22-class VM | ≈ €4–5 |
| Hetzner snapshots | < €1 |
| Cloudflare DNS, TLS, Tunnel, CDN cache | €0 |
| R2 (≤ 10 GB, no egress fees) | €0 |
| Domain | already owned |
| **Total** | **≈ €5–6** |
