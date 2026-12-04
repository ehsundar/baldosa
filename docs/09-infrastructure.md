# 09 · Infrastructure

**Summary.** A single Hetzner Cloud VM runs Docker Compose with four long-lived containers:
`api`, `web`, `postgres`, `cloudflared` (plus a nightly backup job). The VM exposes **no** public HTTP ports;
Cloudflare Tunnel connects outbound and Cloudflare terminates TLS. The web app is a static build served by
the `web` container, and Cloudflare's CDN caches its hashed assets. Images and backups live in R2. A deploy workflow (on every push to `main`, a `v*` tag, or by hand) builds the
container images, pushes them to GHCR and deploys them over SSH.

---

## 1. Hostnames

| Hostname | Points to | Purpose |
|---|---|---|
| `baldosa.ehsandar.dev` | Cloudflare Tunnel → `web:8080` (nginx; SPA: unknown paths such as `/@12,-4` serve `index.html`), hashed `/assets/` cached at Cloudflare's edge | Web app |
| `baldosa-api.ehsandar.dev` | Cloudflare Tunnel → `api:8080` | API |
| `baldosa-cdn.ehsandar.dev` | R2 bucket `baldosa-public` custom domain | All public reads: `world.json`, chunks, tile documents, images |
| `vpn.ehsandar.dev` | VM public IP, **DNS only** (not proxied) | Owner's personal WireGuard VPN, UDP 51820 — not part of Baldosa; see [`infra/vpn/`](../infra/vpn/README.md) and [ADR-0014](adr/0014-wireguard-vpn-on-the-vm.md) |

> **Why `baldosa-api` and not `api.baldosa`?** Cloudflare's free Universal SSL certificate covers the
> apex and **one** level of subdomain (`*.ehsandar.dev`). `api.baldosa.ehsandar.dev` is two levels deep
> and would need Advanced Certificate Manager (paid). Flat names stay free. See
> [ADR-0006](adr/0006-cloudflare-tunnel-and-flat-subdomains.md).

## 2. Deployment topology

```mermaid
flowchart TB
    subgraph gh[GitHub]
        repo[repo] --> ci[Actions]
        ci --> ghcr[(GHCR image)]
    end

    subgraph cfz[Cloudflare]
        dns[DNS + TLS + WAF]
        r2i[(R2 baldosa-public)]
        r2p[(R2 baldosa-private<br/>uploads + originals)]
        r2b[(R2 baldosa-backups)]
    end

    subgraph vm[Hetzner VM · Ubuntu LTS · docker compose]
        cfd[cloudflared]
        api[api]
        web[web<br/>nginx · static build]
        pg[(postgres<br/>volume pgdata)]
        bk[backup<br/>cron container]
    end

    ci -- ssh: compose pull && up -d --> vm
    ghcr -. pull .-> api
    ghcr -. pull .-> web
    dns <--> cfd
    cfd --> api
    cfd --> web
    api --> pg
    api --> r2i
    api --> r2p
    bk --> pg
    bk --> r2b
```

## 3. Hetzner VM

| Item | Choice |
|---|---|
| Type | CX22-class (2 vCPU, 4 GB RAM, 40 GB disk) — ample for a hobby workload |
| OS | Ubuntu 24.04 LTS, unattended security upgrades |
| Access | SSH key only, non-root `deploy` user, password login disabled |
| Firewall | Hetzner Cloud Firewall: inbound **22/tcp** (optionally restricted to own IPs) and **51820/udp** (personal WireGuard VPN, [ADR-0014](adr/0014-wireguard-vpn-on-the-vm.md)); everything else closed |
| VPN | WireGuard `wg0` + VPN-only `unbound` on the host (outside Compose), configured by [`infra/vpn/setup.sh`](../infra/vpn/README.md) |
| Runtime | Docker Engine + Compose plugin |
| Shared host | The VM also runs another, unrelated project (its own compose project and a Caddy on ports 80/443). Baldosa publishes no host port and only adds the compose project `baldosa-production` in `/opt/baldosa`, so the two never collide |
| Backups | Hetzner snapshots weekly (cheap extra safety) + application backups to R2 |

## 4. Compose services

