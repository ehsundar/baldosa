# 09 · Infrastructure

**Summary.** A single Hetzner Cloud VM runs two Docker Compose projects and one PostgreSQL. The **platform**
(`/opt/platform`): the Caddy gateway, the identity service, `cloudflared` and the nightly backup of every
database. **Baldosa** (`/opt/baldosa`): `api` and `web`. PostgreSQL 17 runs on the host itself, one
database per app ([ADR-0018](adr/0018-shared-host-postgresql.md)). The VM exposes **no** public HTTP ports:
Cloudflare Tunnel carries `ehsandar.dev` to the gateway, which routes by path
([ADR-0017](adr/0017-single-origin-path-routing.md)). Images and backups live in R2. A deploy workflow (on
every push to `main`, a `v*` tag, or by hand) builds the images, pushes them to GHCR and deploys them over SSH.

---

## 1. Hostnames and paths

| Hostname / path | Points to | Purpose |
|---|---|---|
| `ehsandar.dev/auth/*` | Tunnel → `caddy:80` → `identity:8081` | Platform sign-in ([Identity](16-identity.md)) |
| `ehsandar.dev/baldosa/api/*` | Tunnel → Caddy (`forward_auth` → `identity:8082/verify`) → `baldosa-api:8080`, prefix stripped | Baldosa API |
| `ehsandar.dev/baldosa/*` | Tunnel → Caddy → `baldosa-web:8080` (nginx; SPA: unknown paths such as `/baldosa/@12,-4` serve `index.html`), hashed `/baldosa/assets/` cached at Cloudflare's edge | Baldosa web app |
| `ehsandar.dev/*` (anything else) | Tunnel → Caddy → `finexito:3000` | Finexito |
| `baldosa.ehsandar.dev`, `baldosa-api.ehsandar.dev` | Tunnel → Caddy: `308` to `/baldosa/…`, `/baldosa/api/…` | Old links |
| `baldosa-cdn.ehsandar.dev` | R2 bucket `baldosa-public` custom domain | All public reads: `world.json`, chunks, tile documents, images |
| `vpn.ehsandar.dev` | VM public IP, **DNS only** (not proxied) | Owner's personal WireGuard VPN, UDP 51820; see [`infra/vpn/`](../infra/vpn/README.md) and [ADR-0014](adr/0014-wireguard-vpn-on-the-vm.md) |

DNS: `ehsandar.dev` and the old Baldosa hostnames are proxied CNAMEs to the tunnel
(`<tunnel id>.cfargotunnel.com`). TLS ends at Cloudflare; inside the tunnel the gateway serves plain HTTP.

## 2. Deployment topology

```mermaid
flowchart TB
    subgraph gh[GitHub]
        repo[repo] --> ci[Actions]
        ci --> ghcr[(GHCR images)]
    end

    subgraph cfz[Cloudflare]
        dns[DNS + TLS + WAF]
        r2i[(R2 baldosa-public)]
        r2p[(R2 baldosa-private<br/>uploads + originals)]
        r2b[(R2 baldosa-backups)]
    end

    subgraph vm[Hetzner VM · Ubuntu LTS]
        subgraph plat[/opt/platform · network platform 172.30.0.0/24/]
            cfd[cloudflared]
            gw[caddy]
            idp[identity]
            bk[backup]
        end
        subgraph bal[/opt/baldosa/]
            api[baldosa-api]
            web[baldosa-web]
        end
        fx[finexito]
        pg[(PostgreSQL 17 on the host<br/>identity · baldosa · finexito · *_staging)]
    end

    ci -- ssh: compose pull && up -d --> vm
    dns <--> cfd
    cfd --> gw
    gw --> idp
    gw --> api
    gw --> web
    gw --> fx
    api --> pg
    idp --> pg
    fx --> pg
    api --> r2i
    api --> r2p
    bk --> pg
    bk --> r2b
```

## 3. Hetzner VM

| Item | Choice |
|---|---|
| Type | CX22-class (2 vCPU, 4 GB RAM, 40 GB disk) |
| OS | Ubuntu 24.04 LTS, unattended security upgrades |
| Access | SSH key only, non-root `deploy` user, password login disabled |
| Firewall | Hetzner Cloud Firewall: inbound **22/tcp** and **51820/udp** (WireGuard); everything else closed. ufw on the host keeps 5432 open only to the `platform` network and the VPN |
| PostgreSQL | 17 from the PGDG apt repository, on the host, set up by [`infra/postgres/setup-host.sh`](../infra/postgres/setup-host.sh): a role and database per app and per staging copy, `sameuser` in `pg_hba.conf`, a `backup` role. Containers reach it at `172.30.0.1:5432` |
| VPN | WireGuard `wg0` + VPN-only `unbound` on the host, configured by [`infra/vpn/setup.sh`](../infra/vpn/README.md); from the VPN, `psql -h 10.77.77.1` reaches the databases |
| Runtime | Docker Engine + Compose plugin |
| Backups | Hetzner snapshots weekly + nightly dumps of every database to R2 |

