# 09 · Infrastructure

**Summary.** One Hetzner Cloud VM serves everything on `ehsandar.dev`
([ADR-0019](adr/0019-native-processes-one-caddy-monorepo.md)). Cloudflare is the only way in: the
Cloudflare Tunnel carries every hostname to **one native Caddy** on `127.0.0.1:8000`, which routes each path
to **a process on loopback or a static directory** ([ADR-0017](adr/0017-single-origin-path-routing.md)). The
Rust services (identity, baldosa-api, finexito, cms, store, messaging) are **systemd units**, not containers; web builds are
directories Caddy serves itself; **only Python would run in containers**, and today nothing does. PostgreSQL 17 runs on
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
| `ehsandar.dev/store/api/webhooks/stripe` | `store` on `127.0.0.1:8085` as `/webhooks/stripe`, **no `forward_auth`** (the store checks Stripe's signature) | Stripe's webhook ([Store](20-store.md)) |
| `ehsandar.dev/store/api/*` | `forward_auth` → `identity` `:8082/verify`, then `store` on `127.0.0.1:8085`, prefix stripped | Store and wallet API |
| `ehsandar.dev/store/*` | static `/srv/www/store/current` (SPA, like Baldosa's; `/store/checkout/dev/{order}` is a screen route like any other) | Store web app |
| `ehsandar.dev/<app>/api/v1/ui/screens/inbox[/*]`, `…/ui/actions/inbox.*`, `…/v1/inbox/*` (Baldosa, Finexito, the store) | `forward_auth` with the app's id, then `messaging` on `127.0.0.1:8088` as `/v1/mounts/<app>/…` (`messaging_inbox`) | Each app's inbox and its bell ([Messaging §8](23-messaging.md#8-the-inbox)) |
| `ehsandar.dev/messaging/api/*` | `forward_auth` → `identity` `:8082/verify`, then `messaging` on `127.0.0.1:8088`, prefix stripped | Messaging's admin section |
| `ehsandar.dev/messaging/hooks/*`, `ehsandar.dev/messaging/u/*` | `messaging` on `127.0.0.1:8088` as `/hooks/…`, `/u/…`, **no `forward_auth`** (`messaging_public`: the provider's signature, or the link's token, is the check) | Resend's webhooks; unsubscribe links |
| `ehsandar.dev/*` (anything else) | static `/srv/www/landing/current` | The personal landing page ([`landing/`](../landing/)) |
| `www.ehsandar.dev` | `308` to `ehsandar.dev` | |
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
        fx[finexito :8083<br/>systemd]
        cms[cms :8084<br/>systemd]
        st[store :8085 / :8086 internal<br/>systemd]
        www[/srv/www/baldosa · finexito · cms · store · landing/]
        bk[platform-backup.timer]
        pg[(PostgreSQL 17<br/>identity · baldosa · finexito · cms · store · *_staging)]
    end

    ci -- ssh: bundle → platform/deploy.sh --> vm
    dns <--> cfd
    cfd --> gw
    gw --> idp
    gw --> api
    gw --> fx
    gw --> st
    st -- :8090 internal --> api
    api -- :8086 internal --> st
    st -- socket, peer --> pg
    gw --> www
    fx -- socket, peer --> pg
    api -- socket, peer --> pg
    idp -- socket, peer --> pg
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
| Firewall | ufw: inbound **22/tcp** and **51820/udp** (WireGuard) only; 5432 open only to a container bridge (unused today) and the VPN. No HTTP port: the tunnel dials out. The Hetzner Cloud Firewall, if one is attached, should allow the same and nothing more |
| Set-up | [`platform/setup.sh`](../platform/setup.sh) (idempotent): Caddy and cloudflared from their apt repositories, rclone, PostgreSQL ([`platform/postgres/setup-host.sh`](../platform/postgres/setup-host.sh)), service users, directories, secret files from templates, ufw, then `deploy.sh config` |
| PostgreSQL | 17 from PGDG: a role and database per app and per staging copy. Native services connect over `/var/run/postgresql` with **`peer`** authentication (OS user = role, no password); containers (none today) and the VPN use TCP with a password (`/root/platform-db-credentials`); `sameuser` everywhere |
| VPN | WireGuard `wg0` + VPN-only `unbound`, [`platform/vpn/setup.sh`](../platform/vpn/README.md); from the VPN, `psql -h 10.77.77.1` reaches the databases |
| Backups | Hetzner snapshots weekly + nightly dumps of every database to R2 |

## 4. What runs

| Unit / container | What | Notes |
|---|---|---|
| `caddy.service` | Gateway (apt package, `/etc/caddy/Caddyfile` + `snippets.caddy`) | `127.0.0.1:8000`; admin API on `localhost:2019` for `systemctl reload caddy`. Strips client `X-Auth-*` headers (including `X-Auth-Roles`); sends `/<app>/api/v1/ui/screens/pages/*` to the CMS (`cms_pages`), and `/<app>/api/v1/ui/screens/content/*`, `/<app>/api/v1/ui/actions/content.*` and `/<app>/api/v1/media/*` too (`cms_content`, ADR-0029); sets `CF-Connecting-IP` to the resolved client |
| `cloudflared.service` | Tunnel `hetzner` ([unit](../platform/systemd/cloudflared.service)) | Locally managed ingress `/etc/cloudflared/config.yml`; `TUNNEL_TOKEN` in `/etc/cloudflared/env`; metrics on `127.0.0.1:20241` |
| `identity.service` | `/opt/identity/current/identity serve` ([unit](../platform/systemd/identity.service)) | User `identity`; `127.0.0.1:8081` public, `:8082` internal; health `/auth/readyz` |
| `baldosa-api.service` | `/opt/baldosa/current/baldosa serve` ([unit](../platform/systemd/baldosa-api.service)) | User `baldosa`; `127.0.0.1:8080`, `:8090` internal (the store's grant deliveries and the CMS's signed events, never routed); health `/readyz`; migrations (its own and the bus's) at start-up, then the one-off start-up tasks (`warmup.rs`); publisher and the bus (sweepers, ad projection, tile pictures) in-process; `BALDOSA_CMS__SECRET` pairs it with the CMS |
| `finexito.service` | `/opt/finexito/current/finexito serve` ([unit](../platform/systemd/finexito.service)) | User `finexito`; `127.0.0.1:8083`, `:8091` internal (the CMS's signed events, never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (task descriptions to and from the CMS); `FINEXITO_CMS__SECRET` pairs it with the CMS ([Finexito](17-finexito.md)) |
| `cms.service` | `/opt/cms/current/cms serve` ([unit](../platform/systemd/cms.service)) | User `cms`; `127.0.0.1:8084`, `:8087` internal (the apps' signed document calls, never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (picture processing, events to apps); answers every app's `/pages/` and `/content/` mounts and picture uploads; secrets: storage (Baldosa's buckets, prefix `cms/`) and one shared secret per app, filled in by `deploy.sh` ([CMS](18-cms.md), [Templates and documents](22-content-templates.md)) |
| `store.service` | `/opt/store/current/store serve` ([unit](../platform/systemd/store.service)) | User `store`; `127.0.0.1:8085` public, `:8086` internal (the apps' wallet calls, never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus (deliveries to apps, schedules) in-process; calls Stripe ([Store](20-store.md)) |
| `messaging.service` | `/opt/messaging/current/messaging serve` ([unit](../platform/systemd/messaging.service)) | User `messaging`; `127.0.0.1:8088` public, `:8089` internal (identity's and the CMS's signed events, apps' message requests; never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (planning, sending through Resend, provider events); released once `vars.MESSAGING_ENABLED` is true ([Messaging](23-messaging.md)) |
| `platform-backup.timer` → `.service` | [`platform/backup/`](../platform/backup/) scripts, 03:00 UTC daily | OS user `backup` (peer → role `backup`, `pg_read_all_data`); `pg_dump -Fc` of each database in `BACKUP_DATABASES` → `baldosa-backups/pg/<db>/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly |
| `postgresql@17-main` | The database server; databases `identity`, `baldosa`, `finexito`, `cms`, `store`, `messaging` | see §3 |

Native units run hardened: their own user, `ProtectSystem=strict`, `PrivateTmp`, `NoNewPrivileges`, no
capabilities, `@system-service` syscall filter, `MemoryDenyWriteExecute`, a `MemoryMax`. Logs go to the
journal (`journalctl -u baldosa-api`). Docker is installed but disabled: no containers run.

**Releases.** `identity`, `baldosa-api`, `finexito-api`, `cms-api`, `store-api` and `messaging-api` live in `/opt/<app>/releases/<sha>/`, web builds in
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
| `/etc/baldosa/env` | `BALDOSA_AUTH__SERVICE_SECRET` (same value as identity's), `BALDOSA_STORE__SECRET` (same value as the store's `STORE_SUBSCRIBERS__BALDOSA__SECRET`), admin emails, R2 endpoint, keys and bucket names | [`baldosa.env.example`](../platform/env/baldosa.env.example) |
| unit `store.service` | environment `production`, JSON logs, binds (public and internal), Baldosa's internal URL, `DATABASE_URL` (socket, peer) | — |
| `/etc/store/env` | `STORE_PAYMENTS__PROVIDER`, `STORE_STRIPE__SECRET_KEY`, `STORE_STRIPE__WEBHOOK_SECRET`, `STORE_SUBSCRIBERS__BALDOSA__SECRET` | [`store.env.example`](../platform/env/store.env.example) |
| unit `messaging.service` | environment `production`, JSON logs, binds (public and internal), identity's internal URL, email connector `resend`, `DATABASE_URL` (socket, peer) | — |
| `/etc/messaging/env` | `MESSAGING_CONNECTORS__RESEND__API_KEY`, `…__WEBHOOK_SECRET`; filled in by `platform messaging-link`: the secrets shared with identity (`MESSAGING_IDENTITY__SERVICE_SECRET`, `…__EVENTS_SECRET`) and the CMS (`MESSAGING_CMS__SECRET`), and `MESSAGING_UNSUBSCRIBE__SECRET` | [`messaging.env.example`](../platform/env/messaging.env.example) |
| `/etc/cloudflared/env` | `TUNNEL_TOKEN` | [`cloudflared.env.example`](../platform/env/cloudflared.env.example) |
| `/etc/platform/backup.env` | `BACKUP_DATABASES`, R2 backup endpoint, keys, bucket, retention | [`backup.env.example`](../platform/env/backup.env.example) |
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
    web --> dep[bundle: platform/ landing/ + tarballs<br/>scp → /opt/platform/src]
    dep --> cfg[deploy.sh config<br/>gateway · tunnel · units]
    cfg --> rel[deploy.sh release ×4<br/>identity · baldosa-api · baldosa-web · landing]
    rel --> smoke[smoke through the gateway<br/>+ public check]
```

- **No CI on pushes or PRs** (to save Actions minutes). The checks are reusable workflows that only the
  deploy runs, in parallel with the builds, and nothing reaches the VM until all are green; each can also be
  run by hand from the Actions tab. `just ci` runs the same checks, tests and web builds locally; run it
  before pushing (`just release` runs it before tagging).
- **A `v*` tag deploys to production** ([`deploy.yml`](../.github/workflows/deploy.yml), GitHub `production`
  environment): `just release v1.2.3` tags `main` and pushes the tag. `just deploy v1.2.3` re-runs an
  existing tag. Runs queue; any ref that is not a `v*` tag is refused.
- **Dev is deployed without CI**, from a local build.
- **Binaries** are compiled on the Ubuntu runner; it must be no newer than the VM's OS (glibc). TLS is rustls,
  so libc is the only dependency.
- **Config** (`deploy.sh config`): the Caddyfile is validated before it replaces the old one and Caddy only
  reloads when it changed; cloudflared and the services restart only when their unit or config changed. The
  deploy workflow runs it with `--releases-follow`: changed units are only reloaded, and each app restarts in
  its own release step, so a unit that sets something only the new binary knows never starts the old one
  (that took the store down on 2026-12-12).
- **Web** is built with `VITE_API_BASE_URL=/baldosa/api` (same origin) and Vite `base: '/baldosa/'`.
- **Without Actions**: `just deploy-config` pushes `platform/` and `landing/` from a clean
  checkout and applies them; binaries are only built in CI.
- **Rollback**: `just rollback <app>` (or `platform rollback <app>` on the VM) — see the
  [Deploy runbook](runbooks/deploy.md).

## 7. Observability

| Need | v1 approach |
|---|---|
| Logs | `tracing` JSON to the journal (`journalctl -u baldosa-api -u identity`) |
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