| Service | Image | Notes |
|---|---|---|
| `postgres` | `postgres:17` | Volume `pgdata`; not published on any host port; healthcheck `pg_isready` |
| `api` | `ghcr.io/<owner>/baldosa-api:<sha>` ([`server/Dockerfile`](../server/Dockerfile): Debian slim, non-root uid 10001, read-only root fs) | Config from `.env` via compose; `depends_on: postgres (healthy)`; healthcheck `/readyz` |
| `web` | `ghcr.io/<owner>/baldosa-web:<sha>` ([`infra/web/Dockerfile`](../infra/web/Dockerfile): Vite build on unprivileged nginx, read-only root fs) | Serves `clients/web/dist` on :8080 with SPA fallback ([`infra/web/nginx.conf`](../infra/web/nginx.conf)): `/assets/*` `public, max-age=31536000, immutable` (cached by Cloudflare's edge and browsers; 404s are not), `index.html` `no-cache` (revalidated, so a deploy shows at once); healthcheck `/healthz`. `VITE_API_BASE_URL` is a build argument |
| `cloudflared` | `cloudflare/cloudflared:<pinned>` | Tunnel `baldosa-hetzner`, **locally managed**: created with the `cloudflared` CLI, credentials from the token in `.env`, ingress `baldosa-api.ehsandar.dev → http://api:8080` and `baldosa.ehsandar.dev → http://web:8080` from [`infra/cloudflared/config.yml`](../infra/cloudflared/config.yml) (mounted read-only from `/opt/baldosa/cloudflared/`); healthcheck `tunnel ready` |
| `backup` | `ghcr.io/<owner>/baldosa-backup:<sha>` ([`infra/backup/`](../infra/backup/): Alpine + `pg_dump` 17 + `rclone`, non-root) | Nightly 03:00 UTC: `pg_dump -Fc` → `baldosa-backups/pg/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly; unhealthy after 26 h without a successful backup |

All services: `restart: unless-stopped`, Docker log rotation, `no-new-privileges` and dropped
capabilities (except `postgres`). The compose file ([`infra/docker-compose.yml`](../infra/docker-compose.yml),
project name `baldosa-production`) and `cloudflared` config live in `infra/`. Secrets live only in
`/opt/baldosa/.env` on the VM (mode 600; template [`infra/.env.production.example`](../infra/.env.production.example))
and in GitHub Actions secrets — never in Git. Each container receives only the variables it needs.

## 5. Configuration and secrets

The API reads its configuration from `server/config/default.toml` (compiled in) overridden by environment
variables named `BALDOSA_<SECTION>__<KEY>` (double underscore between levels), plus `DATABASE_URL` as-is;
see [Development §7](10-development.md#7-server-configuration). Other containers keep their own variable names.

| Variable | Read by | Where | Secret? |
|---|---|---|---|
| `POSTGRES_PASSWORD` (URL-safe, e.g. `openssl rand -hex 32`) | postgres, api, backup | VM `.env` | yes |
| `DATABASE_URL` (built from `POSTGRES_PASSWORD`) | api | compose file | — |
| `BALDOSA_ENVIRONMENT=production` | api | compose file (fixed) | no |
| `BALDOSA_LOG__FORMAT=json` | api | compose file (fixed) | no |
| `BALDOSA_SERVER__TRUST_CF_CONNECTING_IP=true` (client address for rate limits; safe because the API has no published port, only the tunnel) | api | compose file (fixed) | no |
| `API_IMAGE`, `API_TAG`, `BACKUP_IMAGE`, `BACKUP_TAG`, `WEB_IMAGE`, `WEB_TAG` | compose | VM `.env` (tags pinned by the deploy workflow) | no |
| `BALDOSA_SERVER__CORS_ORIGINS=["https://baldosa.ehsandar.dev"]` | api | VM `.env` | no |
| `BALDOSA_AUTH__GOOGLE_WEB_CLIENT_ID` (web OAuth client id, published in `/v1/config`) | api | VM `.env` | no |
| `BALDOSA_AUTH__GOOGLE_CLIENT_IDS` (further audiences, e.g. iOS) | api | VM `.env` | no |
| `BALDOSA_AUTH__ADMIN_EMAILS` | api | VM `.env` | no (private) |
| `BALDOSA_PUBLIC__WEB_BASE_URL=https://baldosa.ehsandar.dev` (share links; must be `https`) | api | compose default / VM `.env` | no |
| `BALDOSA_AUTH__SESSION_COOKIE_DOMAIN` (optional; unset or empty = host-only cookie) | api | VM `.env` | no |
| `BALDOSA_STORAGE__ENDPOINT` (`https://<account_id>.r2.cloudflarestorage.com`), `BALDOSA_STORAGE__ACCESS_KEY_ID`, `BALDOSA_STORAGE__SECRET_ACCESS_KEY`, `BALDOSA_STORAGE__PUBLIC_BUCKET`, `BALDOSA_STORAGE__PRIVATE_BUCKET` | api | VM `.env` | yes |
| `BALDOSA_PUBLIC__CDN_BASE_URL=https://baldosa-cdn.ehsandar.dev` | api | VM `.env` | no |
| `BALDOSA_CLOUDFLARE__PURGE_TOKEN` (cache purge on the zone only, for unpublishing; from M4) | api | VM `.env` | yes |
| `R2_BACKUP_ENDPOINT`, `R2_BACKUP_ACCESS_KEY_ID`, `R2_BACKUP_SECRET_ACCESS_KEY`, `R2_BACKUP_BUCKET` (separate key, scoped to the backup bucket) | backup | VM `.env` | yes |
| `BACKUP_TIME_UTC`, `BACKUP_KEEP_DAILY`, `BACKUP_KEEP_MONTHLY` | backup | VM `.env` (defaults 03:00, 30, 12) | no |
| `CLOUDFLARE_TUNNEL_TOKEN` (`cloudflared tunnel token baldosa-hetzner`) | cloudflared | VM `.env` | yes |
| `SSH_HOST`, `SSH_USER`, `SSH_DEPLOY_KEY`, `SSH_KNOWN_HOSTS` | CI (`deploy.yml`) | GitHub `production` environment secrets | yes |
| `API_BASE_URL`, `CDN_BASE_URL` (optional overrides) | CI | GitHub `production` environment variables | no |

`BALDOSA_DEV_AUTH` must never be set in production. `BALDOSA_ENVIRONMENT=production` makes the API
refuse to start when it is: in production, start-up fails if `dev_auth` is true, if the storage keys
equal the compiled-in local defaults (or are empty), if `public.cdn_base_url` or any `server.cors_origins`
entry is not `https://` or points at `localhost` / `127.0.0.1`, or if `log.format` is `pretty`. In every
environment each `server.cors_origins` entry must be a bare `http(s)://host[:port]` origin (no path, no
`*`). List values (`BALDOSA_AUTH__GOOGLE_CLIENT_IDS`, `BALDOSA_AUTH__ADMIN_EMAILS`) take a JSON array or
a comma-separated string.

The buckets themselves — names, public domain, CORS, lifecycle and lock rules — are described in
[`infra/r2/buckets.json`](../infra/r2/buckets.json) and applied with `just r2-apply` (wrangler); change
the file, never the dashboard. R2 API tokens are scoped per bucket with the least privilege: the API's token can only read/write the
public and private media buckets (and presign `PUT`s for the private one). The backup token is an
"Object Read & Write" token scoped to `baldosa-backups` only: the container lists and reads dumps (restore,
`--prune`), writes new ones and deletes pruned ones, so it needs read, write and delete there and nothing
elsewhere. Because that token can delete backups, also add an R2 **bucket lock** (retention rule) on
`baldosa-backups`, prefix `pg/`, for slightly less than the daily window (e.g. 28 days with
`BACKUP_KEEP_DAILY=30`; longer would make pruning fail), so a leaked token or a pruning bug cannot
destroy recent dumps; the lifecycle rule (delete after 400 days) stays as the upper bound.

## 6. CI/CD

```mermaid
flowchart LR
    push[push / PR] --> chk[server.yml · web.yml<br/>fmt · clippy · tests · sqlx check<br/>tsc · lint · tests · schema diff]
    trig[push to main · v* tag · manual run<br/>main or v* only] --> dchk[deploy.yml: server checks<br/>server.yml]
    dchk --> img[build + push<br/>baldosa-api · baldosa-web · baldosa-backup :sha]
    img --> dep[ssh deploy<br/>copy compose · pull · up -d]
    dep --> smoke[smoke test<br/>API /readyz · web /healthz]
    smoke --> latest[tag :latest<br/>= deployed :sha]
```

- **Checks** (`server.yml`, `web.yml`) run on every push and PR. **Server tests** run against a Postgres
  service container; lint builds use `SQLX_OFFLINE=true` with the checked-in `.sqlx/` cache, as does the
  image build.
- **Every push to `main` deploys** ([`deploy.yml`](../.github/workflows/deploy.yml), in the GitHub
  `production` environment), filtered by path: `server/`, `clients/web/`, `contracts/`, the compose file, the
  tunnel ingress, `infra/backup/`, `infra/web/` or the server workflows. Docs-only commits deploy nothing.
  `v*` tags and manual runs deploy too. Runs queue (never cancel each other). It refuses any ref other than
  `main` or a `v*` tag. All three images are rebuilt on every deploy (layer caches keep unchanged ones fast). `deploy.yml` runs the full server checks
  (`server.yml`, as a reusable workflow) before it pushes any image; images are pushed as `:<sha>` only,
  and `:latest` is moved to that digest only after the deploy and the smoke test (API `/readyz`, web `/healthz`) succeeds.
- **Deploy** copies `infra/docker-compose.yml` to the VM, then runs
  `API_TAG=<sha> BACKUP_TAG=<sha> WEB_TAG=<sha> docker compose pull api backup web && docker compose up -d`. Migrations run
  at start-up; the old container keeps serving until the new one is healthy only if we add a blue/green
  step — for v1, a few seconds of downtime are acceptable.
- **Web** is an image like the API: `infra/web/Dockerfile` builds `clients/web` with the production
  `VITE_API_BASE_URL` (a build argument from the `API_BASE_URL` variable) and serves it with nginx. No
  Cloudflare API token is needed anywhere in CI.
- **Pulling private images**: the deploy job passes its short-lived `GITHUB_TOKEN` (`packages: read`) to the
  VM on stdin, logs in to ghcr.io for the pull and logs out again; no registry credential is stored on the VM.
- **Fallback without Actions**: `just deploy-vm` copies the sources to the VM, builds all three images natively
  there (`linux/amd64`, BuildKit container capped at 2.2 GB and low CPU priority so the other project on the
  host is not starved), tagged with the short commit SHA, and restarts the stack with those local images.
- **Rollback**: redeploy the previous image tag (see [Deploy runbook](runbooks/deploy.md)).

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