## 4. Compose services

**Platform** ([`infra/platform/docker-compose.yml`](../infra/platform/docker-compose.yml), project `platform`, creates the network `platform`):

| Service | Image | Notes |
|---|---|---|
| `caddy` | `caddy:2.10` | [`infra/platform/Caddyfile`](../infra/platform/Caddyfile): path routing, `forward_auth`, strips client `X-Auth-*` headers, sets `CF-Connecting-IP` to the resolved client. No published port |
| `identity` | `ghcr.io/<owner>/identity:<sha>` ([`identity/Dockerfile`](../identity/Dockerfile), non-root, read-only root fs) | Public :8081, internal :8082; healthcheck `/auth/healthz` |
| `cloudflared` | `cloudflare/cloudflared:<pinned>` | Tunnel `baldosa-hetzner`, locally managed; ingress [`infra/platform/cloudflared/config.yml`](../infra/platform/cloudflared/config.yml): every hostname → `http://caddy:80` |
| `backup` | `ghcr.io/<owner>/baldosa-backup:<sha>` ([`infra/backup/`](../infra/backup/)) | Nightly 03:00 UTC: `pg_dump -Fc` of each database in `BACKUP_DATABASES` → `baldosa-backups/pg/<db>/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly; unhealthy after 26 h without a successful backup |

**Baldosa** ([`infra/docker-compose.yml`](../infra/docker-compose.yml), project `baldosa-production`, on the external network `platform`):

| Service | Image | Notes |
|---|---|---|
| `api` (`baldosa-api`) | `ghcr.io/<owner>/baldosa-api:<sha>` ([`server/Dockerfile`](../server/Dockerfile): Debian slim, non-root, read-only root fs) | `DATABASE_URL` to the host PostgreSQL; healthcheck `/readyz` |
| `web` (`baldosa-web`) | `ghcr.io/<owner>/baldosa-web:<sha>` ([`infra/web/Dockerfile`](../infra/web/Dockerfile)) | Serves the build under `/baldosa/` ([`infra/web/nginx.conf`](../infra/web/nginx.conf)): `/baldosa/assets/*` immutable for a year, `index.html` `no-cache`; healthcheck `/healthz` |

All services: `restart: unless-stopped`, Docker log rotation, `no-new-privileges` and dropped capabilities.
Secrets live only in `/opt/platform/.env` and `/opt/baldosa/.env` on the VM (mode 600; templates
[`infra/platform/.env.example`](../infra/platform/.env.example) and
[`infra/.env.production.example`](../infra/.env.production.example)), database passwords also in
`/root/platform-db-credentials`, and in GitHub Actions secrets — never in Git.

## 5. Configuration and secrets

The API reads `server/config/default.toml` (compiled in) overridden by `BALDOSA_<SECTION>__<KEY>`
environment variables plus `DATABASE_URL`; the identity service does the same with `IDENTITY_` ([Identity §8](16-identity.md#8-configuration)).

| Variable | Read by | Where | Secret? |
|---|---|---|---|
| `BALDOSA_DATABASE_URL` → `DATABASE_URL` (`postgres://baldosa:…@172.30.0.1:5432/baldosa`) | api | `/opt/baldosa/.env` | yes |
| `BALDOSA_ENVIRONMENT=production`, `BALDOSA_LOG__FORMAT=json`, `BALDOSA_AUTH__IDENTITY_INTERNAL_URL=http://identity:8082` | api | compose file (fixed) | no |
| `BALDOSA_SERVER__TRUST_CF_CONNECTING_IP=true` (client address for rate limits; Caddy sets the header) | api | compose file (fixed) | no |
| `BALDOSA_AUTH__SERVICE_SECRET` (same value as `BALDOSA_SERVICE_SECRET` in the platform `.env`) | api | `/opt/baldosa/.env` | yes |
| `BALDOSA_AUTH__ADMIN_EMAILS` | api | `/opt/baldosa/.env` | no (private) |
| `BALDOSA_PUBLIC__WEB_BASE_URL=https://ehsandar.dev/baldosa` (share links; must be `https`) | api | compose default | no |
| `BALDOSA_STORAGE__*` (R2 endpoint, keys, buckets), `BALDOSA_PUBLIC__CDN_BASE_URL` | api | `/opt/baldosa/.env` | keys yes |
| `API_IMAGE`, `WEB_IMAGE` (+ `_TAG`) | compose | `/opt/baldosa/.env` (tags pinned by the deploy) | no |
| `IDENTITY_DATABASE_URL`, `IDENTITY_GOOGLE__CLIENT_SECRET`, `IDENTITY_SIGNING__PRIVATE_KEY`, `BALDOSA_SERVICE_SECRET` | identity | `/opt/platform/.env` | yes |
| `IDENTITY_GOOGLE__CLIENT_ID` | identity | `/opt/platform/.env` | no |
| `CLOUDFLARE_TUNNEL_TOKEN` | cloudflared | `/opt/platform/.env` | yes |
| `BACKUP_PGPASSWORD`, `BACKUP_DATABASES`, `R2_BACKUP_*` | backup | `/opt/platform/.env` | keys yes |
| `IDENTITY_IMAGE`, `BACKUP_IMAGE` (+ `_TAG`) | compose | `/opt/platform/.env` | no |
| `SSH_HOST`, `SSH_USER`, `SSH_DEPLOY_KEY`, `SSH_KNOWN_HOSTS` | CI (`deploy.yml`) | GitHub `production` environment secrets | yes |
| `PLATFORM_URL` (optional override of `https://ehsandar.dev` for the public check) | CI | GitHub `production` environment variables | no |

`BALDOSA_DEV_AUTH` and `IDENTITY_DEV_AUTH` must never be set in production; with the environment set to
`production` both services refuse to start when they are, and on other unsafe settings (development keys
and secrets, `http` URLs, pretty logs).

The buckets — names, public domain, CORS, lifecycle and lock rules — are described in
[`infra/r2/buckets.json`](../infra/r2/buckets.json) and applied with `just r2-apply` (wrangler); change
the file, never the dashboard. CORS allows `https://ehsandar.dev` (and the local origins). R2 API tokens
are scoped per bucket with the least privilege: the API's token can only read/write the public and private
media buckets. The backup token is an "Object Read & Write" token scoped to `baldosa-backups` only; add an
R2 **bucket lock** on `baldosa-backups`, prefix `pg/`, for slightly less than the daily window (e.g. 28 days
with `BACKUP_KEEP_DAILY=30`), so a leaked token or a pruning bug cannot destroy recent dumps.

## 6. CI/CD

```mermaid
flowchart LR
    push[push / PR] --> chk[server.yml · identity.yml · web.yml<br/>fmt · clippy · tests · sqlx check<br/>tsc · lint · tests]
    trig[push to main · v* tag · manual run<br/>main or v* only] --> dchk[deploy.yml: server + identity checks]
    trig --> bin[compile baldosa · identity<br/>native release, rust-cache]
    bin --> img[build + push<br/>identity · baldosa-api · baldosa-web · baldosa-backup :sha]
    dchk --> dep
    img --> dep[ssh deploy<br/>copy compose files + Caddyfile + ingress<br/>platform up -d, then baldosa up -d]
    dep --> smoke[smoke test through the gateway, on the VM<br/>/auth/readyz · /baldosa/api/readyz · /baldosa/<br/>public URL: warning only]
    smoke --> latest[tag :latest<br/>= deployed :sha]
```

- **Checks** run on every push and PR; deploys run them (reusable workflows) in parallel with the image
  builds, and nothing reaches the VM until both are done. The Rust images do not compile in Docker in CI:
  the binaries are built natively with a warm `rust-cache` and copied in (`--target prebuilt` of
  `server/Dockerfile` and `identity/Dockerfile`); the default target still compiles inside Docker for local
  builds, `just deploy-vm` and `bootstrap.sh`.
- **Every push to `main` deploys** ([`deploy.yml`](../.github/workflows/deploy.yml), GitHub `production`
  environment), filtered by path: `server/`, `identity/`, `clients/web/`, `contracts/`, `infra/platform/`,
  the Baldosa compose file, `infra/backup/`, `infra/web/` and the workflows. Runs queue; other refs are refused.
- **Deploy** copies the compose files, Caddyfile and tunnel ingress, then `docker compose pull && up -d` in
  `/opt/platform` (Caddy and cloudflared restart only when their config changed) and in `/opt/baldosa`.
  Migrations run at start-up.
- **Web** is built with `VITE_API_BASE_URL=/baldosa/api` (same origin) and Vite `base: '/baldosa/'`.
- **Pulling private images**: the job's short-lived `GITHUB_TOKEN` (`packages: read`) is passed on stdin for
  the pull; no registry credential stays on the VM.
- **Fallback without Actions**: `just deploy-vm` builds all four images on the VM and restarts both stacks.
- **First move to this layout**: [`infra/platform/bootstrap.sh`](../infra/platform/bootstrap.sh), see the
  [Platform runbook](runbooks/platform.md).
- **Rollback**: redeploy the previous image tags ([Deploy runbook](runbooks/deploy.md)).

## 7. Observability

| Need | v1 approach |
|---|---|
| Logs | `tracing` JSON to stdout → `docker logs`; Docker log rotation (`max-size 10m`, `max-file 5`) |
| Uptime | Free external check (e.g. UptimeRobot / Better Stack) on `/healthz`, alerts by email |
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
