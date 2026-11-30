# 09 · Infrastructure

**Summary.** A single Hetzner Cloud VM runs Docker Compose with three long-lived containers:
`api`, `postgres`, `cloudflared` (plus a nightly backup job). The VM exposes **no** public HTTP ports;
Cloudflare Tunnel connects outbound and Cloudflare terminates TLS. The web app is a static build on
Cloudflare. Images and backups live in R2. CI builds a container image on every push to `main` and
deploys it over SSH.

---

## 1. Hostnames

| Hostname | Points to | Purpose |
|---|---|---|
| `baldosa.ehsandar.dev` | Cloudflare static hosting (SPA: unknown paths such as `/@12,-4` serve `index.html`) | Web app |
| `baldosa-api.ehsandar.dev` | Cloudflare Tunnel → `api:8080` | API |
| `baldosa-cdn.ehsandar.dev` | R2 bucket `baldosa-public` custom domain | All public reads: `world.json`, chunks, tile documents, images |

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
        static[Static assets<br/>web build]
        r2i[(R2 baldosa-public)]
        r2p[(R2 baldosa-private<br/>uploads + originals)]
        r2b[(R2 baldosa-backups)]
    end

    subgraph vm[Hetzner VM · Ubuntu LTS · docker compose]
        cfd[cloudflared]
        api[api]
        pg[(postgres<br/>volume pgdata)]
        bk[backup<br/>cron container]
    end

    ci -- wrangler deploy --> static
    ci -- ssh: compose pull && up -d --> vm
    ghcr -. pull .-> api
    dns --> static
    dns <--> cfd
    cfd --> api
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
| Firewall | Hetzner Cloud Firewall: inbound **22/tcp only** (optionally restricted to own IPs); everything else closed |
| Runtime | Docker Engine + Compose plugin |
| Backups | Hetzner snapshots weekly (cheap extra safety) + application backups to R2 |

## 4. Compose services

| Service | Image | Notes |
|---|---|---|
| `postgres` | `postgres:17` | Volume `pgdata`; not published on any host port |
| `api` | `ghcr.io/<owner>/baldosa-api:<sha>` | Reads config from `.env`; `depends_on: postgres (healthy)`; healthcheck `/readyz` |
| `cloudflared` | `cloudflare/cloudflared` | `tunnel run` with token from `.env`; routes `baldosa-api.ehsandar.dev → http://api:8080` |
| `backup` | small image with `pg_dump` + `rclone`/`aws` CLI | Nightly 03:00 UTC: `pg_dump -Fc` → `s3://baldosa-backups/pg/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly |

The compose file and `cloudflared` config live in `infra/`. Secrets live only in `/opt/baldosa/.env` on the
VM (mode 600) and in GitHub Actions secrets — never in Git.

## 5. Configuration and secrets

The API reads its configuration from `server/config/default.toml` (compiled in) overridden by environment
variables named `BALDOSA_<SECTION>__<KEY>` (double underscore between levels), plus `DATABASE_URL` as-is;
see [Development §7](10-development.md#7-server-configuration). Other containers keep their own variable names.

| Variable | Read by | Where | Secret? |
|---|---|---|---|
| `DATABASE_URL`, `POSTGRES_PASSWORD` | api, postgres, backup | VM `.env` | yes |
| `BALDOSA_ENVIRONMENT=production` | api | VM `.env` | no |
| `BALDOSA_LOG__FORMAT=json` | api | VM `.env` | no |
| `BALDOSA_SERVER__CORS_ORIGINS=["https://baldosa.ehsandar.dev"]` | api | VM `.env` | no |
| `BALDOSA_AUTH__GOOGLE_CLIENT_IDS` (from M2) | api | VM `.env` | no |
| `BALDOSA_AUTH__ADMIN_EMAILS` (from M2) | api | VM `.env` | no (private) |
| `BALDOSA_AUTH__SESSION_COOKIE_DOMAIN` (optional; unset = host-only cookie) | api | VM `.env` | no |
| `BALDOSA_STORAGE__ENDPOINT` (`https://<account_id>.r2.cloudflarestorage.com`), `BALDOSA_STORAGE__ACCESS_KEY_ID`, `BALDOSA_STORAGE__SECRET_ACCESS_KEY`, `BALDOSA_STORAGE__PUBLIC_BUCKET`, `BALDOSA_STORAGE__PRIVATE_BUCKET` | api | VM `.env` | yes |
| `BALDOSA_PUBLIC__CDN_BASE_URL=https://baldosa-cdn.ehsandar.dev` | api | VM `.env` | no |
| `BALDOSA_CLOUDFLARE__PURGE_TOKEN` (cache purge on the zone only, for unpublishing; from M4) | api | VM `.env` | yes |
| `R2_BACKUP_*` (separate key, scoped to the backup bucket) | backup | VM `.env` | yes |
| `CLOUDFLARE_TUNNEL_TOKEN` | cloudflared | VM `.env` | yes |
| `SSH_DEPLOY_KEY`, `CLOUDFLARE_API_TOKEN` (static deploy) | CI | GitHub secrets | yes |

`BALDOSA_DEV_AUTH` must never be set in production. `BALDOSA_ENVIRONMENT=production` makes the API
refuse to start when it is: in production, start-up fails if `dev_auth` is true, if the storage keys
equal the compiled-in local defaults (or are empty), if `public.cdn_base_url` or any `server.cors_origins`
entry is not `https://` or points at `localhost` / `127.0.0.1`, or if `log.format` is `pretty`. In every
environment each `server.cors_origins` entry must be a bare `http(s)://host[:port]` origin (no path, no
`*`). List values (`BALDOSA_AUTH__GOOGLE_CLIENT_IDS`, `BALDOSA_AUTH__ADMIN_EMAILS`) take a JSON array or
a comma-separated string.

R2 API tokens are scoped per bucket with the least privilege: the API's token can only read/write the
public and private media buckets (and presign `PUT`s for the private one); the backup token can only write the backups bucket.

## 6. CI/CD

```mermaid
flowchart LR
    push[push / PR] --> chk[check<br/>fmt · clippy · tests · sqlx check<br/>tsc · lint · tests · schema diff]
    chk -->|main only| img[build + push<br/>api image :sha]
    chk -->|main only| webb[vite build<br/>clients/web]
    img --> dep[ssh deploy<br/>compose pull + up -d]
    webb --> wr[deploy static assets]
    dep --> smoke[smoke test<br/>/readyz]
```

- **Server tests** run against a Postgres service container (`sqlx` needs a DB for compile-time query
  checks, or use `SQLX_OFFLINE=true` with the checked-in `.sqlx/` cache).
- **Deploy** is `docker compose pull api && docker compose up -d api`. Migrations run at start-up; the
  old container keeps serving until the new one is healthy only if we add a blue/green step — for v1,
  a few seconds of downtime are acceptable.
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
| Cloudflare DNS, TLS, Tunnel, static hosting | €0 |
| R2 (≤ 10 GB, no egress fees) | €0 |
| Domain | already owned |
| **Total** | **≈ €5–6** |
